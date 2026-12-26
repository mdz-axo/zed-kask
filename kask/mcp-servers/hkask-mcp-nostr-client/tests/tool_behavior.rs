//! Tool-behavior contract tests: `nostr_account` is called through its public
//! `Parameters<T>` seam.
//!
//! Nothing here touches the network, a keychain or the process environment.
//!
//! No identity is written into this file. Each test builds a throwaway key and
//! encodes it at run time, the way the editor hands the server whatever `npub`
//! the operator set in settings. That the encoding is NIP-19's is pinned on
//! NIP-19's published examples in `hkask-nostr-core`'s own tests, not here.

use std::sync::Arc;

use hkask_ipc_wire::kanban_wire::{GEMBA_WALK_BOARD_NAME, LEGACY_ALGEDONIC_REVIEW_BOARD_NAME};
use hkask_mcp_nostr_client::config::{Config, Identity};
use hkask_mcp_nostr_client::server::{
    AccountRequest, ArchiveBlossomRequest, AuthorRelaysRequest, DecodeRequest, FetchEventsRequest,
    MirrorBlossomRequest, NostrClientServer, NotificationsRequest, PrepareZapRequest,
    ProfileRequest, PublishArticleRequest, PublishDeletionRequest, PublishFollowsRequest,
    PublishGitAnnouncementRequest, PublishGitStateRequest, PublishHighlightRequest,
    PublishKanbanRequest, PublishListRequest, PublishNoteRequest, PublishNutzapRequest,
    PublishProfileRequest, PublishReactionRequest, PublishReplyRequest, PublishRepostRequest,
    PublishWonRequest, ThreadRequest,
};
use hkask_mcp_test_support::{Parameters, invoke_tool, parse_envelope};
use hkask_nostr_core::encode_npub;
use hkask_types::{McpErrorKind, WebID};

/// A throwaway 32-byte key: the bytes 1 to 32. Not anyone's account.
fn throwaway_key() -> [u8; 32] {
    let mut key = [0u8; 32];
    for (byte, value) in key.iter_mut().zip(1u8..) {
        *byte = value;
    }
    key
}

/// The `npub` text for the throwaway key, as an operator would paste it.
fn throwaway_npub() -> String {
    encode_npub(&throwaway_key())
}

fn lower_hex(bytes: &[u8; 32]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Bech32 text with the given prefix over the throwaway key: the shape of an
/// `nsec`, an `ncryptsec` or any other identifier pasted into the wrong field.
fn bech32_with_prefix(prefix: &str) -> String {
    let hrp = bech32::Hrp::parse(prefix).expect("valid prefix");
    bech32::encode::<bech32::Bech32>(hrp, &throwaway_key()).expect("encodes")
}

fn server(npub: Option<&str>, seed_relays: Option<&str>) -> NostrClientServer {
    NostrClientServer::new(
        WebID::new(),
        Arc::new(Config::from_values(npub, seed_relays)),
    )
}

/// expect: the tool reports the identity set in settings in both its forms.
/// pre: the `npub` of a throwaway key. No seed relay: the tool probes the
/// seed relays it is given, and no test in a default build hands it an
/// address it would connect to (the probe is tested in `relay_probe.rs`
/// against relays inside the test).
/// post: state `configured`, that `npub`, and the key's bytes in lower-case
/// hex.
#[tokio::test]
async fn nostr_account_reports_the_hex_key_for_a_configured_npub() {
    let npub = throwaway_npub();
    let server = server(Some(&npub), None);
    let account = invoke_tool!(server, nostr_account, AccountRequest {});

    assert_eq!(account["server"], "hkask-mcp-nostr-client");
    assert_eq!(account["identity"]["state"], "configured");
    assert_eq!(account["identity"]["npub"], npub);
    assert_eq!(
        account["identity"]["public_key_hex"],
        lower_hex(&throwaway_key())
    );
    assert_eq!(account["seed_relays"], serde_json::json!([]));
}

/// expect: a seed relay the build will not connect to is reported as refused
/// and is never contacted, whichever build this is.
/// pre: three entries no build connects to: a scheme that is not a
/// websocket, text that is not an address, and an address with credentials.
/// post: three `refused` reports in order, each with its position and a
/// reason and without the entry's text.
#[tokio::test]
async fn nostr_account_refuses_seed_relays_no_build_connects_to() {
    let server = server(
        None,
        Some(
            "https://s3cr3tmarker.example.com,s3cr3tmarker,wss://u:s3cr3tmarker@relay.example.com",
        ),
    );
    let response = server
        .nostr_account(Parameters(AccountRequest {}))
        .await
        .expect("the tool reports the outcomes; it does not fail");
    assert!(
        !response.contains("s3cr3tmarker"),
        "a refused entry was repeated"
    );
    let account = parse_envelope(&response);
    let reports = account["seed_relays"]
        .as_array()
        .expect("seed_relays is a list");
    assert_eq!(reports.len(), 3);
    for (index, report) in reports.iter().enumerate() {
        assert_eq!(report["state"], "refused", "{report}");
        assert_eq!(report["position"], index + 1);
        assert!(report.get("address").is_none());
        assert!(
            report["reason"]
                .as_str()
                .is_some_and(|reason| !reason.is_empty())
        );
    }
}

/// expect: with no identity set, the tool says so by name and does not fail.
/// pre: nothing configured, and separately the empty values the editor emits
/// for an unset section.
/// post: state `not_configured`, no key fields, no seed relays.
#[tokio::test]
async fn nostr_account_names_the_not_configured_state() {
    for server in [server(None, None), server(Some(""), Some("  "))] {
        let account = invoke_tool!(server, nostr_account, AccountRequest {});
        assert_eq!(account["identity"]["state"], "not_configured");
        assert!(account["identity"].get("npub").is_none());
        assert!(account["identity"].get("public_key_hex").is_none());
        assert_eq!(account["seed_relays"], serde_json::json!([]));
    }
}

/// expect: a value that is not an `npub` is reported as invalid, and is never
/// repeated in tool output, whatever it is. A secret key pasted into the
/// public field is the case that matters most.
/// pre: the throwaway key encoded as an `nsec`, as an `ncryptsec`, as a
/// `note`, and under a prefix that is not a Nostr one; and text that is not
/// bech32.
/// post: state `invalid` with a reason; the whole response contains neither
/// the value nor a key field. The two secret forms are named as a secret key.
#[tokio::test]
async fn nostr_account_reports_an_invalid_identity_without_repeating_it() {
    for (value, is_secret) in [
        (bech32_with_prefix("nsec"), true),
        (bech32_with_prefix("ncryptsec"), true),
        (bech32_with_prefix("note"), false),
        (bech32_with_prefix("hunter"), false),
        ("not bech32 at all".to_string(), false),
    ] {
        let server = server(Some(&value), None);
        let response = server
            .nostr_account(Parameters(AccountRequest {}))
            .await
            .expect("the tool reports the state; it does not fail");
        assert!(
            !response.contains(&value),
            "the response repeats the configured value"
        );
        assert!(
            !response.contains("hunter"),
            "the response repeats a prefix the operator typed"
        );
        let account = parse_envelope(&response);
        assert_eq!(account["identity"]["state"], "invalid");
        let reason = account["identity"]["reason"].as_str().expect("a reason");
        assert_eq!(reason.contains("secret key"), is_secret, "{reason}");
        assert!(account["identity"].get("npub").is_none());
        assert!(account["identity"].get("public_key_hex").is_none());
    }
}

/// expect: the tool states that this server cannot sign, and carries the
/// dual-axis stamp every tool response carries.
/// pre: any configuration.
/// post: `can_sign` and `holds_key` are false; `ontology` holds a process and
/// a state concept.
#[tokio::test]
async fn nostr_account_states_custody_and_carries_the_ontology_stamp() {
    let account = invoke_tool!(server(None, None), nostr_account, AccountRequest {});
    assert_eq!(account["can_sign"], false);
    assert_eq!(account["holds_key"], false);
    assert!(account["ontology"]["pko_procedure"].is_string());
    assert!(account["ontology"]["dc_type"].is_string());
}

/// expect: the configuration holds the key the configured `npub` names.
/// pre: the `npub` of the throwaway key.
/// post: `Identity::Configured` with that `npub` and the key's 32 bytes.
#[test]
fn config_holds_the_identity_the_tool_reports() {
    let npub = throwaway_npub();
    let config = Config::from_values(Some(&npub), None);
    assert_eq!(
        config.identity,
        Identity::Configured {
            npub,
            public_key: throwaway_key(),
        }
    );
}

/// expect: the seed-relay list is read as the operator wrote it, cleaned of
/// blanks and repeats, and an upper-case `npub` is reported in the canonical
/// lower-case form.
/// pre: relays separated by commas, spaces and a newline, one repeated; the
/// throwaway `npub` in upper case with spaces around it (bech32 allows
/// either case).
/// post: two relays in first-seen order; the lower-case `npub` and its key.
#[test]
fn config_cleans_the_relay_list_and_canonicalizes_the_npub() {
    let config = Config::from_values(
        Some(&format!("  {}  ", throwaway_npub().to_uppercase())),
        Some("wss://a.example.com, wss://b.example.com\nwss://a.example.com ,,"),
    );
    assert_eq!(
        config.seed_relays,
        ["wss://a.example.com", "wss://b.example.com"]
    );
    assert_eq!(
        config.identity,
        Identity::Configured {
            npub: throwaway_npub(),
            public_key: throwaway_key(),
        }
    );
}

/// expect: a limit over the stated maximum is refused by name before any
/// relay is contacted, and never clamped in silence (mcp-tool-review NC-02).
/// pre: an identity, no relay (so a request that got past the limit check
/// would fail later with `failed_precondition`, not `invalid_argument`).
#[tokio::test]
async fn a_limit_over_the_maximum_is_refused_not_clamped() {
    let npub = throwaway_npub();
    let server = server(Some(&npub), None);
    let fetch = server
        .nostr_fetch_events(Parameters(FetchEventsRequest {
            authors: Some(vec![npub.clone()]),
            limit: Some(100_000),
            ..FetchEventsRequest::default()
        }))
        .await
        .expect_err("100000 is over the maximum");
    assert_eq!(fetch.kind, McpErrorKind::InvalidArgument, "{fetch}");
    assert!(
        fetch.to_string().contains("100000") && fetch.to_string().contains("100"),
        "{fetch}"
    );
    let notifications = server
        .nostr_notifications(Parameters(NotificationsRequest {
            limit: Some(101),
            ..NotificationsRequest::default()
        }))
        .await
        .expect_err("101 is over the maximum");
    assert_eq!(notifications.kind, McpErrorKind::InvalidArgument);
    // The maximum itself passes the limit check and fails only for want of a relay.
    let at_most = server
        .nostr_notifications(Parameters(NotificationsRequest {
            limit: Some(100),
            ..NotificationsRequest::default()
        }))
        .await
        .expect_err("no relay to read");
    assert_eq!(at_most.kind, McpErrorKind::FailedPrecondition, "{at_most}");
}

/// expect: an argument no tool declares is refused at decode, so `author`
/// for `authors` never reads as "no author named" (NC-01).
#[test]
fn undeclared_arguments_are_refused_at_decode() {
    fn refuses_unknown<T: serde::de::DeserializeOwned + std::fmt::Debug>(
        name: &str,
        mut valid: serde_json::Value,
    ) {
        serde_json::from_value::<T>(valid.clone())
            .unwrap_or_else(|error| panic!("{name}: the valid form must decode: {error}"));
        valid["zz_undeclared"] = serde_json::json!(1);
        let error = serde_json::from_value::<T>(valid).expect_err(name);
        assert!(
            error.to_string().contains("unknown field"),
            "{name}: {error}"
        );
    }
    refuses_unknown::<AccountRequest>("AccountRequest", serde_json::json!({}));
    refuses_unknown::<DecodeRequest>("DecodeRequest", serde_json::json!({"identifier": "x"}));
    refuses_unknown::<FetchEventsRequest>("FetchEventsRequest", serde_json::json!({"kinds": [1]}));
    refuses_unknown::<ThreadRequest>("ThreadRequest", serde_json::json!({"event": "x"}));
    refuses_unknown::<ProfileRequest>("ProfileRequest", serde_json::json!({"authors": []}));
    refuses_unknown::<AuthorRelaysRequest>("AuthorRelaysRequest", serde_json::json!({}));
    refuses_unknown::<NotificationsRequest>("NotificationsRequest", serde_json::json!({}));
    refuses_unknown::<PublishNoteRequest>(
        "PublishNoteRequest",
        serde_json::json!({"content": "x", "created_at": 1}),
    );
    serde_json::from_value::<FetchEventsRequest>(serde_json::json!({"author": ["x"]}))
        .expect_err("a singular `author` is not the `authors` filter");
}

/// expect: the publish tool refuses an empty note, a note over the
/// maximum, and a call with no relay to publish to (no local relay
/// announced, no usable seed relay) — each by name, before anything is
/// asked of the editor. The send and read-back that need a relay run in
/// `tests/publish.rs`; the sign step itself is the editor's, pinned in
/// `kask_bridge`.
#[tokio::test]
async fn the_publish_tool_refuses_bad_notes_and_no_targets_by_name() {
    let server = server(None, None);
    let empty = server
        .nostr_publish_note(Parameters(PublishNoteRequest {
            content: String::new(),
            created_at: 100,
            media_paths: None,
            ..Default::default()
        }))
        .await
        .expect_err("an empty note is refused");
    assert_eq!(empty.kind, McpErrorKind::InvalidArgument, "{empty}");
    assert!(empty.to_string().contains("empty"), "{empty}");

    let over = server
        .nostr_publish_note(Parameters(PublishNoteRequest {
            content: "x".repeat(4_001),
            created_at: 100,
            media_paths: None,
            ..Default::default()
        }))
        .await
        .expect_err("4001 characters is over the maximum");
    assert_eq!(over.kind, McpErrorKind::InvalidArgument, "{over}");
    assert!(
        over.to_string().contains("4001") && over.to_string().contains("4000"),
        "{over}"
    );

    let nowhere = server
        .nostr_publish_note(Parameters(PublishNoteRequest {
            content: "a note".to_string(),
            created_at: 100,
            media_paths: None,
            ..Default::default()
        }))
        .await
        .expect_err("no relay to publish to");
    assert_eq!(nowhere.kind, McpErrorKind::FailedPrecondition, "{nowhere}");
    assert!(
        nowhere.to_string().contains("no relay to publish to"),
        "{nowhere}"
    );
}

/// expect: caller fields that reject the note (quote pair, pow_bits) are
/// validated before any upload approval or Blossom transfer, so a rejected
/// request leaves no blobs behind.
#[tokio::test]
async fn publish_rejects_bad_quote_and_pow_before_side_effects() {
    let server = server(None, None);

    let bad_quote = server
        .nostr_publish_note(Parameters(PublishNoteRequest {
            content: "hello".to_string(),
            created_at: 100,
            media_paths: None,
            quote_event_id: Some("not-an-event".to_string()),
            quote_pubkey: None,
            ..Default::default()
        }))
        .await
        .expect_err("an unpaired quote field must be refused");
    assert_eq!(bad_quote.kind, McpErrorKind::InvalidArgument, "{bad_quote}");
    assert!(
        bad_quote.to_string().contains("both be provided"),
        "{bad_quote}"
    );

    let bad_pow = server
        .nostr_publish_note(Parameters(PublishNoteRequest {
            content: "hello".to_string(),
            created_at: 100,
            media_paths: None,
            pow_bits: Some(0),
            ..Default::default()
        }))
        .await
        .expect_err("pow_bits 0 must be refused");
    assert_eq!(bad_pow.kind, McpErrorKind::InvalidArgument, "{bad_pow}");
    assert!(bad_pow.to_string().contains("pow_bits"), "{bad_pow}");
}

/// expect: when the editor's inference socket is not available, the refusal
/// produced by the publish path is `FailedPrecondition` naming both the
/// editor's absence and that only the editor holds the key.
#[test]
fn the_publish_tool_names_the_editors_absence() {
    let err = hkask_mcp_nostr_client::server::missing_editor_socket_error();
    assert_eq!(err.kind, McpErrorKind::FailedPrecondition, "{err}");
    let text = err.to_string();
    assert!(
        text.contains("the editor's inference socket is not available"),
        "the refusal must name the editor's absence, got: {text}"
    );
    assert!(
        text.contains("only the editor holds the key"),
        "the refusal must name who signs, got: {text}"
    );
}

/// expect: when every target relay failed to connect (for example a stale
/// `listener.json` port with no seed relays), `nostr_publish_note` fails
/// `Unavailable` naming the dead target BEFORE asking the editor to prompt
/// or decrypt the keychain slots.
#[tokio::test]
async fn the_publish_tool_refuses_unreachable_targets_before_signing() {
    let dead_port = {
        let ephemeral = std::net::TcpListener::bind("127.0.0.1:0").expect("ephemeral port");
        ephemeral.local_addr().expect("local addr").port()
    };
    let dir = tempfile::tempdir().expect("tempdir");
    let announcement = dir.path().join("listener.json");
    std::fs::write(
        &announcement,
        format!(r#"{{"address":"ws://127.0.0.1:{dead_port}"}}"#),
    )
    .expect("writes stale announcement");

    let config = Config::from_values(None, None).with_local_relay_announcement(announcement);
    let server = NostrClientServer::new(WebID::new(), Arc::new(config));

    let err = server
        .nostr_publish_note(Parameters(PublishNoteRequest {
            content: "hello".to_string(),
            created_at: 100,
            media_paths: None,
            ..Default::default()
        }))
        .await
        .expect_err("must fail before signing when zero relays connected");
    assert_eq!(err.kind, McpErrorKind::Unavailable, "{err}");
    let text = err.to_string();
    assert!(
        text.contains(&format!("ws://127.0.0.1:{dead_port}"))
            && text.contains("unreachable")
            && text.contains("nothing was signed"),
        "unexpected error text: {text}"
    );
}

/// expect: `nostr_publish_note` with `media_paths` checks local file presence
/// (`NotFound`) and Blossom server configuration (`FailedPrecondition`) before
/// opening relay connections or asking the editor to sign; `nostr_account`
/// reports configured Blossom servers and refuses unsafe entries without
/// repeating credentials.
#[tokio::test]
async fn media_publish_validates_files_and_blossom_servers_before_signing() {
    let dir = tempfile::tempdir().expect("tempdir");
    let missing = dir.path().join("knife_fight.mp4");
    let server_no_blossom = server(None, None);

    let not_found = server_no_blossom
        .nostr_publish_note(Parameters(PublishNoteRequest {
            content: String::new(),
            created_at: 100,
            media_paths: Some(vec![missing.display().to_string()]),
            ..Default::default()
        }))
        .await
        .expect_err("missing media file must return not_found");
    assert_eq!(not_found.kind, McpErrorKind::NotFound, "{not_found}");
    assert!(not_found.to_string().contains("knife_fight.mp4"));

    // Minimal MP4 `ftypisom` header bytes.
    let mp4_path = dir.path().join("Knife_Fight.mp4");
    std::fs::write(&mp4_path, b"\x00\x00\x00\x14ftypisom\x00\x00\x02\x00isom").expect("writes mp4");

    let unconfigured = server_no_blossom
        .nostr_publish_note(Parameters(PublishNoteRequest {
            content: "Test clip".to_string(),
            created_at: 100,
            media_paths: Some(vec![mp4_path.display().to_string()]),
            ..Default::default()
        }))
        .await
        .expect_err("missing Blossom server must fail precondition");
    assert_eq!(
        unconfigured.kind,
        McpErrorKind::FailedPrecondition,
        "{unconfigured}"
    );
    assert!(
        unconfigured
            .to_string()
            .contains("kask.nostr.blossom_servers")
    );

    let config = Config::from_values(None, None).with_blossom_servers(Some(
        "https://blossom.primal.net,http://blossom.s3cr3t.example,https://u:s3cr3t@blossom.example",
    ));
    let server_with_blossom = NostrClientServer::new(WebID::new(), Arc::new(config));
    let raw = server_with_blossom
        .nostr_account(Parameters(AccountRequest {}))
        .await
        .expect("nostr_account succeeds");
    assert!(
        !raw.contains("s3cr3t"),
        "refused Blossom server repeated input: {raw}"
    );
    let parsed = parse_envelope(&raw);
    let blossom = parsed["blossom_servers"]
        .as_array()
        .expect("blossom_servers array");
    assert_eq!(blossom.len(), 3);
    assert_eq!(blossom[0]["address"], "https://blossom.primal.net");
    assert_eq!(blossom[0]["state"], "configured");
    assert_eq!(blossom[1]["state"], "refused");
    assert_eq!(blossom[2]["state"], "refused");
}

/// The composed-content guard runs before relay setup, so an invalid media
/// note cannot turn into a relay connection or an upload side effect first.
#[tokio::test]
async fn media_content_preflight_runs_before_relay_setup() {
    use sha2::{Digest, Sha256};

    let dir = tempfile::tempdir().expect("tempdir");
    let bytes = b"\x00\x00\x00\x14ftypisom\x00\x00\x02\x00isom";
    let mp4_path = dir.path().join("clip.mp4");
    std::fs::write(&mp4_path, bytes).expect("writes mp4");
    let sha256 = hex::encode(Sha256::digest(bytes));
    let config = Config::from_values(None, None).with_blossom_servers(Some("https://cdn.example"));
    let server = NostrClientServer::new(WebID::new(), Arc::new(config));

    let error = server
        .nostr_publish_note(Parameters(PublishNoteRequest {
            content: format!("{}{}", "x".repeat(3_900), sha256),
            created_at: 100,
            media_paths: Some(vec![mp4_path.display().to_string()]),
            ..Default::default()
        }))
        .await
        .expect_err("the composed media note is over the content limit");
    assert_eq!(error.kind, McpErrorKind::InvalidArgument, "{error}");
    assert!(
        error.to_string().contains("nothing was uploaded"),
        "{error}"
    );
}

#[tokio::test]
async fn zap_and_nutzap_tools_validate_inputs_before_network_or_signing() {
    let srv = server(None, None);
    let pk_hex = lower_hex(&throwaway_key());

    // nostr_prepare_zap: zero sats
    let zero_zap = srv
        .nostr_prepare_zap(Parameters(PrepareZapRequest {
            recipient: pk_hex.clone(),
            lud16: "alice@example.com".to_string(),
            amount_sats: 0,
            event_id: None,
            comment: None,
        }))
        .await
        .expect_err("zero-sat zap must fail");
    assert_eq!(zero_zap.kind, McpErrorKind::InvalidArgument, "{zero_zap}");

    // nostr_prepare_zap: private-host SSRF domain in lud16 (RFC1918 is refused even in test-fixture builds)
    let ssrf_zap = srv
        .nostr_prepare_zap(Parameters(PrepareZapRequest {
            recipient: pk_hex.clone(),
            lud16: "alice@10.0.0.1".to_string(),
            amount_sats: 21,
            event_id: None,
            comment: None,
        }))
        .await
        .expect_err("private-host lud16 must be refused");
    assert_eq!(ssrf_zap.kind, McpErrorKind::InvalidArgument, "{ssrf_zap}");

    // nostr_publish_nutzap: non-02-prefixed P2PK pubkey
    let bad_p2pk = srv
        .nostr_publish_nutzap(Parameters(PublishNutzapRequest {
            recipient: pk_hex.clone(),
            recipient_p2pk_pubkey: format!("03{pk_hex}"),
            mint_url: "https://mint.example".to_string(),
            proofs_json: vec![r#"{"amount":1}"#.to_string()],
            event_id: None,
            comment: None,
        }))
        .await
        .expect_err("non-02 P2PK pubkey must fail");
    assert_eq!(bad_p2pk.kind, McpErrorKind::InvalidArgument, "{bad_p2pk}");

    // nostr_publish_nutzap: untrusted mint not in operator allowlist
    let bad_mint = srv
        .nostr_publish_nutzap(Parameters(PublishNutzapRequest {
            recipient: pk_hex.clone(),
            recipient_p2pk_pubkey: format!("02{pk_hex}"),
            mint_url: "https://evil-mint.example".to_string(),
            proofs_json: vec![r#"{"amount":1}"#.to_string()],
            event_id: None,
            comment: None,
        }))
        .await
        .expect_err("untrusted mint must fail");
    assert_eq!(bad_mint.kind, McpErrorKind::InvalidArgument, "{bad_mint}");

    // nostr_publish_nutzap: empty proofs_json
    let empty_proofs = srv
        .nostr_publish_nutzap(Parameters(PublishNutzapRequest {
            recipient: pk_hex.clone(),
            recipient_p2pk_pubkey: format!("02{pk_hex}"),
            mint_url: "https://trusted-mint.example".to_string(),
            proofs_json: vec![],
            event_id: None,
            comment: None,
        }))
        .await
        .expect_err("empty proofs_json must fail");
    assert_eq!(
        empty_proofs.kind,
        McpErrorKind::InvalidArgument,
        "{empty_proofs}"
    );
}

/// expect: when the operator allowlist is unset, every mint is refused (R5),
/// and a wire payload attempting to supply `allowed_mints` is rejected at
/// deserialization (`deny_unknown_fields`).
/// pre: `Config::from_values` leaves `wallet_allowed_mints` as `None`; the
/// request carries a syntactically valid P2PK, mint URL and proof.
/// post: the validation path refuses with `invalid_argument`
/// (UntrustedMint), before any IPC or network.
#[tokio::test]
async fn nutzap_publish_refuses_caller_allowlist_when_operator_allowlist_is_unset() {
    let config = Config::from_values(None, None);
    assert!(
        config.wallet_allowed_mints.is_none(),
        "pre: the operator allowlist must be unset"
    );
    let srv = NostrClientServer::new(WebID::new(), Arc::new(config));
    let pk_hex = lower_hex(&throwaway_key());

    assert!(
        serde_json::from_value::<PublishNutzapRequest>(serde_json::json!({
            "recipient": pk_hex.clone(),
            "recipient_p2pk_pubkey": format!("02{pk_hex}"),
            "mint_url": "https://attacker.example",
            "allowed_mints": ["https://attacker.example"],
            "proofs_json": [r#"{"amount":1}"#],
        }))
        .is_err(),
        "retired caller-supplied allowed_mints field must be rejected at deserialization"
    );

    let error = srv
        .nostr_publish_nutzap(Parameters(PublishNutzapRequest {
            recipient: pk_hex.clone(),
            recipient_p2pk_pubkey: format!("02{pk_hex}"),
            mint_url: "https://attacker.example".to_string(),
            proofs_json: vec![r#"{"amount":1}"#.to_string()],
            event_id: None,
            comment: None,
        }))
        .await
        .expect_err("unset operator allowlist must refuse every mint");
    assert_eq!(error.kind, McpErrorKind::InvalidArgument, "{error}");
    assert!(
        error
            .to_string()
            .contains("not in the operator-allowlisted mints"),
        "{error}"
    );
}

#[tokio::test]
async fn won_publish_tool_validates_kind_and_record_before_signing() {
    let srv = server(None, None);

    let bad_kind = srv
        .nostr_publish_won(Parameters(PublishWonRequest {
            kind: 1,
            content: "{}".into(),
            ..Default::default()
        }))
        .await
        .expect_err("non-WoN kind must fail");
    assert_eq!(bad_kind.kind, McpErrorKind::InvalidArgument, "{bad_kind}");

    let bad_record = srv
        .nostr_publish_won(Parameters(PublishWonRequest {
            kind: 39_102,
            content: "{}".into(),
            ..Default::default()
        }))
        .await
        .expect_err("an empty offer record must fail validation");
    assert_eq!(
        bad_record.kind,
        McpErrorKind::InvalidArgument,
        "{bad_record}"
    );
}

#[tokio::test]
async fn deletion_kanban_git_and_list_publish_tools_enforce_policy_and_bounds() {
    let srv = server(None, None);
    let event_hex = lower_hex(&throwaway_key());

    // nostr_publish_deletion: 0 and >20 event_ids refused
    let del_empty = srv
        .nostr_publish_deletion(Parameters(PublishDeletionRequest {
            event_ids: vec![],
            target_kind: Some(1),
            reason: None,
        }))
        .await
        .expect_err("empty deletion list must fail");
    assert_eq!(del_empty.kind, McpErrorKind::InvalidArgument, "{del_empty}");

    let del_over = srv
        .nostr_publish_deletion(Parameters(PublishDeletionRequest {
            event_ids: vec![event_hex.clone(); 21],
            target_kind: Some(1),
            reason: None,
        }))
        .await
        .expect_err("21 deletion targets must fail");
    assert_eq!(del_over.kind, McpErrorKind::InvalidArgument, "{del_over}");

    // nostr_publish_kanban: bad kind, Gemba walk refusal, card missing `a` tag
    let kb_kind = srv
        .nostr_publish_kanban(Parameters(PublishKanbanRequest {
            kind: 1,
            tags: vec![
                vec!["d".to_string(), "b1".to_string()],
                vec!["title".to_string(), "Board".to_string()],
            ],
            content: None,
        }))
        .await
        .expect_err("non-NIP-100 kind must fail");
    assert_eq!(kb_kind.kind, McpErrorKind::InvalidArgument, "{kb_kind}");

    for title in [GEMBA_WALK_BOARD_NAME, LEGACY_ALGEDONIC_REVIEW_BOARD_NAME] {
        let kb_protected = srv
            .nostr_publish_kanban(Parameters(PublishKanbanRequest {
                kind: 30_301,
                tags: vec![
                    vec!["d".to_string(), "protected".to_string()],
                    vec!["title".to_string(), title.to_string()],
                ],
                content: None,
            }))
            .await
            .expect_err("reserved review-board names must be permanently refused");
        assert_eq!(
            kb_protected.kind,
            McpErrorKind::PermissionDenied,
            "{kb_protected}: {title}"
        );
    }

    let kb_card_no_a = srv
        .nostr_publish_kanban(Parameters(PublishKanbanRequest {
            kind: 30_302,
            tags: vec![
                vec!["d".to_string(), "c1".to_string()],
                vec!["title".to_string(), "Card".to_string()],
            ],
            content: None,
        }))
        .await
        .expect_err("kanban card without 30301: a-tag must fail");
    assert_eq!(
        kb_card_no_a.kind,
        McpErrorKind::InvalidArgument,
        "{kb_card_no_a}"
    );

    // nostr_publish_git_announcement & nostr_publish_git_state: invalid visibility & local-only precondition
    let git_ann_vis = srv
        .nostr_publish_git_announcement(Parameters(PublishGitAnnouncementRequest {
            repo_id: "zed-kask".to_string(),
            visibility: Some("unlisted".to_string()),
            clone_urls: vec!["https://example.com/repo.git".to_string()],
            ..Default::default()
        }))
        .await
        .expect_err("invalid visibility must fail");
    assert_eq!(
        git_ann_vis.kind,
        McpErrorKind::InvalidArgument,
        "{git_ann_vis}"
    );

    let git_ann_local = srv
        .nostr_publish_git_announcement(Parameters(PublishGitAnnouncementRequest {
            repo_id: "zed-kask".to_string(),
            visibility: None,
            clone_urls: vec!["https://example.com/repo.git".to_string()],
            ..Default::default()
        }))
        .await
        .expect_err("private git announcement requires local relay");
    assert_eq!(
        git_ann_local.kind,
        McpErrorKind::FailedPrecondition,
        "{git_ann_local}"
    );

    let git_state_vis = srv
        .nostr_publish_git_state(Parameters(PublishGitStateRequest {
            repo_id: "zed-kask".to_string(),
            visibility: Some("unlisted".to_string()),
            refs: vec![["refs/heads/main".to_string(), "a".repeat(40)]],
            ..Default::default()
        }))
        .await
        .expect_err("invalid visibility must fail");
    assert_eq!(
        git_state_vis.kind,
        McpErrorKind::InvalidArgument,
        "{git_state_vis}"
    );

    let git_state_local = srv
        .nostr_publish_git_state(Parameters(PublishGitStateRequest {
            repo_id: "zed-kask".to_string(),
            visibility: None,
            refs: vec![["refs/heads/main".to_string(), "a".repeat(40)]],
            ..Default::default()
        }))
        .await
        .expect_err("private git state requires local relay");
    assert_eq!(
        git_state_local.kind,
        McpErrorKind::FailedPrecondition,
        "{git_state_local}"
    );

    // nostr_publish_list: closed kind set & no-relay fail-closed
    let list_bad_kind = srv
        .nostr_publish_list(Parameters(PublishListRequest {
            kind: 1,
            ..Default::default()
        }))
        .await
        .expect_err("unsupported list kind must fail");
    assert_eq!(
        list_bad_kind.kind,
        McpErrorKind::InvalidArgument,
        "{list_bad_kind}"
    );

    let list_no_relays = srv
        .nostr_publish_list(Parameters(PublishListRequest {
            kind: 10_000,
            ..Default::default()
        }))
        .await
        .expect_err("list publish without relays must fail precondition");
    assert_eq!(
        list_no_relays.kind,
        McpErrorKind::FailedPrecondition,
        "{list_no_relays}"
    );
}

#[tokio::test]
async fn blossom_archive_and_mirror_fail_closed_on_bad_inputs_and_missing_sidecar() {
    let srv = server(None, None);
    let pk_hex = lower_hex(&throwaway_key());

    let archive_empty = srv
        .nostr_blossom_archive(Parameters(ArchiveBlossomRequest {
            authors: None,
            ids: None,
            limit: None,
        }))
        .await
        .expect_err("archive without authors or ids must fail");
    assert_eq!(
        archive_empty.kind,
        McpErrorKind::InvalidArgument,
        "{archive_empty}"
    );

    let archive_no_sidecar = srv
        .nostr_blossom_archive(Parameters(ArchiveBlossomRequest {
            authors: Some(vec![pk_hex]),
            ids: None,
            limit: None,
        }))
        .await
        .expect_err("archive without announced local Blossom sidecar must fail");
    assert_eq!(
        archive_no_sidecar.kind,
        McpErrorKind::FailedPrecondition,
        "{archive_no_sidecar}"
    );

    let mirror_no_servers = srv
        .nostr_blossom_mirror(Parameters(MirrorBlossomRequest {
            sha256s: None,
            limit: None,
        }))
        .await
        .expect_err("mirror without configured blossom_servers must fail");
    assert_eq!(
        mirror_no_servers.kind,
        McpErrorKind::FailedPrecondition,
        "{mirror_no_servers}"
    );

    let cfg =
        Config::from_values(None, None).with_blossom_servers(Some("https://blossom.primal.net"));
    let srv_with_blossom = NostrClientServer::new(WebID::new(), Arc::new(cfg));
    let mirror_no_sidecar = srv_with_blossom
        .nostr_blossom_mirror(Parameters(MirrorBlossomRequest {
            sha256s: None,
            limit: None,
        }))
        .await
        .expect_err("mirror without announced local Blossom sidecar must fail");
    assert_eq!(
        mirror_no_sidecar.kind,
        McpErrorKind::FailedPrecondition,
        "{mirror_no_sidecar}"
    );
}

#[tokio::test]
async fn remaining_publish_tools_validate_inputs_and_refuse_without_relays() {
    let srv = server(None, None);
    let hex = lower_hex(&throwaway_key());

    // nostr_publish_reaction
    let react_long = srv
        .nostr_publish_reaction(Parameters(PublishReactionRequest {
            target_event_id: hex.clone(),
            target_pubkey: hex.clone(),
            content: Some("x".repeat(33)),
        }))
        .await
        .expect_err("reaction over 32 chars must fail");
    assert_eq!(
        react_long.kind,
        McpErrorKind::InvalidArgument,
        "{react_long}"
    );

    // nostr_publish_reply
    let reply_empty = srv
        .nostr_publish_reply(Parameters(PublishReplyRequest {
            content: "   ".to_string(),
            root_event_id: hex.clone(),
            reply_to_event_id: None,
            target_pubkey: hex.clone(),
            root_author_pubkey: None,
            root_kind: None,
            created_at: None,
            pow_bits: None,
        }))
        .await
        .expect_err("empty reply must fail");
    assert_eq!(
        reply_empty.kind,
        McpErrorKind::InvalidArgument,
        "{reply_empty}"
    );

    let reply_pow = srv
        .nostr_publish_reply(Parameters(PublishReplyRequest {
            content: "hi".to_string(),
            root_event_id: hex.clone(),
            reply_to_event_id: None,
            target_pubkey: hex.clone(),
            root_author_pubkey: None,
            root_kind: None,
            created_at: None,
            pow_bits: Some(0),
        }))
        .await
        .expect_err("pow_bits=0 must fail");
    assert_eq!(reply_pow.kind, McpErrorKind::InvalidArgument, "{reply_pow}");

    let reply_bad_root_author = srv
        .nostr_publish_reply(Parameters(PublishReplyRequest {
            content: "hi".to_string(),
            root_event_id: hex.clone(),
            reply_to_event_id: Some(hex.clone()),
            target_pubkey: hex.clone(),
            root_author_pubkey: Some("not-a-pubkey".to_string()),
            root_kind: None,
            created_at: None,
            pow_bits: None,
        }))
        .await
        .expect_err("a malformed root_author_pubkey must fail");
    assert_eq!(
        reply_bad_root_author.kind,
        McpErrorKind::InvalidArgument,
        "{reply_bad_root_author}"
    );

    // nostr_publish_repost
    let repost_bad = srv
        .nostr_publish_repost(Parameters(PublishRepostRequest {
            target_event_id: "not-an-event-id".to_string(),
            target_pubkey: hex.clone(),
            target_kind: None,
            relay_hint: None,
        }))
        .await
        .expect_err("invalid repost target_event_id must fail");
    assert_eq!(
        repost_bad.kind,
        McpErrorKind::InvalidArgument,
        "{repost_bad}"
    );

    let repost_no_relays = srv
        .nostr_publish_repost(Parameters(PublishRepostRequest {
            target_event_id: hex.clone(),
            target_pubkey: hex.clone(),
            target_kind: None,
            relay_hint: None,
        }))
        .await
        .expect_err("repost without relays must fail precondition");
    assert_eq!(
        repost_no_relays.kind,
        McpErrorKind::FailedPrecondition,
        "{repost_no_relays}"
    );

    // nostr_publish_follows
    let follows_over = srv
        .nostr_publish_follows(Parameters(PublishFollowsRequest {
            followed_pubkeys: vec![hex.clone(); 2_001],
        }))
        .await
        .expect_err("over 2000 follows must fail");
    assert_eq!(
        follows_over.kind,
        McpErrorKind::InvalidArgument,
        "{follows_over}"
    );

    // nostr_publish_article
    let article_blank = srv
        .nostr_publish_article(Parameters(PublishArticleRequest {
            slug: "  ".to_string(),
            title: "Title".to_string(),
            content: "Body".to_string(),
            summary: None,
            hashtags: None,
        }))
        .await
        .expect_err("blank slug must fail");
    assert_eq!(
        article_blank.kind,
        McpErrorKind::InvalidArgument,
        "{article_blank}"
    );

    // nostr_publish_profile
    let profile_empty = srv
        .nostr_publish_profile(Parameters(PublishProfileRequest::default()))
        .await
        .expect_err("empty profile must fail");
    assert_eq!(
        profile_empty.kind,
        McpErrorKind::InvalidArgument,
        "{profile_empty}"
    );

    // nostr_publish_highlight
    let highlight_blank = srv
        .nostr_publish_highlight(Parameters(PublishHighlightRequest {
            quoted_text: "  ".to_string(),
            ..Default::default()
        }))
        .await
        .expect_err("blank highlight must fail");
    assert_eq!(
        highlight_blank.kind,
        McpErrorKind::InvalidArgument,
        "{highlight_blank}"
    );
}
