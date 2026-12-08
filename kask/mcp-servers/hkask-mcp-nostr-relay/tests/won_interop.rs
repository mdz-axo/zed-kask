//! WoN interoperability evidence: the real local relay stores and indexes the
//! draft's generic events, replaces addressable versions, and records a
//! NIP-09 deletion request. Loopback only; no external network.
//!
//! Set WON_INTEROP_DIR to the scenario directory produced by won-interop-a.
//! Without it the test is a no-op so ordinary workspace test runs stay
//! self-contained.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

use hkask_mcp_nostr_relay::config::Config;
use hkask_mcp_nostr_relay::server::{ListenerState, open_relay, start_listener};
use hkask_won::{ArtifactError, ArtifactStore, PinnedSource, verify_commitment};
use nostr_sdk::prelude::*;
use serde_json::{Value, json};

const STEP: Duration = Duration::from_secs(10);

fn read_json(dir: &Path, name: &str) -> Value {
    let bytes = std::fs::read(dir.join(name)).expect("scenario file");
    serde_json::from_slice(&bytes).expect("scenario json")
}

fn read_event(dir: &Path, name: &str) -> Event {
    let text = std::fs::read_to_string(dir.join(name)).expect("event file");
    Event::from_json(text).expect("signed event")
}

/// A store with no WoN artifacts: the relay-retention case. Inline
/// `pinned_events` must make retrieval unnecessary.
struct EmptyStore;

impl ArtifactStore for EmptyStore {
    fn fetch(&self, uri: &str) -> Result<Vec<u8>, ArtifactError> {
        Err(ArtifactError::NotFound(uri.to_string()))
    }
}

#[tokio::test]
async fn won_events_interoperate_with_the_local_relay() {
    let Ok(dir) = std::env::var("WON_INTEROP_DIR") else {
        eprintln!("WON_INTEROP_DIR not set; skipping WoN relay interop");
        return;
    };
    let dir = PathBuf::from(dir);
    let keys = read_json(&dir, "keys.json");
    let offeror = Keys::parse(keys["nostr"]["offeror"].as_str().unwrap()).unwrap();
    let submitter = Keys::parse(keys["nostr"]["submitter"].as_str().unwrap()).unwrap();
    let evaluator = Keys::parse(keys["nostr"]["evaluator"].as_str().unwrap()).unwrap();
    let arbiter = Keys::parse(keys["nostr"]["arbiter"].as_str().unwrap()).unwrap();

    let authors: BTreeSet<PublicKey> = [
        offeror.public_key(),
        submitter.public_key(),
        evaluator.public_key(),
        arbiter.public_key(),
    ]
    .into_iter()
    .collect();
    let config = Config {
        port: 0,
        authors: authors.clone(),
        sync_relays: Vec::new(),
        warnings: Vec::new(),
        ..Config::default()
    };
    let store = tempfile::tempdir().expect("temp store");
    let mut relay = open_relay(config, store.path()).await.expect("relay opens");
    start_listener(&mut relay).await;
    let address = match &relay.listener {
        ListenerState::Listening(address) => *address,
        ListenerState::Down(reason) => panic!("listener must be up: {reason}"),
    };
    let url = RelayUrl::parse(&format!("ws://{address}")).expect("relay url");

    let client = Client::default();
    client.add_relay(url.clone()).await.expect("relay added");
    let connected = client.try_connect().timeout(STEP).await;
    assert!(
        connected.success.contains_key(&url),
        "relay accepts a loopback client: {:?}",
        connected.failed
    );

    let names = [
        "condition.json",
        "offer.json",
        "commit.json",
        "submission.json",
        "rubric-result.json",
        "escalation.json",
        "review-record.json",
        "no-delivery-attestation.json",
        "repo-announcement.json",
        "repo-state.json",
    ];
    let mut published = Vec::new();
    for name in names {
        let event = read_event(&dir, name);
        let output = tokio::time::timeout(STEP, client.send_event(&event))
            .await
            .expect("publish within step limit")
            .expect("publish succeeds");
        assert!(
            output.success.contains_key(&url),
            "{name} accepted: {:?}",
            output.failed
        );
        published.push((name, event.id));
    }

    // Addressable replacement: a newer Condition with the same d replaces the
    // original in query results.
    let condition = read_event(&dir, "condition.json");
    let replacement = EventBuilder::new(Kind::from_u16(39101), condition.content.clone())
        .tags(condition.tags.clone())
        .custom_created_at(Timestamp::from_secs(condition.created_at.as_secs() + 1_000))
        .finalize(&offeror)
        .expect("replacement signed");
    let output = tokio::time::timeout(STEP, client.send_event(&replacement))
        .await
        .expect("replacement publish within step limit")
        .expect("replacement publish succeeds");
    assert!(output.success.contains_key(&url), "{:?}", output.failed);

    let condition_filter = Filter::new()
        .kind(Kind::from_u16(39101))
        .identifier("won-video-001");
    let conditions = client
        .fetch_events(condition_filter)
        .timeout(STEP)
        .await
        .expect("condition query");
    let condition_ids: Vec<EventId> = conditions.iter().map(|event| event.id).collect();
    assert_eq!(
        condition_ids,
        vec![replacement.id],
        "only the newest addressable Condition is served"
    );

    // Retention independence: the relay no longer serves the original
    // Condition, but the Commit's inline pinned bytes remain authoritative.
    let commit = read_event(&dir, "commit.json");
    let commit_core =
        hkask_nostr_core::Event::from_json(&commit.as_json()).expect("core event parses");
    let verified = verify_commitment(&commit_core, &EmptyStore)
        .expect("pinned bytes verify without relay history");
    assert_eq!(verified.condition_event_id, condition.id.to_hex());
    assert_ne!(verified.condition_event_id, replacement.id.to_hex());
    assert!(matches!(verified.source, PinnedSource::PinnedEvents));

    // NIP-09 deletion request: the request is stored; the relay's treatment
    // of the target is observed, not assumed.
    let offer = read_event(&dir, "offer.json");
    let deletion = EventBuilder::new(Kind::from_u16(5), "superseded offer")
        .tags([Tag::parse(["e", &offer.id.to_hex()]).expect("e tag")])
        .custom_created_at(Timestamp::from_secs(condition.created_at.as_secs() + 2_000))
        .finalize(&offeror)
        .expect("deletion signed");
    let output = tokio::time::timeout(STEP, client.send_event(&deletion))
        .await
        .expect("deletion publish within step limit")
        .expect("deletion publish succeeds");
    assert!(output.success.contains_key(&url), "{:?}", output.failed);
    let deletion_stored = client
        .fetch_events(Filter::new().id(deletion.id))
        .timeout(STEP)
        .await
        .expect("deletion query");
    assert_eq!(deletion_stored.len(), 1, "the deletion request is stored");
    let offer_after = client
        .fetch_events(Filter::new().id(offer.id))
        .timeout(STEP)
        .await
        .expect("offer query after deletion request");
    let offer_retained = !offer_after.is_empty();

    // Index checks: #e and #p queries return the expected events.
    let commit = read_event(&dir, "commit.json");
    let by_condition = client
        .fetch_events(Filter::new().event(condition.id))
        .timeout(STEP)
        .await
        .expect("#e query");
    let by_submitter = client
        .fetch_events(Filter::new().pubkey(submitter.public_key()))
        .timeout(STEP)
        .await
        .expect("#p query");
    assert!(
        by_condition.iter().any(|event| event.id == commit.id),
        "#e query finds the Commit"
    );
    assert!(
        by_submitter.iter().any(|event| event.id == commit.id),
        "#p query finds the Commit"
    );

    let decisions = relay.gate.recent(50);
    let totals = relay.gate.totals();
    let report = json!({
        "relay": {
            "implementation": "hkask-mcp-nostr-relay",
            "version": env!("CARGO_PKG_VERSION"),
            "listener": format!("ws://{address}"),
            "store": "NostrLmdb (tempdir)",
            "allowlisted_authors": authors.iter().map(|key| key.to_hex()).collect::<Vec<_>>(),
            "rejected_kinds": [4, 13, 14, 1059],
            "supported_nips": [1, 9, 11, 34, 40, 62]
        },
        "published": published.iter().map(|(name, id)| json!({"file": name, "event_id": id.to_hex()})).collect::<Vec<_>>(),
        "addressable_replacement": {
            "d": "won-video-001",
            "original_id": condition.id.to_hex(),
            "replacement_id": replacement.id.to_hex(),
            "served_ids": condition_ids.iter().map(|id| id.to_hex()).collect::<Vec<_>>()
        },
        "deletion": {
            "request_id": deletion.id.to_hex(),
            "request_stored": true,
            "target_offer_id": offer.id.to_hex(),
            "target_retained_after_request": offer_retained,
            "note": "NIP-09 is a deletion request, not guaranteed erasure; the observed relay behavior is recorded."
        },
        "index_queries": {
            "by_condition_e_count": by_condition.len(),
            "by_submitter_p_count": by_submitter.len()
        },
        "admission": {
            "totals": {"admitted": totals.0, "refused": totals.1},
            "recent": decisions.iter().map(|decision| json!({
                "event_id": decision.event_id,
                "kind": decision.kind,
                "outcome": decision.outcome,
                "path": decision.path
            })).collect::<Vec<_>>()
        }
    });
    std::fs::write(
        dir.join("relay-log.json"),
        serde_json::to_vec_pretty(&report).expect("relay report"),
    )
    .expect("write relay log");

    client.shutdown().await;
    println!(
        "relay interop: {} events, replacement served, deletion target retained={offer_retained}",
        published.len()
    );
}
