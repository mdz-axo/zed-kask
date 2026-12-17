//! Characterization tests for curator memory-maintenance semantics.
//!
//! These pin the behavior the M1 consolidation must preserve before the
//! maintenance kernel moves into `hkask-memory`:
//!
//! - dedup applies `limit` to the newest RAW rows, then filters admission
//!   (private rows consume the limit in a public call);
//! - dedup groups by provenance lane, so a private duplicate never deletes a
//!   public row and vice versa;
//! - public prune excludes private rows and reports `excluded_private_rows`.
//!
//! The provenance-isolation contract itself is pinned by
//! `public_prune_dedup_and_reg_query_enforce_provenance_isolation` in
//! `tool_behavior.rs`; this file adds the ordering/limit pins that test does
//! not cover. Keep these tests green across the M1 migration.

use hkask_mcp_curator::types::{MemoryDedupRequest, MemoryPruneRequest};
use hkask_mcp_curator::{CuratorDb, CuratorServer, CuratorStores};
use hkask_mcp_test_support::fixtures::noop_inference_port::NoopInferencePort;
use hkask_mcp_test_support::{invoke_tool, parse_envelope};
use hkask_storage::database::sqlite::SqliteDriver;
use hkask_storage::{EmbeddingStore, HMem, HMemStore, RegulationArchive};
use hkask_types::{Confidence, InferenceProvenance, WebID};
use rmcp::handler::server::wrapper::Parameters;
use std::sync::Arc;

fn server_with_memory() -> (CuratorServer, Arc<hkask_memory::MemoryStore>) {
    let driver = SqliteDriver::in_memory_driver();
    let memory = Arc::new(hkask_memory::MemoryStore::new(
        HMemStore::from_driver(driver.clone()),
        EmbeddingStore::from_driver(driver.clone(), hkask_storage::embedding_dim())
            .expect("embedding store"),
    ));
    let regulation_store =
        Arc::new(RegulationArchive::from_driver(driver).expect("regulation archive"));
    let db = Arc::new(CuratorDb::from_stores(CuratorStores {
        regulation_store: Some(regulation_store),
        memory: Some(memory.clone()),
    }));
    let server = CuratorServer::new(WebID::new(), db, Arc::new(NoopInferencePort));
    (server, memory)
}

fn private_row(
    entity: &str,
    attribute: &str,
    value: &str,
    confidence: f64,
    observed_at: chrono::DateTime<chrono::Utc>,
) -> HMem {
    let mut row = HMem::new_fixture(
        entity,
        attribute,
        serde_json::Value::String(value.to_string()),
        WebID::new(),
    )
    .with_confidence(Confidence::new(confidence))
    .with_inference_provenance(InferenceProvenance::PrivateInference);
    row.observed_at = observed_at;
    row
}

fn public_row(
    entity: &str,
    attribute: &str,
    value: &str,
    confidence: f64,
    observed_at: chrono::DateTime<chrono::Utc>,
) -> HMem {
    let mut row = HMem::new_fixture(
        entity,
        attribute,
        serde_json::Value::String(value.to_string()),
        WebID::new(),
    )
    .with_confidence(Confidence::new(confidence));
    row.observed_at = observed_at;
    row
}

/// The curator's dedup takes the newest `limit` RAW rows, then applies the
/// call's admission filter. A public call whose newest rows are private
/// therefore scans/excludes them and leaves older public duplicates alone;
/// filtering before the limit would scan (and delete) those older rows.
#[tokio::test]
async fn dedup_limit_applies_to_newest_raw_rows_before_admission() {
    let (server, memory) = server_with_memory();
    let now = chrono::Utc::now();

    let private_newest = private_row("lane:dedup", "fact", "secret dup", 0.8, now);
    let private_older = private_row(
        "lane:dedup",
        "fact",
        "secret dup.",
        0.6,
        now - chrono::Duration::hours(1),
    );
    let public_newer = public_row(
        "lane:dedup",
        "fact",
        "public dup",
        0.9,
        now - chrono::Duration::days(1),
    );
    let public_older = public_row(
        "lane:dedup",
        "fact",
        "public dup.",
        0.7,
        now - chrono::Duration::days(2),
    );
    let public_newer_id = public_newer.id;
    let public_older_id = public_older.id;
    for row in [private_newest, private_older, public_newer, public_older] {
        memory.store(row).expect("seed row");
    }

    // limit=2 sees only the two newest raw rows, both private.
    let limited = invoke_tool!(
        server,
        curator_memory_dedup,
        MemoryDedupRequest { limit: Some(2) }
    );
    assert_eq!(limited["scanned"].as_u64(), Some(2), "{limited}");
    assert_eq!(
        limited["excluded_private_rows"].as_u64(),
        Some(2),
        "{limited}"
    );
    assert_eq!(limited["deleted_count"].as_u64(), Some(0), "{limited}");
    assert!(
        memory
            .get_by_id(&public_newer_id)
            .expect("lookup")
            .is_some(),
        "older public rows are outside the raw limit"
    );
    assert!(
        memory
            .get_by_id(&public_older_id)
            .expect("lookup")
            .is_some(),
        "older public rows are outside the raw limit"
    );

    // limit=4 admits the public pair; the higher-confidence row survives.
    let all = invoke_tool!(
        server,
        curator_memory_dedup,
        MemoryDedupRequest { limit: Some(4) }
    );
    assert_eq!(all["scanned"].as_u64(), Some(4), "{all}");
    assert_eq!(all["excluded_private_rows"].as_u64(), Some(2), "{all}");
    assert_eq!(all["deleted_count"].as_u64(), Some(1), "{all}");
    assert!(
        memory
            .get_by_id(&public_newer_id)
            .expect("lookup")
            .is_some(),
        "highest-confidence public row is kept"
    );
    assert!(
        memory
            .get_by_id(&public_older_id)
            .expect("lookup")
            .is_none(),
        "lower-confidence public duplicate is deleted"
    );
}

/// Dedup groups by provenance lane: a private call deletes only the
/// lower-confidence private duplicate and never the public row sharing the
/// same normalized value.
#[tokio::test]
async fn private_dedup_does_not_delete_a_public_row() {
    let (server, memory) = server_with_memory();
    let now = chrono::Utc::now();

    let private_high = private_row("lane:shared", "fact", "shared fact", 0.9, now);
    let private_low = private_row(
        "lane:shared",
        "fact",
        "shared fact.",
        0.8,
        now - chrono::Duration::hours(1),
    );
    let public_low = public_row(
        "lane:shared",
        "fact",
        "shared fact.",
        0.5,
        now - chrono::Duration::hours(2),
    );
    let private_low_id = private_low.id;
    let public_low_id = public_low.id;
    for row in [private_high, private_low, public_low] {
        memory.store(row).expect("seed row");
    }

    let response = hkask_mcp_server::with_call_provenance(
        InferenceProvenance::PrivateInference,
        server.curator_memory_dedup(Parameters(MemoryDedupRequest { limit: None })),
    )
    .await
    .expect("private dedup");
    let body = parse_envelope(&response);
    assert_eq!(body["deleted_count"].as_u64(), Some(1), "{body}");
    assert!(
        memory.get_by_id(&private_low_id).expect("lookup").is_none(),
        "the lower-confidence private duplicate is deleted"
    );
    assert!(
        memory.get_by_id(&public_low_id).expect("lookup").is_some(),
        "the public row must survive a private-call dedup"
    );
}

/// Public prune excludes private rows and reports the exclusion; the
/// allowlisted prefix scope is unchanged.
#[tokio::test]
async fn prune_excludes_private_rows_and_reports_them() {
    let (server, memory) = server_with_memory();
    let old = chrono::Utc::now() - chrono::Duration::days(30);
    let private = private_row(
        "skill_use_issue:private-aged",
        "secret",
        "do not delete from public",
        0.9,
        old,
    );
    let private_id = private.id;
    let public = public_row(
        "skill_use_issue:public-aged",
        "note",
        "public aged row",
        0.9,
        old,
    );
    let public_id = public.id;
    memory.store(private).expect("seed private");
    memory.store(public).expect("seed public");

    let pruned = invoke_tool!(
        server,
        curator_memory_prune,
        MemoryPruneRequest {
            max_age_days: 1,
            spare_recalled_within_days: None,
            all_layers: None,
            prefixes: Some(vec!["skill_use_issue:".to_string()]),
        }
    );
    assert_eq!(pruned["deleted_count"].as_u64(), Some(1), "{pruned}");
    assert_eq!(
        pruned["excluded_private_rows"].as_u64(),
        Some(1),
        "{pruned}"
    );
    assert!(
        memory.get_by_id(&private_id).expect("lookup").is_some(),
        "public prune must not delete a private row"
    );
    assert!(
        memory.get_by_id(&public_id).expect("lookup").is_none(),
        "the aged public row is pruned"
    );
}
