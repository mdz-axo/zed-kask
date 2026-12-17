//! Reader semantics for NIP-23 articles, NIP-22 comments, NIP-09
//! deletion, NIP-40 expiration, and listening-archive handoff.
//!
//! Everything here is a pure function over the events the Nostr tools
//! already returned. The reader does not fetch, sign, or publish; it
//! resolves what the panel already holds and hands selected items to the
//! current listening archive. Protocol truth stays with the events and
//! their relays.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write as _;
use std::path::{Path, PathBuf};

use hkask_ipc_wire::nostr_wire::WireEvent;
use hkask_types::hashing::sha256_bytes;
use serde::{Deserialize, Serialize};

use crate::nostr_event_model::Row;

/// The address of a NIP-23 article: `kind:pubkey:d`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct ArticleAddress {
    pub(crate) kind: u16,
    pub(crate) pubkey: String,
    pub(crate) d: String,
}

impl ArticleAddress {
    /// The address of a kind-30023 event, when it carries a non-empty
    /// `d` tag. Other kinds have no article address.
    pub(crate) fn from_event(event: &WireEvent) -> Option<Self> {
        if event.kind != 30023 {
            return None;
        }
        let d = event
            .tags
            .iter()
            .find(|tag| tag.first().map(String::as_str) == Some("d"))?
            .get(1)?
            .trim();
        if d.is_empty() {
            return None;
        }
        Some(Self {
            kind: event.kind,
            pubkey: event.author.clone(),
            d: d.to_string(),
        })
    }

    pub(crate) fn coordinate(&self) -> String {
        format!("{}:{}:{}", self.kind, self.pubkey, self.d)
    }
}

/// The ids of the latest version of each NIP-23 article in `events`.
///
/// Versions are ordered by `created_at`, then by event id as a
/// deterministic tie-break. Non-article events are ignored.
pub(crate) fn latest_article_ids(events: &[WireEvent]) -> BTreeSet<String> {
    let mut latest: BTreeMap<ArticleAddress, &WireEvent> = BTreeMap::new();
    for event in events {
        let Some(address) = ArticleAddress::from_event(event) else {
            continue;
        };
        match latest.get(&address) {
            Some(current) if (current.created_at, &current.id) >= (event.created_at, &event.id) => {
            }
            _ => {
                latest.insert(address, event);
            }
        }
    }
    latest.into_values().map(|event| event.id.clone()).collect()
}

/// Keep every non-article row and only the latest version of each
/// article. The input order is preserved.
pub(crate) fn latest_article_rows(rows: Vec<Row>) -> Vec<Row> {
    let events: Vec<WireEvent> = rows.iter().map(|row| row.event.clone()).collect();
    let latest = latest_article_ids(&events);
    rows.into_iter()
        .filter(|row| row.event.kind != 30023 || latest.contains(&row.event.id))
        .collect()
}

/// NIP-09 deletion targets observed in a set of events.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct DeletionIndex {
    pub(crate) event_ids: BTreeSet<String>,
    pub(crate) addresses: BTreeSet<String>,
}

impl DeletionIndex {
    /// Whether `event` is named by a kind-5 deletion request, either by
    /// event id (`e`) or by address (`a`). A deletion request is evidence
    /// of the author's request, not proof the event is gone from relays.
    pub(crate) fn is_deleted(&self, event: &WireEvent) -> bool {
        self.event_ids.contains(&event.id)
            || ArticleAddress::from_event(event)
                .is_some_and(|address| self.addresses.contains(&address.coordinate()))
    }
}

/// Index the NIP-09 deletion requests in `events`.
pub(crate) fn deletion_index<'a>(events: impl IntoIterator<Item = &'a WireEvent>) -> DeletionIndex {
    let mut index = DeletionIndex::default();
    for event in events {
        if event.kind != 5 {
            continue;
        }
        for tag in &event.tags {
            let Some(value) = tag.get(1).filter(|value| !value.is_empty()) else {
                continue;
            };
            match tag.first().map(String::as_str) {
                Some("e") => {
                    index.event_ids.insert(value.clone());
                }
                Some("a") => {
                    index.addresses.insert(value.clone());
                }
                _ => {}
            }
        }
    }
    index
}

/// The NIP-40 expiration time of an event, in Unix seconds.
pub(crate) fn expiration_of(event: &WireEvent) -> Option<u64> {
    event
        .tags
        .iter()
        .find(|tag| tag.first().map(String::as_str) == Some("expiration"))?
        .get(1)?
        .trim()
        .parse()
        .ok()
}

/// Whether an event's NIP-40 expiration has passed at `now`.
pub(crate) fn is_expired(event: &WireEvent, now: u64) -> bool {
    expiration_of(event).is_some_and(|expires_at| expires_at <= now)
}

/// One NIP-22 comment and its replies.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CommentNode {
    pub(crate) event: WireEvent,
    /// The comment's parent was not in the supplied set.
    pub(crate) parent_missing: bool,
    pub(crate) children: Vec<CommentNode>,
}

fn tag_value<'a>(event: &'a WireEvent, name: &str) -> Option<&'a str> {
    event
        .tags
        .iter()
        .find(|tag| tag.first().map(String::as_str) == Some(name))?
        .get(1)
        .map(String::as_str)
        .filter(|value| !value.is_empty())
}

/// Build the NIP-22 comment tree for `root_id` from `comments`.
///
/// A comment's parent is its lowercase `e` tag, falling back to the
/// uppercase root `E` tag, then to `root_id`. A comment whose parent is
/// absent from the set is a root with `parent_missing` set, so a gap is
/// visible rather than silently re-parented.
pub(crate) fn comment_tree(root_id: &str, comments: &[WireEvent]) -> Vec<CommentNode> {
    let comments: Vec<&WireEvent> = comments.iter().filter(|event| event.kind == 1111).collect();
    let known: BTreeSet<&str> = comments.iter().map(|event| event.id.as_str()).collect();
    let mut by_parent: BTreeMap<&str, Vec<&WireEvent>> = BTreeMap::new();
    let mut roots: Vec<(&WireEvent, bool)> = Vec::new();

    for comment in &comments {
        let parent = tag_value(comment, "e")
            .or_else(|| tag_value(comment, "E"))
            .unwrap_or(root_id);
        if parent == root_id {
            roots.push((comment, false));
        } else if known.contains(parent) {
            by_parent.entry(parent).or_default().push(comment);
        } else {
            roots.push((comment, true));
        }
    }

    fn build(
        event: &WireEvent,
        parent_missing: bool,
        by_parent: &BTreeMap<&str, Vec<&WireEvent>>,
        seen: &mut BTreeSet<String>,
        depth: usize,
    ) -> CommentNode {
        let mut node = CommentNode {
            event: event.clone(),
            parent_missing,
            children: Vec::new(),
        };
        if depth >= 64 || !seen.insert(event.id.clone()) {
            return node;
        }
        if let Some(children) = by_parent.get(event.id.as_str()) {
            node.children = children
                .iter()
                .map(|child| build(child, false, by_parent, seen, depth + 1))
                .collect();
        }
        node
    }

    let mut seen = BTreeSet::new();
    roots
        .into_iter()
        .map(|(event, missing)| build(event, missing, &by_parent, &mut seen, 0))
        .collect()
}

/// A NIP-51 curation set (for example kind 30000 follow sets or kind
/// 30003 bookmark sets). Private entries live encrypted in `content`;
/// the reader records that they exist and never decrypts them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CurationSet {
    pub(crate) address: String,
    pub(crate) kind: u16,
    pub(crate) d: String,
    pub(crate) title: Option<String>,
    pub(crate) event_ids: Vec<String>,
    pub(crate) addresses: Vec<String>,
    pub(crate) has_private_entries: bool,
}

/// Parse the NIP-51 curation sets in `events` (kinds 30000 and 30003).
pub(crate) fn curation_sets(events: &[WireEvent]) -> Vec<CurationSet> {
    let mut sets = Vec::new();
    for event in events {
        if event.kind != 30000 && event.kind != 30003 {
            continue;
        }
        let Some(d) = tag_value(event, "d") else {
            continue;
        };
        let title = tag_value(event, "title")
            .or_else(|| tag_value(event, "name"))
            .map(str::to_string);
        let event_ids = event
            .tags
            .iter()
            .filter(|tag| tag.first().map(String::as_str) == Some("e"))
            .filter_map(|tag| tag.get(1).filter(|value| !value.is_empty()).cloned())
            .collect();
        let addresses = event
            .tags
            .iter()
            .filter(|tag| tag.first().map(String::as_str) == Some("a"))
            .filter_map(|tag| tag.get(1).filter(|value| !value.is_empty()).cloned())
            .collect();
        sets.push(CurationSet {
            address: format!("{}:{}:{d}", event.kind, event.author),
            kind: event.kind,
            d: d.to_string(),
            title,
            event_ids,
            addresses,
            has_private_entries: !event.content.trim().is_empty(),
        });
    }
    sets
}

/// A reader item handed to the current listening archive.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct ArchiveHandoff {
    pub(crate) id: String,
    pub(crate) source_post_id: String,
    pub(crate) kind: u16,
    pub(crate) author: Option<String>,
    pub(crate) created_at: Option<u64>,
    pub(crate) url: Option<String>,
    pub(crate) content_hash: String,
    pub(crate) evidence_ref: String,
    pub(crate) text_excerpt: Option<String>,
}

impl ArchiveHandoff {
    /// Build a handoff from an event. `content_hash` is SHA-256 of the
    /// stored excerpt, not of the full event; the event id remains the
    /// authoritative evidence pointer.
    pub(crate) fn from_event(event: &WireEvent, source_post_id: &str) -> Self {
        let excerpt: String = event.content.chars().take(500).collect();
        let content_hash = sha256_bytes(excerpt.as_bytes());
        Self {
            id: event.id.clone(),
            source_post_id: source_post_id.to_string(),
            kind: event.kind,
            author: Some(event.author.clone()),
            created_at: Some(event.created_at),
            url: None,
            content_hash,
            evidence_ref: format!("nostr:event:{}", event.id),
            text_excerpt: Some(excerpt),
        }
    }
}

/// Render a manual Substack draft from an event. The draft carries its
/// evidence pointer; publishing is a manual operator action.
pub(crate) fn substack_draft_markdown(event: &WireEvent) -> String {
    let title = tag_value(event, "title")
        .map(str::to_string)
        .or_else(|| {
            event
                .content
                .lines()
                .next()
                .map(|line| line.trim().trim_start_matches('#').trim().to_string())
                .filter(|line| !line.is_empty())
        })
        .unwrap_or_else(|| "Untitled".to_string());
    format!(
        "# {title}\n\nSource: `nostr:event:{}`\nAuthor: `{}`\n\n{}\n",
        event.id, event.author, event.content
    )
}

/// Write the manual Substack draft, creating its directory on first use.
pub(crate) fn write_substack_draft(path: &Path, event: &WireEvent) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("cannot create {}: {error}", parent.display()))?;
    }
    std::fs::write(path, substack_draft_markdown(event))
        .map_err(|error| format!("cannot write {}: {error}", path.display()))
}

/// Append one handoff as a JSON line. The file is created on first use.
pub(crate) fn append_handoff(path: &Path, item: &ArchiveHandoff) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("cannot create {}: {error}", parent.display()))?;
    }
    let line = serde_json::to_string(item).map_err(|error| format!("handoff JSON: {error}"))?;
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(|error| format!("cannot open {}: {error}", path.display()))?;
    writeln!(file, "{line}").map_err(|error| format!("cannot append {}: {error}", path.display()))
}

/// Resolve the handoff file for the current listening session.
///
/// Runtime state names the latest session; the handoff lives beside that
/// session's archive. With no session, it lives under the artifacts
/// root's `nostr-listening/reader-handoff.jsonl`.
pub(crate) fn current_handoff_path(data_dir: &Path, artifacts_dir: &Path) -> PathBuf {
    let state_path = data_dir.join("mcp/listening/state.json");
    let session_id = std::fs::read_to_string(state_path)
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .and_then(|state| {
            state
                .get("posts")?
                .as_object()?
                .values()
                .filter_map(|post| post.get("cursor")?.get("session_id")?.as_str())
                .next()
                .map(str::to_string)
        });
    match session_id {
        Some(session_id) => artifacts_dir
            .join("nostr-listening")
            .join(session_id)
            .join("reader-handoff.jsonl"),
        None => artifacts_dir
            .join("nostr-listening")
            .join("reader-handoff.jsonl"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(kind: u16, id: &str, author: &str, at: u64, tags: &[&[&str]]) -> WireEvent {
        WireEvent {
            id: id.to_string(),
            author: author.to_string(),
            created_at: at,
            kind,
            content: format!("content-{id}"),
            content_truncated: false,
            tags: tags
                .iter()
                .map(|tag| tag.iter().map(|s| s.to_string()).collect())
                .collect(),
            tags_truncated: false,
            sig: None,
            served_by: Vec::new(),
        }
    }

    #[test]
    fn latest_article_version_wins_per_address() {
        let author = "a".repeat(64);
        let old = event(30023, "old", &author, 10, &[&["d", "post"]]);
        let new = event(30023, "new", &author, 20, &[&["d", "post"]]);
        let other = event(30023, "other", &author, 15, &[&["d", "other"]]);
        let note = event(1, "note", &author, 30, &[]);
        let events = vec![old, new.clone(), other.clone(), note.clone()];
        let latest = latest_article_ids(&events);
        assert_eq!(
            latest,
            BTreeSet::from(["new".to_string(), "other".to_string()])
        );

        let rows: Vec<Row> = events
            .iter()
            .map(|event| Row {
                event: event.clone(),
                label: None,
                depth: 0,
                parent_missing: false,
                is_focus: false,
            })
            .collect();
        let kept = latest_article_rows(rows);
        let kept_ids: Vec<&str> = kept.iter().map(|row| row.event.id.as_str()).collect();
        assert_eq!(kept_ids, vec!["new", "other", "note"]);
    }

    #[test]
    fn deletion_index_matches_event_and_address_targets() {
        let author = "a".repeat(64);
        let article = event(30023, "article", &author, 10, &[&["d", "post"]]);
        let note = event(1, "note", &author, 10, &[]);
        let deletion = event(
            5,
            "del",
            &author,
            20,
            &[&["e", "note"], &["a", &format!("30023:{author}:post")]],
        );
        let index = deletion_index([&article, &note, &deletion]);
        assert!(index.is_deleted(&note));
        assert!(index.is_deleted(&article));
        assert!(!index.is_deleted(&deletion));
    }

    #[test]
    fn expiration_is_read_from_nip40() {
        let author = "a".repeat(64);
        let expiring = event(1, "e", &author, 10, &[&["expiration", "100"]]);
        let live = event(1, "l", &author, 10, &[&["expiration", "200"]]);
        assert!(is_expired(&expiring, 100));
        assert!(!is_expired(&live, 100));
        assert_eq!(expiration_of(&live), Some(200));
    }

    #[test]
    fn comment_tree_keeps_nesting_and_missing_parents_visible() {
        let author = "a".repeat(64);
        let root = "root".to_string();
        let top = event(1111, "top", &author, 1, &[&["E", &root]]);
        let reply = event(1111, "reply", &author, 2, &[&["E", &root], &["e", "top"]]);
        let orphan = event(
            1111,
            "orphan",
            &author,
            3,
            &[&["E", &root], &["e", "missing"]],
        );
        let tree = comment_tree(&root, &[top, reply, orphan]);
        assert_eq!(tree.len(), 2);
        assert_eq!(tree[0].event.id, "top");
        assert_eq!(tree[0].children[0].event.id, "reply");
        assert!(tree[1].parent_missing);
        assert_eq!(tree[1].event.id, "orphan");
    }

    #[test]
    fn curation_sets_keep_public_entries_and_mark_private_content() {
        let author = "a".repeat(64);
        let mut public = event(
            30003,
            "set",
            &author,
            10,
            &[
                &["d", "reading"],
                &["title", "Reading list"],
                &["e", "note-1"],
                &["a", "30023:author:post"],
            ],
        );
        public.content = String::new();
        let mut private = event(30000, "private", &author, 11, &[&["d", "secret"]]);
        private.content = "encrypted-private-entries".to_string();
        let sets = curation_sets(&[public, private]);
        assert_eq!(sets.len(), 2);
        assert_eq!(sets[0].address, format!("30003:{author}:reading"));
        assert_eq!(sets[0].title.as_deref(), Some("Reading list"));
        assert_eq!(sets[0].event_ids, vec!["note-1"]);
        assert_eq!(sets[0].addresses, vec!["30023:author:post"]);
        assert!(!sets[0].has_private_entries);
        assert!(sets[1].has_private_entries);
    }

    #[test]
    fn handoff_hashes_the_excerpt_and_appends_jsonl() {
        let author = "a".repeat(64);
        let note = event(1, "note", &author, 10, &[]);
        let item = ArchiveHandoff::from_event(&note, "nostr-core-follows");
        assert_eq!(item.content_hash, sha256_bytes(b"content-note"));
        assert_eq!(item.evidence_ref, "nostr:event:note");

        let dir = std::env::temp_dir().join(format!("nostr-reader-handoff-{}", std::process::id()));
        let path = dir.join("reader-handoff.jsonl");
        let _ = std::fs::remove_dir_all(&dir);
        append_handoff(&path, &item).expect("append handoff");
        append_handoff(&path, &item).expect("append again");
        let text = std::fs::read_to_string(&path).expect("read handoff");
        assert_eq!(text.lines().count(), 2);
        let parsed: ArchiveHandoff =
            serde_json::from_str(text.lines().next().expect("line")).expect("valid handoff");
        assert_eq!(parsed, item);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn substack_draft_is_manual_and_evidence_linked() {
        let author = "a".repeat(64);
        let article = event(
            30023,
            "article",
            &author,
            10,
            &[&["d", "post"], &["title", "A Title"]],
        );
        let markdown = substack_draft_markdown(&article);
        assert!(markdown.starts_with("# A Title\n"));
        assert!(markdown.contains("nostr:event:article"));
        assert!(markdown.contains("content-article"));

        let dir = std::env::temp_dir().join(format!("nostr-substack-draft-{}", std::process::id()));
        let path = dir.join("substack-draft.md");
        let _ = std::fs::remove_dir_all(&dir);
        write_substack_draft(&path, &article).expect("write draft");
        assert_eq!(
            std::fs::read_to_string(&path).expect("read draft"),
            markdown
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn current_handoff_path_uses_the_latest_session() {
        let root = std::env::temp_dir().join(format!("nostr-reader-state-{}", std::process::id()));
        let data = root.join("data");
        let artifacts = root.join("artifacts");
        std::fs::create_dir_all(data.join("mcp/listening")).expect("state dir");
        std::fs::write(
            data.join("mcp/listening/state.json"),
            r#"{"version":1,"posts":{"p":{"cursor":{"session_id":"2026-12-16T212839Z-nostr-core-follows"}}}}"#,
        )
        .expect("state");
        assert_eq!(
            current_handoff_path(&data, &artifacts),
            artifacts
                .join("nostr-listening")
                .join("2026-12-16T212839Z-nostr-core-follows")
                .join("reader-handoff.jsonl")
        );
        std::fs::remove_dir_all(&root).ok();
    }
}
