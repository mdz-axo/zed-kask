use super::*;
use crate::maintenance::{MaintenanceScope, RowAdmission};
use hkask_storage::SqliteDriver;
use hkask_types::Confidence;
use hkask_types::WebID;

fn test_store() -> MemoryStore {
    let driver = SqliteDriver::in_memory_driver();
    let h_mem_store = hkask_storage::HMemStore::from_driver(Arc::clone(&driver));
    let embedding_store =
        hkask_storage::EmbeddingStore::from_driver(driver, hkask_storage::embedding_dim())
            .expect("embedding store");
    MemoryStore::new(h_mem_store, embedding_store)
}

/// Seed a deliberately non-canonical legacy row. HMemStore refuses new
/// non-canonical keys at both insert paths (MI-2), but cleanup/read
/// paths must still handle the grandfathered rows that already exist.
fn insert_legacy(store: &MemoryStore, h_mem: &HMem) -> anyhow::Result<()> {
    store.h_mem_store.driver().execute(
            "INSERT INTO hmems (id, entity, attribute, value, valid_from, recalled_at, owner_webid, ontology)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
            &[
                DbValue::Text(h_mem.id.to_string()),
                DbValue::Text(h_mem.entity.as_str().to_string()),
                DbValue::Text(h_mem.attribute.clone()),
                DbValue::Text(serde_json::to_string(&h_mem.value)?),
                DbValue::Text(h_mem.observed_at.to_rfc3339()),
                DbValue::Text(h_mem.recalled_at.to_rfc3339()),
                DbValue::Text(h_mem.access.owner_webid.to_string()),
                DbValue::Text(serde_json::to_string(&h_mem.ontology)?),
            ],
        )?;
    Ok(())
}

fn prune_scope(
    prefixes: Option<&[&str]>,
    max_age_days: i64,
    spare_recalled_within_days: Option<i64>,
) -> MaintenanceScope {
    MaintenanceScope {
        prefixes: prefixes.map(|prefixes| {
            prefixes
                .iter()
                .map(|prefix| (*prefix).to_string())
                .collect()
        }),
        max_age_days,
        spare_recalled_within_days,
        limit: None,
        admission: RowAdmission::All,
    }
}

fn dedup_scope(limit: usize) -> MaintenanceScope {
    MaintenanceScope {
        prefixes: None,
        max_age_days: 0,
        spare_recalled_within_days: None,
        limit: Some(limit),
        admission: RowAdmission::All,
    }
}

#[test]
fn semantic_write_derives_missing_passages_and_preserves_explicit_text() -> anyhow::Result<()> {
    let store = test_store();
    let vector = vec![1.0; hkask_storage::embedding_dim()];
    for value in [
        serde_json::json!({"resolution": "revised finding"}),
        serde_json::json!({"mutable_state": true, "text": "finding", "source": "instrument log"}),
        serde_json::json!({"text": "", "recall_text": ""}),
        serde_json::json!(["revised finding"]),
        serde_json::json!(42),
        serde_json::json!(null),
        serde_json::json!(""),
        serde_json::json!({"text": "explicit text"}),
        serde_json::json!({"text": "other text", "recall_text": "explicit recall"}),
        serde_json::json!("plain passage"),
    ] {
        let row = HMem::new_fixture("semantic:target", "finding", value.clone(), WebID::new());
        let original_passage = semantic_passage_for_h_mem(&row);
        let write = store.prepare_semantic_write(row)?;
        let passage = write.passage().to_string();
        let id = write.publish(&vector, "test-model")?;
        let stored = store.get_by_id(&id)?.expect("written row");
        assert_eq!(
            semantic_passage_for_h_mem(&stored).as_deref(),
            Some(passage.as_str())
        );
        if let Some(original_passage) = original_passage {
            assert_eq!(
                stored.value, value,
                "supported representations remain unchanged"
            );
            assert_eq!(passage, original_passage);
        } else {
            assert!(!passage.is_empty());
            assert!(stored.value.get("recall_text").is_some());
        }
        assert!(store.has_embedding_for_passage("semantic:target", &passage)?);
    }
    Ok(())
}

#[test]
fn semantic_publication_rejects_split_database_handles() -> anyhow::Result<()> {
    let h_mem_driver = SqliteDriver::in_memory_driver();
    let embedding_driver = SqliteDriver::in_memory_driver();
    let store = MemoryStore::new(
        HMemStore::from_driver(Arc::clone(&h_mem_driver)),
        EmbeddingStore::from_driver(embedding_driver, hkask_storage::embedding_dim())?,
    );
    let result = store
        .prepare_semantic_write(HMem::new_fixture(
            "semantic:target",
            "finding",
            serde_json::json!("must not vanish"),
            WebID::new(),
        ))?
        .publish(&vec![1.0; hkask_storage::embedding_dim()], "test-model");
    let error = result.expect_err("split stores cannot publish atomically");
    assert!(error.to_string().contains("share one database driver"));
    assert_eq!(store.h_mem_count()?, 0);
    assert_eq!(store.embedding_count()?, 0);
    assert!(
        HMemStore::from_driver(Arc::clone(&h_mem_driver))
            .query_by_entity(&hkask_storage::EntityRef::from("semantic:target"))?
            .is_empty()
    );
    Ok(())
}

#[test]
fn semantic_revision_preserves_siblings_and_consumes_old_handle() -> anyhow::Result<()> {
    let store = test_store();
    let vector = vec![1.0; hkask_storage::embedding_dim()];
    let owner = WebID::new();
    let row = HMem::new_fixture(
        "semantic:target",
        "finding",
        serde_json::json!("old"),
        owner,
    )
    .with_perspective(owner);
    let old_id = store
        .prepare_semantic_write(row)?
        .publish(&vector, "test-model")?;
    let sibling_id = store
        .prepare_semantic_write(HMem::new_fixture(
            "semantic:target",
            "sibling",
            serde_json::json!({"mutable_state": true, "text": "not canonical", "recall_text": "old"}),
            owner,
        ))?
        .publish(&vector, "test-model")?;
    let write = store.prepare_semantic_revision(
        &old_id,
        serde_json::json!({"resolution": "new"}),
        Confidence::new(0.7),
    )?;
    let stale =
        store.prepare_semantic_revision(&old_id, serde_json::json!("stale"), Confidence::full())?;
    let passage = write.passage().to_string();
    let id = write.publish(&vector, "test-model")?;
    assert_ne!(id, old_id);
    assert!(store.get_by_id(&old_id)?.is_none());
    assert!(matches!(
        stale.publish(&vector, "test-model"),
        Err(MemoryStoreError::HMem(HMemError::NotFound(_)))
    ));
    let stored = store.get_by_id(&id)?.expect("revised row");
    assert_eq!(stored.access.owner_webid, owner);
    assert_eq!(stored.access.perspective, Some(owner));
    assert_eq!(stored.provenance, hkask_storage::Provenance::ModelInference);
    assert!(store.get_by_id(&sibling_id)?.is_some());
    assert!(store.has_embedding_for_passage("semantic:target", "old")?);
    assert!(store.has_embedding_for_passage("semantic:target", &passage)?);
    assert!(!store.has_embedding_for_passage("semantic:target", "stale")?);
    Ok(())
}

#[test]
fn semantic_revision_retirement_failure_preserves_previous_memory() -> anyhow::Result<()> {
    let store = test_store();
    let vector = vec![1.0; hkask_storage::embedding_dim()];
    let id = store
        .prepare_semantic_write(HMem::new_fixture(
            "semantic:target",
            "finding",
            serde_json::json!("old"),
            WebID::new(),
        ))?
        .publish(&vector, "test-model")?;
    let pool = store.h_mem_store.driver().sqlite_pool().expect("pool");
    pool.get()?.execute_batch(
        "CREATE TRIGGER fail_retirement BEFORE DELETE ON embeddings
         WHEN OLD.passage_text = 'old'
         BEGIN SELECT RAISE(FAIL, 'forced old-vector retirement failure'); END;",
    )?;
    let result = store
        .prepare_semantic_revision(&id, serde_json::json!("new"), Confidence::full())?
        .publish(&vector, "test-model");
    assert!(
        result.is_err(),
        "failed retirement must roll back the entire revision"
    );
    assert_eq!(
        store.get_by_id(&id)?.expect("prior row survives").value,
        "old"
    );
    assert_eq!(store.embedding_count()?, 1);
    assert!(store.has_embedding_for_passage("semantic:target", "old")?);
    assert!(!store.has_embedding_for_passage("semantic:target", "new")?);
    Ok(())
}

#[test]
fn semantic_publication_rolls_back_row_and_vector_on_database_failure() -> anyhow::Result<()> {
    for trigger in [
        "CREATE TRIGGER fail_publish BEFORE INSERT ON embeddings BEGIN SELECT RAISE(FAIL, 'forced failure'); END;",
        "CREATE TRIGGER fail_publish AFTER INSERT ON embeddings BEGIN INSERT INTO vec_embeddings (rowid, embedding) VALUES (NEW.rowid, NEW.vector); END;",
    ] {
        let store = test_store();
        let vector = vec![1.0; hkask_storage::embedding_dim()];
        let id = store
            .prepare_semantic_write(HMem::new_fixture(
                "semantic:target",
                "finding",
                serde_json::json!("old"),
                WebID::new(),
            ))?
            .publish(&vector, "test-model")?;
        let pool = store.h_mem_store.driver().sqlite_pool().expect("pool");
        pool.get()?.execute_batch(trigger)?;
        let result = store
            .prepare_semantic_revision(
                &id,
                serde_json::json!({"resolution": "new"}),
                Confidence::full(),
            )?
            .publish(&vector, "test-model");
        assert!(result.is_err());
        assert_eq!(
            store.get_by_id(&id)?.expect("old row survives").value,
            "old"
        );
        assert_eq!(store.embedding_count()?, 1);
        let hits = store.search_similar(&vector, 5, "test-model", None)?;
        assert_eq!(hits.results.len(), 1);
        assert_eq!(
            hits.results[0].embedding.passage_text.as_deref(),
            Some("old")
        );
        assert!(
            store
                .prepare_semantic_write(HMem::new_fixture(
                    "semantic:new",
                    "finding",
                    serde_json::json!("new"),
                    WebID::new()
                ))?
                .publish(&vector, "test-model")
                .is_err()
        );
        assert!(store.query_deduped_untouched("semantic:new")?.is_empty());
    }
    Ok(())
}

#[test]
fn semantic_revision_round_trips_both_encrypted_deployments() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let dim = hkask_storage::embedding_dim();
    let vector = vec![1.0; dim];
    let registry = hkask_storage::DatabaseRegistry::new();
    for name in ["curator.db", "corpus.db"] {
        let path = directory.path().join(name);
        let path = path.to_str().expect("UTF-8 fixture path");
        let store = MemoryStore::open(&registry, path, "semantic-fixture-key", dim)?;
        let id = store
            .prepare_semantic_write(HMem::new_fixture(
                "semantic:target",
                "finding",
                serde_json::json!("old"),
                WebID::new(),
            ))?
            .publish(&vector, "test-model")?;
        let write = store.prepare_semantic_revision(
            &id,
            serde_json::json!({"resolution": "new"}),
            Confidence::new(0.7),
        )?;
        let passage = write.passage().to_string();
        let written = write.publish(&vector, "test-model")?;
        drop(store);
        let store = MemoryStore::open_existing(&registry, path, "semantic-fixture-key", dim)?;
        let hits = store.search_similar(&vector, 5, "test-model", None)?;
        assert_eq!(hits.results.len(), 1);
        assert_eq!(
            hits.results[0].embedding.passage_text.as_deref(),
            Some(passage.as_str())
        );
        assert_eq!(
            semantic_passage_for_h_mem(&store.get_by_id(&written)?.expect("durable row"))
                .as_deref(),
            Some(passage.as_str())
        );
        let read_only = MemoryStore::open_read_only(path, "semantic-fixture-key", dim)?;
        assert!(
            read_only
                .prepare_semantic_revision(
                    &written,
                    serde_json::json!("forbidden"),
                    Confidence::full()
                )?
                .publish(&vector, "test-model")
                .is_err()
        );
        assert!(
            store.get_by_id(&written)?.is_some(),
            "read-only publication cannot rotate the row"
        );
    }
    Ok(())
}

fn store_h_mem(store: &MemoryStore, entity: &str, attribute: &str, value: &str, webid: WebID) {
    let h_mem = hkask_storage::HMem::new_fixture(
        entity,
        attribute,
        serde_json::Value::String(value.to_string()),
        webid,
    );
    store.store(h_mem).expect("store h_mem");
}

/// algedonic card ba0ac90d: the store rejects non-canonical entity keys
/// at insert — the pipe-concatenation, space, and uppercase forms
/// measured live (2026-10-08: 56 pipe / 68 space / 11 uppercase
/// entities) — with an error that teaches the canonical form, while
/// every canonical class (namespaced system record, bare skill name,
/// bare lesson slug, curator process entity) passes. Dots pass
/// (amendment 2026-10-10, card 91ea8f27): the corpus crate's
/// production entity refs embed source file names, and a file
/// extension is data, not drift. Existing rows are
/// grandfathered: `update_confidence` and the direct `HMemStore` path
/// are deliberately unvalidated.
#[test]
fn store_rejects_non_canonical_entity_keys() {
    let store = test_store();
    let webid = WebID::from_persona(b"curator");

    for malformed in [
        "configuration-safety | semantic-naming-collision-risk",
        "Operator Interaction Protocol",
        "verification protocol",
    ] {
        let h_mem = hkask_storage::HMem::new_fixture(
            malformed,
            "lesson",
            serde_json::Value::String("text".to_string()),
            webid,
        );
        let err = store
            .store(h_mem)
            .expect_err("malformed key must be rejected");
        assert!(matches!(err, MemoryStoreError::InvalidEntityKey(_)));
        assert!(err.to_string().contains("canonical curator entity key"));
    }

    // Every canonical class passes — including the corpus crate's
    // dot-bearing source-file refs (amendment 2026-10-10, card
    // 91ea8f27: `river.txt`'s extension is data, not drift).
    for canonical in [
        "curator:thread:9c8d4a2e-1f2b-4c3d-8e5f-6a7b8c9d0e1f",
        "deep-module",
        "verification-protocol",
        "curator-process",
        "corpus:researcher:consolidated:river.txt:0",
    ] {
        store_h_mem(&store, canonical, "lesson", "text", webid);
    }
}

/// algedonic card 6e178f39 (therapy 2026-11-16, P5): the retired
/// 'skill:' prefix is charset-canonical, so the charset gate alone
/// passes it — the drift class measured live at 22 rows (+4 in the
/// three days before the gate), written by agents copying the insert
/// tool's own retired example. The gate refuses the prefix with an
/// error that teaches the bare form to pass instead; the distinct
/// skill_use_issue: incident namespace and the bare-name convention
/// still pass.
#[test]
fn store_rejects_retired_skill_prefix_keys() {
    let store = test_store();
    let webid = WebID::from_persona(b"curator");

    for drifted in ["skill:mcp-tool-review", "skill:transcript-reel"] {
        let bare = drifted.strip_prefix("skill:").unwrap();
        let h_mem = hkask_storage::HMem::new_fixture(
            drifted,
            "lesson",
            serde_json::Value::String("text".to_string()),
            webid,
        );
        let err = store
            .store(h_mem)
            .expect_err("retired skill: prefix must be rejected");
        assert!(matches!(err, MemoryStoreError::InvalidEntityKey(_)));
        let msg = err.to_string();
        assert!(msg.contains("retired 'skill:' prefix"), "{msg}");
        assert!(msg.contains("BARE skill name"), "{msg}");
        assert!(msg.contains(bare), "{msg}");
    }

    // The distinct incident namespace and the bare-name convention pass.
    store_h_mem(
        &store,
        "skill_use_issue:mcp-tool-review",
        "incident",
        "text",
        webid,
    );
    store_h_mem(&store, "mcp-tool-review", "lesson", "text", webid);
}

/// expect: "The configured memory life changes how memories decay — the
/// setting is behavior, not monitoring decoration." [P1]
/// pre: two stores over in-memory drivers hold an identical h_mem whose
/// recall clock was last touched 15 days ago; one store uses the default
/// S=90, the other the operator-configured S=30.
/// post: querying through the decay-applying path returns measurably
/// deeper decay under S=30 than S=90 — R(15/30) = exp(-0.5) ≈ 0.607
/// vs R(15/90) = exp(-1/6) ≈ 0.846 — so `with_memory_life_days`
/// vs R(15/180) ≈ 0.920 — so `with_memory_life_days` demonstrably
/// reaches the curve, not just a sensor field.
#[test]
fn memory_life_days_controls_decay_depth() {
    let webid = WebID::from_persona(b"curator");
    let driver_short = SqliteDriver::in_memory_driver();
    let h_mem_store_short =
        hkask_storage::HMemStore::from_driver(std::sync::Arc::clone(&driver_short));
    let embedding_store_short =
        hkask_storage::EmbeddingStore::from_driver(driver_short, hkask_storage::embedding_dim())
            .expect("embedding store");
    let short_store =
        MemoryStore::new(h_mem_store_short, embedding_store_short).with_memory_life_days(30.0);
    let default_store = test_store();

    for store in [&default_store, &short_store] {
        let mut h_mem = hkask_storage::HMem::new_fixture(
            "decay:probe",
            "fact",
            serde_json::Value::String("probe".to_string()),
            webid,
        )
        // This test pins the decay curve from full confidence; the
        // new-h_mem default is neutral 0.5, so state the premise.
        .with_confidence(Confidence::full());
        h_mem.recalled_at = chrono::Utc::now() - chrono::Duration::days(15);
        store.h_mem_store.insert(&h_mem).expect("seed probe");
    }

    let decayed_default = default_store
        .query_by_attribute("fact")
        .expect("query default")
        .remove(0)
        .confidence
        .value();
    let decayed_short = short_store
        .query_by_attribute("fact")
        .expect("query short")
        .remove(0)
        .confidence
        .value();

    assert!(
        decayed_short < decayed_default,
        "S=30 must decay deeper than S=90 for the same recall age: \
         {decayed_short} !< {decayed_default}"
    );
    let expected_default = (-15.0_f64 / 90.0).exp();
    assert!(
        (decayed_default - expected_default).abs() < 1e-9,
        "default store must follow R(t)=exp(-t/90) from full confidence: \
         {decayed_default} vs {expected_default}"
    );
}

/// Approved slice 6: exports inspect without recall, while the genuine
/// recall API still applies decay and resets only matching rows' clocks.
#[test]
fn attribute_inspection_preserves_clocks_but_recall_still_touches() -> anyhow::Result<()> {
    let store = test_store();
    let mut qa = HMem::new_fixture(
        "qa:one",
        "training_qa_pair",
        serde_json::json!("qa"),
        WebID::new(),
    );
    qa.recalled_at = chrono::Utc::now() - chrono::Duration::days(30);
    let mut other = HMem::new_fixture("other", "fact", serde_json::json!("fact"), WebID::new());
    other.recalled_at = qa.recalled_at;
    store.store(qa.clone())?;
    store.store(other.clone())?;
    let inspected = store.query_by_attribute_untouched("training_qa_pair")?;
    let inspected = inspected
        .first()
        .ok_or_else(|| anyhow::anyhow!("missing inspected QA"))?;
    assert_eq!(inspected.id, qa.id);
    assert_eq!(inspected.recalled_at, qa.recalled_at);
    assert!(inspected.confidence < qa.confidence);
    assert_eq!(
        store.get_by_id(&qa.id)?.expect("QA exists").recalled_at,
        qa.recalled_at
    );
    let recalled = store.query_by_attribute("training_qa_pair")?;
    let recalled = recalled
        .first()
        .ok_or_else(|| anyhow::anyhow!("missing recalled QA"))?;
    assert_eq!(recalled.id, inspected.id);
    assert!((recalled.confidence.value() - inspected.confidence.value()).abs() < 1e-6);
    assert!(store.get_by_id(&qa.id)?.expect("QA exists").recalled_at > qa.recalled_at);
    assert_eq!(
        store
            .get_by_id(&other.id)?
            .expect("other exists")
            .recalled_at,
        other.recalled_at
    );
    Ok(())
}

#[test]
fn prune_in_scope_deletes_old_h_mems() {
    let store = test_store();
    let webid = WebID::from_persona(b"curator");
    // Insert an old h_mem by backdating its observed_at via direct store access.
    let mut old = hkask_storage::HMem::new_fixture(
        "company:aapl",
        "sector",
        serde_json::Value::String("technology".to_string()),
        webid,
    );
    old.observed_at = chrono::Utc::now() - chrono::Duration::days(100);
    // Backdate valid_from in the DB by inserting then updating — simpler:
    // insert directly with the backdated timestamp via the store's insert.
    store.h_mem_store.insert(&old).expect("insert old h_mem");

    // Insert a recent h_mem.
    store_h_mem(&store, "company:msft", "sector", "technology", webid);

    let outcome = store
        .prune_by_age_in_scope(&prune_scope(None, 50, None))
        .expect("prune succeeds")
        .outcome;
    assert_eq!(outcome.candidates, 1, "one h_mem is older than 50 days");
    assert_eq!(outcome.deleted_count, 1);
    assert_eq!(outcome.spared_count, 0);

    // The recent h_mem survives.
    let remaining = store
        .h_mem_store
        .query_by_entity(&hkask_storage::EntityRef::from("company:msft"))
        .expect("query");
    assert_eq!(remaining.len(), 1);

    // The old h_mem is gone.
    let old_remaining = store
        .h_mem_store
        .query_by_entity(&hkask_storage::EntityRef::from("company:aapl"))
        .expect("query");
    assert!(old_remaining.is_empty(), "old h_mem was pruned");
    assert!(store.get_by_id(&old.id).expect("query pruned ID").is_none());
    assert_eq!(store.h_mem_count().expect("row count"), 1);
}

#[test]
fn prune_in_scope_spares_knowledge_rows() {
    // The forgetting valve is turn-scoped by default: aged episodic
    // rows are deleted while knowledge-layer rows (rulings, verified
    // status, lessons) survive regardless of age. Pinning this guards
    // the valve against silently widening to full-store.
    let store = test_store();
    let webid = WebID::from_persona(b"curator");

    let mut aged_turn = hkask_storage::HMem::new_fixture(
        "curator:thread:prune-scope-test",
        "turn",
        serde_json::Value::String("aged turn".to_string()),
        webid,
    );
    aged_turn.observed_at = chrono::Utc::now() - chrono::Duration::days(100);
    store
        .h_mem_store
        .insert(&aged_turn)
        .expect("insert aged turn");

    let mut aged_ruling = hkask_storage::HMem::new_fixture(
        "zed-kask:provider_budget_blocks",
        "operator_ruling",
        serde_json::Value::String("do not touch the provider files".to_string()),
        webid,
    );
    aged_ruling.observed_at = chrono::Utc::now() - chrono::Duration::days(100);
    store
        .h_mem_store
        .insert(&aged_ruling)
        .expect("insert aged ruling");

    let outcome = store
        .prune_by_age_in_scope(&prune_scope(Some(&["curator:thread:"]), 50, None))
        .expect("scoped prune succeeds")
        .outcome;
    assert_eq!(outcome.candidates, 1, "only the turn row is in scope");
    assert_eq!(outcome.deleted_count, 1);

    let ruling = store
        .h_mem_store
        .query_by_entity(&hkask_storage::EntityRef::from(
            "zed-kask:provider_budget_blocks",
        ))
        .expect("query ruling");
    assert_eq!(ruling.len(), 1, "knowledge row survives the scoped valve");

    let turn = store
        .h_mem_store
        .query_by_entity(&hkask_storage::EntityRef::from(
            "curator:thread:prune-scope-test",
        ))
        .expect("query turn");
    assert!(turn.is_empty(), "aged turn row was pruned");

    // Explicit full-store scope does reach knowledge rows.
    let outcome = store
        .prune_by_age_in_scope(&prune_scope(None, 50, None))
        .expect("full prune succeeds")
        .outcome;
    assert_eq!(
        outcome.deleted_count, 1,
        "the aged knowledge row is deleted"
    );
}

/// F048: the prefix predicate must run before ORDER/LIMIT. With 100k
/// older out-of-prefix rows, a post-LIMIT Rust filter saw only those
/// rows and starved the aged in-prefix turn row.
#[test]
fn prune_in_scope_does_not_starve_in_prefix_rows_behind_the_page_cap() -> anyhow::Result<()> {
    let driver = SqliteDriver::in_memory_driver();
    let store = MemoryStore::new(
        HMemStore::from_driver(Arc::clone(&driver)),
        EmbeddingStore::from_driver(Arc::clone(&driver), hkask_storage::embedding_dim())?,
    );
    let webid = WebID::from_persona(b"curator");

    let mut template =
        hkask_storage::HMem::new_fixture("knowledge:bulk", "fact", serde_json::json!("v"), webid);
    template.observed_at = chrono::Utc::now() - chrono::Duration::days(100);
    store.h_mem_store.insert(&template)?;
    let template_id = template.id.as_uuid();
    driver.execute_batch(&format!(
        "WITH RECURSIVE cnt(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM cnt WHERE x < 100000)
         INSERT INTO hmems (id, entity, attribute, value, valid_from, recalled_at, confidence, perspective, visibility, owner_webid, ontology, provenance, inference_provenance)
         SELECT 'bulk-' || x, 'knowledge:bulk', 'fact', '{{\"v\":\"v\"}}', '2000-01-01T00:00:00+00:00', '2000-01-01T00:00:00+00:00', 1.0, NULL, 'private', owner_webid, '{{\"dc_type\":\"bibo:Note\",\"dc_source\":\"test\"}}', 'model_inference', 'public_provider'
         FROM cnt, hmems WHERE hmems.id = '{template_id}'"
    ))?;

    let mut aged_turn = hkask_storage::HMem::new_fixture(
        "curator:thread:starved",
        "turn",
        serde_json::json!("aged turn"),
        webid,
    );
    aged_turn.observed_at = chrono::Utc::now() - chrono::Duration::days(100);
    store.h_mem_store.insert(&aged_turn)?;

    let outcome = store
        .prune_by_age_in_scope(&prune_scope(Some(&["curator:thread:"]), 50, None))?
        .outcome;
    assert_eq!(
        outcome.candidates, 1,
        "only the in-prefix row is a candidate"
    );
    assert_eq!(outcome.deleted_count, 1);
    assert!(store.get_by_id(&aged_turn.id)?.is_none());
    Ok(())
}

#[test]
fn prune_in_scope_spares_recalled_within_grace_window() {
    let store = test_store();
    let webid = WebID::from_persona(b"curator");
    // Old h_mem that was recalled recently.
    let mut old_recalled = hkask_storage::HMem::new_fixture(
        "company:aapl",
        "sector",
        serde_json::Value::String("technology".to_string()),
        webid,
    );
    old_recalled.observed_at = chrono::Utc::now() - chrono::Duration::days(100);
    old_recalled.recalled_at = chrono::Utc::now() - chrono::Duration::days(1);
    store.h_mem_store.insert(&old_recalled).expect("insert");

    // Old h_mem that was NOT recalled recently.
    let mut old_stale = hkask_storage::HMem::new_fixture(
        "company:goog",
        "sector",
        serde_json::Value::String("technology".to_string()),
        webid,
    );
    old_stale.observed_at = chrono::Utc::now() - chrono::Duration::days(100);
    old_stale.recalled_at = chrono::Utc::now() - chrono::Duration::days(90);
    store.h_mem_store.insert(&old_stale).expect("insert");

    let outcome = store
        .prune_by_age_in_scope(&prune_scope(None, 50, Some(30)))
        .expect("prune succeeds")
        .outcome;
    assert_eq!(outcome.candidates, 2);
    assert_eq!(outcome.deleted_count, 1, "only the stale one is deleted");
    assert_eq!(
        outcome.spared_count, 1,
        "the recently-recalled one is spared"
    );

    // The recalled one survives.
    let survived = store
        .h_mem_store
        .query_by_entity(&hkask_storage::EntityRef::from("company:aapl"))
        .expect("query");
    assert_eq!(survived.len(), 1, "recently-recalled old h_mem was spared");

    // The stale one is gone.
    let gone = store
        .h_mem_store
        .query_by_entity(&hkask_storage::EntityRef::from("company:goog"))
        .expect("query");
    assert!(gone.is_empty(), "stale old h_mem was pruned");
}

#[test]
fn dedup_in_scope_deletes_near_duplicates() {
    let store = test_store();
    let webid = WebID::from_persona(b"curator");
    // Three h_mems for the same entity+attribute with near-duplicate values.
    store_h_mem(&store, "company:aapl", "ticker", "AAPL", webid);
    store_h_mem(&store, "company:aapl", "ticker", "aapl.", webid);
    store_h_mem(&store, "company:aapl", "ticker", " AAPL ", webid);
    // A distinct value that should NOT be deleted.
    store_h_mem(&store, "company:aapl", "ticker", "MSFT", webid);
    // A non-string value that should be skipped.
    let numeric = hkask_storage::HMem::new_fixture(
        "company:aapl",
        "price",
        serde_json::Value::Number(serde_json::Number::from(150)),
        webid,
    );
    store.store(numeric).expect("store numeric");

    let outcome = store
        .dedup_by_normalized_value_in_scope(&dedup_scope(1000))
        .expect("dedup succeeds")
        .outcome;
    assert_eq!(outcome.scanned, 5);
    assert_eq!(
        outcome.groups_with_dupes, 1,
        "one group has near-duplicates"
    );
    assert_eq!(outcome.deleted_count, 2, "two near-duplicates deleted");
    assert_eq!(outcome.skipped_non_string, 1, "numeric value skipped");

    // The remaining h_mems for ticker: one of the AAPL variants + MSFT.
    let remaining = store
        .h_mem_store
        .query_by_entity_attribute(&hkask_storage::EntityRef::from("company:aapl"), "ticker")
        .expect("query");
    // query_by_entity_attribute returns all current h_mems — forgetting
    // deletes rows; there is no validity filter.
    assert_eq!(
        remaining.len(),
        2,
        "one AAPL variant + MSFT survive; two AAPL variants deleted"
    );
}

/// Repeated turn text is a repeated turn: value-dedup must not delete it
/// (Phase B 2026-09-26 removed two such rows as "duplicates").
#[test]
fn dedup_in_scope_skips_turn_storage() {
    let store = test_store();
    let webid = WebID::from_persona(b"curator");
    store_h_mem(&store, "curator:thread:t1", "chunk:0", "continue", webid);
    store_h_mem(&store, "curator:thread:t1", "chunk:0", "continue", webid);

    let outcome = store
        .dedup_by_normalized_value_in_scope(&dedup_scope(1000))
        .expect("dedup")
        .outcome;
    assert_eq!(outcome.deleted_count, 0);
    assert_eq!(outcome.skipped_turn_storage, 2);
    let remaining = store
        .h_mem_store
        .query_by_entity(&hkask_storage::EntityRef::from("curator:thread:t1"))
        .expect("query");
    assert_eq!(remaining.len(), 2, "both turns survive");
}

#[test]
fn dedup_in_scope_keeps_highest_confidence() {
    let store = test_store();
    let webid = WebID::from_persona(b"curator");
    // Low-confidence duplicate inserted first.
    let mut low = hkask_storage::HMem::new_fixture(
        "company:aapl",
        "sector",
        serde_json::Value::String("technology".to_string()),
        webid,
    );
    low.confidence = Confidence::new(0.3);
    store.store(low).expect("store");

    // High-confidence duplicate inserted second.
    let mut high = hkask_storage::HMem::new_fixture(
        "company:aapl",
        "sector",
        serde_json::Value::String("Technology".to_string()),
        webid,
    );
    high.confidence = Confidence::new(0.9);
    store.store(high).expect("store");

    let outcome = store
        .dedup_by_normalized_value_in_scope(&dedup_scope(1000))
        .expect("dedup succeeds")
        .outcome;
    assert_eq!(outcome.deleted_count, 1);

    // The high-confidence one survives.
    let remaining = store
        .h_mem_store
        .query_by_entity_attribute(&hkask_storage::EntityRef::from("company:aapl"), "sector")
        .expect("query");
    assert_eq!(remaining.len(), 1);
    assert!((remaining[0].confidence.value() - 0.9).abs() < 1e-9);
    let stored_rows = store
        .h_mem_store
        .driver()
        .query_optional("SELECT count(*) FROM hmems", &[])
        .expect("raw row count")
        .expect("count row")
        .get_int(0)
        .expect("integer count");
    assert_eq!(
        stored_rows, 1,
        "dedup must delete, not hide, the duplicate row"
    );
}

#[test]
fn h_mems_by_entity_prefix_scopes_shared_thread_chunks() {
    // Curator and non-curator turns use the same shared-copy prefix;
    // extraction scopes that prefix to one thread.
    let store = test_store();
    let webid = WebID::from_persona(b"curator");

    let curator_turn = hkask_storage::HMem::new_fixture(
        "curator:thread:curator-thread",
        "chunk:0",
        serde_json::Value::String("curator turn content".to_string()),
        webid,
    );
    store.store(curator_turn).expect("store curator turn");

    let shared_turn = hkask_storage::HMem::new_fixture(
        "curator:thread:agent-thread",
        "chunk:0",
        serde_json::Value::String("shared turn content".to_string()),
        webid,
    );
    store.store(shared_turn).expect("store shared turn");

    let curator_results = store
        .h_mems_by_entity_prefix("curator:thread:curator-thread")
        .expect("query curator thread");
    assert_eq!(curator_results.len(), 1);

    let agent_results = store
        .h_mems_by_entity_prefix("curator:thread:agent-thread")
        .expect("query agent thread");
    assert_eq!(agent_results.len(), 1);
    assert_ne!(curator_results[0].entity, agent_results[0].entity);
    assert_eq!(
        store
            .h_mems_by_entity_prefix("curator:thread:")
            .expect("query all threads")
            .len(),
        2
    );
}

/// Pin the 2026-09-09 orphan-cleanup ruling (operator: "changes can
/// orphan things if they delete them — you can't orphan things and
/// leave them"): deleting the last h_mem of an entity must remove the
/// entity's embedding rows. The entity_ref is the
/// join key between embeddings and h_mems; once no h_mem backs it,
/// the remaining rows are orphans KNN silently drops.
#[test]
fn delete_h_mem_cleans_references_when_entity_emptied() {
    let store = test_store();
    let webid = WebID::from_persona(b"curator");
    store_h_mem(&store, "thread:a", "turn", "one", webid);
    store_h_mem(&store, "thread:a", "turn", "two", webid);
    store
        .store_embedding(
            "thread:a",
            &vec![0.1; hkask_storage::embedding_dim()],
            "test-model",
            Some("turn text"),
        )
        .expect("seed embedding");

    let first = store
        .h_mem_store
        .query_by_entity(&hkask_storage::EntityRef::from("thread:a"))
        .expect("query first")
        .remove(0);
    store.delete_h_mem(&first.id).expect("delete one");
    // The entity still holds a row — its references must survive.
    assert_eq!(
        store
            .embedding
            .get_all_by_prefix("thread:a")
            .expect("embeddings survive")
            .len(),
        1
    );

    let second = store
        .h_mem_store
        .query_by_entity(&hkask_storage::EntityRef::from("thread:a"))
        .expect("query second")
        .remove(0);
    store.delete_h_mem(&second.id).expect("delete last");
    assert_eq!(
        store
            .embedding
            .get_all_by_prefix("thread:a")
            .expect("embeddings swept")
            .len(),
        0,
        "deleting the last h_mem of an entity must remove its embeddings"
    );
}

/// Pin the live-entity orphan class (2026-10-01 consolidation meals):
/// deleting one row of a multi-row entity must take its passage-scoped
/// embedding with it — the entity's survival must not strand the
/// embedding where the entity-scoped orphan sweep can never see it.
#[test]
fn delete_h_mem_removes_the_deleted_rows_passage_embedding_under_a_live_entity() {
    let store = test_store();
    let webid = WebID::from_persona(b"curator");
    store_h_mem(&store, "thread:t10", "chunk:0", "alpha content", webid);
    store_h_mem(&store, "thread:t10", "chunk:1", "beta content", webid);
    let dim = hkask_storage::embedding_dim();
    store
        .store_embedding(
            "thread:t10",
            &vec![0.4; dim],
            "test-model",
            Some("alpha content"),
        )
        .expect("seed alpha embedding");
    store
        .store_embedding(
            "thread:t10",
            &vec![0.6; dim],
            "test-model",
            Some("beta content"),
        )
        .expect("seed beta embedding");

    let first = store
        .h_mem_store
        .query_by_entity(&hkask_storage::EntityRef::from("thread:t10"))
        .expect("query rows")
        .into_iter()
        .find(|row| row.value == serde_json::json!("alpha content"))
        .expect("alpha row");
    store
        .delete_h_mem(&first.id)
        .expect("delete one row of the live entity");

    assert!(
        !store
            .has_embedding_for_passage("thread:t10", "alpha content")
            .expect("probe alpha"),
        "the deleted row's passage embedding must not survive as an orphan under the live entity"
    );
    assert!(
        store
            .has_embedding_for_passage("thread:t10", "beta content")
            .expect("probe beta"),
        "the surviving sibling's passage embedding must stay"
    );
    assert_eq!(
        store
            .h_mem_store
            .query_by_entity(&hkask_storage::EntityRef::from("thread:t10"))
            .expect("query rows")
            .len(),
        1,
        "the sibling row survives"
    );
}

/// The dedup loop routes through the same cleanup contract: a
/// near-duplicate's passage embedding must not survive the purge as an
/// orphan under the live entity. The two values normalize equal
/// (punctuation/case) but their passages differ, so no surviving
/// sibling shares the deleted row's passage — the raw `delete_by_id`
/// shape the review caught stranded exactly this embedding.
#[test]
fn dedup_in_scope_removes_the_deleted_rows_passage_embedding_under_a_live_entity() {
    let store = test_store();
    let webid = WebID::from_persona(b"curator");
    let high = "Revenue trend is up.";
    let low = "revenue trend is up";
    store_h_mem(&store, "company:a", "lesson", high, webid);
    store_h_mem(&store, "company:a", "lesson", low, webid);
    let dim = hkask_storage::embedding_dim();
    store
        .store_embedding("company:a", &vec![0.4; dim], "test-model", Some(high))
        .expect("seed high embedding");
    store
        .store_embedding("company:a", &vec![0.6; dim], "test-model", Some(low))
        .expect("seed low embedding");

    let outcome = store
        .dedup_by_normalized_value_in_scope(&dedup_scope(100))
        .expect("dedup")
        .outcome;
    assert_eq!(outcome.deleted_count, 1);
    assert_eq!(outcome.failed_count, 0);

    let survivors = store
        .h_mem_store
        .query_by_entity(&hkask_storage::EntityRef::from("company:a"))
        .expect("query rows");
    assert_eq!(survivors.len(), 1, "one of the near-duplicates survives");
    let survivor_passage = survivors[0].value.as_str().expect("string value");
    let deleted_passage = if survivor_passage == high { low } else { high };
    assert!(
        !store
            .has_embedding_for_passage("company:a", deleted_passage)
            .expect("probe deleted"),
        "the deleted near-duplicate's passage embedding must not survive the dedup"
    );
    assert!(
        store
            .has_embedding_for_passage("company:a", survivor_passage)
            .expect("probe survivor"),
        "the surviving row's passage embedding must stay"
    );
}

/// The safety case the per-row cleanup must not break: rows sharing one
/// canonical passage — deleting one spares the passage's embedding
/// because a surviving sibling still holds it.
#[test]
fn delete_h_mem_spares_a_passage_shared_with_a_surviving_sibling() {
    let store = test_store();
    let webid = WebID::from_persona(b"curator");
    store_h_mem(&store, "thread:t11", "chunk:0", "shared content", webid);
    store_h_mem(&store, "thread:t11", "chunk:1", "shared content", webid);
    let dim = hkask_storage::embedding_dim();
    store
        .store_embedding(
            "thread:t11",
            &vec![0.5; dim],
            "test-model",
            Some("shared content"),
        )
        .expect("seed shared embedding");

    let first = store
        .h_mem_store
        .query_by_entity(&hkask_storage::EntityRef::from("thread:t11"))
        .expect("query rows")
        .into_iter()
        .find(|row| row.attribute == "chunk:0")
        .expect("chunk 0");
    store
        .delete_h_mem(&first.id)
        .expect("delete one of the duplicate rows");

    assert!(
        store
            .has_embedding_for_passage("thread:t11", "shared content")
            .expect("probe shared"),
        "the surviving sibling still holds the passage — its embedding must stay"
    );
}

/// Pin the prune valve to the same orphan-cleanup ruling: pruning the
/// aged rows of an entity must not leave its embeddings behind.
#[test]
fn prune_in_scope_cleans_references_of_emptied_entities() {
    let store = test_store();
    let webid = WebID::from_persona(b"curator");
    let mut aged = hkask_storage::HMem::new_fixture(
        "thread:old",
        "turn",
        serde_json::Value::String("aged".to_string()),
        webid,
    );
    aged.observed_at = chrono::Utc::now() - chrono::Duration::days(100);
    store.h_mem_store.insert(&aged).expect("insert aged h_mem");
    store
        .store_embedding(
            "thread:old",
            &vec![0.1; hkask_storage::embedding_dim()],
            "test-model",
            Some("aged turn text"),
        )
        .expect("seed embedding");

    let outcome = store
        .prune_by_age_in_scope(&prune_scope(None, 50, None))
        .expect("prune succeeds")
        .outcome;
    assert!(outcome.deleted_count >= 1, "aged row must be pruned");
    assert_eq!(
        store
            .embedding
            .get_all_by_prefix("thread:old")
            .expect("embeddings swept")
            .len(),
        0,
        "pruning the last h_mem of an entity must remove its embeddings"
    );
}

/// F047: the surviving-reference check and the embedding deletes must run
/// under one write transaction. A publisher that tries to commit after
/// the check must stay blocked until cleanup finishes, then land its
/// vector — the old check-then-delete shape could remove it.
#[test]
fn orphan_cleanup_holds_write_lock_across_check_and_delete() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("orphan-race.db");
    let path_str = path.to_str().expect("utf-8 test path");
    let dim = hkask_storage::embedding_dim();
    let registry = hkask_storage::DatabaseRegistry::new();
    let store = Arc::new(MemoryStore::open(
        &registry,
        path_str,
        "test-passphrase",
        dim,
    )?);
    // Both handles must share the one pool: the race this test pins is
    // between two connections of one pool, not two independent pools.
    let publisher_store = Arc::new(MemoryStore::open(
        &registry,
        path_str,
        "test-passphrase",
        dim,
    )?);
    let webid = WebID::from_persona(b"curator");
    let vector = vec![0.1; dim];

    let old = HMem::new_fixture(
        "race:entity",
        "finding",
        serde_json::json!("old passage"),
        webid,
    );
    store
        .prepare_semantic_write(old.clone())?
        .publish(&vector, "test-model")?;
    store.h_mem_store.delete_by_id(&old.id)?;

    let (checked_tx, checked_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let cleanup_store = Arc::clone(&store);
    let cleanup = std::thread::spawn(move || {
        cleanup_store.cleanup_orphaned_references_atomic_inner(
            "race:entity",
            Some("old passage"),
            move || {
                checked_tx.send(()).expect("signal check");
                release_rx.recv().expect("wait for release");
            },
        );
    });

    checked_rx
        .recv_timeout(std::time::Duration::from_secs(5))
        .expect("cleanup must reach its check");

    let (published_tx, published_rx) = std::sync::mpsc::channel();
    let publisher = std::thread::spawn(move || {
        let row = HMem::new_fixture(
            "race:entity",
            "finding",
            serde_json::json!("new passage"),
            webid,
        );
        publisher_store
            .prepare_semantic_write(row)
            .expect("prepare")
            .publish(&vector, "test-model")
            .expect("publish");
        published_tx.send(()).expect("signal published");
    });

    assert!(
        published_rx
            .recv_timeout(std::time::Duration::from_millis(500))
            .is_err(),
        "publish must block while cleanup holds the write transaction"
    );
    release_tx.send(())?;
    cleanup.join().expect("cleanup thread");
    publisher.join().expect("publisher thread");
    published_rx
        .recv_timeout(std::time::Duration::from_secs(5))
        .expect("publish must complete after cleanup releases the lock");

    assert!(store.has_embedding_for_passage("race:entity", "new passage")?);
    assert!(!store.has_embedding_for_passage("race:entity", "old passage")?);
    Ok(())
}

/// Approved slice 1: cleanup must cover the rows beyond the former
/// 100,000-row discovery cap, with the same literal prefix as deletion.
#[test]
fn prefix_deletion_cleans_references_beyond_query_cap() -> anyhow::Result<()> {
    let store = test_store();
    let owner = WebID::new();
    let prefix = "qa:%_Case:";
    // The entities here are deliberately non-canonical (LIKE wildcards,
    // case variants) — they pin that prefix deletion matches literally.
    // They are seeded through the raw-SQL legacy helper because
    // HMemStore now refuses a new non-canonical key at both insert
    // paths (MI-2): legacy rows like these exist in the live store (124
    // entities, 2026-10-08 audit) and the deletion/cleanup paths must
    // keep handling them — grandfathered, not migrated.
    let bulk = HMem::new_fixture("qa:%_Case:bulk", "qa", serde_json::json!("bulk"), owner);
    insert_legacy(&store, &bulk)?;
    // One bulk entity fills the entire old discovery window; the oldest
    // row belongs to another entity whose coupled references must go too.
    store.h_mem_store.driver().execute(
        "WITH RECURSIVE numbers(n) AS (
            SELECT 1 UNION ALL SELECT n + 1 FROM numbers WHERE n < 99999
         ) INSERT INTO hmems (id, entity, attribute, value, valid_from, recalled_at, owner_webid, ontology)
         SELECT printf('00000000-0000-0000-0000-%012d', n), entity, attribute,
                value, valid_from, recalled_at, owner_webid, ontology
         FROM numbers CROSS JOIN hmems WHERE id = ?1",
        &[DbValue::Text(bulk.id.to_string())],
    )?;
    let mut tail = HMem::new_fixture("qa:%_Case:tail", "qa", serde_json::json!("tail"), owner);
    tail.observed_at = chrono::Utc::now() - chrono::Duration::days(1);
    insert_legacy(&store, &tail)?;
    let retained = ["qa:%_case:keep", "qa:X_Case:keep", "qa:%XCase:keep"];
    let vector = vec![0.2; hkask_storage::embedding_dim()];
    for entity in &retained {
        insert_legacy(
            &store,
            &HMem::new_fixture(*entity, "qa", serde_json::json!("keep"), owner),
        )?;
        store.store_embedding(entity, &vector, "test-model", Some("keep"))?;
    }
    for entity in [&bulk.entity, &tail.entity] {
        store.store_embedding(entity, &vector, "test-model", Some("delete"))?;
    }
    assert_eq!(store.h_mem_count()?, 100_001 + retained.len());
    assert_eq!(store.delete_h_mems_by_entity_prefix(prefix)?, 100_001);
    assert_eq!(store.h_mem_count()?, retained.len());
    for entity in [&bulk.entity, &tail.entity] {
        assert!(
            matches!(
                store.embedding.get(entity),
                Err(EmbeddingError::NotFound(_))
            ),
            "deleted entity {entity} must not retain an embedding"
        );
    }
    for entity in &retained {
        assert_eq!(
            store
                .h_mem_store
                .query_by_entity(&hkask_storage::EntityRef::from(*entity))?
                .len(),
            1
        );
        assert_eq!(
            store
                .embedding
                .get(&hkask_storage::EntityRef::from(*entity))?
                .passage_text
                .as_deref(),
            Some("keep")
        );
    }
    let vectors = store
        .h_mem_store
        .driver()
        .query("SELECT COUNT(*) FROM vec_embeddings", &[])?;
    assert_eq!(
        vectors
            .first()
            .ok_or_else(|| anyhow::anyhow!("missing count"))?
            .get(0)?
            .as_int()?,
        retained.len() as i64
    );
    assert_eq!(store.delete_h_mems_by_entity_prefix(prefix)?, 0);
    Ok(())
}

/// Literal deletion must not decode unrelated wildcard/case matches or
/// require a valid QA payload to clean a selected entity's references.
#[test]
fn prefix_deletion_uses_identities_not_decoded_memories() -> anyhow::Result<()> {
    for (prefix, unrelated) in [
        ("qa:%:", "qa:other:"),
        ("qa:_:", "qa:X:"),
        ("qa:Case:", "qa:case:"),
        ("qa:\\:", "qa:plain:"),
    ] {
        let store = test_store();
        let target = HMem::new_fixture(
            &format!("{prefix}target"),
            "qa",
            serde_json::json!("target"),
            WebID::new(),
        );
        let retained = HMem::new_fixture(unrelated, "qa", serde_json::json!("keep"), WebID::new());
        // Deliberately non-canonical keys (wildcards, case) seeded via the
        // raw-SQL legacy helper — same grandfathering as the query-cap
        // test.
        insert_legacy(&store, &target)?;
        insert_legacy(&store, &retained)?;
        let vector = vec![0.2; hkask_storage::embedding_dim()];
        store.store_embedding(&target.entity, &vector, "test-model", None)?;
        store.store_embedding(&retained.entity, &vector, "test-model", None)?;
        store
            .h_mem_store
            .driver()
            .execute("UPDATE hmems SET value = 'malformed JSON'", &[])?;
        assert_eq!(store.delete_h_mems_by_entity_prefix(prefix)?, 1);
        assert!(store.get_by_id(&target.id)?.is_none());
        assert!(matches!(
            store.embedding.get(&target.entity),
            Err(EmbeddingError::NotFound(_))
        ));
        assert!(store.embedding.get(&retained.entity).is_ok());
        assert_eq!(store.h_mem_count()?, 1);
    }
    Ok(())
}

/// Pin the periodic sweep: embeddings whose entity has no h_mem row
/// (broken join key) are removed — the backstop that also catches rows
/// predating the site-level cleanup (the 57 entity-ref orphans of the
/// 2026-09-09 therapy scan).
#[test]
fn delete_orphaned_embeddings_sweeps_entity_ref_orphans() {
    let store = test_store();
    // An embedding whose entity has no h_mem — the join key is broken.
    store
        .store_embedding(
            "goal:ghost",
            &vec![0.2; hkask_storage::embedding_dim()],
            "test-model",
            Some("ghost text"),
        )
        .expect("seed orphan embedding");

    let deleted = store.delete_orphaned_embeddings().expect("sweep succeeds");
    assert!(
        deleted >= 1,
        "sweep must remove the orphaned embedding rows, got {deleted}"
    );
    assert_eq!(
        store
            .embedding
            .get_all_by_prefix("goal:ghost")
            .expect("embeddings swept")
            .len(),
        0
    );
}

/// Passage-scoped deletion removes exactly the named passage's
/// text and vector; sibling passages of the same entity survive and
/// remain semantically retrievable; the entity's h_mems are untouched.
#[test]
fn passage_deletion_removes_only_the_named_passage() {
    let store = test_store();
    let webid = WebID::from_persona(b"tester");
    store_h_mem(&store, "thread:t09", "turn", "turn content", webid);
    let dim = hkask_storage::embedding_dim();
    let one_hot = |index: usize| {
        let mut vector = vec![0.0; dim];
        vector[index % dim] = 1.0;
        vector
    };
    let alpha = one_hot(0);
    let beta = one_hot(1);
    let gamma = one_hot(2);

    store
        .store_embedding("thread:t09", &alpha, "test-model", Some("alpha passage"))
        .expect("seed alpha");
    store
        .store_embedding("thread:t09", &beta, "test-model", Some("beta passage"))
        .expect("seed beta");
    store
        .store_embedding("thread:t09", &gamma, "test-model", Some("gamma passage"))
        .expect("seed gamma");
    assert_eq!(store.embedding_count().expect("count"), 3);

    // Delete only the middle passage.
    let deleted = store
        .delete_embeddings_by_entity_passages("thread:t09", &["beta passage".to_string()])
        .expect("delete passage");
    assert_eq!(deleted, 1, "exactly the named passage's row is deleted");
    assert_eq!(store.embedding_count().expect("count"), 2);

    // The deleted passage is no longer retrievable.
    let hits = store
        .search_similar(&beta, 3, "test-model", None)
        .expect("search");
    assert!(
        hits.results
            .iter()
            .all(|hit| hit.embedding.passage_text.as_deref() != Some("beta passage")),
        "the deleted passage must not be retrievable"
    );

    // The siblings are the nearest matches for their own vectors.
    for (vector, name) in [(&alpha, "alpha passage"), (&gamma, "gamma passage")] {
        let hits = store
            .search_similar(vector, 1, "test-model", None)
            .expect("search");
        assert_eq!(
            hits.results[0].embedding.passage_text.as_deref(),
            Some(name),
            "the surviving sibling must remain semantically retrievable"
        );
    }

    // The entity's h_mems survive — passage deletion is not entity
    // deletion, and the surviving embeddings are not orphans.
    let h_mems = store.query_deduped("thread:t09").expect("query");
    assert!(!h_mems.is_empty(), "the entity's h_mems must survive");
    assert_eq!(
        store.delete_orphaned_embeddings().expect("orphan sweep"),
        0,
        "surviving passages with a live entity are not orphans"
    );
}

/// Control: a NULL-passage legacy row survives a passage-listed
/// deletion (the caller decides what is covered — a NULL passage is
/// never in the list), and deleting an unlisted passage's text deletes
/// nothing.
#[test]
fn passage_deletion_spares_null_passage_and_unlisted_entities() {
    let store = test_store();
    let webid = WebID::from_persona(b"tester");
    store_h_mem(&store, "thread:t09b", "turn", "turn content", webid);
    let dim = hkask_storage::embedding_dim();
    let vector = vec![0.5; dim];

    store
        .store_embedding(
            "thread:t09b",
            &vector,
            "test-model",
            Some("covered passage"),
        )
        .expect("seed covered");
    store
        .store_embedding("thread:t09b", &vector, "test-model", None)
        .expect("seed legacy NULL-passage row");
    assert_eq!(store.embedding_count().expect("count"), 2);

    // Deleting a passage from a DIFFERENT entity removes nothing here.
    assert_eq!(
        store
            .delete_embeddings_by_entity_passages("thread:other", &["covered passage".to_string()])
            .expect("delete other entity"),
        0
    );
    // Deleting the named passage spares the NULL-passage legacy row.
    assert_eq!(
        store
            .delete_embeddings_by_entity_passages("thread:t09b", &["covered passage".to_string()])
            .expect("delete covered"),
        1
    );
    assert_eq!(store.embedding_count().expect("count"), 1);
    let hits = store
        .search_similar(&vector, 1, "test-model", None)
        .expect("search");
    assert_eq!(
        hits.results[0].embedding.passage_text, None,
        "the NULL-passage legacy row must survive"
    );
}

// ── compute_centroid ─────────────────────────────────────────────

#[test]
fn compute_centroid_averages_prefix_embeddings_and_stores() {
    let store = test_store();
    let dim = hkask_storage::embedding_dim();
    let flat = |x: f32| vec![x; dim];
    store
        .store_embedding("style:test:chunk:1", &flat(0.2), "m", None)
        .expect("seed 1");
    store
        .store_embedding("style:test:chunk:2", &flat(0.4), "m", None)
        .expect("seed 2");
    store
        .store_embedding("style:test:chunk:3", &flat(0.6), "m", None)
        .expect("seed 3");
    // Off-prefix embeddings must not count toward the mean.
    store
        .store_embedding("other:chunk:1", &flat(-0.9), "m", None)
        .expect("seed off-prefix");

    let result = store
        .compute_centroid(
            "style:test:",
            "style:test:centroid",
            dim,
            Some("style:test:centroid"),
            Some("m"),
        )
        .expect("centroid");

    assert_eq!(result.passage_count, 3);
    assert!(result.stored);
    for value in &result.centroid {
        assert!(
            (value - 0.4).abs() < 0.02,
            "mean of 0.2/0.4/0.6 is ~0.4 (within int8 quantum), got {value}"
        );
    }

    // Idempotency: the stored centroid is excluded from its own
    // recomputation, so the passage count stays at the seeded set.
    let again = store
        .compute_centroid(
            "style:test:",
            "style:test:centroid",
            dim,
            Some("style:test:centroid"),
            Some("m"),
        )
        .expect("recompute");
    assert_eq!(
        again.passage_count, 3,
        "a stored centroid must never fold into its own successor"
    );
    for value in &again.centroid {
        assert!((value - 0.4).abs() < 0.02);
    }
}

#[test]
fn compute_centroid_excludes_rule_refs() {
    let store = test_store();
    let dim = hkask_storage::embedding_dim();
    store
        .store_embedding("style:test:chunk:1", &vec![0.5; dim], "m", None)
        .expect("seed passage");
    store
        .store_embedding("style:test:rule:1", &vec![-0.9; dim], "m", None)
        .expect("seed rule");

    let result = store
        .compute_centroid("style:test:", "style:test:centroid", dim, None, None)
        .expect("centroid");
    assert_eq!(result.passage_count, 1, "rule refs must be excluded");
    assert!(!result.stored, "no store_as → nothing stored");
    for value in &result.centroid {
        assert!(
            (value - 0.5).abs() < 0.02,
            "rule ref must not skew the mean, got {value}"
        );
    }
}

#[test]
fn compute_centroid_store_as_without_model_does_not_store() {
    let store = test_store();
    let dim = hkask_storage::embedding_dim();
    store
        .store_embedding("style:test:chunk:1", &vec![0.5; dim], "m", None)
        .expect("seed passage");
    let result = store
        .compute_centroid(
            "style:test:",
            "style:test:centroid",
            dim,
            Some("style:test:centroid"),
            None,
        )
        .expect("centroid");
    assert_eq!(result.passage_count, 1);
    assert!(
        !result.stored,
        "store_as without a model name must not store"
    );
}

/// expect: "Selected refs contribute once, without duplicating or altering source embeddings." [P3]
#[test]
fn compute_centroid_for_refs_math_and_exclusions() {
    let store = test_store();
    let dim = hkask_storage::embedding_dim();
    let first: Vec<f32> = (0..dim)
        .map(|i| -0.5 + (i as f32 / dim as f32) * 0.5)
        .collect();
    let second: Vec<f32> = first.iter().map(|v| v + 0.4).collect();
    for (entity_ref, vector) in [
        ("corpus:first", first),
        ("other:second", second),
        ("corpus:unselected", vec![-0.9; dim]),
        ("style:test:rule:1", vec![-0.9; dim]),
        ("style:test:centroid", vec![-0.9; dim]),
    ] {
        store
            .store_embedding(entity_ref, &vector, "m", None)
            .expect("seed");
    }
    let stored_first = store
        .embedding
        .get(&hkask_storage::EntityRef::from("corpus:first"))
        .expect("stored first")
        .vector;
    let stored_second = store
        .embedding
        .get(&hkask_storage::EntityRef::from("other:second"))
        .expect("stored second")
        .vector;
    let expected_centroid: Vec<f32> = stored_first
        .iter()
        .zip(&stored_second)
        .map(|(a, b)| (a + b) / 2.0)
        .collect();
    let refs: Vec<String> = [
        "corpus:first",
        "other:second",
        "corpus:first",
        "style:test:rule:1",
        "style:test:centroid",
        "style:test:hopper:centroid",
        "excluded:missing",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    for _ in 0..2 {
        let result = store
            .compute_centroid_for_refs(
                &refs,
                "excluded:missing",
                dim,
                Some("style:test:hopper:centroid"),
                Some("m"),
            )
            .expect("selected centroid");
        assert_eq!(result.passage_count, 2);
        assert!(result.stored);
        for (actual, expected) in result.centroid.iter().zip(&expected_centroid) {
            assert!(
                (actual - expected).abs() < 1e-6,
                "centroid mismatch: got {actual}, expected {expected}"
            );
        }
        assert_eq!(store.embedding_count().expect("count"), 6);
    }
    assert_eq!(
        store
            .embedding
            .get(&hkask_storage::EntityRef::from("corpus:first"))
            .expect("original")
            .vector,
        stored_first
    );
    assert_eq!(
        store
            .embedding
            .get(&hkask_storage::EntityRef::from("other:second"))
            .expect("original")
            .vector,
        stored_second
    );
    let prefix = store.compute_centroid("style:test:", "style:test:centroid", dim, None, None);
    assert!(matches!(
        prefix,
        Err(MemoryStoreError::NoEmbeddingsForCentroid(_))
    ));
}

/// expect: "A missing selected passage or invalid dimension cannot silently produce a partial centroid." [P3]
#[test]
fn compute_centroid_for_refs_rejects_missing_empty_and_wrong_dimension() {
    let store = test_store();
    let dim = hkask_storage::embedding_dim();
    store
        .store_embedding("corpus:present", &vec![2.0; dim], "m", None)
        .expect("seed");
    let refs = vec!["corpus:present".into(), "corpus:missing".into()];
    let error = store
        .compute_centroid_for_refs(
            &refs,
            "style:test:centroid",
            dim,
            Some("style:test:centroid"),
            Some("m"),
        )
        .expect_err("missing ref");
    assert!(matches!(
        error,
        MemoryStoreError::Embedding(EmbeddingError::NotFound(_))
    ));
    assert_eq!(store.embedding_count().expect("count"), 1);
    for refs in [
        Vec::new(),
        vec![
            "style:test:rule:absent".into(),
            "style:test:centroid".into(),
        ],
    ] {
        assert!(matches!(
            store.compute_centroid_for_refs(&refs, "style:test:centroid", dim, None, None),
            Err(MemoryStoreError::NoEmbeddingsForCentroid(_))
        ));
    }
    assert!(matches!(
        store.compute_centroid_for_refs(&["corpus:present".into()], "", dim + 1, None, None),
        Err(MemoryStoreError::Embedding(
            EmbeddingError::DimensionMismatch { .. }
        ))
    ));
}

/// expect: "A failed centroid INSERT preserves the previous value and its KNN index." [P3]
#[test]
fn compute_centroid_insert_failure_preserves_original() -> anyhow::Result<()> {
    for trigger in [
        // Fail the metadata INSERT after replacement has deleted the old rows.
        "CREATE TRIGGER fail_centroid_insert BEFORE INSERT ON embeddings
         WHEN NEW.entity_ref = 'style:test:hopper:centroid'
         BEGIN SELECT RAISE(FAIL, 'forced centroid INSERT failure'); END;",
        // Occupy the new rowid so the subsequent vec INSERT actually fails.
        "CREATE TRIGGER fail_centroid_vec_insert AFTER INSERT ON embeddings
         WHEN NEW.entity_ref = 'style:test:hopper:centroid'
         BEGIN INSERT INTO vec_embeddings (rowid, embedding)
             VALUES (NEW.rowid, vec_quantize_int8(NEW.vector, 'unit')); END;",
    ] {
        let driver = SqliteDriver::in_memory_driver();
        let dim = hkask_storage::embedding_dim();
        let store = MemoryStore::new(
            hkask_storage::HMemStore::from_driver(Arc::clone(&driver)),
            hkask_storage::EmbeddingStore::from_driver(Arc::clone(&driver), dim)?,
        );
        let destination = "style:test:hopper:centroid";
        let source = vec![0.6; dim];
        let original = vec![0.3; dim];
        let source_id = store.store_embedding("corpus:source", &source, "m", Some("source"))?;
        let original_id = store.store_embedding(destination, &original, "old", Some("original"))?;
        let stored_source = store
            .embedding
            .get(&hkask_storage::EntityRef::from("corpus:source"))?
            .vector;
        let stored_original = store
            .embedding
            .get(&hkask_storage::EntityRef::from(destination))?
            .vector;
        let pool = driver.sqlite_pool().expect("SQLite pool");
        pool.get()?.execute_batch(trigger)?;

        let error = store
            .compute_centroid_for_refs(
                &["corpus:source".into()],
                destination,
                dim,
                Some(destination),
                Some("new"),
            )
            .expect_err("forced INSERT must fail");
        assert!(
            matches!(
                error,
                MemoryStoreError::Embedding(EmbeddingError::Storage(_))
            ),
            "{error}"
        );
        let retained = store
            .embedding
            .get(&hkask_storage::EntityRef::from(destination))?;
        assert_eq!(retained.id, original_id);
        assert_eq!(retained.vector, stored_original);
        assert_eq!(retained.model, "old");
        assert_eq!(retained.passage_text.as_deref(), Some("original"));
        assert_eq!(store.embedding_count()?, 2);
        assert_eq!(
            store
                .embedding
                .get(&hkask_storage::EntityRef::from("corpus:source"))?
                .id,
            source_id
        );
        assert_eq!(
            store
                .embedding
                .get(&hkask_storage::EntityRef::from("corpus:source"))?
                .vector,
            stored_source
        );
        let nearest = store.search_similar(&original, 1, "old", None)?;
        let nearest = nearest
            .results
            .first()
            .expect("old centroid remains indexed");
        assert_eq!(nearest.embedding.id, original_id);
        assert!(nearest.distance < 1e-4, "got distance {}", nearest.distance);
        let vectors: i64 =
            pool.get()?
                .query_row("SELECT COUNT(*) FROM vec_embeddings", [], |row| row.get(0))?;
        assert_eq!(vectors, 2, "rollback must also remove any new index row");
    }
    Ok(())
}

/// expect: "Concurrent recomputations leave one centroid without copying source embeddings." [P3]
#[test]
fn compute_centroid_concurrently_keeps_one_destination() -> anyhow::Result<()> {
    let store = Arc::new(test_store());
    let dim = hkask_storage::embedding_dim();
    let destination = "style:test:hopper:centroid";
    let source = vec![0.5; dim];
    let source_id = store.store_embedding("corpus:source", &source, "m", Some("source"))?;
    let stored_source = store
        .embedding
        .get(&hkask_storage::EntityRef::from("corpus:source"))?
        .vector;
    // Ordinary embedding writes must still append, including old duplicate destinations.
    store.store_embedding(destination, &vec![0.0; dim], "old", None)?;
    store.store_embedding(destination, &vec![0.2; dim], "old", None)?;
    assert_eq!(store.embedding_count()?, 3);
    let barrier = std::sync::Barrier::new(8);
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..8)
            .map(|_| {
                scope.spawn(|| {
                    barrier.wait();
                    for _ in 0..4 {
                        let result = store.compute_centroid_for_refs(
                            &["corpus:source".into(), "corpus:source".into()],
                            destination,
                            dim,
                            Some(destination),
                            Some("new"),
                        )?;
                        assert!(result.stored);
                        assert_eq!(result.passage_count, 1);
                        assert_eq!(result.centroid, stored_source);
                    }
                    Ok::<_, MemoryStoreError>(())
                })
            })
            .collect();
        for handle in handles {
            handle.join().expect("centroid worker")?;
        }
        Ok::<_, MemoryStoreError>(())
    })?;
    assert_eq!(store.embeddings_by_prefix(destination)?.len(), 1);
    assert_eq!(store.embedding_count()?, 2);
    for (actual, expected) in store
        .embedding
        .get(&hkask_storage::EntityRef::from(destination))?
        .vector
        .iter()
        .zip(&stored_source)
    {
        assert!(
            (actual - expected).abs() < 0.02,
            "stored centroid drifted beyond int8 quantum: got {actual}, expected {expected}"
        );
    }
    assert_eq!(
        store
            .embedding
            .get(&hkask_storage::EntityRef::from("corpus:source"))?
            .id,
        source_id
    );
    assert_eq!(
        store
            .embedding
            .get(&hkask_storage::EntityRef::from("corpus:source"))?
            .vector,
        stored_source
    );
    assert_eq!(
        store.search_similar(&source, 10, "m", None)?.results.len(),
        1,
        "the source row remains indexed under its model"
    );
    assert_eq!(
        store
            .search_similar(&source, 10, "new", None)?
            .results
            .len(),
        1,
        "the recomputed centroid remains indexed under its model"
    );
    Ok(())
}

#[test]
fn compute_centroid_empty_prefix_set_errors() {
    let store = test_store();
    let dim = hkask_storage::embedding_dim();
    let error = store
        .compute_centroid("style:absent:", "style:absent:centroid", dim, None, None)
        .expect_err("no embeddings under prefix");
    assert!(
        matches!(error, MemoryStoreError::NoEmbeddingsForCentroid(ref prefix) if prefix == "style:absent:"),
        "wrong error: {error:?}"
    );
}

/// mcp-tool-review CU-14 pin: the exact-entity read and delete touch one
/// entity. A sibling whose key begins with it is neither returned nor
/// deleted (the prefix forms return and delete both), and the emptied
/// entity's embedding goes with its rows while the sibling's stays.
#[test]
fn exact_entity_read_and_delete_leave_prefix_siblings_alone() -> anyhow::Result<()> {
    let store = test_store();
    let owner = hkask_types::WebID::new();
    for (entity, text) in [("curator:thread:a", "one"), ("curator:thread:ab", "two")] {
        store.store(HMem::new_fixture(
            entity,
            "chunk:1:0",
            serde_json::json!(text),
            owner,
        ))?;
        let mut vector = vec![0.0f32; hkask_storage::embedding_dim()];
        vector[0] = 1.0;
        store.store_embedding(entity, &vector, "test-model", Some(text))?;
    }

    assert_eq!(store.h_mems_by_entity_prefix("curator:thread:a")?.len(), 2);
    let exact = store.h_mems_by_entity("curator:thread:a")?;
    assert_eq!(exact.len(), 1);
    assert_eq!(exact[0].entity, "curator:thread:a");

    assert_eq!(store.delete_h_mems_by_entity("curator:thread:a")?, 1);
    assert!(store.h_mems_by_entity("curator:thread:a")?.is_empty());
    assert!(!store.has_embedding_for_passage("curator:thread:a", "one")?);
    assert_eq!(store.h_mems_by_entity("curator:thread:ab")?.len(), 1);
    assert!(store.has_embedding_for_passage("curator:thread:ab", "two")?);
    assert_eq!(store.delete_h_mems_by_entity("curator:thread:a")?, 0);
    Ok(())
}
/// The entity_ref invariant: an embedding's `entity_ref` must name the
/// h_mem whose `entity` it vectorizes. Recall hydrates KNN hits by
/// joining on this string; a drift between the two stores would make
/// recall silently return nothing or the wrong passage. There is no
/// foreign key — this test is the named pin.
#[test]
fn entity_ref_joins_embedding_to_its_own_h_mem() -> anyhow::Result<()> {
    let store = test_store();
    let dim = hkask_storage::embedding_dim();
    let entities = ["thread:join-a", "thread:join-b"];
    for (index, entity) in entities.iter().enumerate() {
        let mut vector = vec![0.0f32; dim];
        vector[index] = 1.0;
        store.store(hkask_storage::HMem::new_fixture(
            *entity,
            "note",
            serde_json::json!(format!("join-passage-{index}")),
            WebID::new(),
        ))?;
        store.store_embedding(entity, &vector, "test-model", None)?;
    }
    for (index, entity) in entities.iter().enumerate() {
        let mut query = vec![0.0f32; dim];
        query[index] = 1.0;
        let hits = store.search_similar(&query, 1, "test-model", None)?;
        assert_eq!(hits.results.len(), 1, "one nearest neighbour expected");
        let hit_entity = hits.results[0].embedding.entity_ref.as_str();
        assert_eq!(
            hit_entity, *entity,
            "KNN hit must name the embedding's own entity_ref"
        );
        let rows = store.h_mems_by_entity(hit_entity)?;
        assert_eq!(
            rows.len(),
            1,
            "entity_ref must resolve to exactly one h_mem"
        );
        assert_eq!(rows[0].entity, hit_entity);
    }
    Ok(())
}

#[test]
fn delete_h_mem_if_present_consumes_once() -> anyhow::Result<()> {
    let store = test_store();
    let h_mem = HMem::new_fixture(
        "knowledge:test",
        "fact",
        serde_json::json!("v"),
        WebID::new(),
    );
    let id = h_mem.id;
    store.store(h_mem)?;

    assert!(
        store.delete_h_mem_if_present(&id)?,
        "the first delete consumes the row"
    );
    assert!(
        !store.delete_h_mem_if_present(&id)?,
        "a concurrent revision that already consumed the row gets false"
    );
    assert!(store.get_by_id(&id)?.is_none());
    Ok(())
}
