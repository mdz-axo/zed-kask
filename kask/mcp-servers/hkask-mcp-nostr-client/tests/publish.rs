//! The publish path's send half, against relays started inside the test.
//!
//! Compiled only with the `test-fixture` feature, the one build that will
//! connect to a relay on loopback. Nothing here leaves the machine, every
//! key is generated inside the test, and the editor is not there: the sign
//! step is the editor's (pinned in `kask_bridge`), so the session's send
//! and read-back are driven with a key the test itself generates.

use std::sync::Arc;

use hkask_ipc_wire::inference_ipc::{
    InferenceMethod, InferenceOutcome, InferenceRequest, InferenceResponse,
};
use hkask_ipc_wire::nostr_wire::NostrGitNip34Wire;
use hkask_mcp_nostr_client::config::Config;
use hkask_mcp_nostr_client::read::Session;
use hkask_mcp_nostr_client::relays::BUILD_ADDRESS_POLICY;
use hkask_mcp_nostr_client::server::{
    NostrClientServer, PublishGitPatchRequest, PublishGitPullRequestRequest,
    PublishGitPullRequestUpdateRequest, PublishGitStatusRequest,
};
use hkask_mcp_nostr_client::test_support::TestRelay;
use hkask_mcp_test_support::{Parameters, parse_envelope};
use hkask_types::WebID;
use nostr_sdk::prelude::*;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt};

fn note(keys: &Keys, at: u64, text: &str) -> Event {
    EventBuilder::new(Kind::from_u16(1), text)
        .custom_created_at(Timestamp::from_secs(at))
        .finalize(keys)
        .expect("a throwaway key signs")
}

fn config(seed: &TestRelay) -> Arc<Config> {
    let url = seed.url().to_string();
    Arc::new(Config::from_values(None, Some(&url)))
}

/// expect: the session publishes a signed event to the relay it is
/// connected to, reports the relay's own answer, and the read-back finds
/// the event by id with the relay that holds it. The event is signed by a
/// key generated inside the test.
#[tokio::test]
async fn a_session_publishes_reports_each_relay_and_reads_the_event_back() {
    let keys = Keys::generate();
    let published = note(&keys, 100, "published by the test");
    let seed = TestRelay::start().await.expect("the relay starts");

    let session = Session::open(&config(&seed), BUILD_ADDRESS_POLICY).await;
    assert!(session.has_targets());
    let reports = session.send(&published).await;
    assert_eq!(reports.len(), 1, "{reports:?}");
    assert_eq!(reports[0]["state"], "accepted", "{reports:?}");
    assert_eq!(reports[0]["role"], "seed", "{reports:?}");

    let reading = session.read(&[Filter::new().id(published.id)], 1).await;
    assert_eq!(reading.events.len(), 1, "the read-back finds it by id");
    assert_eq!(reading.events[0].0.id, published.id);
    assert_eq!(reading.events[0].1, [seed.url().to_string()]);

    // Live-output schema pin: `Session::send` reports + publish envelope
    // deserialize cleanly into the shared `NostrPublishResponseWire` DTO.
    let wire_relays: Vec<hkask_ipc_wire::nostr_wire::NostrPublishRelayOutcomeWire> =
        serde_json::from_value(serde_json::Value::Array(reports.clone()))
            .expect("live Session::send reports match NostrPublishRelayOutcomeWire");
    assert_eq!(wire_relays.len(), 1);
    assert_eq!(wire_relays[0].state.as_deref(), Some("accepted"));
    assert_eq!(wire_relays[0].role.as_deref(), Some("seed"));

    let envelope = serde_json::json!({
        "published": hkask_ipc_wire::nostr_wire::WireEvent::bounded(
            published.id.to_hex(),
            published.pubkey.to_hex(),
            published.created_at.as_secs(),
            published.kind.as_u16(),
            &published.content,
            std::iter::empty::<&[String]>(),
        ),
        "relays": reports,
        "read_back": { "found": true, "served_by": reading.events[0].1 },
    });
    let wire: hkask_ipc_wire::nostr_wire::NostrPublishResponseWire =
        serde_json::from_value(envelope)
            .expect("live publish response matches NostrPublishResponseWire");
    assert_eq!(
        wire.published.as_ref().and_then(|p| p.id.as_deref()),
        Some(published.id.to_hex().as_str())
    );
    assert!(wire.read_back.as_ref().is_some_and(|rb| rb.found));
}

/// expect: a relay that refuses the event is reported in the relay's own
/// words, bounded, and the read-back finds nothing.
#[tokio::test]
async fn a_refusing_relay_is_reported_in_its_own_words() {
    let keys = Keys::generate();
    let published = note(&keys, 100, "refused by the relay");
    let seed = TestRelay::start_rejecting("blocked: this relay takes nothing")
        .await
        .expect("the relay starts");

    let session = Session::open(&config(&seed), BUILD_ADDRESS_POLICY).await;
    let reports = session.send(&published).await;
    assert_eq!(reports.len(), 1, "{reports:?}");
    assert_eq!(reports[0]["state"], "refused", "{reports:?}");
    assert!(
        reports[0]["reason"]
            .as_str()
            .expect("the relay's own words")
            .contains("blocked"),
        "{reports:?}"
    );

    let reading = session.read(&[Filter::new().id(published.id)], 1).await;
    assert_eq!(reading.events.len(), 0, "nothing was stored");

    let wire_relays: Vec<hkask_ipc_wire::nostr_wire::NostrPublishRelayOutcomeWire> =
        serde_json::from_value(serde_json::Value::Array(reports))
            .expect("refused Session::send report matches NostrPublishRelayOutcomeWire");
    assert_eq!(wire_relays[0].state.as_deref(), Some("refused"));
    assert!(
        wire_relays[0]
            .reason
            .as_deref()
            .is_some_and(|r| r.contains("blocked"))
    );
}

/// Start a minimal loopback Blossom (`BUD-02` + `BUD-11`) HTTP server that
/// checks `PUT /upload`, decodes and verifies `Authorization: Nostr <base64url>`
/// (`kind: 24242`), verifies `X-SHA-256` against the body SHA-256, and returns
/// `201 Created` with a `BlobDescriptor` (or a tampered hash when `tamper_hash`
/// is true).
async fn start_mock_blossom_server(expected_pubkey_hex: String, tamper_hash: bool) -> String {
    use base64::Engine as _;
    use sha2::{Digest, Sha256};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("binds loopback Blossom server");
    let addr = listener.local_addr().expect("addr");
    let base_url = format!("http://{addr}");
    let expected_domain = addr.to_string();
    let returned_base = base_url.clone();

    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let mut buf = Vec::new();
            let mut header_end = None;
            let mut chunk = [0u8; 4096];
            while header_end.is_none() {
                let n = stream.read(&mut chunk).await.expect("reads request");
                if n == 0 {
                    break;
                }
                buf.extend_from_slice(&chunk[..n]);
                header_end = buf.windows(4).position(|w| w == b"\r\n\r\n").map(|p| p + 4);
            }
            let Some(body_offset) = header_end else {
                continue;
            };
            let header_text = String::from_utf8_lossy(&buf[..body_offset]).into_owned();
            if header_text.starts_with("HEAD ") || header_text.starts_with("OPTIONS ") {
                let reply = "HTTP/1.1 405 Method Not Allowed\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                let _ = stream.write_all(reply.as_bytes()).await;
                let _ = stream.shutdown().await;
                continue;
            }
            assert!(
                header_text.starts_with("PUT /upload "),
                "expected PUT /upload, got: {header_text}"
            );

            let mut content_len = 0usize;
            let mut auth_token = None;
            let mut x_sha256 = None;
            for line in header_text.lines().skip(1) {
                if let Some((name, val)) = line.split_once(':') {
                    let val = val.trim();
                    if name.eq_ignore_ascii_case("content-length") {
                        content_len = val.parse().expect("content-length");
                    } else if name.eq_ignore_ascii_case("authorization") {
                        auth_token = val.strip_prefix("Nostr ").map(str::to_string);
                    } else if name.eq_ignore_ascii_case("x-sha-256") {
                        x_sha256 = Some(val.to_string());
                    }
                }
            }
            while buf.len() < body_offset + content_len {
                let n = stream.read(&mut chunk).await.expect("reads body");
                if n == 0 {
                    break;
                }
                buf.extend_from_slice(&chunk[..n]);
            }
            let body = &buf[body_offset..body_offset + content_len];
            let actual_sha = hex::encode(Sha256::digest(body));
            assert_eq!(x_sha256.as_deref(), Some(actual_sha.as_str()));

            let token_b64 = auth_token.expect("Authorization: Nostr header required");
            let token_json = String::from_utf8(
                base64::engine::general_purpose::STANDARD
                    .decode(token_b64)
                    .expect("standard padded base64 auth"),
            )
            .expect("utf8 auth");
            let verified =
                hkask_nostr_core::Event::from_json(&token_json).expect("BUD-11 auth verifies");
            assert_eq!(verified.kind(), 24_242);
            assert_eq!(hex::encode(verified.pubkey()), expected_pubkey_hex);
            assert!(
                verified
                    .tags()
                    .iter()
                    .any(|t| t == &["t".to_string(), "upload".to_string()])
            );
            assert!(
                verified
                    .tags()
                    .iter()
                    .any(|t| t == &["server".to_string(), expected_domain.clone()])
            );
            assert!(
                verified
                    .tags()
                    .iter()
                    .any(|t| t == &["x".to_string(), actual_sha.clone()])
            );

            let reported_sha = if tamper_hash {
                "0".repeat(64)
            } else {
                actual_sha.clone()
            };
            let descriptor = serde_json::json!({
                "url": format!("{returned_base}/{actual_sha}.mp4"),
                "sha256": reported_sha,
                "size": body.len(),
                "type": "video/mp4",
                "uploaded": 1_700_000_000u64,
            })
            .to_string();
            let http = format!(
                "HTTP/1.1 201 Created\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{descriptor}",
                descriptor.len()
            );
            stream.write_all(http.as_bytes()).await.expect("writes 201");
        }
    });

    base_url
}

/// expect: local MP4 media is hashed, authorized with a verified `BUD-11`
/// `kind: 24242` token, uploaded via `BUD-02` `PUT /upload` (rejecting a
/// server that returns a mismatched SHA-256 and keeping the honest server's
/// URL), composed into a `NIP-92` `imeta` kind 1 note, published to the relay,
/// and read back intact by event id.
#[tokio::test]
async fn blossom_upload_verifies_bud02_descriptor_and_publishes_nip92_imeta_note() {
    use hkask_mcp_nostr_client::blossom::{
        BlossomPlan, compose_note_content, encode_blossom_auth_header, prepare_local_media,
        resolve_blossom_targets, upload_prepared_media_with_plan,
    };

    let keys = Keys::generate();
    let pubkey_hex = keys.public_key().to_hex();
    let tampered_server = start_mock_blossom_server(pubkey_hex.clone(), true).await;
    let honest_server = start_mock_blossom_server(pubkey_hex, false).await;

    let dir = tempfile::tempdir().expect("tempdir");
    let mp4_path = dir.path().join("Knife_Fight.mp4");
    std::fs::write(
        &mp4_path,
        b"\x00\x00\x00\x18ftypmp42\x00\x00\x00\x00mp42isomfake-video-payload",
    )
    .expect("writes mp4");

    let prepared = prepare_local_media(&[mp4_path.display().to_string()])
        .await
        .expect("prepares mp4");
    assert_eq!(prepared.len(), 1);
    assert_eq!(prepared[0].mime_type, "video/mp4");

    let targets = resolve_blossom_targets(
        &[tampered_server.clone(), honest_server.clone()],
        BUILD_ADDRESS_POLICY,
    )
    .expect("resolves loopback Blossom targets under test-fixture");
    assert_eq!(targets.len(), 2);

    // Build a throwaway BUD-11 `kind: 24242` event matching what the editor signs.
    let mut auth_tags = vec![
        Tag::parse(["t", "upload"]).expect("t tag"),
        Tag::parse(["expiration", "1900000300"]).expect("exp tag"),
        Tag::parse(["x", &prepared[0].sha256]).expect("x tag"),
    ];
    for target in &targets {
        auth_tags.push(Tag::parse(["server", &target.server_domain]).expect("server tag"));
    }
    let auth_event = EventBuilder::new(Kind::from_u16(24_242), "Upload media blob")
        .tags(auth_tags)
        .custom_created_at(Timestamp::from_secs(1_700_000_000))
        .finalize(&keys)
        .expect("signs BUD-11 auth");
    let auth_json: serde_json::Value =
        serde_json::from_str(&auth_event.as_json()).expect("serializes auth");
    let auth_header = encode_blossom_auth_header(&auth_json).expect("encodes Nostr base64url");

    let plan = BlossomPlan {
        local_target: None,
        public_targets: targets,
        public_base_url: None,
        has_public_relays: true,
    };
    let (attachments, reports) =
        upload_prepared_media_with_plan(&prepared, &plan, &auth_header, BUILD_ADDRESS_POLICY)
            .await
            .expect("honest Blossom server succeeds after tampered server is rejected");
    assert_eq!(attachments.len(), 1);
    assert_eq!(
        attachments[0].url,
        format!("{honest_server}/{}.mp4", prepared[0].sha256)
    );
    assert_eq!(reports[0]["servers"][0]["state"], "rejected_response");
    assert_eq!(reports[0]["servers"][1]["state"], "uploaded");

    let content = compose_note_content("Knife fight test post", &attachments);
    assert!(content.contains(&attachments[0].url));

    let imeta_tag = Tag::parse([
        "imeta".to_string(),
        format!("url {}", attachments[0].url),
        format!("m {}", attachments[0].mime_type),
        format!("x {}", attachments[0].sha256),
        format!("size {}", attachments[0].size),
    ])
    .expect("imeta tag");
    let published = EventBuilder::new(Kind::from_u16(1), &content)
        .tag(imeta_tag)
        .custom_created_at(Timestamp::from_secs(1_700_000_010))
        .finalize(&keys)
        .expect("signs kind 1 note with imeta");

    let seed = TestRelay::start().await.expect("relay starts");
    let session = Session::open(&config(&seed), BUILD_ADDRESS_POLICY).await;
    let relay_reports = session.send(&published).await;
    assert_eq!(relay_reports[0]["state"], "accepted");

    let reading = session.read(&[Filter::new().id(published.id)], 1).await;
    assert_eq!(reading.events.len(), 1);
    let stored = &reading.events[0].0;
    assert_eq!(stored.content, content);
    assert!(
        stored
            .tags
            .iter()
            .any(|t| t.as_slice().first().map(String::as_str) == Some("imeta")),
        "stored event carries the NIP-92 imeta tag"
    );
}

/// A7 (`exp_a2be8e6e7445464585ad131f4519eed4`) task 1: `acn_ask_publish_loopback`.
///
/// expect: a signed ACN Ask commitment event carrying conditions_of_satisfaction,
/// disqualifier, deadline, and price_sats tags round-trips cleanly over the local
/// loopback TestRelay with exact content and tag fidelity.
#[tokio::test]
async fn acn_ask_publish_loopback() {
    let requester_keys = Keys::generate();
    let ask_payload = serde_json::json!({
        "protocol": "acn/v0",
        "phase": "ask",
        "commitment_id": "a7-loopback-ask-001",
        "conditions_of_satisfaction": [
            "all deterministic boundary invariants pass",
            "spend crosses ApprovalPort::request_spend_approval"
        ],
        "disqualifier": "unattended settlement or automated goal closure",
        "deadline": "2026-12-01T00:00:00Z",
        "price_sats": 0
    })
    .to_string();

    let ask_event = EventBuilder::new(Kind::from_u16(1), &ask_payload)
        .tags([
            Tag::parse(["t", "acn-ask"]).expect("acn-ask tag"),
            Tag::parse(["d", "a7-loopback-ask-001"]).expect("d tag"),
            Tag::parse(["disqualifier", "unattended-spend-or-closure"]).expect("disqualifier tag"),
        ])
        .custom_created_at(Timestamp::from_secs(1_700_000_100))
        .finalize(&requester_keys)
        .expect("throwaway requester key signs ACN Ask");

    let seed = TestRelay::start().await.expect("loopback relay starts");
    let session = Session::open(&config(&seed), BUILD_ADDRESS_POLICY).await;
    let reports = session.send(&ask_event).await;
    assert_eq!(reports.len(), 1, "{reports:?}");
    assert_eq!(reports[0]["state"], "accepted", "{reports:?}");

    let reading = session.read(&[Filter::new().id(ask_event.id)], 1).await;
    assert_eq!(reading.events.len(), 1, "loopback read-back finds ACN Ask");
    let stored = &reading.events[0].0;
    assert_eq!(stored.id, ask_event.id);
    assert_eq!(stored.content, ask_payload);
    assert!(
        stored
            .tags
            .iter()
            .any(|t| t.as_slice() == ["disqualifier", "unattended-spend-or-closure"]),
        "stored ACN Ask preserves disqualifier tag"
    );
}

struct GitPublishFixture {
    server: NostrClientServer,
    requests: Arc<std::sync::Mutex<Vec<NostrGitNip34Wire>>>,
    _relay: TestRelay,
    signer_task: tokio::task::JoinHandle<()>,
    _dir: tempfile::TempDir,
}

impl Drop for GitPublishFixture {
    fn drop(&mut self) {
        self.signer_task.abort();
    }
}

async fn git_publish_fixture() -> GitPublishFixture {
    let relay = TestRelay::start().await.expect("local relay starts");
    let dir = tempfile::tempdir().expect("temp dir");
    let listener_path = dir.path().join("listener.json");
    std::fs::write(
        &listener_path,
        serde_json::json!({ "address": relay.url().to_string().trim_end_matches('/') }).to_string(),
    )
    .expect("relay announcement");
    let socket_path = dir.path().join("signer.sock");
    let listener = tokio::net::UnixListener::bind(&socket_path).expect("IPC listener");
    let requests = Arc::new(std::sync::Mutex::new(Vec::new()));
    let recorded = Arc::clone(&requests);
    let signer_task = tokio::spawn(async move {
        let keys = Keys::generate();
        loop {
            let (stream, _) = listener.accept().await.expect("IPC accept");
            let mut reader = tokio::io::BufReader::new(stream);
            let mut line = String::new();
            if reader.read_line(&mut line).await.expect("IPC read") == 0 {
                continue;
            }
            let request: InferenceRequest = serde_json::from_str(&line).expect("IPC request");
            assert!(matches!(request.method, InferenceMethod::SignNostrGitNip34));
            let payload = request
                .params
                .nostr_git_nip34
                .expect("NIP-34 signing payload");
            recorded
                .lock()
                .expect("recorded requests")
                .push(payload.clone());
            let tags: Vec<Tag> = payload
                .tags
                .iter()
                .map(|parts| Tag::parse(parts.iter().map(String::as_str)).expect("tag"))
                .collect();
            let event = EventBuilder::new(Kind::from_u16(payload.kind), payload.content)
                .tags(tags)
                .custom_created_at(Timestamp::from_secs(payload.created_at))
                .finalize(&keys)
                .expect("fixture signature");
            let response = InferenceResponse {
                id: request.id,
                outcome: InferenceOutcome::NostrSignedEvent {
                    event: serde_json::to_value(event).expect("signed event JSON"),
                },
            };
            let mut stream = reader.into_inner();
            stream
                .write_all(
                    serde_json::to_string(&response)
                        .expect("response JSON")
                        .as_bytes(),
                )
                .await
                .expect("IPC response");
            stream.write_all(b"\n").await.expect("IPC newline");
            stream.flush().await.expect("IPC flush");
        }
    });
    let config = Config::from_values(None, None)
        .with_local_relay_announcement(listener_path)
        .with_editor_signing_socket(socket_path);
    GitPublishFixture {
        server: NostrClientServer::new(WebID::new(), Arc::new(config)),
        requests,
        _relay: relay,
        signer_task,
        _dir: dir,
    }
}

fn has_tag(event: &serde_json::Value, expected: &[&str]) -> bool {
    event["tags"].as_array().is_some_and(|tags| {
        tags.iter().any(|tag| {
            tag.as_array().is_some_and(|actual| {
                actual.len() == expected.len()
                    && actual
                        .iter()
                        .zip(expected)
                        .all(|(value, expected)| value.as_str() == Some(*expected))
            })
        })
    })
}

#[tokio::test]
async fn git_contribution_tools_round_trip_editor_signed_events() {
    let fx = git_publish_fixture().await;
    let owner = Keys::generate().public_key().to_hex();
    let pr_author = Keys::generate().public_key().to_hex();
    let coordinate = format!("30617:{owner}:zed-kask");
    let commit = "a".repeat(40);
    let merge_base = "b".repeat(40);
    let euc = "c".repeat(40);
    let pr_root = "d".repeat(64);

    let patch = fx
        .server
        .nostr_publish_git_patch(Parameters(PublishGitPatchRequest {
            repo_address: coordinate.clone(),
            patch_body: "From a Mon Sep 17 00:00:00 2001\nSubject: [PATCH] test\n".to_string(),
            commit_id: Some(commit.clone()),
            is_root: true,
            is_root_revision: false,
            predecessor_event_id: None,
            predecessor_relay: None,
            earliest_unique_commit: Some(euc.clone()),
            visibility: None,
        }))
        .await
        .expect("patch publishes through the fixture");
    let patch = parse_envelope(&patch);
    assert_eq!(patch["published"]["kind"], 1617);
    assert!(has_tag(&patch["published"], &["a", &coordinate]));
    assert!(has_tag(&patch["published"], &["p", &owner]));
    assert!(has_tag(&patch["published"], &["r", &euc]));
    assert!(has_tag(&patch["published"], &["t", "root"]));
    assert!(has_tag(&patch["published"], &["commit", &commit]));

    let pr = fx
        .server
        .nostr_publish_git_pull_request(Parameters(PublishGitPullRequestRequest {
            repo_address: coordinate.clone(),
            subject: "Test PR".to_string(),
            body_markdown: "PR body".to_string(),
            tip_commit: commit.clone(),
            clone_urls: vec!["https://git.example.com/zed-kask.git".to_string()],
            branch_name: Some("test-branch".to_string()),
            merge_base: Some(merge_base.clone()),
            earliest_unique_commit: Some(euc.clone()),
            visibility: None,
        }))
        .await
        .expect("PR publishes through the fixture");
    let pr = parse_envelope(&pr);
    assert_eq!(pr["published"]["kind"], 1618);
    assert_eq!(pr["published"]["content"], "PR body");
    assert!(has_tag(&pr["published"], &["subject", "Test PR"]));
    assert!(has_tag(&pr["published"], &["c", &commit]));
    assert!(has_tag(
        &pr["published"],
        &["clone", "https://git.example.com/zed-kask.git"]
    ));
    assert!(has_tag(&pr["published"], &["branch-name", "test-branch"]));
    assert!(has_tag(&pr["published"], &["merge-base", &merge_base]));

    let update = fx
        .server
        .nostr_publish_git_pull_request_update(Parameters(PublishGitPullRequestUpdateRequest {
            repo_address: coordinate,
            pr_event_id: pr_root.clone(),
            pr_author_pubkey: pr_author.clone(),
            tip_commit: commit,
            clone_urls: vec!["https://git.example.com/zed-kask.git".to_string()],
            merge_base: Some(merge_base),
            earliest_unique_commit: Some(euc),
            visibility: None,
        }))
        .await
        .expect("PR update publishes through the fixture");
    let update = parse_envelope(&update);
    assert_eq!(update["published"]["kind"], 1619);
    assert!(has_tag(&update["published"], &["E", &pr_root]));
    assert!(has_tag(&update["published"], &["P", &pr_author]));
    assert_eq!(fx.requests.lock().expect("requests").len(), 3);
}

#[tokio::test]
async fn git_contribution_tools_reject_invalid_inputs_before_signing() {
    let fx = git_publish_fixture().await;
    let owner = Keys::generate().public_key().to_hex();
    let coordinate = format!("30617:{owner}:zed-kask");
    let commit = "a".repeat(40);
    let patch = |body: String, repo_address: String| PublishGitPatchRequest {
        repo_address,
        patch_body: body,
        commit_id: Some(commit.clone()),
        is_root: true,
        is_root_revision: false,
        predecessor_event_id: None,
        predecessor_relay: None,
        earliest_unique_commit: None,
        visibility: None,
    };
    let oversized = fx
        .server
        .nostr_publish_git_patch(Parameters(patch(
            "x".repeat(hkask_git_nostr::MAX_PATCH_BYTES + 1),
            coordinate.clone(),
        )))
        .await
        .expect_err("60 KiB patch limit");
    assert_eq!(oversized.kind, hkask_types::McpErrorKind::InvalidArgument);
    let bad_coordinate = fx
        .server
        .nostr_publish_git_patch(Parameters(patch("patch".to_string(), "bad".to_string())))
        .await
        .expect_err("invalid repository coordinate");
    assert_eq!(
        bad_coordinate.kind,
        hkask_types::McpErrorKind::InvalidArgument
    );

    let bad_patch_commit = fx
        .server
        .nostr_publish_git_patch(Parameters(PublishGitPatchRequest {
            commit_id: Some("bad".to_string()),
            ..patch("patch".to_string(), coordinate.clone())
        }))
        .await
        .expect_err("invalid patch commit");
    assert_eq!(
        bad_patch_commit.kind,
        hkask_types::McpErrorKind::InvalidArgument
    );
    let bad_patch_euc = fx
        .server
        .nostr_publish_git_patch(Parameters(PublishGitPatchRequest {
            earliest_unique_commit: Some("bad".to_string()),
            ..patch("patch".to_string(), coordinate.clone())
        }))
        .await
        .expect_err("invalid patch EUC");
    assert_eq!(
        bad_patch_euc.kind,
        hkask_types::McpErrorKind::InvalidArgument
    );

    let valid_pr = || PublishGitPullRequestRequest {
        repo_address: coordinate.clone(),
        subject: "Test PR".to_string(),
        body_markdown: String::new(),
        tip_commit: commit.clone(),
        clone_urls: vec!["https://git.example.com/zed-kask.git".to_string()],
        branch_name: None,
        merge_base: None,
        earliest_unique_commit: None,
        visibility: None,
    };
    for (case, request) in [
        (
            "invalid PR tip",
            PublishGitPullRequestRequest {
                tip_commit: "not-a-commit".to_string(),
                ..valid_pr()
            },
        ),
        (
            "missing PR clone URLs",
            PublishGitPullRequestRequest {
                clone_urls: Vec::new(),
                ..valid_pr()
            },
        ),
        (
            "invalid PR clone URL",
            PublishGitPullRequestRequest {
                clone_urls: vec!["not a URL".to_string()],
                ..valid_pr()
            },
        ),
        (
            "invalid PR merge base",
            PublishGitPullRequestRequest {
                merge_base: Some("bad".to_string()),
                ..valid_pr()
            },
        ),
        (
            "invalid PR EUC",
            PublishGitPullRequestRequest {
                earliest_unique_commit: Some("bad".to_string()),
                ..valid_pr()
            },
        ),
    ] {
        let error = fx
            .server
            .nostr_publish_git_pull_request(Parameters(request))
            .await
            .expect_err(case);
        assert_eq!(error.kind, hkask_types::McpErrorKind::InvalidArgument);
    }

    let valid_update = || PublishGitPullRequestUpdateRequest {
        repo_address: coordinate.clone(),
        pr_event_id: "d".repeat(64),
        pr_author_pubkey: owner.clone(),
        tip_commit: commit.clone(),
        clone_urls: vec!["https://git.example.com/zed-kask.git".to_string()],
        merge_base: None,
        earliest_unique_commit: None,
        visibility: None,
    };
    for (case, request) in [
        (
            "invalid PR root",
            PublishGitPullRequestUpdateRequest {
                pr_event_id: "not-an-event".to_string(),
                ..valid_update()
            },
        ),
        (
            "invalid PR root author",
            PublishGitPullRequestUpdateRequest {
                pr_author_pubkey: "not-a-key".to_string(),
                ..valid_update()
            },
        ),
        (
            "invalid update merge base",
            PublishGitPullRequestUpdateRequest {
                merge_base: Some("bad".to_string()),
                ..valid_update()
            },
        ),
    ] {
        let error = fx
            .server
            .nostr_publish_git_pull_request_update(Parameters(request))
            .await
            .expect_err(case);
        assert_eq!(error.kind, hkask_types::McpErrorKind::InvalidArgument);
    }
    assert!(fx.requests.lock().expect("requests").is_empty());
}

#[tokio::test]
async fn git_status_preserves_legacy_shape_and_carries_applied_provenance() {
    let fx = git_publish_fixture().await;
    let owner = Keys::generate().public_key().to_hex();
    let root_author = Keys::generate().public_key().to_hex();
    let coordinate = format!("30617:{owner}:zed-kask");
    let root = "d".repeat(64);
    let revision = "e".repeat(64);
    let merge_commit = "a".repeat(40);
    let euc = "c".repeat(40);

    let legacy = fx
        .server
        .nostr_publish_git_status(Parameters(PublishGitStatusRequest {
            target_event_id: root.clone(),
            repo_address: None,
            status: "open".to_string(),
            note: None,
            visibility: None,
            accepted_revision_event_id: None,
            merge_commit: None,
            applied_as_commits: Vec::new(),
            root_author_pubkey: None,
            earliest_unique_commit: None,
        }))
        .await
        .expect("legacy open status remains compatible");
    let legacy = parse_envelope(&legacy);
    assert_eq!(legacy["published"]["kind"], 1630);
    assert_eq!(
        legacy["published"]["tags"],
        serde_json::json!([["e", root, "", "root"]])
    );

    let legacy_closed = fx
        .server
        .nostr_publish_git_status(Parameters(PublishGitStatusRequest {
            target_event_id: root.clone(),
            repo_address: Some(coordinate.clone()),
            status: "closed".to_string(),
            note: None,
            visibility: None,
            accepted_revision_event_id: None,
            merge_commit: None,
            applied_as_commits: Vec::new(),
            root_author_pubkey: None,
            earliest_unique_commit: None,
        }))
        .await
        .expect("legacy closed status with a repository remains compatible");
    let legacy_closed = parse_envelope(&legacy_closed);
    assert_eq!(
        legacy_closed["published"]["tags"],
        serde_json::json!([["e", root.clone(), "", "root"], ["a", coordinate.clone()]])
    );

    let merged = fx
        .server
        .nostr_publish_git_status(Parameters(PublishGitStatusRequest {
            target_event_id: root.clone(),
            repo_address: Some(coordinate.clone()),
            status: "applied".to_string(),
            note: Some("merged".to_string()),
            visibility: None,
            accepted_revision_event_id: Some(revision.clone()),
            merge_commit: Some(merge_commit.clone()),
            applied_as_commits: Vec::new(),
            root_author_pubkey: Some(root_author.clone()),
            earliest_unique_commit: Some(euc.clone()),
        }))
        .await
        .expect("applied status carries merge provenance");
    let merged = parse_envelope(&merged);
    assert_eq!(merged["published"]["kind"], 1631);
    assert!(has_tag(&merged["published"], &["e", &root, "", "root"]));
    assert!(has_tag(
        &merged["published"],
        &["e", &revision, "", "reply"]
    ));
    assert!(has_tag(&merged["published"], &["a", &coordinate]));
    assert!(has_tag(&merged["published"], &["p", &root_author]));
    assert!(has_tag(&merged["published"], &["r", &euc]));
    assert!(has_tag(
        &merged["published"],
        &["merge-commit", &merge_commit]
    ));
    assert!(has_tag(&merged["published"], &["r", &merge_commit]));

    let first_applied = "1".repeat(40);
    let second_applied = "2".repeat(40);
    let applied = fx
        .server
        .nostr_publish_git_status(Parameters(PublishGitStatusRequest {
            target_event_id: root,
            repo_address: Some(coordinate),
            status: "applied".to_string(),
            note: None,
            visibility: None,
            accepted_revision_event_id: None,
            merge_commit: None,
            applied_as_commits: vec![first_applied.clone(), second_applied.clone()],
            root_author_pubkey: Some(root_author),
            earliest_unique_commit: None,
        }))
        .await
        .expect("applied status carries commit provenance");
    let applied = parse_envelope(&applied);
    assert!(has_tag(
        &applied["published"],
        &["applied-as-commits", &first_applied, &second_applied]
    ));
    assert!(has_tag(&applied["published"], &["r", &first_applied]));
    assert!(has_tag(&applied["published"], &["r", &second_applied]));
}

#[tokio::test]
async fn git_status_rejects_invalid_provenance_before_signing() {
    let fx = git_publish_fixture().await;
    let owner = Keys::generate().public_key().to_hex();
    let root = "d".repeat(64);
    let base = PublishGitStatusRequest {
        target_event_id: root,
        repo_address: Some(format!("30617:{owner}:zed-kask")),
        status: "applied".to_string(),
        note: None,
        visibility: None,
        accepted_revision_event_id: None,
        merge_commit: None,
        applied_as_commits: Vec::new(),
        root_author_pubkey: None,
        earliest_unique_commit: None,
    };
    let non_applied = fx
        .server
        .nostr_publish_git_status(Parameters(PublishGitStatusRequest {
            status: "open".to_string(),
            merge_commit: Some("a".repeat(40)),
            ..base
        }))
        .await
        .expect_err("merge provenance is applied-only");
    assert_eq!(non_applied.kind, hkask_types::McpErrorKind::InvalidArgument);

    let base = PublishGitStatusRequest {
        target_event_id: "d".repeat(64),
        repo_address: Some(format!("30617:{owner}:zed-kask")),
        status: "applied".to_string(),
        note: None,
        visibility: None,
        accepted_revision_event_id: None,
        merge_commit: None,
        applied_as_commits: Vec::new(),
        root_author_pubkey: None,
        earliest_unique_commit: None,
    };
    let conflicting = fx
        .server
        .nostr_publish_git_status(Parameters(PublishGitStatusRequest {
            merge_commit: Some("a".repeat(40)),
            applied_as_commits: vec!["b".repeat(40)],
            ..base
        }))
        .await
        .expect_err("merge and applied-as-commits are alternatives");
    assert_eq!(conflicting.kind, hkask_types::McpErrorKind::InvalidArgument);

    let valid_status = || PublishGitStatusRequest {
        target_event_id: "d".repeat(64),
        repo_address: Some(format!("30617:{owner}:zed-kask")),
        status: "applied".to_string(),
        note: None,
        visibility: None,
        accepted_revision_event_id: None,
        merge_commit: None,
        applied_as_commits: Vec::new(),
        root_author_pubkey: None,
        earliest_unique_commit: None,
    };
    for (case, request) in [
        (
            "accepted revision must be an event id",
            PublishGitStatusRequest {
                accepted_revision_event_id: Some("bad".to_string()),
                ..valid_status()
            },
        ),
        (
            "accepted revision is applied-only",
            PublishGitStatusRequest {
                status: "closed".to_string(),
                accepted_revision_event_id: Some("e".repeat(64)),
                ..valid_status()
            },
        ),
        (
            "root author must be a public key",
            PublishGitStatusRequest {
                root_author_pubkey: Some("bad".to_string()),
                ..valid_status()
            },
        ),
        (
            "EUC must be a commit",
            PublishGitStatusRequest {
                earliest_unique_commit: Some("bad".to_string()),
                ..valid_status()
            },
        ),
        (
            "merge commit must be a commit",
            PublishGitStatusRequest {
                merge_commit: Some("bad".to_string()),
                ..valid_status()
            },
        ),
        (
            "applied commits must be commits",
            PublishGitStatusRequest {
                applied_as_commits: vec!["bad".to_string()],
                ..valid_status()
            },
        ),
    ] {
        let error = fx
            .server
            .nostr_publish_git_status(Parameters(request))
            .await
            .expect_err(case);
        assert_eq!(error.kind, hkask_types::McpErrorKind::InvalidArgument);
    }
    assert!(fx.requests.lock().expect("requests").is_empty());
}
