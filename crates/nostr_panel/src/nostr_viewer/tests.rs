use super::*;
use crate::nostr_composer::PUBLISH_TOOL;
use gpui::{TestAppContext, size};
use hkask_ipc_wire::nostr_wire::{CLIENT_TOOL_NAMES, RELAY_TOOL_NAMES};
use image::Frame;
use std::collections::BTreeSet;

fn event(id: &str, at: u64, content: &str) -> Value {
    let root: String = "b".repeat(64);
    kind_event(1, id, at, content, &[&["e", root.as_str(), "", "root"]])
}

/// An event of any kind with its tags, as the tools return them.
fn kind_event(kind: u16, id: &str, at: u64, content: &str, tags: &[&[&str]]) -> Value {
    authored_event(&"a".repeat(64), kind, id, at, content, tags)
}

/// An event by a named author, as the tools return them.
fn authored_event(
    author: &str,
    kind: u16,
    id: &str,
    at: u64,
    content: &str,
    tags: &[&[&str]],
) -> Value {
    json!({
        "id": id,
        "author": author,
        "created_at": at,
        "kind": kind,
        "content": content,
        "content_truncated": false,
        "tags": tags,
        "tags_truncated": false,
    })
}

/// An event as the viewer's own `Row`, built the way `parse_surfaced`
/// builds it.
fn wire_row(value: &Value) -> Row {
    serde_json::from_value(value.clone()).expect("an event as the tools return it")
}

/// A tool the viewer names that a server does not have fails at
/// dispatch as "tool not found". The one media tool it names
/// (MEDIA_FETCH_IMAGE_TOOL) is the media server's own, pinned against
/// that server's generated list by `wire_tool_name_is_the_servers_own`
/// in hkask-mcp-media — the same chain, one link shorter.
#[test]
fn dispatched_tools_are_the_servers_own() {
    for tool in [
        ARCHIVE_TOOL,
        STATUS_TOOL,
        LOG_TOOL,
        SYNC_TOOL,
        CACHE_QUERY_TOOL,
        CACHE_INGEST_TOOL,
    ] {
        assert!(RELAY_TOOL_NAMES.contains(&tool), "{tool}");
    }
    assert!(CLIENT_TOOL_NAMES.contains(&THREAD_TOOL));
    assert!(CLIENT_TOOL_NAMES.contains(&PROFILE_TOOL));
    assert!(CLIENT_TOOL_NAMES.contains(&FETCH_TOOL));
    assert!(CLIENT_TOOL_NAMES.contains(&NOTIFICATIONS_TOOL));
    assert!(CLIENT_TOOL_NAMES.contains(&ACCOUNT_TOOL));
    assert!(CLIENT_TOOL_NAMES.contains(&DECODE_TOOL));
    assert!(CLIENT_TOOL_NAMES.contains(&BLOSSOM_ARCHIVE_TOOL));
    assert!(CLIENT_TOOL_NAMES.contains(&BLOSSOM_MIRROR_TOOL));
    assert!(CLIENT_TOOL_NAMES.contains(&PUBLISH_TOOL));
    assert!(hkask_ipc_wire::nostr_wire::BLOSSOM_TOOL_NAMES.contains(&BLOSSOM_STATUS_TOOL));
    assert!(
        !CLIENT_TOOL_NAMES.contains(&MEDIA_FETCH_IMAGE_TOOL)
            && !RELAY_TOOL_NAMES.contains(&MEDIA_FETCH_IMAGE_TOOL),
        "the fetch tool belongs to the media server, not a nostr server"
    );
}

#[test]
fn parse_decode_result_handles_npub_nevent_naddr_and_hex() {
    let nevent = parse_decode_result(&json!({
        "type": "nevent",
        "event_id_hex": "aa".repeat(32),
        "note": "note1abc",
        "author_hex": "bb".repeat(32),
        "kind": 1,
        "relay_hints": { "addresses": ["wss://nos.lol"], "contacted": false }
    }))
    .expect("nevent parses");
    assert_eq!(nevent.kind_label, "nevent");
    assert_eq!(
        nevent.event_id_hex.as_deref(),
        Some("aa".repeat(32).as_str())
    );
    assert_eq!(
        nevent.public_key_hex.as_deref(),
        Some("bb".repeat(32).as_str())
    );
    assert_eq!(nevent.relay_hints, vec!["wss://nos.lol"]);

    let hex = parse_decode_result(&json!({
        "type": "hex",
        "hex": "cc".repeat(32),
        "as_event_id": { "note": "note1cc" },
        "as_public_key": { "npub": "npub1cc" }
    }))
    .expect("hex parses");
    assert_eq!(hex.kind_label, "hex");
    assert_eq!(hex.note.as_deref(), Some("note1cc"));
    assert_eq!(hex.npub.as_deref(), Some("npub1cc"));

    assert!(parse_decode_result(&json!({})).is_err());
}

#[test]
fn auto_refresh_defaults_off() {
    let viewer = NostrViewer::new();
    assert!(!viewer.auto_refresh_enabled);
    assert!(viewer._auto_refresh_task.is_none());
}

/// expect: the archive query's result reads as the local archive feed,
/// and a read of relays as a different feed that says how the relays
/// answered.
#[test]
fn a_list_of_events_is_a_feed_named_for_where_it_came_from() {
    let archive = json!({ "returned": 1, "limit": 20, "events": [event("e1", 100, "hello")] });
    let Some(Ok(Surfaced::Feed(feed))) = parse_surfaced(&archive, FeedOrigin::Archive) else {
        panic!("the archive result is a feed");
    };
    assert_eq!(feed.name.as_ref(), "Local archive");
    assert_eq!(feed.rows.len(), 1);
    assert!(feed.rows[0].event.served_by.is_empty());
    assert!(feed.remarks.is_empty());

    let mut served = event("e2", 200, "from relays");
    served["served_by"] = json!(["wss://relay.example.com/"]);
    let read = json!({
        "events": [served],
        "relays": [
            { "address": "wss://relay.example.com/", "state": "complete" },
            { "address": "wss://down.example.com/", "state": "unreachable" },
        ],
        "every_relay_finished": false,
        "more_may_exist": true,
    });
    let Some(Ok(Surfaced::Feed(feed))) = parse_surfaced(&read, FeedOrigin::Conversation) else {
        panic!("a read of relays is a feed");
    };
    assert_eq!(feed.name.as_ref(), "Read from relays");
    assert_eq!(feed.rows[0].event.served_by, ["wss://relay.example.com/"]);
    assert_eq!(
        feed.remarks[0].text.as_ref(),
        "2 relays asked: 1 complete, 1 unreachable"
    );
    assert!(feed.remarks[0].caveat, "not every relay finished");
    assert!(feed.remarks[1].caveat, "more may exist");
}

/// expect: a conversation keeps each note's depth, its missing-parent
/// mark and the list of notes not found; notifications keep their type.
#[test]
fn a_conversation_and_notifications_keep_what_the_tool_said_about_each_note() {
    let mut reply = event("e2", 200, "a reply");
    reply["depth"] = json!(1);
    reply["parent_missing"] = json!(true);
    reply["is_focus"] = json!(true);
    let thread = json!({
        "root": "e1",
        "notes": [event("e1", 100, "root"), reply],
        "missing": ["e9"],
        "missing_count": 1,
    });
    let Some(Ok(Surfaced::Conversation(conversation))) =
        parse_surfaced(&thread, FeedOrigin::Conversation)
    else {
        panic!("a thread result is a conversation");
    };
    assert_eq!(conversation.root, "e1");
    assert_eq!(conversation.missing, ["e9"]);
    assert_eq!(conversation.rows[1].depth, 1);
    assert!(conversation.rows[1].parent_missing);
    assert!(conversation.rows[1].is_focus);
    assert!(!conversation.rows[0].is_focus);

    let mut reaction = event("e3", 300, "+");
    reaction["type"] = json!("reaction");
    let notifications = json!({ "notifications": [reaction] });
    let Some(Ok(Surfaced::Feed(feed))) = parse_surfaced(&notifications, FeedOrigin::Conversation)
    else {
        panic!("notifications are a feed");
    };
    assert_eq!(feed.name.as_ref(), "Notifications");
    assert_eq!(feed.rows[0].label.as_deref(), Some("reaction"));
}

/// expect: a result that is not events is left alone, and one whose
/// events are malformed is an error, not an empty feed.
#[test]
fn other_results_are_not_feeds_and_malformed_events_are_an_error() {
    assert!(parse_surfaced(&json!({ "state": "configured" }), FeedOrigin::Conversation).is_none());
    assert!(parse_surfaced(&json!({ "events": "no" }), FeedOrigin::Conversation).is_none());
    let malformed = json!({ "events": [{ "id": 7 }] });
    assert!(matches!(
        parse_surfaced(&malformed, FeedOrigin::Conversation),
        Some(Err(_))
    ));
}

/// expect: a control or direction-override character in third-party
/// text is shown, not obeyed; line breaks and tabs are kept.
#[test]
fn control_and_direction_override_characters_are_made_visible() {
    let shown = display_text("a\u{202E}b\u{0007}c\nd\te\u{2066}f");
    assert_eq!(shown.as_ref(), "a\u{FFFD}b\u{FFFD}c\nd\te\u{FFFD}f");
    assert_eq!(short_hex(&"ab".repeat(32)), "abababab…abab");
    assert_eq!(short_hex("short"), "short");
}

/// expect: a tool result from the conversation is shown whether it
/// arrives as text or as a value, and the newest result is what is on
/// screen; a thread result switches to the conversation and selects the
/// note that was asked for.
#[gpui::test]
fn tool_results_from_the_conversation_are_shown_in_either_transport(cx: &mut TestAppContext) {
    let viewer = cx.new(|_| NostrViewer::new());
    let as_text = json!({ "content": { "events": [event("e1", 100, "first")] } }).to_string();
    viewer.update(cx, |viewer, cx| {
        viewer.ingest_tool_result(&Value::String(as_text), cx);
        let feed = viewer.feed.as_ref().expect("a feed is shown");
        assert_eq!(feed.rows[0].event.id, "e1");
        assert_eq!(feed.origin, FeedOrigin::Conversation);
        assert_eq!(viewer.tab, ViewerTab::Timeline);

        let as_value = json!({ "content": { "events": [event("e2", 200, "second")] } });
        viewer.ingest_tool_result(&as_value, cx);
        assert_eq!(viewer.feed.as_ref().expect("a feed").rows[0].event.id, "e2");

        viewer.ingest_tool_result(&json!({ "content": { "state": "configured" } }), cx);
        assert_eq!(
            viewer.feed.as_ref().expect("a feed").rows[0].event.id,
            "e2",
            "a result that is not events changes nothing"
        );

        let mut asked = event("e4", 400, "asked for");
        asked["is_focus"] = json!(true);
        let thread = json!({ "root": "e3", "notes": [event("e3", 300, "root"), asked] });
        viewer.ingest_tool_result(&thread, cx);
        assert_eq!(viewer.tab, ViewerTab::Conversation);
        assert_eq!(viewer.selected.as_deref(), Some("e4"));
        assert_eq!(viewer.selected_row().expect("selected").event.id, "e4");
    });
}

/// expect: a result that answers an older request does not replace a
/// newer one.
#[test]
fn a_stale_answer_is_not_applied() {
    let mut request = Request::new();
    let first = request.begin();
    let second = request.begin();
    assert!(!request.finish(first, None), "the older answer is ignored");
    assert_eq!(request.state, Load::Loading);
    assert!(request.finish(second, Some("down".into())));
    assert_eq!(request.state, Load::Failed("down".into()));
}

/// expect: every kind the Timeline names by sentence names the spec
/// that defines it; a kind with no spec is shown by its NIP-01 range,
/// never an invented label.
#[test]
fn kind_labels_name_their_spec_and_unknown_kinds_fall_to_the_range() {
    for (kind, label, spec) in KIND_LABELS {
        assert!(!label.is_empty(), "kind {kind} has a label");
        assert!(
            spec.starts_with("NIP-"),
            "kind {kind} names its spec: {spec}"
        );
    }
    assert_eq!(kind_label(1111), Some(("commented", "NIP-22")));
    assert_eq!(kind_label(10002), Some(("set relay list", "NIP-65")));
    assert_eq!(
        kind_label(10050),
        None,
        "an app's private kind gets no invented label"
    );
    assert_eq!(kind_range_name(1), "regular");
    assert_eq!(kind_range_name(10050), "replaceable");
    assert_eq!(kind_range_name(25000), "ephemeral");
    assert_eq!(kind_range_name(30443), "addressable");
}

/// expect: an event's derived view — Note or Record — is decided by
/// its NIP-01 kind range, with kind 0 a Record (a client's own
/// state), kind 3 Follows and an article (30023) a Note.
#[test]
fn an_events_derived_view_is_decided_by_the_nip_01_range() {
    assert_eq!(kind_class(0), KindClass::Record);
    assert_eq!(kind_class(1), KindClass::Note);
    assert_eq!(kind_class(3), KindClass::Follows);
    assert_eq!(kind_class(7), KindClass::Note);
    assert_eq!(kind_class(1111), KindClass::Note);
    assert_eq!(kind_class(9999), KindClass::Note);
    assert_eq!(kind_class(10002), KindClass::Record);
    assert_eq!(kind_class(20000), KindClass::Ephemeral);
    assert_eq!(kind_class(30023), KindClass::Note);
    assert_eq!(kind_class(30443), KindClass::Record);
}

/// expect: a row says what it is, with a count from its tags; a kind
/// outside the table is named by its range with the count, never a
/// made-up app label.
#[test]
fn mute_list_preserves_event_mutes_but_not_rebuilt_pubkeys() {
    let author = "a".repeat(64);
    let muted_author = "b".repeat(64);
    let muted_event = "c".repeat(64);
    let row = wire_row(&authored_event(
        &author,
        10_000,
        "mute",
        1,
        "",
        &[&["p", &muted_author], &["e", &muted_event], &["t", "topic"]],
    ));

    let (mute, _) = NostrViewer::extract_nip51_from_rows(&[row]);
    let (_, authors, preserved, _) = mute.expect("mute list");
    assert!(authors.contains(&muted_author));
    assert!(
        preserved
            .iter()
            .any(|tag| tag.first().map(String::as_str) == Some("e")
                && tag.get(1) == Some(&muted_event)),
        "event mutes must survive the next author toggle: {preserved:?}"
    );
    assert!(
        !preserved
            .iter()
            .any(|tag| tag.first().map(String::as_str) == Some("p")),
        "author tags are rebuilt from the set: {preserved:?}"
    );
    assert!(
        preserved
            .iter()
            .any(|tag| tag.first().map(String::as_str) == Some("t")),
        "unrelated tags are preserved: {preserved:?}"
    );
}

#[test]
fn a_row_says_what_it_is_with_a_count_from_its_tags() {
    let author: String = "a".repeat(64);
    let one = wire_row(&authored_event(
        &author,
        3,
        "e1",
        100,
        "[]",
        &[&["p", &"b".repeat(64)]],
    ));
    assert_eq!(what_it_is(&one.event), "updated follows (1 person)");
    let four = wire_row(&authored_event(
        &author,
        3,
        "e2",
        100,
        "[]",
        &[
            &["p", &"b".repeat(64)],
            &["p", &"c".repeat(64)],
            &["p", &"d".repeat(64)],
            &["p", &"e".repeat(64)],
        ],
    ));
    assert_eq!(what_it_is(&four.event), "updated follows (4 people)");

    let relay_list = wire_row(&kind_event(
        10002,
        "e3",
        100,
        "",
        &[
            &["r", "wss://nostr.mom/"],
            &["r", "wss://nos.lol/"],
            &["r", "wss://nostr.bitcoiner.social/"],
        ],
    ));
    assert_eq!(what_it_is(&relay_list.event), "set relay list: 3 relays");

    let private = wire_row(&kind_event(
        10050,
        "e4",
        100,
        "AAEABQ",
        &[
            &["relay", "wss://a.example/"],
            &["relay", "wss://b.example/"],
        ],
    ));
    assert_eq!(
        what_it_is(&private.event),
        "kind 10050 (replaceable): 2 relays"
    );

    let profile = wire_row(&kind_event(0, "e5", 100, "{\"name\":\"mdz-axo\"}", &[]));
    assert_eq!(what_it_is(&profile.event), "set profile");
    let note = wire_row(&kind_event(1, "e6", 100, "hello", &[]));
    assert_eq!(what_it_is(&note.event), "posted a note");

    let referenced: String = "c".repeat(64);
    let comment = wire_row(&authored_event(
        &author,
        1111,
        "e7",
        100,
        "you - so are these the dm's?",
        &[
            &["E", referenced.as_str()],
            &["e", referenced.as_str()],
            &["p", referenced.as_str()],
            &["K", "1"],
            &["k", "1"],
        ],
    ));
    assert_eq!(
        what_it_is(&comment.event),
        "commented on a note by cccccccc…cccc"
    );
}

/// expect: a note shows its text; an article shows its title; a
/// profile shows its about; a record never shows its payload — the
/// one-line summary comes from its tags.
#[test]
fn a_note_shows_its_text_and_a_record_never_its_payload() {
    let note = wire_row(&kind_event(1, "e1", 100, "first line\nsecond", &[]));
    assert_eq!(supporting_line(&note.event), "first line");
    let titled = wire_row(&kind_event(
        30023,
        "e2",
        100,
        "# Heading\n\nBody",
        &[&["title", "An article"]],
    ));
    assert_eq!(supporting_line(&titled.event), "An article");
    let untitled = wire_row(&kind_event(30023, "e3", 100, "# Heading\n\nBody", &[]));
    assert_eq!(supporting_line(&untitled.event), "# Heading");
    let profile = wire_row(&kind_event(
        0,
        "e4",
        100,
        "{\"name\":\"mdz-axo\",\"about\":\"hi there\"}",
        &[],
    ));
    assert_eq!(supporting_line(&profile.event), "hi there");
    let follows = wire_row(&kind_event(3, "e5", 100, "[]", &[&["p", &"b".repeat(64)]]));
    assert_eq!(supporting_line(&follows.event), "");
    let encrypted = wire_row(&kind_event(
        10012,
        "e6",
        100,
        "ApyszrE+Dk4zm7chSUgGBfOQ",
        &[
            &["relay", "wss://a.example/"],
            &["relay", "wss://b.example/"],
        ],
    ));
    assert_eq!(supporting_line(&encrypted.event), "a.example, b.example");
}

/// expect: a reply's chip names the author of the note it answers,
/// from its tags and the page's names alone; an author the page does
/// not name keeps the shortened key; a note with no `e` tag starts a
/// thread and has no chip.
#[test]
fn a_reply_names_the_note_it_answers_from_its_tags_alone() {
    let referenced: String = "b".repeat(64);
    let answered_by: String = "c".repeat(64);
    let comment = wire_row(&kind_event(
        1111,
        "e1",
        100,
        "you - so are these the dm's?",
        &[
            &["E", referenced.as_str()],
            &["e", referenced.as_str()],
            &["p", answered_by.as_str()],
            &["K", "1"],
            &["k", "1"],
        ],
    ));
    let mut names: BTreeMap<String, AuthorProfile> = BTreeMap::new();
    names.insert(
        answered_by.clone(),
        AuthorProfile {
            name: Some("mdz".to_string()),
            nip05: None,
        },
    );
    let reply = reply_reference(&comment.event, &names).expect("a comment answers a note");
    assert_eq!(reply.note, referenced);
    assert_eq!(reply.label, "↳ in reply to @mdz");
    names.remove(&answered_by);
    let reply = reply_reference(&comment.event, &names).expect("a comment answers a note");
    assert_eq!(
        reply.label,
        format!("↳ in reply to @{}", short_hex(&answered_by))
    );
    // A kind-1 note with an `e` tag is a reply too; without a `p`
    // tag it names no author.
    let reply_note = wire_row(&event("e2", 100, "a reply"));
    let reply =
        reply_reference(&reply_note.event, &names).expect("a note with an e tag answers a note");
    assert_eq!(reply.note, referenced);
    assert_eq!(reply.label, "↳ in reply to a note");
    // A note with no `e` tag starts a thread; a profile is not a
    // reply.
    let root_note = wire_row(&kind_event(1, "e3", 100, "hello", &[]));
    assert_eq!(reply_reference(&root_note.event, &names), None);
    let profile = wire_row(&kind_event(0, "e4", 100, "{}", &[]));
    assert_eq!(reply_reference(&profile.event, &names), None);
}

/// expect: a kind 1 reply's chip answers its direct parent, not the
/// thread root — NIP-10 puts the root first among the `e` tags, so the
/// chip must read the markers, not the tag order; an unmarked `e`
/// beside a marker is a mention, never the parent; without markers the
/// positional scheme puts the parent last.
#[test]
fn a_text_notes_chip_answers_its_direct_parent_not_the_root() {
    let root: String = "b".repeat(64);
    let parent: String = "c".repeat(64);
    let parent_author: String = "d".repeat(64);
    let names: BTreeMap<String, AuthorProfile> = BTreeMap::new();
    let reply = wire_row(&kind_event(
        1,
        "e1",
        100,
        "a reply to a reply",
        &[
            &["e", root.as_str(), "", "root"],
            &["e", parent.as_str(), "", "reply"],
            &["p", parent_author.as_str()],
        ],
    ));
    let chip = reply_reference(&reply.event, &names).expect("a marked reply answers a note");
    assert_eq!(chip.note, parent);
    assert_eq!(
        chip.label,
        format!("↳ in reply to @{}", short_hex(&parent_author))
    );
    let mention = wire_row(&kind_event(
        1,
        "e2",
        100,
        "a reply with a mention",
        &[
            &["e", root.as_str(), "", "root"],
            &["e", parent.as_str()],
            &["p", parent_author.as_str()],
        ],
    ));
    let chip = reply_reference(&mention.event, &names).expect("a direct reply answers a note");
    assert_eq!(chip.note, root);
    let positional = wire_row(&kind_event(
        1,
        "e3",
        100,
        "an old-style reply",
        &[
            &["e", root.as_str()],
            &["e", parent.as_str()],
            &["p", parent_author.as_str()],
        ],
    ));
    let chip =
        reply_reference(&positional.event, &names).expect("a positional reply answers a note");
    assert_eq!(chip.note, parent);
    // A note whose only marked `e` tags are mentions declares no
    // parent, so it carries no reply chip.
    let mention_only = wire_row(&kind_event(
        1,
        "e4",
        100,
        "a note that mentions",
        &[&["e", root.as_str(), "", "mention"]],
    ));
    assert_eq!(reply_reference(&mention_only.event, &names), None);
}

/// expect: names and NIP-05 addresses come from the newest kind 0 in
/// the page; an author with none keeps the shortened key.
#[test]
fn names_come_from_the_newest_kind_0_in_the_page() {
    let author: String = "a".repeat(64);
    let older = wire_row(&authored_event(
        &author,
        0,
        "e1",
        100,
        "{\"name\":\"old\"}",
        &[],
    ));
    let newer = wire_row(&authored_event(
        &author,
        0,
        "e2",
        200,
        "{\"name\":\"mdz-axo\",\"nip05\":\"mdz-axo@example.com\"}",
        &[],
    ));
    let stranger: String = "b".repeat(64);
    let other = wire_row(&authored_event(&stranger, 1, "e3", 150, "hello", &[]));
    let names = names_from_rows(&[older, newer, other]);
    let profile = names
        .get(&author)
        .expect("the newest kind 0 names the author");
    assert_eq!(profile.name.as_deref(), Some("mdz-axo"));
    assert_eq!(profile.nip05.as_deref(), Some("mdz-axo@example.com"));
    assert!(!names.contains_key(&stranger));
    let broken: String = "c".repeat(64);
    let malformed = wire_row(&authored_event(&broken, 0, "e4", 100, "not json", &[]));
    assert!(names_from_rows(&[malformed]).is_empty());
}

/// expect: a row's time reads relative — now, then minutes, hours and
/// days — and falls back to the local clock for a claimed future
/// time, the local date beyond a week, and the unreadable claim.
#[test]
fn relative_time_reads_now_then_minutes_hours_and_days() {
    let offset = UtcOffset::UTC;
    let now = OffsetDateTime::from_unix_timestamp(1_000_000).expect("a fixed now");
    assert_eq!(relative_time_text(1_000_000, now, offset), "now");
    assert_eq!(relative_time_text(1_000_000 - 30, now, offset), "now");
    assert_eq!(relative_time_text(1_000_000 - 90, now, offset), "1m");
    assert_eq!(relative_time_text(1_000_000 - 3_700, now, offset), "1h");
    assert_eq!(relative_time_text(1_000_000 - 90_000, now, offset), "1d");
    let ahead = 1_000_000 + 60;
    assert_eq!(
        relative_time_text(ahead, now, offset),
        local_time_text(ahead, offset)
    );
    let old = 1_000_000 - 8 * 86_400;
    assert_eq!(
        relative_time_text(old, now, offset),
        day_text(old, now, offset)
    );
    assert_eq!(
        relative_time_text(u64::MAX, now, offset),
        format!("{} (not a date)", u64::MAX)
    );
}

/// expect: an author's face is drawn from the pubkey alone — one
/// author is always the same color, and two authors differ.
#[test]
fn an_authors_face_comes_from_the_pubkey_alone() {
    let author: String = "a".repeat(64);
    assert_eq!(identicon_color(&author), identicon_color(&author));
    let other: String = "b".repeat(64);
    assert_ne!(identicon_color(&author), identicon_color(&other));
}

/// expect: only a click made while a conversation is on screen
/// remembers the thread behind it, and never the thread asked for
/// itself.
#[test]
fn only_a_conversation_refocus_remembers_the_thread_behind() {
    let root: String = "b".repeat(64);
    let mut viewer = NostrViewer::new();
    viewer.tab = ViewerTab::Conversation;
    assert_eq!(viewer.thread_left_behind(&root), None);
    viewer.conversation = Some(Conversation {
        root: root.clone(),
        rows: Vec::new(),
        missing: Vec::new(),
        remarks: Vec::new(),
    });
    assert_eq!(viewer.thread_left_behind(&root), None);
    let other: String = "c".repeat(64);
    assert_eq!(viewer.thread_left_behind(&other), Some(root));
    viewer.tab = ViewerTab::Timeline;
    assert_eq!(viewer.thread_left_behind(&other), None);
}

/// expect: For reading collapses one author's records of one local
/// minute under one exact-count row, and nothing is dropped when the
/// group is expanded; Everything shows every row; a lone record
/// stays a row.
#[test]
fn for_reading_collapses_one_authors_records_of_one_minute_exactly() {
    let author: String = "a".repeat(64);
    let mut values = Vec::new();
    values.push(authored_event(
        &author,
        1111,
        "e0",
        600,
        "you - so are these the dm's?",
        &[&["e", &"f".repeat(64)]],
    ));
    values.push(authored_event(
        &author,
        3,
        "e1",
        500,
        "[]",
        &[&["p", &"b".repeat(64)]],
    ));
    for (id, kind) in [
        ("e2", 10002),
        ("e3", 10051),
        ("e4", 30443),
        ("e5", 10005),
        ("e6", 10007),
        ("e7", 10050),
        ("e8", 10086),
        ("e9", 10012),
        ("e10", 0),
    ] {
        values.push(authored_event(&author, kind, id, 100, "{}", &[]));
    }
    let rows: Vec<Row> = values.iter().map(wire_row).collect();
    let names = names_from_rows(&rows);
    let empty: HashSet<(String, i64)> = HashSet::new();

    let reading = timeline_lines(
        &rows,
        &names,
        TimelineFilter::ForReading,
        None,
        &empty,
        UtcOffset::UTC,
    );
    assert!(matches!(reading[0], TimelineLine::Divider { .. }));
    assert!(matches!(&reading[1], TimelineLine::Entry { row } if row.event.kind == 1111));
    assert!(matches!(&reading[2], TimelineLine::Entry { row } if row.event.kind == 3));
    match &reading[3] {
        TimelineLine::Collapsed { count, .. } => assert_eq!(*count, 9),
        other => panic!("the minute's nine records are collapsed, not {other:?}"),
    }
    assert_eq!(reading.len(), 4, "nothing else is on screen");

    let mut expanded: HashSet<(String, i64)> = HashSet::new();
    expanded.insert((author.clone(), minute_bucket(100, UtcOffset::UTC)));
    let expanded_view = timeline_lines(
        &rows,
        &names,
        TimelineFilter::ForReading,
        None,
        &expanded,
        UtcOffset::UTC,
    );
    assert_eq!(
        expanded_view.len(),
        4 + 9,
        "the collapsed row stays and every record follows"
    );
    assert!(
        expanded_view[4..]
            .iter()
            .all(|line| matches!(line, TimelineLine::Entry { .. }))
    );

    let everything = timeline_lines(
        &rows,
        &names,
        TimelineFilter::Everything,
        None,
        &empty,
        UtcOffset::UTC,
    );
    assert_eq!(everything.len(), 1 + 11, "one divider and every event");

    // A lone record stays a row: one event is not a group.
    let lone = vec![wire_row(&authored_event(
        &author,
        0,
        "z1",
        100,
        "{\"name\":\"solo\"}",
        &[],
    ))];
    let lone_names = names_from_rows(&lone);
    let lone_view = timeline_lines(
        &lone,
        &lone_names,
        TimelineFilter::ForReading,
        None,
        &empty,
        UtcOffset::UTC,
    );
    assert!(matches!(&lone_view[1], TimelineLine::Entry { row } if row.event.kind == 0));
}

/// expect: day dividers are drawn at each local day, and only there.
#[test]
fn day_dividers_are_drawn_at_each_local_day() {
    let author: String = "a".repeat(64);
    let rows = vec![
        wire_row(&authored_event(&author, 1, "e1", 86_401, "day 2", &[])),
        wire_row(&authored_event(&author, 1, "e2", 1, "day 1", &[])),
    ];
    let names = names_from_rows(&rows);
    let lines = timeline_lines(
        &rows,
        &names,
        TimelineFilter::ForReading,
        None,
        &HashSet::new(),
        UtcOffset::UTC,
    );
    assert!(matches!(lines[0], TimelineLine::Divider { at: 86_401 }));
    assert!(matches!(&lines[1], TimelineLine::Entry { row } if row.event.id == "e1"));
    assert!(matches!(lines[2], TimelineLine::Divider { at: 1 }));
    assert!(matches!(&lines[3], TimelineLine::Entry { row } if row.event.id == "e2"));
}

/// expect: the Threads feed shows only the notes that start a thread,
/// the Replies feed only the notes that answer one — the same
/// answer-a-note resolver the reply chip reads, so a note's chip and
/// its feed agree; a day whose every row is filtered out draws no
/// divider; For reading keeps the whole page.
#[test]
fn threads_and_replies_feeds_show_their_own_notes_only() {
    let root: String = "b".repeat(64);
    let parent: String = "c".repeat(64);
    let parent_author: String = "d".repeat(64);
    let commented: String = "e".repeat(64);
    let commenter: String = "f".repeat(64);
    let rows = vec![
        wire_row(&kind_event(
            3,
            "r3",
            3 * 86_400 + 200,
            "[]",
            &[&["p", root.as_str()]],
        )),
        wire_row(&kind_event(1, "n1", 2 * 86_400 + 190, "a post", &[])),
        wire_row(&kind_event(
            1,
            "n2",
            2 * 86_400 + 180,
            "a reply",
            &[
                &["e", root.as_str(), "", "root"],
                &["e", parent.as_str(), "", "reply"],
                &["p", parent_author.as_str()],
            ],
        )),
        wire_row(&kind_event(
            1111,
            "c1",
            2 * 86_400 + 170,
            "a comment",
            &[
                &["E", commented.as_str()],
                &["e", commented.as_str()],
                &["p", commenter.as_str()],
            ],
        )),
        wire_row(&kind_event(
            1,
            "n3",
            86_400 + 100,
            "a mention",
            &[&["e", root.as_str(), "", "mention"]],
        )),
        wire_row(&kind_event(0, "r1", 86_400 + 90, "{\"name\":\"mdz\"}", &[])),
    ];
    let names = names_from_rows(&rows);
    let empty: HashSet<(String, i64)> = HashSet::new();

    let threads = timeline_lines(
        &rows,
        &names,
        TimelineFilter::Threads,
        None,
        &empty,
        UtcOffset::UTC,
    );
    assert_eq!(threads.len(), 4, "two dividers and the two thread roots");
    assert!(matches!(threads[0], TimelineLine::Divider { at } if at == 2 * 86_400 + 190));
    assert!(matches!(&threads[1], TimelineLine::Entry { row } if row.event.id == "n1"));
    assert!(matches!(threads[2], TimelineLine::Divider { at } if at == 86_400 + 100));
    assert!(matches!(&threads[3], TimelineLine::Entry { row } if row.event.id == "n3"));

    let replies = timeline_lines(
        &rows,
        &names,
        TimelineFilter::Replies,
        None,
        &empty,
        UtcOffset::UTC,
    );
    assert_eq!(replies.len(), 3, "one divider and the two answers");
    assert!(matches!(replies[0], TimelineLine::Divider { at } if at == 2 * 86_400 + 180));
    assert!(matches!(&replies[1], TimelineLine::Entry { row } if row.event.id == "n2"));
    assert!(matches!(&replies[2], TimelineLine::Entry { row } if row.event.id == "c1"));

    let reading = timeline_lines(
        &rows,
        &names,
        TimelineFilter::ForReading,
        None,
        &empty,
        UtcOffset::UTC,
    );
    assert_eq!(reading.len(), 3 + 6, "three dividers and every event");
}

/// expect: the Timeline's empty message says whose truth it is — an
/// empty page is the query's truth, a page the filter empties is the
/// filter's, and the Following feed names which of its own truths
/// it is.
#[test]
fn the_empty_timeline_names_whose_truth_it_is() {
    let (title, _) = empty_timeline(TimelineFilter::ForReading, None, true);
    assert_eq!(title, "No events");
    let (title, _) = empty_timeline(TimelineFilter::Everything, None, true);
    assert_eq!(title, "No events");
    let (title, hint) = empty_timeline(TimelineFilter::Threads, None, false);
    assert_eq!(title, "No threads");
    assert!(hint.contains("starts a thread"));
    let (title, hint) = empty_timeline(TimelineFilter::Replies, None, false);
    assert_eq!(title, "No replies");
    assert!(hint.contains("answers another note"));
    let (title, hint) = empty_timeline(
        TimelineFilter::Following,
        Some(&Follows::Authors(BTreeSet::new())),
        false,
    );
    assert_eq!(title, "No notes from the authors you follow");
    assert!(hint.contains("allowlisted authors"));
    let (title, _) = empty_timeline(TimelineFilter::Following, Some(&Follows::NoIdentity), false);
    assert_eq!(title, "No identity set");
    let (title, _) = empty_timeline(
        TimelineFilter::Following,
        Some(&Follows::InvalidIdentity),
        false,
    );
    assert_eq!(title, "The npub is not usable");
    let (title, _) = empty_timeline(TimelineFilter::Following, Some(&Follows::NoList), false);
    assert_eq!(title, "No follows list of yours in the archive");
    let (title, _) = empty_timeline(TimelineFilter::Following, None, false);
    assert_eq!(title, "Nothing shown");
}

/// expect: a follows list is its `p` tags — every author it names —
/// and the identity setting reaches the archive read only in a shape
/// no error can echo as a secret.
#[test]
fn a_follows_list_is_its_p_tags_and_the_identity_shape_is_checked() {
    let friend: String = "b".repeat(64);
    let other: String = "c".repeat(64);
    let list = wire_row(&kind_event(
        3,
        "f1",
        100,
        "[]",
        &[
            &["p", friend.as_str()],
            &["p", other.as_str()],
            &["p", ""],
            &["e", friend.as_str()],
        ],
    ));
    assert_eq!(
        follows_of(&list.event),
        BTreeSet::from([friend, other]),
        "an empty p tag names no one"
    );

    assert!(identity_is_sendable("npub1something"));
    assert!(identity_is_sendable(&"b".repeat(64)));
    assert!(!identity_is_sendable("nsec1secret"));
    assert!(!identity_is_sendable("hello"));
    assert!(!identity_is_sendable(""));
}

/// expect: the Following feed shows only the notes of the authors
/// your own follows list names — records and strangers are filtered
/// out, a day whose every row is filtered out draws no divider, and
/// a follows answer that is not authors shows nothing.
#[test]
fn the_following_feed_shows_your_follows_notes_only() {
    let friend: String = "b".repeat(64);
    let stranger: String = "c".repeat(64);
    let rows = vec![
        wire_row(&authored_event(
            &friend,
            1,
            "n1",
            2 * 86_400 + 190,
            "a post",
            &[],
        )),
        wire_row(&authored_event(
            &friend,
            1111,
            "c1",
            2 * 86_400 + 180,
            "a comment",
            &[&["e", stranger.as_str()], &["p", stranger.as_str()]],
        )),
        wire_row(&authored_event(
            &friend,
            3,
            "r1",
            2 * 86_400 + 170,
            "[]",
            &[&["p", stranger.as_str()]],
        )),
        wire_row(&authored_event(
            &stranger,
            1,
            "n2",
            2 * 86_400 + 160,
            "a stranger",
            &[],
        )),
        wire_row(&authored_event(
            &friend,
            10002,
            "r2",
            86_400 + 100,
            "",
            &[&["r", "wss://nostr.mom/"]],
        )),
    ];
    let names = names_from_rows(&rows);
    let follows = Follows::Authors(BTreeSet::from([friend]));
    let lines = timeline_lines(
        &rows,
        &names,
        TimelineFilter::Following,
        Some(&follows),
        &HashSet::new(),
        UtcOffset::UTC,
    );
    assert_eq!(
        lines.len(),
        3,
        "one divider and the friend's note and comment"
    );
    assert!(matches!(lines[0], TimelineLine::Divider { at } if at == 2 * 86_400 + 190));
    assert!(matches!(&lines[1], TimelineLine::Entry { row } if row.event.id == "n1"));
    assert!(matches!(&lines[2], TimelineLine::Entry { row } if row.event.id == "c1"));

    for not_authors in [
        None,
        Some(Follows::NoIdentity),
        Some(Follows::InvalidIdentity),
        Some(Follows::NoList),
    ] {
        let lines = timeline_lines(
            &rows,
            &names,
            TimelineFilter::Following,
            not_authors.as_ref(),
            &HashSet::new(),
            UtcOffset::UTC,
        );
        assert!(
            lines.is_empty(),
            "a follows answer that is not authors shows nothing"
        );
    }
}

/// expect: with no identity set in the Nostr settings — the default
/// — the Following feed says so, without dispatching anything.
#[gpui::test]
fn with_no_identity_set_the_following_feed_says_so(cx: &mut TestAppContext) {
    cx.update(|cx| {
        if !cx.has_global::<settings::SettingsStore>() {
            settings::init(cx);
        }
    });
    let viewer = cx.new(|_| NostrViewer::new());
    viewer.update(cx, |viewer, cx| {
        viewer.load_follows(cx);
        assert_eq!(viewer.follows, Some(Follows::NoIdentity));
    });
}

/// A Following refresh rebuilds media state from the current archive ∪
/// Following rows. Media whose rows left both sources is dropped, including
/// its embedded player; media still shown by the archive is retained.
#[gpui::test]
fn following_refresh_rebuilds_media_state_from_the_current_union(cx: &mut TestAppContext) {
    cx.update(|cx| {
        if !cx.has_global::<settings::SettingsStore>() {
            settings::init(cx);
        }
    });
    let friend = "b".repeat(64);
    let response = std::sync::Arc::new(std::sync::Mutex::new(Ok(json!({
        "content": { "events": [authored_event(
            &friend,
            1,
            "feed-a-video",
            200,
            "a video",
            &[&[
                "imeta",
                "url https://media.example/a.mp4",
                "blurhash 00TSUA",
                "dim 2x1",
            ]],
        )] }
    })
    .to_string())));
    let calls = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let _invoker = hkask_tool_invoker::ScopedToolInvoker::install(Some(std::sync::Arc::new(
        FakePublishInvoker {
            response: response.clone(),
            calls,
        },
    )));
    let viewer = cx.new(|_| {
        let mut viewer = NostrViewer::new();
        viewer.follows = Some(Follows::Authors(BTreeSet::from([friend.clone()])));
        viewer
    });
    let widget = cx.new(|cx| {
        MediaWidget::new(
            MediaRef::new("/definitely/missing.png".into(), MediaKind::Image),
            cx,
        )
    });
    viewer.update(cx, |viewer, _cx| {
        viewer.video_widgets.insert("feed-a-video".into(), widget);
    });

    viewer.update(cx, |viewer, cx| viewer.load_following_feed(cx));
    cx.run_until_parked();

    viewer.read_with(cx, |viewer, _| {
        assert_eq!(
            viewer
                .media_attachments
                .keys()
                .map(String::as_str)
                .collect::<Vec<_>>(),
            ["feed-a-video"]
        );
        assert_eq!(
            viewer
                .media_previews
                .keys()
                .map(String::as_str)
                .collect::<Vec<_>>(),
            ["feed-a-video"]
        );
        assert!(viewer.video_widgets.contains_key("feed-a-video"));
    });

    // The archive still shows one video; a Following refresh must keep its
    // media state while dropping rows that left both sources.
    let archive_widget = cx.new(|cx| {
        MediaWidget::new(
            MediaRef::new("/definitely/missing.png".into(), MediaKind::Image),
            cx,
        )
    });
    viewer.update(cx, |viewer, _cx| {
        viewer.fetched_images.insert(
            "feed-b-image".into(),
            Arc::new(RenderImage::new(vec![Frame::new(image::RgbaImage::new(
                1, 1,
            ))])),
        );
        viewer.feed = Some(Feed {
            name: "Archive".into(),
            origin: FeedOrigin::Archive,
            rows: vec![wire_row(&authored_event(
                &friend,
                1,
                "archive-video",
                150,
                "an archived video",
                &[&[
                    "imeta",
                    "url https://media.example/archive.mp4",
                    "blurhash 00TSUA",
                    "dim 2x1",
                ]],
            ))],
            remarks: Vec::new(),
            complete: true,
        });
        viewer
            .video_widgets
            .insert("archive-video".into(), archive_widget);
    });
    *response.lock().expect("response") = Ok(json!({
        "content": { "events": [authored_event(
            &friend,
            1,
            "feed-b-image",
            100,
            "a photo",
            &[&[
                "imeta",
                "url https://media.example/b.jpg",
                "blurhash 00TSUA",
                "dim 2x1",
            ]],
        )] }
    })
    .to_string());

    viewer.update(cx, |viewer, cx| viewer.load_following_feed(cx));
    cx.run_until_parked();

    viewer.read_with(cx, |viewer, _| {
        assert_eq!(
            viewer
                .media_attachments
                .keys()
                .map(String::as_str)
                .collect::<Vec<_>>(),
            ["archive-video", "feed-b-image"],
            "feed A's media is gone; the archive and feed B remain"
        );
        assert_eq!(
            viewer
                .media_previews
                .keys()
                .map(String::as_str)
                .collect::<Vec<_>>(),
            ["archive-video", "feed-b-image"]
        );
        assert!(
            !viewer.video_widgets.contains_key("feed-a-video"),
            "the dropped row's player is released"
        );
        assert!(
            viewer.video_widgets.contains_key("archive-video"),
            "the archive's player survives a Following refresh"
        );
        assert!(
            viewer.fetched_images.contains_key("feed-b-image"),
            "the current feed's fetched image is retained"
        );
    });
}

/// expect: reactions are counted by the note each answers and the
/// emoji each carries — NIP-25's `+` and an empty content both read
/// as the like — a reaction naming no note counts for nothing, a
/// read that hits its limit marks every count a floor, and the row's
/// text says which.
#[test]
fn reactions_are_counted_by_the_note_they_answer() {
    let target: String = "b".repeat(64);
    let other: String = "c".repeat(64);
    let rows: Vec<Row> = [
        kind_event(
            7,
            "r1",
            100,
            "+",
            &[&["e", target.as_str()], &["p", &"a".repeat(64)]],
        ),
        kind_event(7, "r2", 99, "❤", &[&["e", target.as_str()]]),
        kind_event(7, "r3", 98, "+", &[&["e", other.as_str()]]),
        kind_event(7, "r4", 97, "+", &[]),
        kind_event(7, "r5", 96, "", &[&["e", target.as_str()]]),
        kind_event(1, "n1", 95, "a note", &[]),
    ]
    .iter()
    .map(wire_row)
    .collect();
    let (counts, clipped) = reaction_counts(&rows);
    let per_target = counts.get(&target).expect("the target's reactions");
    assert_eq!(
        per_target.get("👍"),
        Some(&2),
        "+ and the empty content read as the like"
    );
    assert_eq!(per_target.get("❤"), Some(&1));
    assert_eq!(per_target.len(), 2);
    assert_eq!(counts.get(&other).and_then(|per| per.get("👍")), Some(&1));
    assert_eq!(
        counts.len(),
        2,
        "a reaction naming no note counts for nothing"
    );
    assert!(!clipped);

    let full: Vec<Row> = (0..ARCHIVE_PAGE)
        .map(|ix| {
            wire_row(&kind_event(
                7,
                &format!("f{ix}"),
                100,
                "+",
                &[&["e", target.as_str()]],
            ))
        })
        .collect();
    let (counts, clipped) = reaction_counts(&full);
    assert_eq!(
        counts.get(&target).and_then(|per| per.get("👍")),
        Some(&(ARCHIVE_PAGE as u64))
    );
    assert!(
        clipped,
        "a read that hits its limit marks every count a floor"
    );

    let likes = BTreeMap::from([("👍".to_string(), 2), ("❤".to_string(), 1)]);
    assert_eq!(reactions_text(&likes, false), "👍 2 · ❤ 1");
    assert_eq!(reactions_text(&likes, true), "👍 2 · ❤ 1 · more may exist");
    assert_eq!(
        reactions_text(&BTreeMap::from([("👍".to_string(), 1)]), false),
        "👍 1"
    );
}

/// expect: a note's `imeta` tag (NIP-92, variadic `key value` pairs)
/// names the media it carries — url, blurhash, dimensions — and a
/// dimension that does not parse names none.
#[test]
fn an_imeta_tag_names_the_media_a_note_carries() {
    let note = wire_row(&kind_event(
        1,
        "n1",
        100,
        "a photo https://nostr.build/i/x.jpg",
        &[
            &[
                "imeta",
                "url https://nostr.build/i/x.jpg",
                "m image/jpeg",
                "blurhash 00TSUA",
                "dim 3024x4032",
            ],
            &["e", &"b".repeat(64)],
        ],
    ));
    let meta = media_of(&note.event).expect("the imeta tag names the media");
    assert_eq!(meta.url, "https://nostr.build/i/x.jpg");
    assert_eq!(meta.blurhash.as_deref(), Some("00TSUA"));
    assert_eq!(meta.dimensions, Some((3024, 4032)));

    let undated = wire_row(&kind_event(
        1,
        "n2",
        100,
        "a photo",
        &[&[
            "imeta",
            "url https://nostr.build/i/y.jpg",
            "blurhash 00TSUA",
            "dim not-a-size",
        ]],
    ));
    let meta = media_of(&undated.event).expect("the imeta tag still names the media");
    assert_eq!(
        meta.dimensions, None,
        "a dimension that does not parse names none"
    );

    let bare = wire_row(&kind_event(
        1,
        "n3",
        100,
        "a photo",
        &[&["imeta", "url https://nostr.build/i/z.jpg"]],
    ));
    let bare_meta = media_of(&bare.event).expect("imeta without blurhash still resolves");
    assert_eq!(bare_meta.blurhash, None);

    let plain = wire_row(&kind_event(1, "n4", 100, "a note", &[]));
    assert!(media_of(&plain.event).is_none());
}

#[test]
fn media_of_resolves_imeta_without_blurhash_video_and_content_urls() {
    let no_blurhash = wire_row(&kind_event(
        1,
        "m1",
        100,
        "photo",
        &[&["imeta", "url https://nostr.build/i/z.jpg", "m image/jpeg"]],
    ));
    assert_eq!(
        media_of(&no_blurhash.event),
        Some(MediaAttachment {
            url: "https://nostr.build/i/z.jpg".into(),
            kind: MediaAttachmentKind::Image,
            blurhash: None,
            dimensions: None,
        })
    );

    let video_imeta = wire_row(&kind_event(
        1,
        "m2",
        100,
        "walk",
        &[&[
            "imeta",
            "url https://blossom.primal.net/clip.mp4",
            "m video/mp4",
        ]],
    ));
    assert_eq!(
        media_of(&video_imeta.event),
        Some(MediaAttachment {
            url: "https://blossom.primal.net/clip.mp4".into(),
            kind: MediaAttachmentKind::Video,
            blurhash: None,
            dimensions: None,
        })
    );

    let bare_video = wire_row(&kind_event(
        1,
        "m3",
        100,
        "Starting to walk... https://blossom.primal.net/walk.mp4",
        &[],
    ));
    assert_eq!(
        media_of(&bare_video.event),
        Some(MediaAttachment {
            url: "https://blossom.primal.net/walk.mp4".into(),
            kind: MediaAttachmentKind::Video,
            blurhash: None,
            dimensions: None,
        })
    );
}

#[test]
fn extract_links_parses_markdown_iframes_and_bare_urls() {
    let content = "See [Effective CTest](https://youtu.be/whaPQ5BU2y8), \
        <iframe src=\"https://www.youtube.com/embed/bsXLMQ6WgIk\"></iframe>, \
        <iframe src=\"//www.slideshare.net/slideshow/embed_code/key/8ArXI0cb8eaBHu\"></iframe>, \
        [bad](javascript:alert(1)), and https://purplekarrot.net/blog.";
    let links = extract_links(content);
    let urls: Vec<&str> = links.iter().map(|l| l.url.as_str()).collect();
    assert_eq!(
        urls,
        vec![
            "https://youtu.be/whaPQ5BU2y8",
            "https://www.youtube.com/embed/bsXLMQ6WgIk",
            "https://www.slideshare.net/slideshow/embed_code/key/8ArXI0cb8eaBHu",
            "https://purplekarrot.net/blog",
        ]
    );
    assert_eq!(links[0].label, "Effective CTest");
    assert_eq!(links[1].label, "YouTube video");
    assert_eq!(links[2].label, "SlideShare presentation");
    assert!(is_platform_video_url("https://youtu.be/whaPQ5BU2y8"));
    assert!(is_platform_video_url(
        "https://www.youtube.com/embed/bsXLMQ6WgIk"
    ));
    assert!(is_platform_video_url("https://vimeo.com/12345"));
    assert!(!is_platform_video_url("https://purplekarrot.net/blog"));
}

/// expect: each note's own blurhash decodes to a small preview keyed
/// by note id — local computation, nothing fetched — and a hash that
/// is not a blurhash is skipped, not guessed at.
#[test]
fn a_notes_own_blurhash_decodes_to_its_preview() {
    let rows: Vec<Row> = [
        kind_event(
            1,
            "n1",
            100,
            "a photo",
            &[&[
                "imeta",
                "url https://nostr.build/i/x.jpg",
                "blurhash 00TSUA",
                "dim 2x1",
            ]],
        ),
        kind_event(
            1,
            "n2",
            99,
            "a broken hash",
            &[&[
                "imeta",
                "url https://nostr.build/i/y.jpg",
                "blurhash not-a-hash",
            ]],
        ),
        kind_event(1, "n3", 98, "a note", &[]),
    ]
    .iter()
    .map(wire_row)
    .collect();
    let (_, previews) = media_index_of(&rows);
    assert_eq!(previews.len(), 1, "only the decodable hash previews");
    assert!(previews.contains_key("n1"));
}

/// expect: the fetch click's label names the host, so the reader knows
/// which host the click contacts. A URL whose host cannot be read is
/// labelled by its whole URL.
#[test]
fn the_fetch_label_names_the_host() {
    assert_eq!(host_of("https://nostr.build/i/x.jpg"), "nostr.build");
    assert_eq!(
        host_of("https://user:pass@example.com:8080/x.png"),
        "example.com"
    );
    assert_eq!(
        host_of("https://cdn.example.co.uk/a?b#c"),
        "cdn.example.co.uk"
    );
    assert_eq!(host_of("not a url"), "not a url");
}

/// expect: fetched bytes decode to a bounded image — scaled to fit
/// FETCHED_IMAGE_HEIGHT, aspect kept, never upscaled — so one image
/// cannot take the pane over.
#[test]
fn a_fetched_image_decodes_bounded_and_never_upscaled() {
    let mut png = Vec::new();
    image::RgbImage::new(800, 400)
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .expect("encode an 800x400 PNG");
    let decoded = decode_fetched_image(&png).expect("a fetched PNG decodes");
    let size = decoded.size(0);
    assert_eq!(size.height, FETCHED_IMAGE_HEIGHT.into());
    assert_eq!(size.width, 480.into(), "the aspect is kept");

    let mut small = Vec::new();
    image::RgbImage::new(20, 10)
        .write_to(
            &mut std::io::Cursor::new(&mut small),
            image::ImageFormat::Png,
        )
        .expect("encode a 20x10 PNG");
    let kept = decode_fetched_image(&small).expect("a small fetched PNG decodes");
    assert_eq!(kept.size(0).width, 20.into(), "never upscaled");

    let refused = decode_fetched_image(b"not an image").expect_err("non-image bytes");
    assert!(refused.contains("did not decode"));
}

/// expect: a note's media offers a labelled fetch click — the label
/// names the host — and once a fetch answered, the fetched image
/// replaces the placeholder and the click is gone.
#[gpui::test]
fn a_media_row_offers_a_labelled_fetch_and_shows_the_fetched_image(cx: &mut TestAppContext) {
    cx.update(|cx| {
        if !cx.has_global::<settings::SettingsStore>() {
            settings::init(cx);
        }
        if !cx.has_global::<theme::GlobalTheme>() {
            theme_settings::init(theme::LoadThemes::JustBase, cx);
        }
    });
    let viewer = cx.new(|_| NostrViewer::new());
    viewer.update(cx, |viewer, cx| {
        let media = kind_event(
            1,
            "e7",
            30,
            "a photo",
            &[&[
                "imeta",
                "url https://nostr.build/i/x.jpg",
                "blurhash 00TSUA",
                "dim 2x1",
            ]],
        );
        viewer.ingest_tool_result(&json!({ "events": [media] }), cx);
    });

    struct Host {
        viewer: Entity<NostrViewer>,
    }
    impl Render for Host {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            div().size_full().child(self.viewer.clone())
        }
    }
    let (_, cx) = cx.add_window_view(|_window, _cx| Host {
        viewer: viewer.clone(),
    });
    cx.simulate_resize(size(px(280.), px(600.)));
    cx.run_until_parked();

    // The Timeline enumerates lines: divider 0, then the media row 1.
    let chip = cx
        .debug_bounds("nostr-load-image-1")
        .expect("the labelled fetch click is laid out");
    assert!(
        chip.right() <= px(280.) + px(1.),
        "the fetch click fits a 280px pane: right edge {:?}",
        chip.right()
    );

    // A fetched image replaces the placeholder: the image is shown and
    // the click is gone.
    viewer.update(cx, |viewer, cx| {
        viewer.fetched_images.insert(
            "e7".to_string(),
            Arc::new(RenderImage::new(vec![Frame::new(image::RgbaImage::new(
                2, 1,
            ))])),
        );
        cx.notify();
    });
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("nostr-fetched-image-1").is_some(),
        "the fetched image is shown"
    );
    assert!(
        cx.debug_bounds("nostr-load-image-1").is_none(),
        "the fetch click is gone once the image is fetched"
    );
}

/// expect: a refused fetch is visible as a failure and the click stays
/// offered for a retry — an unwired invoker's refusal included.
#[gpui::test]
fn a_fetch_refusal_is_visible_and_the_click_is_offered_again(cx: &mut TestAppContext) {
    let _invoker = hkask_tool_invoker::ScopedToolInvoker::install(None);
    cx.update(|cx| {
        if !cx.has_global::<settings::SettingsStore>() {
            settings::init(cx);
        }
        if !cx.has_global::<theme::GlobalTheme>() {
            theme_settings::init(theme::LoadThemes::JustBase, cx);
        }
    });
    let viewer = cx.new(|_| NostrViewer::new());
    viewer.update(cx, |viewer, cx| {
        let media = kind_event(
            1,
            "e7",
            30,
            "a photo",
            &[&[
                "imeta",
                "url https://nostr.build/i/x.jpg",
                "blurhash 00TSUA",
                "dim 2x1",
            ]],
        );
        viewer.ingest_tool_result(&json!({ "events": [media] }), cx);
    });

    viewer.update(cx, |viewer, cx| {
        viewer.fetch_image(
            "e7".to_string(),
            "https://nostr.build/i/x.jpg".to_string(),
            cx,
        );
        let request = viewer
            .image_requests
            .get("e7")
            .expect("the request is kept");
        assert!(
            matches!(request.state, Load::Failed(_)),
            "the unwired invoker's refusal is visible, not swallowed"
        );
    });

    struct Host {
        viewer: Entity<NostrViewer>,
    }
    impl Render for Host {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            div().size_full().child(self.viewer.clone())
        }
    }
    let (_, cx) = cx.add_window_view(|_window, _cx| Host {
        viewer: viewer.clone(),
    });
    cx.simulate_resize(size(px(280.), px(600.)));
    cx.run_until_parked();
    // The Timeline enumerates lines: divider 0, then the media row 1.
    assert!(
        cx.debug_bounds("nostr-load-image-1").is_some(),
        "a refused fetch leaves the click offered for a retry"
    );
}

/// expect: the toolbar decode toggle opens the decode bar, and the Decode
/// button dispatches run_decode — the unwired invoker's refusal is the
/// observable proof that the click reached the handler.
#[gpui::test]
fn decode_button_runs_the_decode_action(cx: &mut TestAppContext) {
    let _invoker = hkask_tool_invoker::ScopedToolInvoker::install(None);
    cx.update(|cx| {
        if !cx.has_global::<settings::SettingsStore>() {
            settings::init(cx);
        }
        if !cx.has_global::<theme::GlobalTheme>() {
            theme_settings::init(theme::LoadThemes::JustBase, cx);
        }
    });
    let viewer = cx.new(|_| NostrViewer::new());

    struct Host {
        viewer: Entity<NostrViewer>,
    }
    impl Render for Host {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            div().size_full().child(self.viewer.clone())
        }
    }
    let (_, cx) = cx.add_window_view(|_window, _cx| Host {
        viewer: viewer.clone(),
    });
    cx.simulate_resize(size(px(400.), px(700.)));
    cx.run_until_parked();

    let toggle = cx
        .debug_bounds("nostr-viewer-decode")
        .expect("the decode toolbar toggle is laid out");
    cx.simulate_click(toggle.center(), gpui::Modifiers::default());
    cx.run_until_parked();

    let run = cx
        .debug_bounds("nostr-decode-run")
        .expect("the decode bar opens with a Decode button");
    cx.update(|window, cx| {
        viewer.update(cx, |viewer, cx| {
            let editor = viewer
                .decode_editor
                .as_ref()
                .expect("the decode editor is created when the bar opens");
            editor.update(cx, |editor, cx| {
                editor.set_text("a".repeat(64), window, cx);
            });
        });
    });
    cx.simulate_click(run.center(), gpui::Modifiers::default());
    cx.run_until_parked();

    viewer.read_with(cx, |viewer, _| {
        let result = viewer
            .decode_result
            .as_ref()
            .expect("the Decode click produced a result");
        assert!(
            result.is_err(),
            "the unwired invoker's refusal is surfaced by the Decode button"
        );
    });
}

/// expect: the detail keeps the exact UTC reading; the local forms
/// come from `time_format`, and the machine's locale decides them, so
/// they are not asserted byte for byte.
#[test]
fn utc_text_keeps_the_utc_reading() {
    let shown = utc_text(0);
    assert!(
        shown.starts_with("01/01/1970"),
        "the UTC date is shown: {shown}"
    );
    assert!(
        shown.ends_with(" UTC"),
        "the UTC reading is labelled: {shown}"
    );
}

/// expect: a profile lookup reads the name out of the tool's result —
/// found with a name, found without one, or not a profile result at
/// all, which is not a lookup.
#[test]
fn a_profile_lookup_names_the_author_from_the_tool_result() {
    let author: String = "a".repeat(64);
    let named = json!({
        "profiles": [{ "public_key_hex": author, "found": true,
                      "fields": { "name": "mdz-axo" } }],
    });
    assert_eq!(profile_name_of(&named), Some(Some("mdz-axo".to_string())));
    let unnamed = json!({
        "profiles": [{ "public_key_hex": author, "found": true,
                      "fields": { "about": "hi" } }],
    });
    assert_eq!(profile_name_of(&unnamed), Some(None));
    let absent = json!({
        "profiles": [{ "public_key_hex": author, "found": false }],
    });
    assert_eq!(profile_name_of(&absent), Some(None));
    assert_eq!(profile_name_of(&json!({ "events": [] })), None);
}

/// expect: the viewer fits a narrow pane. A long unbroken line of
/// third-party text must not push a row or the selected event's
/// content past the pane's edge, and must not make a row taller than
/// another row of the same shape: one long note would otherwise push
/// every other note off screen. The Timeline row's header carries the
/// right-aligned relative time; its supporting, reply-chip and
/// trailer lines truncate like the header. A selected row gains the
/// trailer line, a comment gains its reply chip line, and both short
/// notes carry their reaction count line, so equal heights are
/// asserted between same-shape rows.
///
/// What this was shown to catch (2026-11-13): with the row's `min_w_0`
/// and both labels' `truncate` removed, the long row grows from 59.5px
/// to 391px and the equal-height assertion fails. The right-edge
/// assertions did not fail under that change (the text wraps instead of
/// overflowing), so they are a floor, not the discriminating check.
#[gpui::test]
fn the_viewer_fits_a_narrow_pane(cx: &mut TestAppContext) {
    cx.update(|cx| {
        if !cx.has_global::<settings::SettingsStore>() {
            settings::init(cx);
        }
        if !cx.has_global::<theme::GlobalTheme>() {
            theme_settings::init(theme::LoadThemes::JustBase, cx);
        }
    });
    let viewer = cx.new(|_| NostrViewer::new());
    let long = "x".repeat(600);
    let referenced: String = "f".repeat(64);
    viewer.update(cx, |viewer, cx| {
        let mut wide = event("e1", 100, &long);
        wide["tags"] = json!([["t", long]]);
        let records = kind_event(
            10002,
            "e5",
            100,
            "",
            &[&["r", "wss://nostr.mom/"], &["r", "wss://nos.lol/"]],
        );
        let more = kind_event(10051, "e6", 100, "", &[&["relay", "wss://a.example/"]]);
        let media = kind_event(
            1,
            "e7",
            30,
            "a photo",
            &[&[
                "imeta",
                "url https://nostr.build/i/x.jpg",
                "blurhash 00TSUA",
                "dim 2x1",
            ]],
        );
        let comment = kind_event(
            1111,
            "e3",
            90,
            "a comment",
            &[&["e", referenced.as_str()], &["p", referenced.as_str()]],
        );
        viewer.ingest_tool_result(
            &json!({ "events": [
                wide, records, more, comment,
                event("e2", 50, "short"), event("e4", 40, "short too"),
                media,
            ] }),
            cx,
        );
        viewer.selected = Some("e1".to_string());
        // Both short notes carry a reaction count, so the
        // equal-height assertion still compares same-shape rows.
        viewer
            .reactions
            .insert("e2".to_string(), BTreeMap::from([("👍".to_string(), 12)]));
        viewer
            .reactions
            .insert("e4".to_string(), BTreeMap::from([("❤".to_string(), 1)]));
    });

    struct Host {
        viewer: Entity<NostrViewer>,
    }
    impl Render for Host {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            div().size_full().child(self.viewer.clone())
        }
    }
    let (_, cx) = cx.add_window_view(|_window, _cx| Host {
        viewer: viewer.clone(),
    });
    cx.simulate_resize(size(px(280.), px(600.)));
    cx.run_until_parked();

    for selector in [
        "nostr-filter-reading",
        "nostr-filter-following",
        "nostr-filter-threads",
        "nostr-filter-replies",
        "nostr-filter-everything",
        "nostr-viewer-rows",
        "nostr-viewer-detail",
        "nostr-divider-0",
        "nostr-row-1",
        "nostr-collapsed-2",
        "nostr-row-3",
        "nostr-row-4",
        "nostr-row-5",
        "nostr-row-6",
        "nostr-viewer-detail-content",
    ] {
        let bounds = cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} is laid out"));
        assert!(
            bounds.right() <= px(280.) + px(1.),
            "{selector} must fit a 280px pane: right edge {:?}",
            bounds.right()
        );
    }
    let short_a = cx.debug_bounds("nostr-row-4").expect("laid out");
    let short_b = cx.debug_bounds("nostr-row-5").expect("laid out");
    assert_eq!(
        short_a.size.height, short_b.size.height,
        "same-shape rows are the same height however long their notes"
    );
    let detail = cx.debug_bounds("nostr-viewer-detail").expect("laid out");
    assert!(
        detail.bottom() <= px(600.) + px(1.),
        "the selected event's detail must fit a 600px pane: bottom edge {:?}",
        detail.bottom()
    );
}

/// Regression pin: a loaded video inside `NostrViewer`'s 240px media box
/// must scale its frame inside the box so the `TransportBar` (play/pause
/// and seek slider) stays visible inside the box instead of being pushed
/// past `overflow_hidden` and clipped off.
#[gpui::test]
async fn video_widget_fits_frame_and_transport_inside_box(cx: &mut TestAppContext) {
    cx.update(|cx| {
        if !cx.has_global::<settings::SettingsStore>() {
            settings::init(cx);
        }
        if !cx.has_global::<theme::GlobalTheme>() {
            theme_settings::init(theme::LoadThemes::JustBase, cx);
        }
    });
    let fixture = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../hkask-media-widget/test_data/playback-opus.mp4"
    );
    approve_gallery_media_path(std::path::Path::new(fixture)).expect("approve test video fixture");

    let viewer = cx.new(|_| NostrViewer::new());
    viewer.update(cx, |viewer, cx| {
        let clip = kind_event(
            1,
            "clip1",
            40,
            "Knife Fight clip",
            &[&[
                "imeta",
                "url https://blossom.primal.net/clip.mp4",
                "m video/mp4",
                "dim 1920x1080",
            ]],
        );
        viewer.ingest_tool_result(&json!({ "events": [clip] }), cx);
        viewer.load_video("clip1".to_string(), fixture.to_string(), cx);
    });

    struct Host {
        viewer: Entity<NostrViewer>,
    }
    impl Render for Host {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            div().size_full().child(self.viewer.clone())
        }
    }
    let (_, cx) = cx.add_window_view(|_window, _cx| Host {
        viewer: viewer.clone(),
    });
    cx.simulate_resize(size(px(520.), px(720.)));
    cx.run_until_parked();

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while cx.debug_bounds("media-video-frame").is_none() && std::time::Instant::now() < deadline {
        let timer = cx.update(|_window, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(20))
        });
        timer.await;
        cx.run_until_parked();
    }

    let box_bounds = cx
        .debug_bounds("nostr-video-box-1")
        .expect("video wrapper box laid out");
    let frame_bounds = cx
        .debug_bounds("media-video-frame")
        .expect("video frame laid out");
    let transport_bounds = cx
        .debug_bounds("media-transport")
        .expect("transport bar laid out");

    assert!(
        frame_bounds.size.height > px(0.),
        "video frame must be visible, got height {:?}",
        frame_bounds.size.height
    );
    assert!(
        transport_bounds.size.height > px(0.),
        "transport bar must be visible, got height {:?}",
        transport_bounds.size.height
    );
    assert!(
        frame_bounds.bottom() <= box_bounds.bottom() + px(1.),
        "video frame must fit inside the 240px box (box bottom {:?}, frame bottom {:?})",
        box_bounds.bottom(),
        frame_bounds.bottom()
    );
    assert!(
        transport_bounds.bottom() <= box_bounds.bottom() + px(1.),
        "transport bar must stay inside the 240px box (box bottom {:?}, transport bottom {:?})",
        box_bounds.bottom(),
        transport_bounds.bottom()
    );
}

#[test]
fn extract_lud16_reads_nostr_profile_fields_shape() {
    let canonical = r#"{
        "found": 1,
        "asked": 1,
        "profiles": [{
            "public_key_hex": "aa",
            "found": true,
            "fields": {
                "name": "alice",
                "lud16": " alice@getalby.com "
            }
        }]
    }"#;
    assert_eq!(
        extract_lud16_from_profile_response(canonical),
        Some("alice@getalby.com".to_string())
    );

    let missing = r#"{"profiles": [{"found": true, "fields": {"name": "bob"}}]}"#;
    assert_eq!(extract_lud16_from_profile_response(missing), None);
}

#[test]
fn reaction_emoji_maps_like_and_dislike_and_tracks_own_reactions() {
    assert_eq!(reaction_emoji("+"), "👍");
    assert_eq!(reaction_emoji(""), "👍");
    assert_eq!(reaction_emoji("-"), "👎");
    assert_eq!(reaction_emoji("🔥"), "🔥");

    let mine = "a".repeat(64);
    let other = "b".repeat(64);
    let mut r1 = kind_event(7, "rx1", 100, "+", &[&["e", "note-1"]]);
    r1["author"] = json!(mine);
    let mut r2 = kind_event(7, "rx2", 101, "-", &[&["e", "note-1"]]);
    r2["author"] = json!(other);
    let rows = vec![wire_row(&r1), wire_row(&r2)];
    let own = own_reactions_from(&rows, Some(&mine));
    assert_eq!(
        own.get(&("note-1".to_string(), "👍".to_string())),
        Some(&"rx1".to_string())
    );
    assert!(!own.contains_key(&("note-1".to_string(), "👎".to_string())));
}

#[test]
fn zap_receipt_totals_sums_valid_nip57_receipts_and_skips_malformed() {
    assert_eq!(bolt11_amount_sats("lnbc210n1dummy"), Some(21));
    assert_eq!(bolt11_amount_sats("lnbc10u1dummy"), Some(1_000));
    assert_eq!(bolt11_amount_sats("lnbc1dummy"), None);

    // Standard NIP-19 published test vector (never a real key).
    let key = hkask_nostr_signer::SecretKey::from_nsec(
        "nsec1vl029mgpspedva04g90vltkh6fvh240zqtv9k0t9af8935ke9laqsnlfe5",
    )
    .expect("test key");
    let recipient = "b".repeat(64);
    let signed_zap_req = hkask_nostr_signer::sign_zap_request(
        &key,
        1_700_000_000,
        &recipient,
        21_000,
        &["wss://nos.lol".to_string()],
        None,
        None,
        "gm",
    )
    .expect("signed zap request");
    let valid_desc = signed_zap_req.to_json();
    let forged_desc = r#"{"id":"aa","kind":9734,"pubkey":"bb","created_at":1,"tags":[],"content":"forged","sig":"cc"}"#;
    let signed_note =
        hkask_nostr_signer::sign_event(&key, 1, 1_700_000_000, "not a zap").expect("note");
    let wrong_kind_desc = signed_note.to_json();

    let make_receipt = |id: &str, target: &str, bolt11: &str, desc: &str| {
        let ev = kind_event(
            9735,
            id,
            1_700_000_000,
            "",
            &[&["e", target], &["bolt11", bolt11], &["description", desc]],
        );
        wire_row(&ev)
    };
    let rows = vec![
        make_receipt("z1", "note-a", "lnbc210n1qq", &valid_desc),
        make_receipt("z2", "note-a", "lnbc1u1qq", &valid_desc),
        make_receipt("z3", "note-a", "lnbc5u1qq", &wrong_kind_desc),
        make_receipt("z4", "note-a", "lnbc5u1qq", forged_desc),
        make_receipt("z5", "note-b", "lnbc10u1qq", &valid_desc),
    ];
    let totals = zap_receipt_totals(&rows);
    assert_eq!(totals.get("note-a"), Some(&(2, 121)));
    assert_eq!(totals.get("note-b"), Some(&(1, 1_000)));
    assert_eq!(zap_totals_text(2, 121), "⚡ 121 sats (2)");
    assert_eq!(zap_totals_text(1, 1_000), "⚡ 1000 sats");
}

/// expect: a relay read that did not hear every relay finish is carried on
/// the feed as incomplete (F024), while a local archive read is complete by
/// construction.
#[test]
fn relay_read_completeness_is_carried_on_the_feed() {
    let archive = json!({ "returned": 1, "limit": 20, "events": [event("e1", 100, "hello")] });
    let Some(Ok(Surfaced::Feed(feed))) = parse_surfaced(&archive, FeedOrigin::Archive) else {
        panic!("the archive result is a feed");
    };
    assert!(feed.complete, "a local archive read has no relay fan-out");

    let read = json!({
        "events": [],
        "relays": [
            { "address": "wss://relay.example.com/", "state": "complete" },
            { "address": "wss://down.example.com/", "state": "unreachable" },
        ],
        "every_relay_finished": false,
        "more_may_exist": true,
    });
    let Some(Ok(Surfaced::Feed(feed))) = parse_surfaced(&read, FeedOrigin::Conversation) else {
        panic!("a read of relays is a feed");
    };
    assert!(!feed.complete, "an unfinished relay fan-out is incomplete");
}

/// expect: an incomplete relay read leaves the NIP-51 mute/bookmark states
/// non-mutable, so a toggle cannot publish a replacement from a partial
/// set; a complete empty read is still ConfirmedEmpty (F024).
#[test]
fn incomplete_relay_read_cannot_make_nip51_lists_mutable() {
    let mut viewer = NostrViewer::new();
    viewer.mutes_state = ReplaceableListState::LoadingRelays;
    viewer.bookmarks_state = ReplaceableListState::LoadingRelays;
    let incomplete = Feed {
        name: "Read from relays".into(),
        origin: FeedOrigin::Conversation,
        rows: Vec::new(),
        remarks: Vec::new(),
        complete: false,
    };
    viewer.apply_nip51_relay_feed(&incomplete, true, true);
    assert!(!viewer.mutes_state.is_mutable());
    assert!(!viewer.bookmarks_state.is_mutable());
    assert!(
        viewer
            .mutes_state
            .clone_for_mutation("mute list (kind:10000)")
            .is_err(),
        "a toggle refuses to publish from an incomplete read"
    );

    let complete_empty = Feed {
        complete: true,
        ..incomplete
    };
    viewer.apply_nip51_relay_feed(&complete_empty, true, true);
    assert!(matches!(
        viewer.mutes_state,
        ReplaceableListState::ConfirmedEmpty
    ));
    assert!(matches!(
        viewer.bookmarks_state,
        ReplaceableListState::ConfirmedEmpty
    ));
}

/// expect: the kind-3 relay fallback refuses an incomplete read and accepts
/// a complete one (F024).
#[test]
fn kind3_fallback_refuses_an_incomplete_relay_read() {
    let author = "b".repeat(64);
    let row = wire_row(&kind_event(3, "f1", 100, "", &[&["p", author.as_str()]]));
    let incomplete = Feed {
        name: "Read from relays".into(),
        origin: FeedOrigin::Conversation,
        rows: vec![row],
        remarks: Vec::new(),
        complete: false,
    };
    assert!(matches!(
        NostrViewer::follows_from_relay_feed(&incomplete),
        Err(_)
    ));

    let complete = Feed {
        complete: true,
        ..incomplete
    };
    match NostrViewer::follows_from_relay_feed(&complete) {
        Ok(Follows::Authors(set)) => assert!(set.contains(&author)),
        other => panic!("a complete kind-3 read yields its follow set: {other:?}"),
    }
}

/// expect: switching tabs suspends retained embedded players (F023).
#[gpui::test]
fn tab_change_suspends_retained_video_players(cx: &mut TestAppContext) {
    let viewer = cx.new(|_| NostrViewer::new());
    let widget = cx.new(|cx| {
        MediaWidget::new(
            MediaRef::new("/definitely/missing.png".into(), MediaKind::Image),
            cx,
        )
    });
    viewer.update(cx, |viewer, _cx| {
        viewer.video_widgets.insert("note-1".into(), widget.clone());
        viewer
            .link_video_widgets
            .insert("https://example.com/v".into(), widget.clone());
        viewer.tab = ViewerTab::Timeline;
    });
    viewer.update(cx, |viewer, cx| {
        viewer.activate_tab(ViewerTab::Conversation, cx)
    });
    assert!(
        widget.read_with(cx, |widget, _cx| widget.is_suspended()),
        "the retained player is suspended when its tab goes away"
    );
}

/// expect: the timeline embedding path marks a retained widget visible, so
/// a suspended player reactivates when it is rendered again (F023).
#[gpui::test]
fn embedded_video_marks_the_retained_widget_visible(cx: &mut TestAppContext) {
    let viewer = cx.new(|_| NostrViewer::new());
    let widget = cx.new(|cx| {
        MediaWidget::new(
            MediaRef::new("/definitely/missing.png".into(), MediaKind::Image),
            cx,
        )
    });
    widget.update(cx, |widget, cx| widget.suspend(cx));
    assert!(widget.read_with(cx, |widget, _cx| widget.is_suspended()));

    viewer.update(cx, |viewer, cx| {
        viewer.video_widgets.insert("note-1".into(), widget.clone());
        let meta = MediaAttachment {
            url: "https://example.com/v.mp4".into(),
            kind: MediaAttachmentKind::Video,
            blurhash: None,
            dimensions: None,
        };
        let _ = viewer.media_block(0, "note-1", None, meta, cx);
    });
    assert!(
        !widget.read_with(cx, |widget, _cx| widget.is_suspended()),
        "the embedding path re-marked the widget visible"
    );
}

#[derive(Clone)]
struct FakePublishInvoker {
    response: std::sync::Arc<std::sync::Mutex<Result<String, InvokeError>>>,
    calls: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
}

impl hkask_tool_invoker::ToolInvoker for FakePublishInvoker {
    fn invoke_tool(
        &self,
        _server: &str,
        tool: &str,
        _args: serde_json::Value,
    ) -> Task<Result<String, InvokeError>> {
        self.calls.lock().expect("calls").push(tool.to_string());
        Task::ready(self.response.lock().expect("response").clone())
    }
}

#[derive(Clone, Copy)]
enum PublishAction {
    Reaction,
    Repost,
    Follow,
    Delete,
    Bookmark,
    Mute,
}

impl PublishAction {
    fn all() -> [Self; 6] {
        [
            Self::Reaction,
            Self::Repost,
            Self::Follow,
            Self::Delete,
            Self::Bookmark,
            Self::Mute,
        ]
    }

    fn target(self) -> &'static str {
        match self {
            Self::Follow => "author",
            _ => "e1",
        }
    }

    fn accepted_message(self) -> String {
        match self {
            Self::Reaction => "Reacted 👍 (NIP-25 · 1 relay(s))".into(),
            Self::Repost => "Reposted (NIP-18 · 1 relay(s))".into(),
            Self::Follow => "Followed (NIP-02 kind:3 · 1 relay(s))".into(),
            Self::Delete => "Deletion requested (NIP-09 · 1 relay(s))".into(),
            Self::Bookmark => "Bookmarked (NIP-51 kind:10003)".into(),
            Self::Mute => "Muted author (NIP-51 kind:10000)".into(),
        }
    }

    fn all_failed_message(self) -> String {
        match self {
            Self::Reaction => "Reaction 👍 failed: no relay accepted the event.".into(),
            Self::Repost => "Repost failed: no relay accepted the event.".into(),
            Self::Follow => "Follow list update failed: no relay accepted the kind:3 event.".into(),
            Self::Delete => "Deletion request failed: no relay accepted the kind:5 event.".into(),
            Self::Bookmark => "Bookmark update failed: no relay accepted.".into(),
            Self::Mute => "Mute list update failed: no relay accepted.".into(),
        }
    }
}

fn publish_receipt(accepted: bool) -> String {
    if accepted {
        json!({
            "published": {"id": "published-1"},
            "relays": [{"address": "wss://relay.example", "role": "seed", "state": "accepted"}],
            "read_back": {"found": true}
        })
        .to_string()
    } else {
        json!({
            "published": {"id": "published-1"},
            "relays": [{
                "address": "wss://relay.example",
                "role": "seed",
                "state": "refused",
                "reason": "down"
            }],
            "read_back": {"found": false}
        })
        .to_string()
    }
}

fn run_publish_action(cx: &mut TestAppContext, action: PublishAction) -> (String, bool, String) {
    let viewer = cx.new(|_| {
        let mut viewer = NostrViewer::new();
        viewer.follows_state = ReplaceableListState::ConfirmedEmpty;
        viewer.bookmarks_state = ReplaceableListState::ConfirmedEmpty;
        viewer.mutes_state = ReplaceableListState::ConfirmedEmpty;
        viewer
    });
    viewer.update(cx, |viewer, cx| match action {
        PublishAction::Reaction => {
            viewer.send_reaction("e1".into(), "author".into(), "👍".into(), cx)
        }
        PublishAction::Repost => viewer.send_repost("e1".into(), "author".into(), 1, cx),
        PublishAction::Follow => viewer.toggle_follow("author".into(), cx),
        PublishAction::Delete => viewer.request_delete("e1".into(), 1, cx),
        PublishAction::Bookmark => viewer.toggle_bookmark("e1".into(), cx),
        PublishAction::Mute => viewer.toggle_mute("e1".into(), "author".into(), cx),
    });
    cx.run_until_parked();
    viewer.read_with(cx, |viewer, _| {
        assert!(viewer.reaction_in_flight.is_none());
        viewer.reaction_feedback.clone().expect("feedback")
    })
}

#[gpui::test]
fn publish_feedback_preserves_each_action_message(cx: &mut TestAppContext) {
    cx.update(|cx| {
        if !cx.has_global::<settings::SettingsStore>() {
            settings::init(cx);
        }
    });
    let _invoker = hkask_tool_invoker::ScopedToolInvoker::install(None);
    let response = std::sync::Arc::new(std::sync::Mutex::new(Ok(publish_receipt(true))));
    let calls = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    hkask_tool_invoker::set_tool_invoker(Some(std::sync::Arc::new(FakePublishInvoker {
        response: response.clone(),
        calls,
    })));

    for action in PublishAction::all() {
        *response.lock().expect("response") = Ok(publish_receipt(true));
        let (target, ok, message) = run_publish_action(cx, action);
        assert_eq!(target, action.target());
        assert!(ok);
        assert_eq!(message, action.accepted_message());
    }

    for action in PublishAction::all() {
        *response.lock().expect("response") = Ok(publish_receipt(false));
        let (target, ok, message) = run_publish_action(cx, action);
        assert_eq!(target, action.target());
        assert!(!ok);
        assert_eq!(message, action.all_failed_message());
    }
}

#[gpui::test]
fn publish_feedback_helper_preserves_error_classes(cx: &mut TestAppContext) {
    let _invoker = hkask_tool_invoker::ScopedToolInvoker::install(None);
    let viewer = cx.new(|_| NostrViewer::new());

    viewer.update(cx, |viewer, cx| {
        viewer.dispatch_publish_feedback(
            "e1".into(),
            Ok(Task::ready(Ok("not json".into()))),
            "no relay".into(),
            |_, _, _| panic!("malformed receipt must not reach the accepted closure"),
            cx,
        );
    });
    cx.run_until_parked();
    viewer.read_with(cx, |viewer, _| {
        assert!(viewer.reaction_in_flight.is_none());
        let (_, ok, message) = viewer.reaction_feedback.clone().expect("feedback");
        assert!(!ok);
        assert!(message.contains("publish response was not valid JSON"));
    });

    viewer.update(cx, |viewer, cx| {
        viewer.dispatch_publish_feedback(
            "e1".into(),
            Ok(Task::ready(Err(InvokeError::Unavailable(
                "bad\u{7}news".into(),
            )))),
            "no relay".into(),
            |_, _, _| panic!("transport failure must not reach the accepted closure"),
            cx,
        );
    });
    cx.run_until_parked();
    viewer.read_with(cx, |viewer, _| {
        let (_, ok, message) = viewer.reaction_feedback.clone().expect("feedback");
        assert!(!ok);
        assert!(!message.contains('\u{7}'), "transport error is sanitized");
    });

    viewer.update(cx, |viewer, cx| {
        viewer.dispatch_publish_feedback(
            "e1".into(),
            Err("immediate failure".into()),
            "no relay".into(),
            |_, _, _| panic!("immediate failure must not reach the accepted closure"),
            cx,
        );
    });
    cx.run_until_parked();
    viewer.read_with(cx, |viewer, _| {
        assert!(viewer.reaction_in_flight.is_none());
        assert_eq!(
            viewer.reaction_feedback,
            Some(("e1".into(), false, "immediate failure".into()))
        );
    });
}

#[gpui::test]
fn publish_actions_keep_the_reentrancy_guard(cx: &mut TestAppContext) {
    let calls = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let _invoker = hkask_tool_invoker::ScopedToolInvoker::install(Some(std::sync::Arc::new(
        FakePublishInvoker {
            response: std::sync::Arc::new(std::sync::Mutex::new(Ok(publish_receipt(true)))),
            calls: calls.clone(),
        },
    )));
    let viewer = cx.new(|_| NostrViewer::new());
    for action in PublishAction::all() {
        viewer.update(cx, |viewer, cx| {
            viewer.reaction_in_flight = Some("busy".into());
            match action {
                PublishAction::Reaction => {
                    viewer.send_reaction("e1".into(), "author".into(), "👍".into(), cx)
                }
                PublishAction::Repost => viewer.send_repost("e1".into(), "author".into(), 1, cx),
                PublishAction::Follow => viewer.toggle_follow("author".into(), cx),
                PublishAction::Delete => viewer.request_delete("e1".into(), 1, cx),
                PublishAction::Bookmark => viewer.toggle_bookmark("e1".into(), cx),
                PublishAction::Mute => viewer.toggle_mute("e1".into(), "author".into(), cx),
            }
        });
    }
    cx.run_until_parked();
    assert!(calls.lock().expect("calls").is_empty());
    viewer.read_with(cx, |viewer, _| {
        assert_eq!(viewer.reaction_in_flight.as_deref(), Some("busy"));
        assert!(viewer.reaction_feedback.is_none());
    });
}

fn tracker_key(last_byte: u8) -> nostr::key::Keys {
    let mut secret = [0u8; 32];
    secret[31] = last_byte;
    nostr::key::Keys::new(
        nostr::key::SecretKey::from_slice(&secret).expect("fixed tracker test key"),
    )
}

fn tracker_signed(
    key: &nostr::key::Keys,
    kind: u16,
    at: u64,
    tags: Vec<Vec<String>>,
) -> hkask_nostr_core::Event {
    use nostr::event::{EventBuilder, FinalizeEvent, Kind, Tag};
    use nostr::types::Timestamp;

    let tags = tags
        .into_iter()
        .map(|values| Tag::parse(values).expect("tracker test tags are nonempty"))
        .collect::<Vec<_>>();
    let event = EventBuilder::new(Kind::from(kind), "")
        .tags(tags)
        .custom_created_at(Timestamp::from_secs(at))
        .finalize(key)
        .expect("tracker test event signs");
    event.verify().expect("tracker test event verifies");
    let json = event.try_as_json().expect("tracker test event serializes");
    hkask_nostr_core::Event::from_json(&json).expect("core verifies tracker test event")
}

fn tracker_signed_value(event: &hkask_nostr_core::Event) -> Value {
    let mut value: Value = serde_json::from_str(&event.to_json()).expect("signed event JSON");
    let object = value.as_object_mut().expect("event object");
    let author = object
        .get("pubkey")
        .and_then(Value::as_str)
        .expect("event pubkey")
        .to_string();
    object.insert("author".into(), Value::String(author));
    object.insert("content_truncated".into(), Value::Bool(false));
    object.insert("tags_truncated".into(), Value::Bool(false));
    value
}

fn tracker_signed_row(event: &hkask_nostr_core::Event) -> Row {
    wire_row(&tracker_signed_value(event))
}

fn hex_id(event: &hkask_nostr_core::Event) -> String {
    event
        .id()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn tracker_tag<const N: usize>(values: [&str; N]) -> Vec<String> {
    values.into_iter().map(str::to_string).collect()
}

#[test]
fn tracker_projection_uses_reduced_status_and_latest_eligible_revision() {
    let owner = tracker_key(1);
    let author = tracker_key(2);
    let delegate = tracker_key(3);
    let owner_hex = owner.public_key().to_hex();
    let author_hex = author.public_key().to_hex();
    let address = format!("30617:{owner_hex}:project");
    let root = tracker_signed(
        &author,
        1618,
        10,
        vec![
            tracker_tag(["a", &address]),
            tracker_tag(["c", &"a".repeat(40)]),
            tracker_tag(["clone", "https://git.example/original"]),
        ],
    );
    let root_hex = root
        .id()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    let eligible_update = tracker_signed(
        &author,
        1619,
        20,
        vec![
            tracker_tag(["a", &address]),
            tracker_tag(["E", &root_hex]),
            tracker_tag(["P", &author_hex]),
            tracker_tag(["c", &"c".repeat(40)]),
            tracker_tag(["clone", "https://git.example/eligible"]),
        ],
    );
    let unauthorized_update = tracker_signed(
        &delegate,
        1619,
        100,
        vec![
            tracker_tag(["a", &address]),
            tracker_tag(["E", &root_hex]),
            tracker_tag(["P", &author_hex]),
            tracker_tag(["c", &"d".repeat(40)]),
            tracker_tag(["clone", "https://git.example/unauthorized"]),
        ],
    );
    let unauthorized_status = tracker_signed(
        &delegate,
        1632,
        100,
        vec![tracker_tag(["e", &root_hex, "", "root"])],
    );
    let eligible_status = tracker_signed(
        &owner,
        1631,
        30,
        vec![tracker_tag(["e", &root_hex, "", "root"])],
    );
    let card = wire_row(&kind_event(
        30302,
        "tracker-card",
        200,
        "",
        &[&["k", "1618"], &["e", &root_hex], &["a", &address]],
    ));
    let rows = vec![
        tracker_signed_row(&root),
        tracker_signed_row(&eligible_update),
        tracker_signed_row(&unauthorized_update),
        tracker_signed_row(&unauthorized_status),
        tracker_signed_row(&eligible_status),
        card.clone(),
    ];
    let tracker = ContributionTracker::from_rows(&rows);
    let projection = tracker.projection(&card.event).expect("tracker projection");
    let pull_request = projection
        .pull_request
        .as_ref()
        .expect("root creates one PR");
    assert_eq!(pull_request.status.kind, 1631);
    assert_eq!(
        pull_request
            .revision
            .as_ref()
            .map(|revision| revision.event_id),
        Some(*eligible_update.id())
    );
    assert_eq!(
        pull_request
            .revision
            .as_ref()
            .map(|revision| revision.commit.as_str()),
        Some("c".repeat(40).as_str())
    );
    assert!(
        projection
            .supporting_line()
            .contains("latest eligible revision")
    );
}

#[test]
fn tracker_projection_does_not_invent_rootless_prs_or_trust_unsigned_rows() {
    let owner = tracker_key(1);
    let author = tracker_key(2);
    let owner_hex = owner.public_key().to_hex();
    let address = format!("30617:{owner_hex}:project");
    let root_id = "ab".repeat(32);
    let update = tracker_signed(
        &author,
        1619,
        20,
        vec![
            tracker_tag(["a", &address]),
            tracker_tag(["E", &root_id]),
            tracker_tag(["P", &author.public_key().to_hex()]),
            tracker_tag(["c", &"c".repeat(40)]),
            tracker_tag(["clone", "https://git.example/update"]),
        ],
    );
    let status = tracker_signed(
        &owner,
        1632,
        30,
        vec![tracker_tag(["e", &root_id, "", "root"])],
    );
    let card = wire_row(&kind_event(
        30302,
        "rootless-card",
        200,
        "",
        &[&["k", "1618"], &["e", &root_id], &["a", &address]],
    ));
    let rootless = ContributionTracker::from_rows(&[
        tracker_signed_row(&update),
        tracker_signed_row(&status),
        card.clone(),
    ]);
    let projection = rootless
        .projection(&card.event)
        .expect("rootless projection");
    assert!(projection.pull_request.is_none());
    assert!(projection.root_missing);
    assert!(
        projection
            .supporting_line()
            .contains("awaiting verified root")
    );

    let unsigned = ContributionTracker::from_rows(std::slice::from_ref(&card));
    let projection = unsigned
        .projection(&card.event)
        .expect("unsigned projection");
    assert!(projection.pull_request.is_none());
    assert!(!projection.root_missing);
    assert!(
        projection
            .supporting_line()
            .contains("verified reduction unavailable")
    );
}

#[test]
fn tracker_projection_signed_card_alone_is_not_root_evidence() {
    let owner = tracker_key(1);
    let author = tracker_key(2);
    let address = format!("30617:{}:project", owner.public_key().to_hex());
    let root_id = "ab".repeat(32);
    let card_event = tracker_signed(
        &author,
        30302,
        200,
        vec![
            tracker_tag(["k", "1618"]),
            tracker_tag(["e", &root_id]),
            tracker_tag(["a", &address]),
        ],
    );
    let card = tracker_signed_row(&card_event);

    let tracker = ContributionTracker::from_rows(std::slice::from_ref(&card));
    let projection = tracker.projection(&card.event).expect("tracker projection");
    assert!(projection.pull_request.is_none());
    assert!(
        !projection.root_missing,
        "a signed tracker card is not an update or status for its linked root"
    );
}

#[test]
fn tracker_projection_ignores_verified_events_for_other_roots() {
    let owner = tracker_key(1);
    let address = format!("30617:{}:project", owner.public_key().to_hex());
    let root_id = "ab".repeat(32);
    let other_root_id = "cd".repeat(32);
    let unrelated_status = tracker_signed(
        &owner,
        1632,
        30,
        vec![tracker_tag(["e", &other_root_id, "", "root"])],
    );
    let card = wire_row(&kind_event(
        30302,
        "rootless-card",
        200,
        "",
        &[&["k", "1618"], &["e", &root_id], &["a", &address]],
    ));

    let tracker =
        ContributionTracker::from_rows(&[tracker_signed_row(&unrelated_status), card.clone()]);
    let projection = tracker.projection(&card.event).expect("tracker projection");
    assert!(projection.pull_request.is_none());
    assert!(
        !projection.root_missing,
        "verified status for another root is not evidence for this root"
    );
}

#[test]
fn tracker_projection_truncated_and_unrelated_rows_stay_degraded() {
    let owner = tracker_key(1);
    let author = tracker_key(2);
    let address = format!("30617:{}:project", owner.public_key().to_hex());
    let root_id = "ab".repeat(32);
    let update = tracker_signed(
        &author,
        1619,
        20,
        vec![
            tracker_tag(["a", &address]),
            tracker_tag(["E", &root_id]),
            tracker_tag(["P", &author.public_key().to_hex()]),
            tracker_tag(["c", &"c".repeat(40)]),
            tracker_tag(["clone", "https://git.example/update"]),
        ],
    );
    let mut truncated_value = tracker_signed_value(&update);
    truncated_value["tags_truncated"] = Value::Bool(true);
    let truncated_update = wire_row(&truncated_value);
    let unsigned_status = wire_row(&kind_event(
        1632,
        "unsigned-status",
        30,
        "",
        &[&["e", &root_id, "", "root"]],
    ));
    let unrelated_signed = tracker_signed(&owner, 1, 40, vec![]);
    let card = wire_row(&kind_event(
        30302,
        "rootless-card",
        200,
        "",
        &[&["k", "1618"], &["e", &root_id], &["a", &address]],
    ));

    let mixed = ContributionTracker::from_rows(&[
        truncated_update.clone(),
        unsigned_status.clone(),
        tracker_signed_row(&unrelated_signed),
        card.clone(),
    ]);
    let projection = mixed.projection(&card.event).expect("tracker projection");
    assert!(projection.pull_request.is_none());
    assert!(
        !projection.root_missing,
        "truncated evidence and an unrelated signed row cannot establish root evidence"
    );

    let degraded =
        ContributionTracker::from_rows(&[truncated_update, unsigned_status, card.clone()]);
    let projection = degraded
        .projection(&card.event)
        .expect("tracker projection");
    assert!(!projection.root_missing);
    assert!(
        projection
            .supporting_line()
            .contains("verified reduction unavailable"),
        "older unsigned and truncated rows remain explicitly degraded"
    );
}

#[test]
fn tracker_projection_leaves_other_event_text_untouched() {
    let note = wire_row(&kind_event(1, "ordinary-note", 100, "hello\nworld", &[]));
    let tracker = ContributionTracker::from_rows(std::slice::from_ref(&note));
    assert!(tracker.projection(&note.event).is_none());
    assert_eq!(what_it_is(&note.event), "posted a note");
    assert_eq!(supporting_line(&note.event), "hello");
    assert_eq!(display_text("a\u{202e}b\u{0007}"), "a\u{fffd}b\u{fffd}");
}

#[gpui::test]
fn tracker_projection_is_rendered_by_the_existing_row_and_detail(cx: &mut TestAppContext) {
    cx.update(|cx| {
        if !cx.has_global::<settings::SettingsStore>() {
            settings::init(cx);
        }
        if !cx.has_global::<theme::GlobalTheme>() {
            theme_settings::init(theme::LoadThemes::JustBase, cx);
        }
    });
    let owner = tracker_key(1);
    let author = tracker_key(2);
    let address = format!("30617:{}:project", owner.public_key().to_hex());
    let root = tracker_signed(
        &author,
        1618,
        10,
        vec![
            tracker_tag(["a", &address]),
            tracker_tag(["c", &"a".repeat(40)]),
            tracker_tag(["clone", "https://git.example/original"]),
        ],
    );
    let root_hex = root
        .id()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    let update = tracker_signed(
        &author,
        1619,
        20,
        vec![
            tracker_tag(["a", &address]),
            tracker_tag(["E", &root_hex]),
            tracker_tag(["P", &author.public_key().to_hex()]),
            tracker_tag(["c", &"c".repeat(40)]),
            tracker_tag(["clone", "https://git.example/eligible"]),
        ],
    );
    let status = tracker_signed(
        &owner,
        1631,
        30,
        vec![tracker_tag(["e", &root_hex, "", "root"])],
    );
    let card = kind_event(
        30302,
        "tracker-card",
        200,
        "",
        &[&["k", "1618"], &["e", &root_hex], &["a", &address]],
    );
    let viewer = cx.new(|_| NostrViewer::new());
    viewer.update(cx, |viewer, cx| {
        viewer.ingest_tool_result(
            &json!({"events": [
                card,
                tracker_signed_value(&root),
                tracker_signed_value(&update),
                tracker_signed_value(&status),
            ]}),
            cx,
        );
        viewer.selected = Some("tracker-card".to_string());
    });

    struct Host {
        viewer: Entity<NostrViewer>,
    }
    impl Render for Host {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            div().size_full().child(self.viewer.clone())
        }
    }
    let (_, cx) = cx.add_window_view(|_window, _cx| Host { viewer });
    cx.simulate_resize(size(px(360.), px(600.)));
    cx.run_until_parked();
    assert!(cx.debug_bounds("nostr-tracker-projection-1").is_some());
    assert!(cx.debug_bounds("nostr-tracker-detail").is_some());
}

#[test]
fn following_look_back_is_bounded_by_cache_days_and_zero_is_unbounded() {
    assert_eq!(super::feeds::following_since(0), None);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_secs();
    let since = super::feeds::following_since(30).expect("30-day window");
    assert!(since <= now.saturating_sub(30 * 86_400));
    assert!(since + 5 >= now.saturating_sub(30 * 86_400));
}

#[test]
fn following_merge_prefers_fresh_rows_and_orders_newest_first() {
    let key = tracker_key(7);
    let older = tracker_signed(&key, 1, 100, vec![]);
    let newer = tracker_signed(&key, 1, 200, vec![]);
    let older_row = tracker_signed_row(&older);
    let newer_row = tracker_signed_row(&newer);

    let merged = super::feeds::merge_following_rows(
        vec![older_row.clone()],
        vec![newer_row, older_row],
        200,
    );

    assert_eq!(merged.len(), 2, "a fresh duplicate replaces the cached row");
    assert_eq!(merged[0].event.id, hex_id(&newer));
    assert_eq!(merged[1].event.id, hex_id(&older));
}

#[derive(Clone, Default)]
struct FakeToolRouter {
    responses: std::sync::Arc<
        std::sync::Mutex<std::collections::BTreeMap<String, Result<String, InvokeError>>>,
    >,
    calls: std::sync::Arc<std::sync::Mutex<Vec<(String, serde_json::Value)>>>,
}

impl FakeToolRouter {
    fn with_response(self, tool: &str, response: serde_json::Value) -> Self {
        self.responses
            .lock()
            .expect("responses")
            .insert(tool.to_string(), Ok(response.to_string()));
        self
    }
}

impl hkask_tool_invoker::ToolInvoker for FakeToolRouter {
    fn invoke_tool(
        &self,
        _server: &str,
        tool: &str,
        args: serde_json::Value,
    ) -> Task<Result<String, InvokeError>> {
        self.calls
            .lock()
            .expect("calls")
            .push((tool.to_string(), args));
        let response = self
            .responses
            .lock()
            .expect("responses")
            .get(tool)
            .cloned()
            .unwrap_or_else(|| Ok(json!({"content": {"events": []}}).to_string()));
        Task::ready(response)
    }
}

/// expect: the Following loader reads the relay cache, asks the client for
/// complete signed events, ingests them, and shows the merged cache window.
#[gpui::test]
fn following_feed_reads_the_cache_and_ingests_complete_signed_events(cx: &mut TestAppContext) {
    cx.update(|cx| {
        if !cx.has_global::<settings::SettingsStore>() {
            settings::init(cx);
        }
    });
    let key = tracker_key(7);
    let author = key.public_key().to_hex();
    let cached_event = tracker_signed(&key, 1, 100, vec![]);
    let fresh_event = tracker_signed(&key, 1, 200, vec![]);
    let raw_fresh: serde_json::Value =
        serde_json::from_str(&fresh_event.to_json()).expect("raw event JSON");
    let router = FakeToolRouter::default()
        .with_response(
            CACHE_QUERY_TOOL,
            json!({"content": {"events": [tracker_signed_value(&cached_event)]}}),
        )
        .with_response(
            FETCH_TOOL,
            json!({"content": {
                "events": [tracker_signed_value(&fresh_event)],
                "raw_events": [raw_fresh],
            }}),
        )
        .with_response(
            CACHE_INGEST_TOOL,
            json!({"content": {"stored": 1, "invalid": 0}}),
        );
    let calls = router.calls.clone();
    let _invoker =
        hkask_tool_invoker::ScopedToolInvoker::install(Some(std::sync::Arc::new(router)));
    let viewer = cx.new(|_| {
        let mut viewer = NostrViewer::new();
        viewer.follows = Some(Follows::Authors(std::collections::BTreeSet::from([
            author.clone()
        ])));
        viewer
    });

    viewer.update(cx, |viewer, cx| viewer.load_following_feed(cx));
    cx.run_until_parked();

    let calls = calls.lock().expect("calls").clone();
    let fetch = calls
        .iter()
        .find(|(tool, _)| tool == FETCH_TOOL)
        .map(|(_, args)| args)
        .expect("client fetch");
    assert_eq!(fetch["include_raw_events"], true);
    assert!(
        fetch["since"].as_u64().is_some(),
        "the 30-day window is sent"
    );
    let ingest = calls
        .iter()
        .find(|(tool, _)| tool == CACHE_INGEST_TOOL)
        .map(|(_, args)| args)
        .expect("cache ingest");
    assert_eq!(ingest["events"][0]["pubkey"], author);
    assert!(
        ingest["events"][0].get("author").is_none(),
        "ingest gets canonical NIP-01, not a display row"
    );
    assert_eq!(
        calls
            .iter()
            .filter(|(tool, _)| tool == CACHE_QUERY_TOOL)
            .count(),
        2,
        "the cache is read before and after ingest"
    );

    viewer.read_with(cx, |viewer, _| {
        let feed = viewer.following_feed.as_ref().expect("following feed");
        let ids: Vec<&str> = feed.rows.iter().map(|row| row.event.id.as_str()).collect();
        assert_eq!(
            ids,
            vec![
                hex_id(&fresh_event).as_str(),
                hex_id(&cached_event).as_str()
            ]
        );
    });
}
