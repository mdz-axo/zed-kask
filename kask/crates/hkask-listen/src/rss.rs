//! Pure RSS 2.0 and Atom 1.0 parser using `quick-xml`.
//!
//! Computes exact SHA-256 `content_hash`, classifies Substack/publisher paywall
//! & truncation markers, strips HTML for bounded excerpts, and filters by UTC window.

use chrono::{DateTime, Utc};
use hkask_types::hashing::sha256_bytes;
use quick_xml::Reader;
use quick_xml::events::Event;
use serde::{Deserialize, Serialize};

use crate::error::ListenError;

/// Paywall / truncation classification for RSS/Substack items.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccessLabel {
    PublicFull,
    PublicTruncated,
    PaidSubscriberOnly,
    Unknown,
}

/// Normalized item matching `session-archive.schema.json` `items[]` and
/// `crates/nostr_panel/src/reader.rs::ArchiveHandoff`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EvidenceItem {
    pub id: String,
    pub source_post_id: String,
    pub kind: serde_json::Value,
    #[serde(default)]
    pub author: Option<String>,
    #[serde(default)]
    pub created_at: Option<serde_json::Value>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub content_hash: Option<String>,
    pub evidence_ref: String,
    #[serde(default)]
    pub text_excerpt: Option<String>,
}

pub const MAX_EXCERPT_CHARS: usize = 450;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedFeed {
    pub title: String,
    pub raw_item_count: usize,
    pub items: Vec<ParsedFeedItem>,
    pub unparsed_dates: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedFeedItem {
    pub evidence: EvidenceItem,
    pub title: String,
    pub access_label: AccessLabel,
    pub access_marker: String,
    pub published_epoch: Option<i64>,
}

/// Parse an RSS 2.0 or Atom 1.0 XML payload into normalized `EvidenceItem`s,
/// keeping only items within `[window_start, window_end]` (UTC Unix seconds).
pub fn parse_feed_xml(
    xml: &[u8],
    post_id: &str,
    kind: &str,
    feed_url: &str,
    window_start: i64,
    window_end: i64,
) -> Result<ParsedFeed, ListenError> {
    let mut reader = Reader::from_reader(xml);
    reader.config_mut().trim_text(false);

    let mut buf = Vec::new();
    let mut feed_title = String::new();
    let mut in_item = false;
    let mut in_author = false;
    let mut active_tag: Option<String> = None;

    let mut raw_item_count = 0usize;
    let mut unparsed_dates = 0usize;
    let mut items = Vec::new();

    // Per-item accumulators
    let mut cur_title = String::new();
    let mut cur_link = String::new();
    let mut cur_guid = String::new();
    let mut cur_date = String::new();
    let mut cur_author = String::new();
    let mut cur_content = String::new();
    let mut cur_description = String::new();
    let mut has_content_encoded = false;

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(ref e)) => {
                let name = e.name().as_ref().to_ascii_lowercase();
                if name == "item" || name == "entry" {
                    in_item = true;
                    raw_item_count += 1;
                    cur_title.clear();
                    cur_link.clear();
                    cur_guid.clear();
                    cur_date.clear();
                    cur_author.clear();
                    cur_content.clear();
                    cur_description.clear();
                    has_content_encoded = false;
                    active_tag = None;
                } else if in_item {
                    if name == "author" {
                        in_author = true;
                    } else if name == "link" && cur_link.is_empty() {
                        if let Some(href) = attr_value(e, "href") {
                            cur_link = href;
                        }
                        active_tag = Some(name);
                    } else {
                        if name == "content:encoded" || name == "content" {
                            has_content_encoded = true;
                        }
                        active_tag = Some(name);
                    }
                } else if name == "title" && feed_title.is_empty() {
                    active_tag = Some("feed_title".into());
                }
            }
            Ok(Event::Empty(ref e)) => {
                if in_item {
                    let name = e.name().as_ref().to_ascii_lowercase();
                    if name == "link"
                        && cur_link.is_empty()
                        && let Some(href) = attr_value(e, "href")
                    {
                        cur_link = href;
                    }
                }
            }
            Ok(Event::Text(e)) => {
                let text = quick_xml::escape::unescape(e.as_ref())
                    .map(|c| c.into_owned())
                    .unwrap_or_else(|_| e.as_ref().to_string());
                push_text(
                    &active_tag,
                    in_author,
                    &text,
                    &mut feed_title,
                    &mut cur_title,
                    &mut cur_link,
                    &mut cur_guid,
                    &mut cur_date,
                    &mut cur_author,
                    &mut cur_content,
                    &mut cur_description,
                );
            }
            Ok(Event::CData(e)) => {
                let text = e.as_ref().to_string();
                push_text(
                    &active_tag,
                    in_author,
                    &text,
                    &mut feed_title,
                    &mut cur_title,
                    &mut cur_link,
                    &mut cur_guid,
                    &mut cur_date,
                    &mut cur_author,
                    &mut cur_content,
                    &mut cur_description,
                );
            }
            Ok(Event::GeneralRef(e)) => {
                let resolved = match e.as_ref() {
                    "lt" => Some("<".to_string()),
                    "gt" => Some(">".to_string()),
                    "amp" => Some("&".to_string()),
                    "quot" => Some("\"".to_string()),
                    "apos" => Some("'".to_string()),
                    "nbsp" => Some(" ".to_string()),
                    _ => e.resolve_char_ref().ok().flatten().map(|ch| ch.to_string()),
                };
                if let Some(text) = resolved {
                    push_text(
                        &active_tag,
                        in_author,
                        &text,
                        &mut feed_title,
                        &mut cur_title,
                        &mut cur_link,
                        &mut cur_guid,
                        &mut cur_date,
                        &mut cur_author,
                        &mut cur_content,
                        &mut cur_description,
                    );
                }
            }
            Ok(Event::End(ref e)) => {
                let name = e.name().as_ref().to_ascii_lowercase();
                if name == "item" || name == "entry" {
                    in_item = false;
                    in_author = false;
                    active_tag = None;

                    let published_epoch = parse_feed_timestamp(cur_date.trim());
                    if published_epoch.is_none() && !cur_date.trim().is_empty() {
                        unparsed_dates += 1;
                    }
                    let in_window =
                        published_epoch.is_some_and(|ts| ts >= window_start && ts <= window_end);
                    if !in_window {
                        continue;
                    }

                    let title = cur_title.trim().to_string();
                    let link = cur_link.trim().to_string();
                    let guid = cur_guid.trim().to_string();
                    let id = if !guid.is_empty() {
                        guid.clone()
                    } else if !link.is_empty() {
                        link.clone()
                    } else {
                        sha256_bytes(title.as_bytes())
                    };
                    let body = if !cur_content.trim().is_empty() {
                        cur_content.as_str()
                    } else {
                        cur_description.as_str()
                    };
                    let (access_label, access_marker) = classify_access(
                        body,
                        has_content_encoded && !cur_content.trim().is_empty(),
                    );
                    let content_hash = sha256_bytes(body.as_bytes());
                    let excerpt_body = if access_label == AccessLabel::PaidSubscriberOnly {
                        "[paid_subscriber_only — metadata recorded only]".to_string()
                    } else {
                        strip_html_and_truncate(body, MAX_EXCERPT_CHARS)
                    };
                    let text_excerpt = if title.is_empty() {
                        excerpt_body
                    } else if excerpt_body.is_empty() {
                        title.clone()
                    } else {
                        format!("{title} — {excerpt_body}")
                    };
                    let evidence_ref = if !guid.is_empty() {
                        format!("{feed_url}#{guid}")
                    } else if !link.is_empty() {
                        link.clone()
                    } else {
                        feed_url.to_string()
                    };

                    items.push(ParsedFeedItem {
                        evidence: EvidenceItem {
                            id,
                            source_post_id: post_id.to_string(),
                            kind: serde_json::Value::String(kind.to_string()),
                            author: (!cur_author.trim().is_empty())
                                .then(|| cur_author.trim().to_string()),
                            created_at: published_epoch.map(serde_json::Value::from),
                            url: (!link.is_empty()).then_some(link),
                            content_hash: Some(content_hash),
                            evidence_ref,
                            text_excerpt: Some(text_excerpt),
                        },
                        title,
                        access_label,
                        access_marker,
                        published_epoch,
                    });
                } else if name == "author" {
                    in_author = false;
                    active_tag = None;
                } else {
                    active_tag = None;
                }
            }
            Ok(Event::Eof) => break,
            Err(e) => return Err(ListenError::Xml(e.to_string())),
            _ => {}
        }
        buf.clear();
    }

    if feed_title.trim().is_empty() && raw_item_count == 0 {
        return Err(ListenError::Xml(
            "response did not contain a valid RSS or Atom feed".into(),
        ));
    }

    Ok(ParsedFeed {
        title: feed_title.trim().to_string(),
        raw_item_count,
        items,
        unparsed_dates,
    })
}

#[allow(clippy::too_many_arguments)]
fn push_text(
    active_tag: &Option<String>,
    in_author: bool,
    text: &str,
    feed_title: &mut String,
    cur_title: &mut String,
    cur_link: &mut String,
    cur_guid: &mut String,
    cur_date: &mut String,
    cur_author: &mut String,
    cur_content: &mut String,
    cur_description: &mut String,
) {
    let Some(tag) = active_tag.as_deref() else {
        return;
    };
    match tag {
        "feed_title" => feed_title.push_str(text),
        "title" => cur_title.push_str(text),
        "link" if cur_link.is_empty() => cur_link.push_str(text),
        "guid" | "id" => cur_guid.push_str(text),
        "pubdate" | "published" | "updated" if cur_date.is_empty() => cur_date.push_str(text),
        "dc:creator" => cur_author.push_str(text),
        "name" if in_author => cur_author.push_str(text),
        "content:encoded" | "content" => cur_content.push_str(text),
        "description" | "summary" => cur_description.push_str(text),
        _ => {}
    }
}

fn attr_value(e: &quick_xml::events::BytesStart<'_>, key: &str) -> Option<String> {
    e.attributes()
        .flatten()
        .find(|a| a.key.as_ref() == key)
        .and_then(|a| a.normalized_value(quick_xml::XmlVersion::Implicit1_0).ok())
        .map(|v| v.into_owned())
}

pub fn parse_feed_timestamp(raw: &str) -> Option<i64> {
    if raw.is_empty() {
        return None;
    }
    if let Ok(dt) = DateTime::parse_from_rfc2822(raw) {
        return Some(dt.with_timezone(&Utc).timestamp());
    }
    if let Ok(dt) = DateTime::parse_from_rfc3339(raw) {
        return Some(dt.with_timezone(&Utc).timestamp());
    }
    None
}

fn classify_access(body: &str, has_full_content_tag: bool) -> (AccessLabel, String) {
    let lower = body.to_ascii_lowercase();
    for marker in [
        "this post is for paid subscribers",
        "subscribe to continue reading",
        "already a paid subscriber?",
    ] {
        if lower.contains(marker) {
            return (AccessLabel::PaidSubscriberOnly, marker.to_string());
        }
    }
    for marker in ["continue reading", "read more</a>"] {
        if lower.contains(marker) {
            return (AccessLabel::PublicTruncated, marker.to_string());
        }
    }
    if has_full_content_tag && body.trim().len() > 200 {
        return (AccessLabel::PublicFull, "content_encoded_present".into());
    }
    (AccessLabel::Unknown, "none".into())
}

pub fn strip_html_and_truncate(html: &str, max_chars: usize) -> String {
    let mut out = String::with_capacity(html.len().min(max_chars + 64));
    let mut in_tag = false;
    let mut last_was_space = true;
    for ch in html.chars() {
        match ch {
            '<' => {
                in_tag = true;
                if !last_was_space {
                    out.push(' ');
                    last_was_space = true;
                }
            }
            '>' => in_tag = false,
            _ if !in_tag => {
                if ch.is_whitespace() {
                    if !last_was_space {
                        out.push(' ');
                        last_was_space = true;
                    }
                } else {
                    out.push(ch);
                    last_was_space = false;
                }
            }
            _ => {}
        }
    }
    let decoded = out
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#8217;", "'")
        .replace("&#8220;", "\"")
        .replace("&#8221;", "\"")
        .replace("&#8212;", "—");
    decoded.trim().chars().take(max_chars).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_rss2_paywall_and_window_filter() {
        let xml = br#"<?xml version="1.0" encoding="UTF-8"?>
        <rss version="2.0" xmlns:content="http://purl.org/rss/1.0/modules/content/" xmlns:dc="http://purl.org/dc/elements/1.1/">
          <channel>
            <title>Test Substack</title>
            <item>
              <title><![CDATA[Public Essay]]></title>
              <link>https://example.substack.com/p/public</link>
              <guid>guid-1</guid>
              <pubDate>Mon, 21 Dec 2026 16:31:42 GMT</pubDate>
              <dc:creator><![CDATA[Jane Doe]]></dc:creator>
              <content:encoded><![CDATA[<p>This is a full public essay with plenty of substantive text to clear the two hundred character threshold for full public content classification so that the deterministic parser labels it accurately as public_full without any shell awk bugs.</p>]]></content:encoded>
            </item>
            <item>
              <title><![CDATA[Paid Post]]></title>
              <link>https://example.substack.com/p/paid</link>
              <guid>guid-2</guid>
              <pubDate>Mon, 21 Dec 2026 12:00:00 GMT</pubDate>
              <content:encoded><![CDATA[<p>This post is for paid subscribers only.</p>]]></content:encoded>
            </item>
            <item>
              <title><![CDATA[Too Old]]></title>
              <link>https://example.substack.com/p/old</link>
              <guid>guid-3</guid>
              <pubDate>Mon, 01 Jan 2024 00:00:00 GMT</pubDate>
              <description>Old item</description>
            </item>
          </channel>
        </rss>"#;

        let start = parse_feed_timestamp("2026-12-01T00:00:00Z").unwrap();
        let end = parse_feed_timestamp("2026-12-30T00:00:00Z").unwrap();
        let parsed = parse_feed_xml(
            xml,
            "fri-substack",
            "substack_rss",
            "https://example.substack.com/feed",
            start,
            end,
        )
        .expect("parses");

        assert_eq!(parsed.title, "Test Substack");
        assert_eq!(parsed.raw_item_count, 3);
        assert_eq!(parsed.items.len(), 2);
        assert_eq!(parsed.items[0].access_label, AccessLabel::PublicFull);
        assert_eq!(parsed.items[0].evidence.author.as_deref(), Some("Jane Doe"));
        assert_eq!(
            parsed.items[1].access_label,
            AccessLabel::PaidSubscriberOnly
        );
        assert!(
            parsed.items[1]
                .evidence
                .text_excerpt
                .as_deref()
                .unwrap()
                .contains("paid_subscriber_only")
        );
    }

    #[test]
    fn parses_atom_feed() {
        let atom = br#"<?xml version="1.0" encoding="utf-8"?>
        <feed xmlns="http://www.w3.org/2005/Atom">
          <title>GitHub Releases</title>
          <entry>
            <id>tag:github.com,2008:Repository/1/v1.2.0</id>
            <title>Release v1.2.0</title>
            <link href="https://github.com/org/repo/releases/tag/v1.2.0"/>
            <updated>2026-12-28T10:00:00Z</updated>
            <author><name>alice</name></author>
            <content type="html">&lt;p&gt;Shipped deterministic RSS.&lt;/p&gt;</content>
          </entry>
        </feed>"#;

        let start = parse_feed_timestamp("2026-12-20T00:00:00Z").unwrap();
        let end = parse_feed_timestamp("2026-12-30T00:00:00Z").unwrap();
        let parsed = parse_feed_xml(
            atom,
            "gh-rel",
            "rss",
            "https://github.com/org/repo/releases.atom",
            start,
            end,
        )
        .expect("atom parses");

        assert_eq!(parsed.items.len(), 1);
        assert_eq!(parsed.items[0].evidence.author.as_deref(), Some("alice"));
        assert_eq!(
            parsed.items[0].evidence.url.as_deref(),
            Some("https://github.com/org/repo/releases/tag/v1.2.0")
        );
        assert_eq!(
            parsed.items[0].evidence.text_excerpt.as_deref(),
            Some("Release v1.2.0 — Shipped deterministic RSS.")
        );
    }
}
