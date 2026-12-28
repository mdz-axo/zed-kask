//! Tool-behavior contract tests: every tool is called through its public
//! `Parameters<T>` seam, against a real relay engine, a real LMDB store in a
//! temp directory, and the real accept layer on a loopback port.
//!
//! Nothing here leaves the machine. Where a test needs a "public relay" to
//! sync from, it starts a second in-process relay on loopback and hands its
//! address to `sync::run` directly; the configured-relay check that refuses
//! loopback addresses is tested separately in `config.rs`.

use std::collections::BTreeSet;
use std::net::Ipv4Addr;
use std::sync::Arc;
use std::time::Duration;

use hkask_mcp_nostr_relay::admission::{PATH_SYNC, PATH_WEBSOCKET, Refusal};
use hkask_mcp_nostr_relay::config::Config;
use hkask_mcp_nostr_relay::server::{
    ACCESS_LIMITS, CacheIngestRequest, CacheQueryRequest, ListenerState, LogRequest,
    MAX_CONTENT_CHARS, MAX_QUERY_EVENTS, NostrRelayServer, QueryRequest, RawEventInput, RelayState,
    StatusRequest, SyncRequest, open_relay, prune_cache, start_listener,
};
use hkask_mcp_nostr_relay::sync;
use hkask_mcp_test_support::{invoke_tool, parse_envelope};
use hkask_types::{McpErrorKind, WebID};
use nostr_sdk::prelude::*;
use rmcp::handler::server::wrapper::Parameters;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

struct Fixture {
    server: NostrRelayServer,
    state: Arc<RelayState>,
    port: u16,
    _dir: tempfile::TempDir,
}

impl Fixture {
    fn url(&self) -> String {
        format!("ws://127.0.0.1:{}", self.port)
    }
}

async fn fixture_with(authors: &[&Keys], sync_relays: Vec<RelayUrl>) -> Fixture {
    let dir = tempfile::tempdir().expect("temp dir");
    let config = Config {
        port: 0,
        authors: authors
            .iter()
            .map(|keys| keys.public_key())
            .collect::<BTreeSet<_>>(),
        sync_relays,
        warnings: Vec::new(),
        ..Config::default()
    };
    let mut state = open_relay(config, &dir.path().join("events"))
        .await
        .expect("relay opens");
    start_listener(&mut state).await;
    let port = match &state.listener {
        ListenerState::Listening(address) => address.port(),
        ListenerState::Down(reason) => panic!("listener must be up in tests: {reason}"),
    };
    let state = Arc::new(state);
    Fixture {
        server: NostrRelayServer::new(WebID::new(), state.clone()),
        state,
        port,
        _dir: dir,
    }
}

async fn fixture(authors: &[&Keys]) -> Fixture {
    fixture_with(authors, Vec::new()).await
}

/// Open a relay on `config`, start its listener, and return the server, its
/// `nostr_relay_status` payload, and the temp dir keeping the store alive.
async fn status_server(config: Config) -> (NostrRelayServer, serde_json::Value, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut state = open_relay(config, &dir.path().join("events"))
        .await
        .expect("relay opens");
    start_listener(&mut state).await;
    let server = NostrRelayServer::new(WebID::new(), Arc::new(state));
    let status = invoke_tool!(server, nostr_relay_status, StatusRequest {});
    (server, status, dir)
}

fn note(keys: &Keys, kind: Kind, text: &str) -> Event {
    EventBuilder::new(kind, text)
        .finalize(keys)
        .expect("event signs")
}

fn raw_input(event: &Event) -> RawEventInput {
    serde_json::from_str(&serde_json::to_string(event).expect("event JSON"))
        .expect("canonical NIP-01 event")
}

fn read_sync_state(store_path: &std::path::Path) -> sync::SyncState {
    let path = sync::state_path(store_path);
    let bytes = std::fs::read(&path).unwrap_or_else(|err| panic!("read {}: {err}", path.display()));
    serde_json::from_slice(&bytes).expect("sync state parses")
}

/// Publish one event over the websocket with the SDK's own client and
/// return `(relays that accepted, failure messages)`.
async fn publish(url: &str, event: &Event) -> (usize, Vec<String>) {
    let client = Client::default();
    client.add_relay(url).await.expect("relay added");
    client.connect().await;
    let result = tokio::time::timeout(Duration::from_secs(10), client.send_event(event)).await;
    client.shutdown().await;
    match result {
        Ok(Ok(output)) => (
            output.success.len(),
            output.failed.values().map(ToString::to_string).collect(),
        ),
        Ok(Err(error)) => (0, vec![error.to_string()]),
        Err(_) => (0, vec!["timed out".to_string()]),
    }
}

/// Send one raw HTTP request and return the response's status line, header block, and body.
async fn raw_response(port: u16, request: String) -> (String, String, String) {
    let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port))
        .await
        .expect("connects");
    stream.write_all(request.as_bytes()).await.expect("writes");
    let mut buffer = vec![0u8; 4096];
    let read = tokio::time::timeout(Duration::from_secs(5), stream.read(&mut buffer))
        .await
        .expect("answers within 5s")
        .expect("reads");
    let text = String::from_utf8_lossy(&buffer[..read]).to_string();
    let status = text.lines().next().unwrap_or_default().to_string();
    let (headers, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
    assert!(
        !text
            .to_ascii_lowercase()
            .contains("access-control-allow-origin"),
        "no response may carry Access-Control-Allow-Origin: {text}"
    );
    (status, headers.to_string(), body.to_string())
}

/// Send one raw HTTP request and return the response's status line and body.
async fn raw_request(port: u16, request: String) -> (String, String) {
    let (status, _headers, body) = raw_response(port, request).await;
    (status, body)
}

fn upgrade_request(host: &str, origin: Option<&str>) -> String {
    let origin = origin
        .map(|origin| format!("Origin: {origin}\r\n"))
        .unwrap_or_default();
    format!(
        "GET / HTTP/1.1\r\nHost: {host}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
         Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n{origin}\r\n"
    )
}

// ── nostr_relay_status ──────────────────────────────────────────────

#[tokio::test]
async fn status_reports_the_listener_the_policy_and_the_access_limits() {
    let author = Keys::generate();
    let fx = fixture(&[&author]).await;
    let status = invoke_tool!(fx.server, nostr_relay_status, StatusRequest {});

    assert_eq!(status["listener"]["state"], "listening");
    assert_eq!(status["listener"]["address"], fx.url());
    assert_eq!(status["archive"]["stored_events"], 0);
    assert_eq!(status["archive"]["encrypted_at_rest"], false);
    assert_eq!(
        status["policy"]["allowlisted_authors"],
        serde_json::json!([author.public_key().to_hex()])
    );
    let refused: Vec<u64> = status["policy"]["refused_kinds"]
        .as_array()
        .expect("refused kinds")
        .iter()
        .filter_map(|kind| kind.as_u64())
        .collect();
    assert!(
        refused.contains(&1059),
        "gift wraps are refused: {refused:?}"
    );
    assert_eq!(
        status["access_limits"].as_array().expect("limits").len(),
        ACCESS_LIMITS.len()
    );
    assert_eq!(status["policy"]["won_require_funding_proof"], false);
    assert_eq!(status["policy"]["won_escalation_limit_per_author"], 0);
    assert_eq!(status["won_admission_since_start"]["commits_admitted"], 0);
    assert_eq!(status["ontology"]["dc_type"], "bibo:Report");
}

#[tokio::test]
async fn status_reports_the_optional_won_policy_when_enabled() {
    let author = Keys::generate();
    let config = Config {
        authors: BTreeSet::from([author.public_key()]),
        won_require_funding_proof: true,
        won_escalation_limit_per_author: 2,
        ..Config::default()
    };
    let (_server, status, _dir) = status_server(config).await;
    assert_eq!(status["policy"]["won_require_funding_proof"], true);
    assert_eq!(status["policy"]["won_escalation_limit_per_author"], 2);
    assert_eq!(status["won_admission_since_start"]["commits_admitted"], 0);
}

#[tokio::test]
async fn status_reports_a_port_that_is_already_taken_and_the_tools_still_work() {
    let first = fixture(&[]).await;
    let config = Config {
        port: first.port,
        ..Config::default()
    };
    let (server, status, _dir) = status_server(config).await;
    assert_eq!(status["listener"]["state"], "down");
    let reason = status["listener"]["reason"].as_str().expect("reason");
    assert!(reason.contains(&first.port.to_string()), "{reason}");
    let listing = invoke_tool!(server, nostr_relay_query, QueryRequest::default());
    assert_eq!(listing["returned"], 0);
}

#[tokio::test]
async fn status_and_query_redact_nsec_secret_material_and_reject_url_credentials() {
    let secret_nsec = "nsec1s3cr3tnseckeymaterial00000000000000000000000000000000000";
    let secret_ncrypt = "ncryptsec1s3cr3tncryptmaterial0000000000000000000000000000000";
    let cred_relay = "wss://operator:s3cr3tpass@relay.example.com";

    let dir = tempfile::tempdir().expect("temp dir");
    let config = Config::from_values(
        Some("0"),
        Some(&format!("{secret_nsec}, nostr:{secret_ncrypt}")),
        Some(cred_relay),
    );
    assert!(
        config.sync_relays.is_empty(),
        "credentialed relay URL must be rejected: {:?}",
        config.sync_relays
    );
    let state = open_relay(config, &dir.path().join("events"))
        .await
        .expect("relay opens");
    let server = NostrRelayServer::new(WebID::new(), Arc::new(state));

    let raw_status = server
        .nostr_relay_status(Parameters(StatusRequest {}))
        .await
        .expect("status succeeds");
    assert!(
        !raw_status.contains("s3cr3tnseckeymaterial")
            && !raw_status.contains("s3cr3tncryptmaterial")
            && !raw_status.contains("s3cr3tpass")
            && !raw_status.contains("nsec1")
            && !raw_status.contains("ncryptsec1"),
        "nostr_relay_status leaked raw secret material: {raw_status}"
    );
    assert!(
        raw_status.contains("<redacted nsec>"),
        "nostr_relay_status must substitute <redacted nsec>: {raw_status}"
    );

    for author in [
        secret_nsec.to_string(),
        format!("nostr: {secret_nsec}"),
        format!("prefix {secret_nsec}"),
    ] {
        let query_err = server
            .nostr_relay_query(Parameters(QueryRequest {
                authors: Some(vec![author]),
                ..QueryRequest::default()
            }))
            .await
            .expect_err("nsec in query authors must be rejected");
        let err_msg = query_err.to_string();
        assert!(
            !err_msg.contains("s3cr3tnseckeymaterial") && !err_msg.contains("nsec1"),
            "nostr_relay_query error leaked nsec: {err_msg}"
        );
        assert!(
            err_msg.contains("<redacted nsec>"),
            "nostr_relay_query error must substitute <redacted nsec>: {err_msg}"
        );
    }
}

// ── The accept layer, over a real socket ────────────────────────────

#[tokio::test]
async fn the_listener_refuses_web_page_origins_and_foreign_hosts() {
    let fx = fixture(&[]).await;
    let host = format!("127.0.0.1:{}", fx.port);

    let (status, _) = raw_request(fx.port, upgrade_request(&host, None)).await;
    assert_eq!(status, "HTTP/1.1 101 Switching Protocols");

    for origin in ["https://evil.example", "null", &format!("http://{host}")] {
        let (status, body) = raw_request(fx.port, upgrade_request(&host, Some(origin))).await;
        assert_eq!(status, "HTTP/1.1 403 Forbidden", "origin {origin}");
        assert_eq!(body, "origin not allowed");
    }

    let (status, _) = raw_request(
        fx.port,
        upgrade_request(&format!("attacker.example:{}", fx.port), None),
    )
    .await;
    assert_eq!(status, "HTTP/1.1 421 Misdirected Request");
}

#[tokio::test]
async fn the_listener_serves_a_relay_info_document_only_without_an_origin() {
    let fx = fixture(&[]).await;
    let get = |origin: &str| {
        format!(
            "GET / HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAccept: application/nostr+json\r\n{origin}Connection: close\r\n\r\n",
            fx.port
        )
    };
    let (status, headers, body) = raw_response(fx.port, get("")).await;
    assert_eq!(status, "HTTP/1.1 200 OK");
    assert!(
        headers
            .to_ascii_lowercase()
            .contains("cache-control: no-store"),
        "NIP-11 response must carry Cache-Control: no-store: {headers}"
    );
    let document: serde_json::Value = serde_json::from_str(&body).expect("NIP-11 JSON");
    assert_eq!(document["limitation"]["auth_required"], false);
    assert_eq!(document["limitation"]["payment_required"], false);
    assert_eq!(document["limitation"]["restricted_writes"], true);

    let (status, _) = raw_request(fx.port, get("Origin: https://evil.example\r\n")).await;
    assert_eq!(status, "HTTP/1.1 403 Forbidden");
}

// ── The websocket path into the archive ─────────────────────────────

#[tokio::test]
async fn a_published_event_is_stored_only_for_an_allowlisted_author() {
    let author = Keys::generate();
    let stranger = Keys::generate();
    let fx = fixture(&[&author]).await;

    let accepted = note(&author, Kind::TextNote, "from the allowlist");
    assert_eq!(publish(&fx.url(), &accepted).await.0, 1);

    let (ok, failures) = publish(&fx.url(), &note(&stranger, Kind::TextNote, "not listed")).await;
    assert_eq!(ok, 0);
    assert!(
        failures.iter().any(|f| f.contains("allowlist")),
        "the client is told why: {failures:?}"
    );

    let listing = invoke_tool!(fx.server, nostr_relay_query, QueryRequest::default());
    assert_eq!(listing["returned"], 1);
    assert_eq!(listing["events"][0]["id"], accepted.id.to_hex());
    assert_eq!(listing["events"][0]["author"], author.public_key().to_hex());
}

#[tokio::test]
async fn a_gift_wrap_is_refused_on_the_websocket_even_from_an_allowlisted_author() {
    let author = Keys::generate();
    let fx = fixture(&[&author]).await;
    let (ok, failures) = publish(&fx.url(), &note(&author, Kind::GiftWrap, "opaque")).await;
    assert_eq!(ok, 0, "{failures:?}");
    let status = invoke_tool!(fx.server, nostr_relay_status, StatusRequest {});
    assert_eq!(status["archive"]["stored_events"], 0);
}

// ── nostr_relay_query ───────────────────────────────────────────────

#[tokio::test]
async fn query_filters_by_author_and_kind_and_marks_content_as_untrusted() {
    let alice = Keys::generate();
    let bob = Keys::generate();
    let fx = fixture(&[&alice, &bob]).await;
    for event in [
        note(&alice, Kind::TextNote, "alice note"),
        note(&alice, Kind::Comment, "alice comment"),
        note(&bob, Kind::TextNote, "bob note"),
    ] {
        fx.state.relay.add_event(event).await.expect("stored");
    }

    let by_alice = invoke_tool!(
        fx.server,
        nostr_relay_query,
        QueryRequest {
            authors: Some(vec![alice.public_key().to_hex()]),
            ..QueryRequest::default()
        }
    );
    assert_eq!(by_alice["returned"], 2);

    let comments = invoke_tool!(
        fx.server,
        nostr_relay_query,
        QueryRequest {
            kinds: Some(vec![1111]),
            ..QueryRequest::default()
        }
    );
    assert_eq!(comments["returned"], 1);
    assert_eq!(comments["events"][0]["content"], "alice comment");
    assert!(
        comments["content_trust"]
            .as_str()
            .expect("trust note")
            .contains("untrusted")
    );
    assert_eq!(comments["ontology"]["dc_type"], "dcmitype:Dataset");
}

/// expect: the query reads a note's reactions — the events whose `e`
/// tags reference it — through the `references` filter; a note nobody
/// reacted to returns nothing.
#[tokio::test]
async fn query_reads_a_notes_reactions_by_reference() {
    let alice = Keys::generate();
    let bob = Keys::generate();
    let fx = fixture(&[&alice, &bob]).await;
    let target = note(&alice, Kind::TextNote, "a note worth a reaction");
    let other = note(&alice, Kind::TextNote, "a note nobody reacted to");
    fx.state
        .relay
        .add_event(target.clone())
        .await
        .expect("stored");
    fx.state
        .relay
        .add_event(other.clone())
        .await
        .expect("stored");
    let reaction = EventBuilder::new(Kind::Reaction, "+")
        .tags([Tag::event(target.id), Tag::public_key(alice.public_key())])
        .finalize(&bob)
        .expect("reaction signs");
    fx.state.relay.add_event(reaction).await.expect("stored");

    let by_reference = invoke_tool!(
        fx.server,
        nostr_relay_query,
        QueryRequest {
            references: Some(vec![target.id.to_hex()]),
            ..QueryRequest::default()
        }
    );
    assert_eq!(by_reference["returned"], 1);
    assert_eq!(by_reference["events"][0]["kind"], 7);
    assert_eq!(by_reference["events"][0]["content"], "+");

    let nobody = invoke_tool!(
        fx.server,
        nostr_relay_query,
        QueryRequest {
            references: Some(vec![other.id.to_hex()]),
            ..QueryRequest::default()
        }
    );
    assert_eq!(nobody["returned"], 0);
}

#[tokio::test]
async fn query_truncates_long_content_and_caps_the_limit() {
    let author = Keys::generate();
    let fx = fixture(&[&author]).await;
    let long = "é".repeat(MAX_CONTENT_CHARS + 500);
    fx.state
        .relay
        .add_event(note(&author, Kind::TextNote, &long))
        .await
        .expect("stored");

    let listing = invoke_tool!(
        fx.server,
        nostr_relay_query,
        QueryRequest {
            limit: Some(MAX_QUERY_EVENTS as u32),
            ..QueryRequest::default()
        }
    );
    assert_eq!(listing["limit"], MAX_QUERY_EVENTS);
    let event = &listing["events"][0];
    assert_eq!(event["content_truncated"], true);
    assert_eq!(
        event["content"].as_str().expect("content").chars().count(),
        MAX_CONTENT_CHARS
    );
}

#[tokio::test]
async fn query_refuses_bad_input_with_invalid_argument() {
    let fx = fixture(&[]).await;
    for request in [
        QueryRequest {
            authors: Some(vec!["not-a-key".to_string()]),
            ..QueryRequest::default()
        },
        QueryRequest {
            references: Some(vec!["not-an-id".to_string()]),
            ..QueryRequest::default()
        },
        QueryRequest {
            limit: Some(0),
            ..QueryRequest::default()
        },
        QueryRequest {
            since: Some(200),
            until: Some(100),
            ..QueryRequest::default()
        },
        QueryRequest {
            limit: Some(MAX_QUERY_EVENTS as u32 + 1),
            ..QueryRequest::default()
        },
    ] {
        let error = fx
            .server
            .nostr_relay_query(Parameters(request))
            .await
            .expect_err("bad input refused");
        assert_eq!(error.kind, McpErrorKind::InvalidArgument, "{error}");
    }
}

/// expect: a limit over the stated maximum is refused by name, for the
/// query and for the log, and never silently clamped (mcp-tool-review NR-02).
#[tokio::test]
async fn a_limit_over_the_maximum_is_refused_not_clamped() {
    let fx = fixture(&[]).await;
    let query = fx
        .server
        .nostr_relay_query(Parameters(QueryRequest {
            limit: Some(100_000),
            ..QueryRequest::default()
        }))
        .await
        .expect_err("100000 is over the query maximum");
    assert_eq!(query.kind, McpErrorKind::InvalidArgument);
    assert!(
        query.to_string().contains("100000") && query.to_string().contains("100"),
        "{query}"
    );
    let log = fx
        .server
        .nostr_relay_log(Parameters(LogRequest { limit: Some(5_000) }))
        .await
        .expect_err("5000 is over the log maximum");
    assert_eq!(log.kind, McpErrorKind::InvalidArgument);
    assert!(log.to_string().contains("200"), "{log}");

    let at_most = invoke_tool!(fx.server, nostr_relay_log, LogRequest { limit: Some(200) });
    assert_eq!(
        at_most["limit"], 200,
        "the maximum itself is accepted and echoed"
    );
    let default = invoke_tool!(fx.server, nostr_relay_log, LogRequest { limit: None });
    assert_eq!(default["limit"], 50);
}

/// expect: an argument no tool declares is refused at decode, so a
/// misspelled filter never runs as the unfiltered default (NR-01).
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
    refuses_unknown::<StatusRequest>("StatusRequest", serde_json::json!({}));
    refuses_unknown::<QueryRequest>("QueryRequest", serde_json::json!({"kinds": [1]}));
    refuses_unknown::<SyncRequest>("SyncRequest", serde_json::json!({}));
    refuses_unknown::<LogRequest>("LogRequest", serde_json::json!({"limit": 5}));
    // The misspelling that matters: `kind` for `kinds` must not read the whole archive.
    serde_json::from_value::<QueryRequest>(serde_json::json!({"kind": [1]}))
        .expect_err("a singular `kind` is not the `kinds` filter");
}

// ── nostr_relay_sync ────────────────────────────────────────────────

#[tokio::test]
async fn sync_stores_only_what_the_admission_rule_accepts() {
    let author = Keys::generate();
    let stranger = Keys::generate();

    // A stand-in for a public relay: open, in memory, on loopback. It holds
    // an allowlisted note, a stranger's note, and an allowlisted gift wrap.
    let source = LocalRelay::builder().build();
    source.run().await.expect("source relay runs");
    let wanted = note(&author, Kind::TextNote, "keep me");
    for event in [
        wanted.clone(),
        note(&stranger, Kind::TextNote, "not mine"),
        note(&author, Kind::GiftWrap, "private"),
    ] {
        source.add_event(event).await.expect("source stores");
    }
    let source_url = source.url().await;

    let fx = fixture(&[&author]).await;
    let report = sync::run(
        &fx.state.relay,
        &fx.state.store,
        &fx.state.gate,
        &[source_url],
        &fx.state.store_path,
    )
    .await
    .expect("sync runs");

    assert_eq!(report.stored, 1, "{report:?}");
    assert_eq!(report.refused, report.fetched - report.admitted);
    assert!(report.relays.values().all(|state| state == "connected"));

    let listing = invoke_tool!(fx.server, nostr_relay_query, QueryRequest::default());
    assert_eq!(listing["returned"], 1);
    assert_eq!(listing["events"][0]["id"], wanted.id.to_hex());

    // A second sync finds nothing new.
    let source_url = source.url().await;
    let again = sync::run(
        &fx.state.relay,
        &fx.state.store,
        &fx.state.gate,
        &[source_url],
        &fx.state.store_path,
    )
    .await
    .expect("second sync runs");
    assert_eq!(again.stored, 0, "{again:?}");
    source.shutdown();
}

/// A relay that never connects must not hold the sync up. Observed live
/// 2026-11-12: one of three relays answered at once, and the sync still took
/// 40 seconds, because the fetch waited its full limit on the two that had
/// not connected.
///
/// The dead relay here accepts the TCP connection and never answers the
/// websocket handshake, so it is still "connecting" when the fetch starts.
#[tokio::test]
async fn sync_does_not_wait_the_fetch_limit_on_a_relay_that_never_connected() {
    let author = Keys::generate();
    let source = LocalRelay::builder().build();
    source.run().await.expect("source relay runs");
    source
        .add_event(note(&author, Kind::TextNote, "keep me"))
        .await
        .expect("source stores");
    let live = source.url().await;

    let silent = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .expect("silent listener binds");
    let dead = RelayUrl::parse(&format!(
        "ws://127.0.0.1:{}",
        silent.local_addr().expect("silent address").port()
    ))
    .expect("dead relay url");
    // Hold accepted sockets open and say nothing.
    tokio::spawn(async move {
        let mut held = Vec::new();
        while let Ok((socket, _)) = silent.accept().await {
            held.push(socket);
        }
    });

    let fx = fixture(&[&author]).await;
    let timeouts = sync::Timeouts {
        connect: Duration::from_secs(1),
        fetch: Duration::from_secs(8),
    };
    let started = std::time::Instant::now();
    let report = sync::run_with(
        &fx.state.relay,
        &fx.state.store,
        &fx.state.gate,
        &[live.clone(), dead.clone()],
        &fx.state.store_path,
        timeouts,
    )
    .await
    .expect("sync runs with one relay down");
    let elapsed = started.elapsed();

    assert_eq!(report.stored, 1, "{report:?}");
    assert_eq!(
        report.relays.get(&live.to_string()).map(String::as_str),
        Some("connected")
    );
    assert!(
        report
            .relays
            .get(&dead.to_string())
            .is_some_and(|state| state.starts_with("unreachable")),
        "{report:?}"
    );
    // Connect limit 1s plus a prompt fetch from the live relay. Before the
    // fix this took connect + the whole 8s fetch limit.
    assert!(
        elapsed < Duration::from_secs(5),
        "sync waited on the unreachable relay: {elapsed:?}"
    );
    source.shutdown();
}

#[tokio::test]
async fn sync_admits_nothing_a_relay_returns_outside_the_allowlist() {
    // The gate, not the fetch filter, is the control: call it directly with
    // what a misbehaving relay could return.
    let author = Keys::generate();
    let stranger = Keys::generate();
    let fx = fixture(&[&author]).await;
    assert_eq!(
        fx.state
            .gate
            .admit(PATH_SYNC, &note(&stranger, Kind::TextNote, "injected")),
        Err(Refusal::AuthorNotAllowed)
    );
    assert_eq!(
        fx.state
            .gate
            .admit(PATH_SYNC, &note(&author, Kind::GiftWrap, "injected")),
        Err(Refusal::KindNotAccepted(1059))
    );
}

#[tokio::test]
async fn sync_without_authors_or_relays_is_a_failed_precondition() {
    let fx = fixture(&[]).await;
    let error = fx
        .server
        .nostr_relay_sync(Parameters(SyncRequest::default()))
        .await
        .expect_err("no authors");
    assert_eq!(error.kind, McpErrorKind::FailedPrecondition, "{error}");
    assert!(error.to_string().contains("allowlist"), "{error}");

    let author = Keys::generate();
    let fx = fixture(&[&author]).await;
    let error = fx
        .server
        .nostr_relay_sync(Parameters(SyncRequest::default()))
        .await
        .expect_err("no relays");
    assert_eq!(error.kind, McpErrorKind::FailedPrecondition, "{error}");
    assert!(error.to_string().contains("sync relay"), "{error}");
}

#[tokio::test]
async fn sync_refuses_a_relay_the_operator_did_not_configure() {
    let author = Keys::generate();
    let configured = RelayUrl::parse("wss://relay.example.com").expect("relay url");
    let fx = fixture_with(&[&author], vec![configured]).await;
    for requested in ["wss://other.example.com", "ws://127.0.0.1:1", "not a url"] {
        let error = fx
            .server
            .nostr_relay_sync(Parameters(SyncRequest {
                relays: Some(vec![requested.to_string()]),
            }))
            .await
            .expect_err("unconfigured relay refused");
        assert_eq!(
            error.kind,
            McpErrorKind::InvalidArgument,
            "{requested}: {error}"
        );
    }
}

#[tokio::test]
async fn sync_uses_per_author_incremental_since_cursor_on_subsequent_runs() {
    let author = Keys::generate();
    let source = LocalRelay::builder().build();
    source.run().await.expect("source relay runs");

    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_secs();
    let old_note = EventBuilder::new(Kind::TextNote, "one hour ago")
        .custom_created_at(Timestamp::from(now.saturating_sub(3_600)))
        .finalize(&author)
        .expect("signs");
    let recent_note = EventBuilder::new(Kind::TextNote, "ten seconds ago")
        .custom_created_at(Timestamp::from(now.saturating_sub(10)))
        .finalize(&author)
        .expect("signs");
    source.add_event(old_note.clone()).await.expect("stores");
    source.add_event(recent_note.clone()).await.expect("stores");

    let fx = fixture(&[&author]).await;
    let source_url = source.url().await;

    // First sync: author has no local events yet -> full backfill fetches both notes.
    let first = sync::run(
        &fx.state.relay,
        &fx.state.store,
        &fx.state.gate,
        std::slice::from_ref(&source_url),
        &fx.state.store_path,
    )
    .await
    .expect("first sync succeeds");
    assert_eq!(first.backfill_authors, 1);
    assert_eq!(first.incremental_authors, 0);
    assert_eq!(first.fetched, 2);
    assert_eq!(first.stored, 2);

    // Publish a newer note on the source relay.
    let newest_note = EventBuilder::new(Kind::TextNote, "just now")
        .custom_created_at(Timestamp::from(now))
        .finalize(&author)
        .expect("signs");
    source.add_event(newest_note.clone()).await.expect("stores");

    // Second sync: uses incremental `since` cursor (newest - SYNC_OVERLAP_SECS),
    // skipping the 1-hour-old note while pulling the newly published note.
    let second = sync::run(
        &fx.state.relay,
        &fx.state.store,
        &fx.state.gate,
        &[source_url],
        &fx.state.store_path,
    )
    .await
    .expect("second sync succeeds");
    assert_eq!(second.backfill_authors, 0);
    assert_eq!(second.incremental_authors, 1);
    assert_eq!(
        second.fetched, 2,
        "only recent_note + newest_note within overlap window"
    );
    assert_eq!(second.stored, 1, "only newest_note is new");
    assert_eq!(second.not_stored, 1, "recent_note was already archived");
}

/// A first sync truncated at the per-author page limit must persist its
/// oldest-fetched cursor and resume paging backward on later runs, instead of
/// switching to `since=newest-300` and never fetching the older history.
#[tokio::test]
async fn sync_resumes_a_truncated_backfill_from_the_persisted_cursor() {
    let author = Keys::generate();
    let source = LocalRelay::builder().build();
    source.run().await.expect("source relay runs");

    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_secs();
    let stamps = [
        now.saturating_sub(7_200),
        now.saturating_sub(3_600),
        now.saturating_sub(1_800),
        now.saturating_sub(600),
        now.saturating_sub(10),
    ];
    for (index, ts) in stamps.iter().enumerate() {
        let event = EventBuilder::new(Kind::TextNote, format!("note {index}"))
            .custom_created_at(Timestamp::from(*ts))
            .finalize(&author)
            .expect("signs");
        source.add_event(event).await.expect("source stores");
    }

    let fx = fixture(&[&author]).await;
    let source_url = source.url().await;
    let options = sync::SyncOptions {
        timeouts: sync::Timeouts::default(),
        max_events_per_sync: 2,
    };
    let author_hex = author.public_key().to_hex();

    // First sync: no persisted state, so the newest page of 2 is fetched and
    // the author is left mid-backfill with the oldest fetched timestamp.
    let first = sync::run_with_options(
        &fx.state.relay,
        &fx.state.store,
        &fx.state.gate,
        std::slice::from_ref(&source_url),
        &fx.state.store_path,
        options,
    )
    .await
    .expect("first sync succeeds");
    assert_eq!(first.backfill_authors, 1, "{first:?}");
    assert_eq!(first.incremental_authors, 0, "{first:?}");
    assert_eq!(first.fetched, 2, "{first:?}");
    assert_eq!(first.stored, 2, "{first:?}");
    assert!(first.truncated, "{first:?}");

    let state = read_sync_state(&fx.state.store_path);
    let entry = state.authors.get(&author_hex).expect("author state saved");
    assert!(
        !entry.complete,
        "backfill must remain incomplete: {entry:?}"
    );
    assert_eq!(entry.oldest_fetched, Some(stamps[3]), "{entry:?}");

    // Subsequent syncs page backward with `until` until a short page proves
    // the relay has no older history.
    let mut runs = 1;
    loop {
        let report = sync::run_with_options(
            &fx.state.relay,
            &fx.state.store,
            &fx.state.gate,
            std::slice::from_ref(&source_url),
            &fx.state.store_path,
            options,
        )
        .await
        .expect("paged sync succeeds");
        runs += 1;
        assert_eq!(report.backfill_authors, 1, "{report:?}");
        assert_eq!(report.incremental_authors, 0, "{report:?}");
        let state = read_sync_state(&fx.state.store_path);
        let entry = state.authors.get(&author_hex).expect("author state saved");
        if entry.complete {
            break;
        }
        assert!(runs < 8, "backfill did not complete: {report:?}");
    }
    assert!(
        runs <= 5,
        "COUNT may complete the remaining boundary in one follow-up: {runs} runs"
    );

    let state = read_sync_state(&fx.state.store_path);
    let entry = state.authors.get(&author_hex).expect("author state saved");
    assert!(entry.complete, "{entry:?}");
    assert_eq!(entry.oldest_fetched, Some(stamps[0]), "{entry:?}");

    let listing = invoke_tool!(
        fx.server,
        nostr_relay_query,
        QueryRequest {
            limit: Some(100),
            ..QueryRequest::default()
        }
    );
    assert_eq!(listing["returned"], 5, "{listing}");

    // Once complete, a newer event is picked up by the incremental
    // `since=newest-300` cursor, not by another backfill.
    let newest_note = EventBuilder::new(Kind::TextNote, "just now")
        .custom_created_at(Timestamp::from(now))
        .finalize(&author)
        .expect("signs");
    source.add_event(newest_note.clone()).await.expect("stores");

    let incremental = sync::run_with_options(
        &fx.state.relay,
        &fx.state.store,
        &fx.state.gate,
        &[source_url],
        &fx.state.store_path,
        options,
    )
    .await
    .expect("incremental sync succeeds");
    assert_eq!(incremental.backfill_authors, 0, "{incremental:?}");
    assert_eq!(incremental.incremental_authors, 1, "{incremental:?}");
    assert_eq!(
        incremental.fetched, 2,
        "only the two events within the overlap window: {incremental:?}"
    );
    assert_eq!(incremental.stored, 1, "{incremental:?}");
    assert_eq!(incremental.not_stored, 1, "{incremental:?}");
    source.shutdown();
}

/// A full page of events sharing one `created_at` second cannot be escaped
/// when the boundary set exceeds the configured page ceiling. The cursor
/// stops and reports the stall rather than issuing an unbounded request or
/// skipping the unfetched boundary events.
#[tokio::test]
async fn sync_stalls_when_a_same_timestamp_boundary_exceeds_the_page_ceiling() {
    let author = Keys::generate();
    let source = LocalRelay::builder().build();
    source.run().await.expect("source relay runs");

    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_secs();
    let boundary = now.saturating_sub(600);
    let older = now.saturating_sub(7_200);
    for index in 0..5 {
        let event = EventBuilder::new(Kind::TextNote, format!("boundary {index}"))
            .custom_created_at(Timestamp::from(boundary))
            .finalize(&author)
            .expect("signs");
        source.add_event(event).await.expect("source stores");
    }
    let older_event = EventBuilder::new(Kind::TextNote, "older")
        .custom_created_at(Timestamp::from(older))
        .finalize(&author)
        .expect("signs");
    source.add_event(older_event).await.expect("source stores");

    let fx = fixture(&[&author]).await;
    let source_url = source.url().await;
    let options = sync::SyncOptions {
        timeouts: sync::Timeouts::default(),
        max_events_per_sync: 2,
    };
    let author_hex = author.public_key().to_hex();

    let mut runs = 0;
    let report = loop {
        let report = sync::run_with_options(
            &fx.state.relay,
            &fx.state.store,
            &fx.state.gate,
            std::slice::from_ref(&source_url),
            &fx.state.store_path,
            options,
        )
        .await
        .expect("bounded sync returns a report");
        runs += 1;
        let state = read_sync_state(&fx.state.store_path);
        let entry = state.authors.get(&author_hex).expect("author state saved");
        if entry.stalled {
            break report;
        }
        assert!(runs < 4, "bounded boundary neither stalled nor completed");
    };
    assert!(report.truncated, "{report:?}");
    assert_eq!(report.stalled_authors, 1, "{report:?}");

    let state = read_sync_state(&fx.state.store_path);
    let entry = state.authors.get(&author_hex).expect("author state saved");
    assert!(!entry.complete, "{entry:?}");
    assert!(entry.stalled, "{entry:?}");

    // Only the first bounded page was admitted; the older event behind the
    // unreachable boundary was not skipped to.
    let listing = invoke_tool!(
        fx.server,
        nostr_relay_query,
        QueryRequest {
            limit: Some(100),
            ..QueryRequest::default()
        }
    );
    assert_eq!(listing["returned"], 2, "{listing}");
    source.shutdown();
}

/// Relays have different histories. One merged cursor would skip the middle
/// of the relay whose page did not supply the global oldest timestamp.
#[tokio::test]
async fn sync_keeps_independent_cursors_for_relays_with_different_histories() {
    let author = Keys::generate();
    let source_a = LocalRelay::builder().build();
    let source_b = LocalRelay::builder().build();
    source_a.run().await.expect("source A runs");
    source_b.run().await.expect("source B runs");

    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_secs();
    for (offset, text) in [(100, "a-100"), (9, "a-9"), (8, "a-8")] {
        let event = EventBuilder::new(Kind::TextNote, text)
            .custom_created_at(Timestamp::from(now.saturating_sub(offset)))
            .finalize(&author)
            .expect("signs");
        source_a.add_event(event).await.expect("source A stores");
    }
    for (offset, text) in [(100, "b-100"), (99, "b-99"), (95, "b-95"), (85, "b-85")] {
        let event = EventBuilder::new(Kind::TextNote, text)
            .custom_created_at(Timestamp::from(now.saturating_sub(offset)))
            .finalize(&author)
            .expect("signs");
        source_b.add_event(event).await.expect("source B stores");
    }

    let fx = fixture(&[&author]).await;
    let relays = vec![source_a.url().await, source_b.url().await];
    let options = sync::SyncOptions {
        timeouts: sync::Timeouts::default(),
        max_events_per_sync: 2,
    };
    let author_hex = author.public_key().to_hex();

    let mut runs = 0;
    loop {
        let report = sync::run_with_options(
            &fx.state.relay,
            &fx.state.store,
            &fx.state.gate,
            &relays,
            &fx.state.store_path,
            options,
        )
        .await
        .expect("paged sync succeeds");
        runs += 1;
        let state = read_sync_state(&fx.state.store_path);
        let entry = state.authors.get(&author_hex).expect("author state saved");
        if entry.complete {
            break;
        }
        assert!(runs < 10, "per-relay backfill did not complete: {report:?}");
    }

    let state = read_sync_state(&fx.state.store_path);
    let entry = state.authors.get(&author_hex).expect("author state saved");
    assert!(entry.complete, "{entry:?}");
    assert_eq!(entry.relays.len(), 2, "{entry:?}");
    assert!(
        entry.relays.values().all(|cursor| cursor.complete),
        "{entry:?}"
    );

    let listing = invoke_tool!(
        fx.server,
        nostr_relay_query,
        QueryRequest {
            limit: Some(100),
            ..QueryRequest::default()
        }
    );
    assert_eq!(listing["returned"], 7, "{listing}");
    source_a.shutdown();
    source_b.shutdown();
}

#[tokio::test]
async fn incremental_sync_pages_through_more_than_one_page_of_new_notes() {
    let author = Keys::generate();
    let source = LocalRelay::builder().build();
    source.run().await.expect("source relay runs");

    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_secs();
    let old = EventBuilder::new(Kind::TextNote, "old")
        .custom_created_at(Timestamp::from(now.saturating_sub(10_000)))
        .finalize(&author)
        .expect("signs");
    source.add_event(old).await.expect("source stores");

    let fx = fixture(&[&author]).await;
    let source_url = source.url().await;
    let options = sync::SyncOptions {
        timeouts: sync::Timeouts::default(),
        max_events_per_sync: 2,
    };
    sync::run_with_options(
        &fx.state.relay,
        &fx.state.store,
        &fx.state.gate,
        std::slice::from_ref(&source_url),
        &fx.state.store_path,
        options,
    )
    .await
    .expect("initial backfill completes");

    for (offset, text) in [
        (500, "new-500"),
        (400, "new-400"),
        (300, "new-300"),
        (200, "new-200"),
        (100, "new-100"),
    ] {
        let event = EventBuilder::new(Kind::TextNote, text)
            .custom_created_at(Timestamp::from(now.saturating_sub(offset)))
            .finalize(&author)
            .expect("signs");
        source.add_event(event).await.expect("source stores");
    }

    let report = sync::run_with_options(
        &fx.state.relay,
        &fx.state.store,
        &fx.state.gate,
        std::slice::from_ref(&source_url),
        &fx.state.store_path,
        options,
    )
    .await
    .expect("paged incremental sync succeeds");
    assert_eq!(report.incremental_authors, 1, "{report:?}");
    assert_eq!(report.stored, 5, "{report:?}");
    assert!(!report.truncated, "{report:?}");

    let listing = invoke_tool!(
        fx.server,
        nostr_relay_query,
        QueryRequest {
            limit: Some(100),
            ..QueryRequest::default()
        }
    );
    assert_eq!(listing["returned"], 6, "{listing}");
    source.shutdown();
}

#[tokio::test]
async fn incremental_since_is_per_relay_so_a_returning_relay_catches_its_own_notes() {
    let author = Keys::generate();
    let source_a = LocalRelay::builder().build();
    let source_b = LocalRelay::builder().build();
    source_a.run().await.expect("source A runs");
    source_b.run().await.expect("source B runs");

    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_secs();
    for source in [&source_a, &source_b] {
        let event = EventBuilder::new(Kind::TextNote, "initial")
            .custom_created_at(Timestamp::from(now.saturating_sub(10_000)))
            .finalize(&author)
            .expect("signs");
        source.add_event(event).await.expect("source stores");
    }

    let fx = fixture(&[&author]).await;
    let url_a = source_a.url().await;
    let url_b = source_b.url().await;
    let options = sync::SyncOptions {
        timeouts: sync::Timeouts::default(),
        max_events_per_sync: 10,
    };
    sync::run_with_options(
        &fx.state.relay,
        &fx.state.store,
        &fx.state.gate,
        &[url_a.clone(), url_b.clone()],
        &fx.state.store_path,
        options,
    )
    .await
    .expect("initial backfill of both relays");

    // A advances while B is not queried. B also has a note older than A's
    // newest but newer than B's own last successful sync.
    let a_new = EventBuilder::new(Kind::TextNote, "a-new")
        .custom_created_at(Timestamp::from(now.saturating_sub(100)))
        .finalize(&author)
        .expect("signs");
    source_a.add_event(a_new).await.expect("source A stores");
    let b_missed = EventBuilder::new(Kind::TextNote, "b-missed")
        .custom_created_at(Timestamp::from(now.saturating_sub(5_000)))
        .finalize(&author)
        .expect("signs");
    source_b.add_event(b_missed).await.expect("source B stores");

    sync::run_with_options(
        &fx.state.relay,
        &fx.state.store,
        &fx.state.gate,
        std::slice::from_ref(&url_a),
        &fx.state.store_path,
        options,
    )
    .await
    .expect("A-only sync succeeds");

    let report = sync::run_with_options(
        &fx.state.relay,
        &fx.state.store,
        &fx.state.gate,
        &[url_a, url_b],
        &fx.state.store_path,
        options,
    )
    .await
    .expect("B's return sync succeeds");
    assert_eq!(report.stored, 1, "{report:?}");

    let listing = invoke_tool!(
        fx.server,
        nostr_relay_query,
        QueryRequest {
            limit: Some(100),
            ..QueryRequest::default()
        }
    );
    let contents: Vec<&str> = listing["events"]
        .as_array()
        .expect("events")
        .iter()
        .filter_map(|event| event["content"].as_str())
        .collect();
    assert!(
        contents.contains(&"b-missed"),
        "B's own last-success cursor must recover its missed note: {listing}"
    );
    source_a.shutdown();
    source_b.shutdown();
}

/// A relay may cap results below the requested limit. COUNT distinguishes
/// that cap from end-of-history; the cursor must stop rather than silently
/// marking an incomplete boundary complete.
#[tokio::test]
async fn sync_stalls_instead_of_skipping_a_relay_capped_boundary() {
    let author = Keys::generate();
    let source = LocalRelay::builder().max_filter_limit(2).build();
    source.run().await.expect("source relay runs");

    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_secs();
    let boundary = now.saturating_sub(600);
    for index in 0..5 {
        let event = EventBuilder::new(Kind::TextNote, format!("capped {index}"))
            .custom_created_at(Timestamp::from(boundary))
            .finalize(&author)
            .expect("signs");
        source.add_event(event).await.expect("source stores");
    }

    let fx = fixture(&[&author]).await;
    let source_url = source.url().await;
    let options = sync::SyncOptions {
        timeouts: sync::Timeouts::default(),
        max_events_per_sync: 2,
    };
    let author_hex = author.public_key().to_hex();

    let mut runs = 0;
    let stalled = loop {
        let report = sync::run_with_options(
            &fx.state.relay,
            &fx.state.store,
            &fx.state.gate,
            std::slice::from_ref(&source_url),
            &fx.state.store_path,
            options,
        )
        .await
        .expect("capped sync returns a report");
        runs += 1;
        let state = read_sync_state(&fx.state.store_path);
        let entry = state.authors.get(&author_hex).expect("author state saved");
        if entry.stalled {
            assert_eq!(report.stalled_authors, 1, "{report:?}");
            break true;
        }
        assert!(runs < 5, "capped boundary neither stalled nor completed");
        if entry.complete {
            break false;
        }
    };
    assert!(stalled, "a capped boundary must not be marked complete");

    let state = read_sync_state(&fx.state.store_path);
    let entry = state.authors.get(&author_hex).expect("author state saved");
    assert!(!entry.complete, "{entry:?}");
    assert!(entry.stalled, "{entry:?}");

    let listing = invoke_tool!(
        fx.server,
        nostr_relay_query,
        QueryRequest {
            limit: Some(100),
            ..QueryRequest::default()
        }
    );
    assert_eq!(
        listing["returned"], 2,
        "only the retrievable page was stored"
    );
    source.shutdown();
}

/// A relay cap below the requested limit is not fatal when the returned page
/// still reaches an older timestamp: the cursor can advance and finish.
#[tokio::test]
async fn sync_pages_past_a_relay_cap_when_the_boundary_is_reachable() {
    let author = Keys::generate();
    let source = LocalRelay::builder().max_filter_limit(2).build();
    source.run().await.expect("source relay runs");

    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_secs();
    for (offset, text) in [
        (400, "cap-400"),
        (300, "cap-300"),
        (200, "cap-200"),
        (100, "cap-100"),
    ] {
        let event = EventBuilder::new(Kind::TextNote, text)
            .custom_created_at(Timestamp::from(now.saturating_sub(offset)))
            .finalize(&author)
            .expect("signs");
        source.add_event(event).await.expect("source stores");
    }

    let fx = fixture(&[&author]).await;
    let source_url = source.url().await;
    let options = sync::SyncOptions {
        timeouts: sync::Timeouts::default(),
        max_events_per_sync: 5,
    };
    let author_hex = author.public_key().to_hex();

    let mut runs = 0;
    loop {
        let report = sync::run_with_options(
            &fx.state.relay,
            &fx.state.store,
            &fx.state.gate,
            std::slice::from_ref(&source_url),
            &fx.state.store_path,
            options,
        )
        .await
        .expect("capped sync succeeds");
        runs += 1;
        let state = read_sync_state(&fx.state.store_path);
        let entry = state.authors.get(&author_hex).expect("author state saved");
        assert!(
            !entry.stalled,
            "reachable capped history stalled: {entry:?}"
        );
        if entry.complete {
            assert!(!report.truncated, "{report:?}");
            break;
        }
        assert!(runs < 6, "reachable capped history did not complete");
    }

    let listing = invoke_tool!(
        fx.server,
        nostr_relay_query,
        QueryRequest {
            limit: Some(100),
            ..QueryRequest::default()
        }
    );
    assert_eq!(listing["returned"], 4, "{listing}");
    source.shutdown();
}

// ── nostr_relay_log ─────────────────────────────────────────────────

#[tokio::test]
async fn the_log_records_admissions_and_refusals_newest_first() {
    let author = Keys::generate();
    let stranger = Keys::generate();
    let fx = fixture(&[&author]).await;

    let refused = note(&stranger, Kind::TextNote, "no");
    let admitted = note(&author, Kind::TextNote, "yes");
    publish(&fx.url(), &refused).await;
    publish(&fx.url(), &admitted).await;

    let log = invoke_tool!(fx.server, nostr_relay_log, LogRequest::default());
    assert_eq!(log["returned"], 2);
    assert_eq!(log["decisions"][0]["event_id"], admitted.id.to_hex());
    assert_eq!(log["decisions"][0]["outcome"], "admitted");
    assert_eq!(log["decisions"][0]["path"], PATH_WEBSOCKET);
    assert_eq!(log["decisions"][1]["event_id"], refused.id.to_hex());
    assert_eq!(
        log["decisions"][1]["outcome"],
        Refusal::AuthorNotAllowed.message()
    );
    assert_eq!(log["since_start"]["admitted"], 1);
    assert_eq!(log["since_start"]["refused"], 1);

    let error = fx
        .server
        .nostr_relay_log(Parameters(LogRequest { limit: Some(0) }))
        .await
        .expect_err("zero limit refused");
    assert_eq!(error.kind, McpErrorKind::InvalidArgument);
}

/// expect: the behaviour `ACCESS_LIMITS` states is the behaviour the store
/// has (mcp-tool-review NR-04, pinned for the operator's decision): an
/// allowlisted author's NIP-09 deletion request, whether published over the
/// websocket or copied in by a sync, removes the archived event it names;
/// a stranger's deletion request naming the same event changes nothing.
#[tokio::test]
async fn an_allowlisted_authors_deletion_request_removes_the_archived_event() {
    let author = Keys::generate();
    let stranger = Keys::generate();
    let fx = fixture(&[&author]).await;
    let target = note(&author, Kind::TextNote, "to be withdrawn");
    fx.state
        .relay
        .add_event(target.clone())
        .await
        .expect("stored");
    assert_eq!(
        invoke_tool!(fx.server, nostr_relay_query, QueryRequest::default())["returned"],
        1
    );

    // A stranger's deletion naming it: refused by the gate, archive untouched.
    let forged = EventDeletionRequest::new()
        .id(target.id)
        .into_event_builder()
        .finalize(&stranger)
        .expect("signs");
    publish(&fx.url(), &forged).await;
    assert_eq!(
        invoke_tool!(fx.server, nostr_relay_query, QueryRequest::default())["returned"],
        1,
        "a stranger cannot delete an allowlisted author's event"
    );

    // The author's own deletion over the websocket: the event is gone.
    let withdrawal = EventDeletionRequest::new()
        .id(target.id)
        .into_event_builder()
        .finalize(&author)
        .expect("signs");
    let (accepted, _) = publish(&fx.url(), &withdrawal).await;
    assert_eq!(accepted, 1, "kind 5 is not a refused kind");
    let after = invoke_tool!(
        fx.server,
        nostr_relay_query,
        QueryRequest {
            kinds: Some(vec![1]),
            ..QueryRequest::default()
        }
    );
    assert_eq!(
        after["returned"], 0,
        "the store processed the deletion request"
    );
    assert!(
        ACCESS_LIMITS
            .iter()
            .any(|limit| limit.contains("deletion requests (NIP-09, kind 5)")),
        "status tells the reader this happens"
    );
}

// ── The archive survives a restart ──────────────────────────────────

#[tokio::test]
async fn stored_events_are_still_there_when_the_store_is_reopened() {
    let author = Keys::generate();
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("events");
    let config = Config {
        authors: BTreeSet::from([author.public_key()]),
        ..Config::default()
    };
    let event = note(&author, Kind::TextNote, "durable");
    {
        let state = open_relay(config.clone(), &path).await.expect("opens");
        state.relay.add_event(event.clone()).await.expect("stored");
    }
    let state = open_relay(config, &path).await.expect("reopens");
    let server = NostrRelayServer::new(WebID::new(), Arc::new(state));
    let listing = invoke_tool!(server, nostr_relay_query, QueryRequest::default());
    assert_eq!(listing["returned"], 1);
    assert_eq!(listing["events"][0]["id"], event.id.to_hex());

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&path)
            .expect("store dir")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o700, "the archive directory is private");
    }
}

/// `parse_envelope` is the seam the macro uses; keep the import honest.
#[test]
fn the_envelope_helper_unwraps_content() {
    let body = parse_envelope(r#"{"content":{"returned":0}}"#);
    assert_eq!(body["returned"], 0);
}

// ── The separate Following cache ────────────────────────────────────

#[tokio::test]
async fn cache_ingest_verifies_events_and_query_never_touches_the_archive() {
    // The cache is user-directed, not allowlist-gated: this author is not in
    // the relay's archive allowlist, yet a valid signed event is cacheable.
    let author = Keys::generate();
    let fx = fixture(&[]).await;
    let event = note(&author, Kind::TextNote, "cached hello");

    let report = invoke_tool!(
        fx.server,
        nostr_relay_cache_ingest,
        CacheIngestRequest {
            events: vec![raw_input(&event)],
        }
    );

    assert_eq!(report["stored"], 1);
    assert_eq!(report["invalid"], 0);
    assert_eq!(report["cache"]["stored_events"], 1);
    assert_eq!(report["cache"]["retention_days"], 30);

    let cached = invoke_tool!(
        fx.server,
        nostr_relay_cache_query,
        CacheQueryRequest {
            authors: Some(vec![author.public_key().to_hex()]),
            kinds: Some(vec![1]),
            ..CacheQueryRequest::default()
        }
    );
    assert_eq!(cached["returned"], 1);
    assert_eq!(cached["events"][0]["id"], event.id.to_hex());
    assert_eq!(cached["events"][0]["content"], "cached hello");
    assert_eq!(
        fx.state
            .store
            .count(Filter::new())
            .await
            .expect("archive count"),
        0,
        "a cache ingest must never write the durable archive"
    );

    let status = invoke_tool!(fx.server, nostr_relay_status, StatusRequest {});
    assert_eq!(status["cache"]["state"], "available");
    assert_eq!(status["cache"]["durable"], false);
}

#[tokio::test]
async fn cache_ingest_refuses_a_forged_event() {
    let author = Keys::generate();
    let fx = fixture(&[]).await;
    let event = note(&author, Kind::TextNote, "signed");
    let mut forged = raw_input(&event);
    forged.content = "forged after signing".to_string();

    let report = invoke_tool!(
        fx.server,
        nostr_relay_cache_ingest,
        CacheIngestRequest {
            events: vec![forged],
        }
    );

    assert_eq!(report["stored"], 0);
    assert_eq!(report["invalid"], 1);
    assert_eq!(
        fx.state
            .cache
            .as_ref()
            .expect("cache")
            .count(Filter::new())
            .await
            .expect("cache count"),
        0
    );
}

#[tokio::test]
async fn cache_retention_hides_and_prunes_expired_events_only_from_the_cache() {
    let author = Keys::generate();
    let fx = fixture(&[&author]).await;
    let now = Timestamp::now().as_secs();
    let old = EventBuilder::new(Kind::TextNote, "old")
        .custom_created_at(Timestamp::from_secs(now - 40 * 86_400))
        .finalize(&author)
        .expect("old event signs");
    let fresh = note(&author, Kind::TextNote, "fresh");
    // Both events are also in the durable archive.
    fx.state
        .relay
        .add_event(old.clone())
        .await
        .expect("archived");
    fx.state
        .relay
        .add_event(fresh.clone())
        .await
        .expect("archived");
    let report = invoke_tool!(
        fx.server,
        nostr_relay_cache_ingest,
        CacheIngestRequest {
            events: vec![raw_input(&old), raw_input(&fresh)],
        }
    );
    assert_eq!(report["stored"], 2);

    // The read bound applies before any sweep runs.
    let cached = invoke_tool!(
        fx.server,
        nostr_relay_cache_query,
        CacheQueryRequest::default()
    );
    assert_eq!(cached["returned"], 1);
    assert_eq!(cached["events"][0]["content"], "fresh");

    let pruned = prune_cache(fx.state.cache.as_ref().expect("cache"), 30)
        .await
        .expect("prune");
    assert!(!pruned.disabled);
    assert_eq!(pruned.remaining, 1);
    assert_eq!(
        fx.state
            .store
            .count(Filter::new())
            .await
            .expect("archive count"),
        2,
        "retention must not delete the durable archive"
    );
}

#[tokio::test]
async fn zero_cache_days_disables_age_eviction() {
    let author = Keys::generate();
    let dir = tempfile::tempdir().expect("temp dir");
    let config = Config {
        cache_days: 0,
        ..Config::default()
    };
    let state = open_relay(config, &dir.path().join("events"))
        .await
        .expect("relay opens");
    let server = NostrRelayServer::new(WebID::new(), Arc::new(state));
    let now = Timestamp::now().as_secs();
    let old = EventBuilder::new(Kind::TextNote, "old")
        .custom_created_at(Timestamp::from_secs(now - 400 * 86_400))
        .finalize(&author)
        .expect("old event signs");

    let report = invoke_tool!(
        server,
        nostr_relay_cache_ingest,
        CacheIngestRequest {
            events: vec![raw_input(&old)],
        }
    );
    assert_eq!(report["stored"], 1);
    let cached = invoke_tool!(
        server,
        nostr_relay_cache_query,
        CacheQueryRequest::default()
    );
    assert_eq!(cached["returned"], 1, "zero keeps the old event");

    let state = server.state.clone();
    let pruned = prune_cache(state.cache.as_ref().expect("cache"), 0)
        .await
        .expect("prune");
    assert!(pruned.disabled);
    assert_eq!(pruned.remaining, 1);
}

#[tokio::test]
async fn nip09_deletion_removes_target_and_blocks_republication() {
    let author = Keys::generate();
    let fx = fixture(&[&author]).await;

    let target = note(&author, Kind::TextNote, "delete me");
    assert_eq!(publish(&fx.url(), &target).await.0, 1);

    let before = invoke_tool!(
        fx.server,
        nostr_relay_query,
        QueryRequest {
            kinds: Some(vec![Kind::TextNote.as_u16()]),
            ..QueryRequest::default()
        }
    );
    assert_eq!(before["returned"], 1);

    let first_deletion = EventBuilder::new(Kind::EventDeletion, "first deletion")
        .tag(Tag::event(target.id))
        .finalize(&author)
        .expect("first deletion signs");
    let second_deletion = EventBuilder::new(Kind::EventDeletion, "duplicate deletion")
        .tag(Tag::event(target.id))
        .finalize(&author)
        .expect("second deletion signs");
    assert_eq!(publish(&fx.url(), &first_deletion).await.0, 1);
    assert_eq!(publish(&fx.url(), &second_deletion).await.0, 1);

    let after_delete = invoke_tool!(
        fx.server,
        nostr_relay_query,
        QueryRequest {
            kinds: Some(vec![Kind::TextNote.as_u16()]),
            ..QueryRequest::default()
        }
    );
    assert_eq!(
        after_delete["returned"], 0,
        "NIP-09 deletion must remove the target note from the archive"
    );

    // Re-publishing the deleted target must not resurrect it.
    let _ = publish(&fx.url(), &target).await;
    let after_republish = invoke_tool!(
        fx.server,
        nostr_relay_query,
        QueryRequest {
            kinds: Some(vec![Kind::TextNote.as_u16()]),
            ..QueryRequest::default()
        }
    );
    assert_eq!(
        after_republish["returned"], 0,
        "a deleted event must stay blocked from republication"
    );
}

#[tokio::test]
async fn cache_query_reports_freshness_metadata_and_optional_raw_long_form_events() {
    let author = Keys::generate();
    let fx = fixture(&[]).await;
    let long_body = "x".repeat(MAX_CONTENT_CHARS + 500);
    let article = EventBuilder::new(Kind::LongFormTextNote, &long_body)
        .tag(Tag::identifier("essay-1"))
        .finalize(&author)
        .expect("long-form article signs");

    let empty = invoke_tool!(
        fx.server,
        nostr_relay_cache_query,
        CacheQueryRequest::default()
    );
    assert_eq!(empty["cache"]["stored_events"], 0);
    assert!(empty["cache"]["last_ingested_at"].is_null());

    let ingest = invoke_tool!(
        fx.server,
        nostr_relay_cache_ingest,
        CacheIngestRequest {
            events: vec![raw_input(&article)],
        }
    );
    assert_eq!(ingest["stored"], 1);
    assert!(ingest["cache"]["last_ingested_at"].as_u64().is_some());

    let cached_raw = invoke_tool!(
        fx.server,
        nostr_relay_cache_query,
        CacheQueryRequest {
            kinds: Some(vec![Kind::LongFormTextNote.as_u16()]),
            include_raw_events: Some(true),
            limit: Some(5),
            ..CacheQueryRequest::default()
        }
    );
    assert_eq!(cached_raw["cache"]["stored_events"], 1);
    assert!(cached_raw["cache"]["last_ingested_at"].as_u64().is_some());
    assert_eq!(cached_raw["events"][0]["content_truncated"], true);
    assert_eq!(
        cached_raw["raw_events"][0]["content"].as_str(),
        Some(long_body.as_str())
    );

    let err = fx
        .server
        .nostr_relay_cache_query(Parameters(CacheQueryRequest {
            include_raw_events: Some(true),
            limit: Some(25),
            ..CacheQueryRequest::default()
        }))
        .await
        .expect_err("limit over MAX_RAW_CACHE_QUERY_EVENTS must be refused");
    assert_eq!(err.kind, hkask_types::McpErrorKind::InvalidArgument);
}
