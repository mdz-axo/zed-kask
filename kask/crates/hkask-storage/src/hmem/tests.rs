use super::*;
use crate::database::sqlite::SqliteDriver;

#[test]
fn new_h_mem_starts_at_neutral_confidence() {
    let h_mem = HMem::new(
        "curator:thread:t",
        "turn",
        serde_json::json!("text"),
        WebID::new(),
    );
    assert_eq!(h_mem.confidence, Confidence::neutral());
}

#[test]
fn insert_refuses_a_non_canonical_entity_key() {
    let store = HMemStore::from_driver(SqliteDriver::in_memory_driver());
    let h_mem = HMem::new("Bad Key", "fact", serde_json::json!("x"), WebID::new())
        .with_ontology(HMemOntology::state("bibo:Note", Vec::new(), "test"));
    assert!(matches!(
        store.insert(&h_mem),
        Err(HMemError::InvalidEntityKey { .. })
    ));
    assert!(matches!(
        store.insert_batch_atomic(&[h_mem]),
        Err(HMemError::InvalidEntityKey { .. })
    ));
}

/// Seed a deliberately non-canonical legacy row through raw SQL: HMemStore
/// refuses new non-canonical keys (MI-2), but prefix/read/update paths
/// must keep handling grandfathered rows.
fn insert_legacy(store: &HMemStore, h_mem: &HMem) -> Result<(), HMemError> {
    store.driver().execute(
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

/// Write invariant 7: an untagged h_mem never reaches storage. The store
/// refuses it before SQL, naming the row it refused.
#[test]
fn insert_refuses_an_untagged_h_mem() -> anyhow::Result<()> {
    let store = HMemStore::from_driver(SqliteDriver::in_memory_driver());
    let owner = WebID::new();
    let refused = |h_mem: &HMem| match store.insert(h_mem) {
        Err(HMemError::Untagged { entity, attribute }) => format!("{entity}:{attribute}"),
        other => panic!("an untagged write must be refused with Untagged, got {other:?}"),
    };

    assert_eq!(
        refused(&HMem::new(
            "curator:thread:none",
            "turn",
            serde_json::json!(1),
            owner,
        )),
        "curator:thread:none:turn"
    );
    assert_eq!(
        refused(
            &HMem::new("curator:thread:empty", "turn", serde_json::json!(1), owner,)
                .with_ontology(HMemOntology::default())
        ),
        "curator:thread:empty:turn"
    );

    store.insert(
        &HMem::new("curator:thread:tagged", "turn", serde_json::json!(1), owner)
            .with_ontology(HMemOntology::state("bibo:Note", Vec::new(), "test")),
    )?;
    assert_eq!(store.max_rowid()?, 1);
    Ok(())
}

/// The database is the second layer: a raw INSERT that bypasses
/// `HMemStore` is refused by the `hmems.ontology` CHECK constraint.
#[test]
fn schema_check_refuses_untagged_rows() -> anyhow::Result<()> {
    let store = HMemStore::from_driver(SqliteDriver::in_memory_driver());
    let insert = |id: usize, ontology: Option<&str>| {
        store.driver().execute(
            &format!(
                "INSERT INTO hmems (id, entity, attribute, value, valid_from, owner_webid, ontology) \
                 VALUES ('id-{id}', 'e', 'a', '1', '2026-01-01T00:00:00Z', 'w', ?1)"
            ),
            &[ontology.map_or(DbValue::Null, |value: &str| {
                DbValue::Text(value.to_string())
            })],
        )
    };
    let tagged = r#"{"dc_type":"bibo:Note","dc_source":"test"}"#;
    assert!(insert(0, Some(tagged)).is_ok(), "a tagged row is admitted");

    for (id, ontology) in [
        (1, None),
        (2, Some("null")),
        (3, Some("not json")),
        (4, Some("{}")),
        (6, Some(r#"{"dc_type":"","dc_source":"test"}"#)),
        (7, Some(r#"{"dc_type":"bibo:Note"}"#)),
    ] {
        assert!(
            insert(id, ontology).is_err(),
            "the CHECK constraint must refuse ontology {ontology:?}"
        );
    }
    Ok(())
}

/// The prefix reads are LITERAL, not LIKE: `_` and `%` are ordinary
/// characters. The pre-fix split (listing LIKE, deletion literal) made
/// the purge preview over-report what a delete removes — an entity key
/// like `skill_use_issue:` wildcard-matched `skillXuseXissue:` rows.
/// The spare predicate must be in SQL before the page limit: a
/// recently-recalled row that sorts first must not hide an older
/// prunable row behind the cap.
#[test]
fn prunable_queries_filter_spared_rows_before_the_limit() -> anyhow::Result<()> {
    let store = HMemStore::from_driver(SqliteDriver::in_memory_driver());
    let now = chrono::Utc::now();
    let old = now - chrono::Duration::days(100);
    let owner = WebID::new();

    let mut spared =
        HMem::new_fixture("curator:thread:spared", "note", serde_json::json!(1), owner);
    spared.observed_at = old - chrono::Duration::days(1);
    spared.recalled_at = now;
    let mut prunable = HMem::new_fixture(
        "curator:thread:prunable",
        "note",
        serde_json::json!(2),
        owner,
    );
    prunable.observed_at = old;
    prunable.recalled_at = old;
    store.insert(&spared)?;
    store.insert(&prunable)?;

    let cutoff = now - chrono::Duration::days(50);
    let spare_cutoff = now - chrono::Duration::days(30);
    let unfiltered = store.query_older_than(&cutoff, 1)?;
    assert_eq!(
        unfiltered[0].id, spared.id,
        "the fixture must reproduce the starvation ordering"
    );

    let page = store.query_prunable_older_than(&cutoff, &spare_cutoff, 1)?;
    assert_eq!(page.len(), 1);
    assert_eq!(page[0].id, prunable.id);
    assert_eq!(store.count_spared_older_than(&cutoff, &spare_cutoff)?, 1);

    let prefix_page = store.query_prunable_older_than_in_prefixes(
        &cutoff,
        &["curator:thread:"],
        &spare_cutoff,
        1,
    )?;
    assert_eq!(prefix_page.len(), 1);
    assert_eq!(prefix_page[0].id, prunable.id);
    assert_eq!(
        store.count_spared_older_than_in_prefixes(&cutoff, &["curator:thread:"], &spare_cutoff)?,
        1
    );
    Ok(())
}

#[test]
fn entity_prefix_reads_are_literal_not_like_wildcards() -> anyhow::Result<()> {
    let store = HMemStore::from_driver(SqliteDriver::in_memory_driver());
    store.insert(&HMem::new_fixture(
        "skill_use_issue:a",
        "note",
        serde_json::json!(1),
        WebID::new(),
    ))?;
    store.insert(&HMem::new_fixture(
        "skillxusexissue:b",
        "note",
        serde_json::json!(2),
        WebID::new(),
    ))?;
    let listed = store.query_by_entity_prefix("skill_use_issue:", 10)?;
    assert_eq!(listed.len(), 1, "literal prefix: no wildcard expansion");
    assert_eq!(listed[0].entity, "skill_use_issue:a");
    assert_eq!(store.count_by_entity_prefix("skill_use_issue:")?, 1);
    // The since-variant shares the literal predicate.
    let since =
        store.query_by_entity_prefix_since("skill_use_issue:", "1970-01-01T00:00:00+00:00", 10)?;
    assert_eq!(since.len(), 1, "the since-variant stays literal too");
    Ok(())
}

/// A page boundary inside a run of equal `valid_from` values must resume
/// inside the tie: a bare timestamp cursor re-reads the page and then
/// advances past the remaining tied rows.
#[test]
fn keyset_prefix_scan_resumes_inside_timestamp_ties() -> anyhow::Result<()> {
    let store = HMemStore::from_driver(SqliteDriver::in_memory_driver());
    let observed_at = DateTime::parse_from_rfc3339("2000-01-02T00:00:00+00:00")
        .expect("timestamp")
        .with_timezone(&Utc);
    let mut ids = Vec::new();
    for index in 0..5 {
        let mut row = HMem::new_fixture(
            "bulk:tie",
            &format!("fact{index}"),
            serde_json::json!(index),
            WebID::new(),
        );
        row.observed_at = observed_at;
        ids.push(row.id.to_string());
        store.insert(&row)?;
    }
    ids.sort();

    let mut seen = Vec::new();
    let mut cursor: Option<(String, String)> = None;
    loop {
        let page = store.query_by_entity_prefix_keyset(
            "bulk:tie",
            cursor
                .as_ref()
                .map(|(valid_from, id)| (valid_from.as_str(), id.as_str())),
            2,
        )?;
        let page_len = page.len();
        if let Some(last) = page.last() {
            cursor = Some((last.observed_at.to_rfc3339(), last.id.to_string()));
        }
        seen.extend(page.into_iter().map(|row| row.id.to_string()));
        if page_len < 2 {
            break;
        }
    }
    assert_eq!(
        seen, ids,
        "every tied row is returned exactly once, in keyset order"
    );
    Ok(())
}

#[test]
fn malformed_ontology_and_visibility_degrade_readably_instead_of_failing_recall()
-> anyhow::Result<()> {
    let store = HMemStore::from_driver(SqliteDriver::in_memory_driver());
    let row = HMem::new_fixture(
        "corrupt:meta",
        "fact",
        serde_json::json!("still readable"),
        WebID::new(),
    );
    store.insert(&row)?;
    store.driver().execute(
        "UPDATE hmems SET ontology = ?1, visibility = ?2, perspective = ?3 WHERE id = ?4",
        &[
            DbValue::Text(r#"{"dc_type":"x","dc_source":"y","dc_subject":123}"#.to_string()),
            DbValue::Text("weird".to_string()),
            DbValue::Text("not-a-webid".to_string()),
            DbValue::Text(row.id.to_string()),
        ],
    )?;
    let loaded = store.query_by_entity(&EntityRef::new("corrupt:meta"))?;
    assert_eq!(loaded.len(), 1);
    assert_eq!(loaded[0].value, serde_json::json!("still readable"));
    assert_eq!(loaded[0].ontology, None);
    assert_eq!(loaded[0].access.visibility, Visibility::Private);
    assert_eq!(loaded[0].access.perspective, None);
    Ok(())
}

/// CU-26: the tight successor bound. ASCII increments stay ASCII,
/// continuation-byte increments stay valid UTF-8, and the two bytes whose
/// successors are never valid UTF-8 bytes (0x7F -> 0x80, 0xBF -> 0xC0)
/// return None — the documented fallback to the literal substr
/// predicate. The empty prefix has no last byte: None.
#[test]
fn prefix_successor_increments_or_falls_back() {
    assert_eq!(HMemStore::prefix_successor("ab"), Some("ac".to_string()));
    assert_eq!(HMemStore::prefix_successor("a"), Some("b".to_string()));
    assert_eq!(HMemStore::prefix_successor("az"), Some("a{".to_string()));
    assert_eq!(
        HMemStore::prefix_successor("\u{00E9}"),
        Some("\u{00EA}".to_string())
    );
    // U+007F (DEL, one byte 0x7F) and U+00BF (0xC2 0xBF) are the
    // fallback triggers; the empty prefix has no last byte.
    assert_eq!(HMemStore::prefix_successor("a\u{007F}"), None);
    assert_eq!(HMemStore::prefix_successor("\u{00BF}"), None);
    assert_eq!(HMemStore::prefix_successor(""), None);
}

/// CU-26 equivalence pin (written before the range rewrite, run on the
/// substr form first, then re-run on the range form): the prefix read
/// returns EXACTLY the prefix set — the boundary neighbors "a" and "ac"
/// never leak in, and a prefix containing DEL (0x7F, whose successor
/// byte 0x80 is not valid UTF-8, the fallback trigger) still matches
/// literally. The delete removes exactly that set and nothing else.
#[test]
fn prefix_boundary_set_is_exact_across_query_count_and_delete() -> anyhow::Result<()> {
    let store = HMemStore::from_driver(SqliteDriver::in_memory_driver());
    let entities = ["a", "ab", "abc", "ab:x", "ab\u{007F}", "ac", "b"];
    for (index, entity) in entities.iter().enumerate() {
        let h_mem = HMem::new_fixture(
            *entity,
            &format!("fact{index}"),
            serde_json::json!(index),
            WebID::new(),
        );
        if entity.contains('\u{007F}') {
            // DEL is outside the canonical charset; seed the legacy
            // boundary case through raw SQL (grandfathered row).
            insert_legacy(&store, &h_mem)?;
        } else {
            store.insert(&h_mem)?;
        }
    }
    let expected: Vec<&str> = vec!["ab", "abc", "ab:x", "ab\u{007F}"];

    let listed = store.query_by_entity_prefix("ab", 10)?;
    let mut got: Vec<String> = listed.iter().map(|h| h.entity.to_string()).collect();
    got.sort();
    let mut want: Vec<String> = expected
        .iter()
        .map(std::string::ToString::to_string)
        .collect();
    want.sort();
    assert_eq!(got, want, "the prefix set is exact — no boundary leak");
    assert_eq!(store.count_by_entity_prefix("ab")?, expected.len());

    let since = store.query_by_entity_prefix_since("ab", "1970-01-01T00:00:00+00:00", 10)?;
    assert_eq!(
        since.len(),
        expected.len(),
        "the since-variant matches the same set"
    );

    let (removed_count, removed) = store.delete_by_entity_prefix_with_entities("ab")?;
    let mut removed_entities: Vec<String> = removed.into_iter().collect();
    removed_entities.sort();
    let mut sorted_want = want.clone();
    sorted_want.sort();
    assert_eq!(
        removed_entities, sorted_want,
        "the prefix delete removes exactly the prefix set"
    );
    assert_eq!(
        removed_count,
        expected.len(),
        "the returned row count matches the removed set"
    );
    let survivors = store.query_all(100)?;
    let mut survivor_entities: Vec<String> =
        survivors.iter().map(|h| h.entity.to_string()).collect();
    survivor_entities.sort();
    let mut remaining: Vec<String> = ["a", "ac", "b"]
        .iter()
        .map(std::string::ToString::to_string)
        .collect();
    remaining.sort();
    assert_eq!(
        survivor_entities, remaining,
        "nothing outside the prefix was touched"
    );
    Ok(())
}

/// The provenance tier round-trips through the store, and the default
/// is the ceiling's fail-safe direction: an unstamped `HMem::new`
/// reads as `model_inference`, never `tool_observed` (R5 — a
/// model-synthesized memory never retrieves as tool-observed).
#[test]
fn provenance_round_trips_and_defaults_to_model_inference() -> anyhow::Result<()> {
    let store = HMemStore::from_driver(SqliteDriver::in_memory_driver());
    let unstamped = HMem::new_fixture(
        "company:a",
        "lesson",
        serde_json::json!("mix shift"),
        WebID::new(),
    );
    let stamped = HMem::new_fixture(
        "curator:goal:1",
        "current",
        serde_json::json!({"achieved": true}),
        WebID::new(),
    )
    .with_provenance(Provenance::ToolObserved);
    assert_eq!(unstamped.provenance, Provenance::ModelInference);
    store.insert(&unstamped)?;
    store.insert(&stamped)?;
    assert_eq!(
        store.get_by_id(&unstamped.id)?.expect("stored").provenance,
        Provenance::ModelInference
    );
    assert_eq!(
        store.get_by_id(&stamped.id)?.expect("stored").provenance,
        Provenance::ToolObserved
    );
    Ok(())
}

/// A stored tier outside the closed set reads as `model_inference` —
/// fail-safe down, never up (a corrupted or future tier must not
/// surface as tool-observed).
#[test]
fn unknown_stored_tier_reads_as_model_inference() {
    assert_eq!(
        Provenance::parse_stored("tool_observed"),
        Provenance::ToolObserved
    );
    assert_eq!(
        Provenance::parse_stored("model_inference"),
        Provenance::ModelInference
    );
    assert_eq!(
        Provenance::parse_stored("future_tier"),
        Provenance::ModelInference
    );
    assert_eq!(Provenance::parse_stored(""), Provenance::ModelInference);
}

/// FR-4's mark round-trips through the store, and the default is the
/// unmarked leg: an `HMem::new` reads back `PublicProvider`, while an
/// ingest path's `PrivateInference` stamp survives the round trip.
#[test]
fn inference_mark_round_trips_and_defaults_to_public_provider() -> anyhow::Result<()> {
    let store = HMemStore::from_driver(SqliteDriver::in_memory_driver());
    let unmarked = HMem::new_fixture(
        "company:a",
        "lesson",
        serde_json::json!("mix shift"),
        WebID::new(),
    );
    let marked = HMem::new_fixture(
        "curator:goal:1",
        "current",
        serde_json::json!({"achieved": true}),
        WebID::new(),
    )
    .with_inference_provenance(InferenceProvenance::PrivateInference);
    assert_eq!(
        unmarked.inference_provenance,
        InferenceProvenance::PublicProvider
    );
    store.insert(&unmarked)?;
    store.insert(&marked)?;
    assert_eq!(
        store
            .get_by_id(&unmarked.id)?
            .expect("stored")
            .inference_provenance,
        InferenceProvenance::PublicProvider
    );
    assert_eq!(
        store
            .get_by_id(&marked.id)?
            .expect("stored")
            .inference_provenance,
        InferenceProvenance::PrivateInference
    );
    Ok(())
}

/// A value/confidence update carries the private-inference mark through
/// (FR-4): `update` mints a replacement row, and a replacement that
/// dropped the mark would let private content flow into non-private
/// recall and public exports the moment the per-surface filters land.
#[test]
fn update_carries_the_inference_mark_through() -> anyhow::Result<()> {
    let store = HMemStore::from_driver(SqliteDriver::in_memory_driver());
    let marked = HMem::new_fixture(
        "company:a",
        "lesson",
        serde_json::json!("stale read"),
        WebID::new(),
    )
    .with_inference_provenance(InferenceProvenance::PrivateInference);
    store.insert(&marked)?;
    store.update(&marked.id, serde_json::json!("refreshed"), 0.4)?;
    let replaced = store
        .query_by_entity(&crate::EntityRef::from("company:a"))?
        .into_iter()
        .find(|h_mem| h_mem.value == serde_json::json!("refreshed"))
        .expect("replacement row");
    assert_eq!(
        replaced.inference_provenance,
        InferenceProvenance::PrivateInference,
        "the replacement row must keep the private-inference mark"
    );
    Ok(())
}

/// Approved slice 1: identities and deletion commit together; a partially
/// executed DELETE must roll back before the pool connection is reused.
#[test]
fn prefix_deletion_rolls_back_and_returns_exact_distinct_entities() -> anyhow::Result<()> {
    let store = HMemStore::from_driver(SqliteDriver::in_memory_driver());
    let first = HMem::new_fixture("qa:target", "first", serde_json::json!("one"), WebID::new());
    let second = HMem::new_fixture(
        "qa:target",
        "second",
        serde_json::json!("two"),
        WebID::new(),
    );
    let unrelated = HMem::new_fixture("keep", "fact", serde_json::json!("keep"), WebID::new());
    for memory in [&first, &second, &unrelated] {
        store.insert(memory)?;
    }
    store.driver().execute_batch(
        "CREATE TRIGGER fail_last_delete BEFORE DELETE ON hmems
         WHEN OLD.entity = 'qa:target' AND (SELECT COUNT(*) FROM hmems WHERE entity = 'qa:target') = 1
         BEGIN SELECT RAISE(FAIL, 'forced partial DELETE failure'); END;",
    )?;
    assert!(store.delete_by_entity_prefix_with_entities("qa:").is_err());
    assert_eq!(
        store.count()?,
        3,
        "even the first deleted row must be restored"
    );
    for memory in [&first, &second, &unrelated] {
        assert!(store.get_by_id(&memory.id)?.is_some());
    }
    store
        .driver()
        .execute_batch("DROP TRIGGER fail_last_delete;")?;
    let (count, entities) = store.delete_by_entity_prefix_with_entities("qa:")?;
    assert_eq!(count, 2);
    assert_eq!(
        entities,
        std::collections::HashSet::from(["qa:target".to_string()])
    );
    assert!(store.get_by_id(&unrelated.id)?.is_some());
    let (count, entities) = store.delete_by_entity_prefix_with_entities("qa:")?;
    assert_eq!(count, 0);
    assert!(entities.is_empty());
    Ok(())
}

#[test]
fn atomic_batch_rolls_back_earlier_inserts_when_commit_marker_fails() -> anyhow::Result<()> {
    let store = HMemStore::from_driver(SqliteDriver::in_memory_driver());
    let lesson = HMem::new_fixture(
        "lesson:atomic",
        "fact",
        serde_json::json!("durable lesson"),
        WebID::new(),
    );
    let watermark = HMem::new_fixture(
        "curator:distilled:atomic",
        "distilled_through",
        serde_json::json!({"through": chrono::Utc::now().to_rfc3339()}),
        WebID::new(),
    );
    store.driver().execute_batch(
        "CREATE TRIGGER fail_atomic_watermark BEFORE INSERT ON hmems
         WHEN NEW.entity = 'curator:distilled:atomic'
         BEGIN SELECT RAISE(FAIL, 'forced watermark failure'); END;",
    )?;

    assert!(
        store
            .insert_batch_atomic(&[lesson.clone(), watermark])
            .is_err()
    );
    assert!(
        store.get_by_id(&lesson.id)?.is_none(),
        "the lesson inserted before the failing watermark must roll back"
    );
    assert_eq!(store.count()?, 0);
    Ok(())
}

/// expect: "A failed marker replacement restores the prior marker and publishes no partial lesson."
/// [P5] Motivating: Organic Growth — latest-only control state must remain crash-safe.
/// [P2] Constraining: Transparent Imperfection — failure preserves the last proven coverage boundary.
/// pre: one prior marker exists and the replacement insert is forced to fail
/// post: prior marker survives; replacement marker and lesson are absent
#[test]
fn atomic_replacement_failure_preserves_prior_marker() -> anyhow::Result<()> {
    let store = HMemStore::from_driver(SqliteDriver::in_memory_driver());
    let entity = "curator:distilled:replace";
    let old_marker = HMem::new_fixture(
        entity,
        "distilled_through",
        serde_json::json!({"through": "2026-09-20T00:00:00Z"}),
        WebID::new(),
    );
    store.insert(&old_marker)?;
    let lesson = HMem::new_fixture(
        "lesson:replacement",
        "fact",
        serde_json::json!("new lesson"),
        WebID::new(),
    );
    let new_marker = HMem::new_fixture(
        entity,
        "distilled_through",
        serde_json::json!({"through": "2026-09-21T00:00:00Z"}),
        WebID::new(),
    );
    store.driver().execute_batch(
        "CREATE TRIGGER fail_replacement_marker BEFORE INSERT ON hmems
         WHEN NEW.entity = 'curator:distilled:replace'
         BEGIN SELECT RAISE(FAIL, 'forced replacement failure'); END;",
    )?;

    assert!(
        store
            .insert_batch_replacing_key_atomic(
                &[lesson.clone(), new_marker.clone()],
                &crate::EntityRef::from(entity),
                "distilled_through",
            )
            .is_err()
    );
    assert!(store.get_by_id(&old_marker.id)?.is_some());
    assert!(store.get_by_id(&lesson.id)?.is_none());
    assert!(store.get_by_id(&new_marker.id)?.is_none());
    assert_eq!(store.count()?, 1);
    Ok(())
}

/// A file-backed SQLite database with WAL pragmas, sqlite-vec, and the
/// full h_mem schema initialized — the fixture the real-WAL-semantics
/// tests share (a file-backed pool, not the in-memory driver). `extra`
/// runs additional setup SQL on the same initializing connection. The
/// directory rides the return as the keep-alive for `path`.
fn file_backed_schema_db(
    filename: &str,
    extra: Option<&str>,
) -> anyhow::Result<(tempfile::TempDir, std::path::PathBuf)> {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join(filename);
    {
        let mut conn = rusqlite::Connection::open(&path)?;
        crate::init_wal_pragmas(&mut conn)?;
        crate::core::connection::init_sqlite_vec_on(&conn)?;
        conn.execute_batch(
            &include_str!("../core/sql/schema.sql")
                .replace("$DIM", &crate::embedding_dim().to_string()),
        )?;
        if let Some(extra) = extra {
            conn.execute_batch(extra)?;
        }
    }
    Ok((directory, path))
}

/// expect: "A commit failure rolls back data and marker on one connection; a later successful batch survives reopen" [P1]
/// post: after the operation returns, a second pooled connection sees no failed batch records
#[test]
fn atomic_batch_commit_failure_is_rolled_back_before_reuse_and_reopen() -> anyhow::Result<()> {
    let (_directory, path) = file_backed_schema_db(
        "atomic-batch.sqlite",
        Some(
            "CREATE TABLE commit_parent (id INTEGER PRIMARY KEY);
             CREATE TABLE commit_child (parent_id INTEGER REFERENCES commit_parent(id)
                 DEFERRABLE INITIALLY DEFERRED);
             CREATE TRIGGER fail_at_commit AFTER INSERT ON hmems
             WHEN NEW.entity = 'batch:marker'
             BEGIN INSERT INTO commit_child VALUES (1); END;",
        ),
    )?;
    let pool = crate::SqlitePool::builder()
        .file(&path)
        .max_size(2)
        .init(crate::init_wal_pragmas)
        .build()?;
    // Retain the observer so insert_batch_atomic must use a different
    // connection. Its own leased connection owns BEGIN, writes and COMMIT.
    let observer = pool.get()?;
    let store = HMemStore::from_driver(Arc::new(SqliteDriver::new(pool.clone())));
    let owner = WebID::new();
    let records = [
        HMem::new_fixture("batch:data", "fact", serde_json::json!("payload"), owner),
        HMem::new_fixture(
            "batch:marker",
            "commit",
            serde_json::json!("complete"),
            owner,
        ),
    ];
    let error = store
        .insert_batch_atomic(&records)
        .expect_err("deferred constraint fails at commit");
    assert!(error.to_string().contains("FOREIGN KEY"), "{error}");
    for table in ["hmems", "commit_child"] {
        let count: i64 =
            observer.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))?;
        assert_eq!(count, 0, "failed commit must roll back {table}");
    }
    observer.execute_batch("DROP TRIGGER fail_at_commit;")?;
    store.insert_batch_atomic(&records)?;
    let count: i64 = observer.query_row("SELECT COUNT(*) FROM hmems", [], |r| r.get(0))?;
    assert_eq!(count, 2);
    drop(store);
    drop(observer);
    drop(pool);

    let reopened_pool = crate::SqlitePool::builder()
        .file(&path)
        .max_size(2)
        .init(crate::init_wal_pragmas)
        .build()?;
    let reopened = HMemStore::from_driver(Arc::new(SqliteDriver::new(reopened_pool)));
    for original in records {
        let stored = reopened
            .get_by_id(&original.id)?
            .expect("committed record survives reopen");
        assert_eq!(stored.value, original.value);
        assert_eq!(stored.access.owner_webid, owner);
    }
    assert_eq!(reopened.count()?, 2);
    Ok(())
}

#[test]
fn update_deletes_prior_row_and_preserves_metadata() -> anyhow::Result<()> {
    let store = HMemStore::from_driver(SqliteDriver::in_memory_driver());
    let original = HMem::new_fixture("entity", "fact", serde_json::json!("old"), WebID::new())
        .with_perspective(WebID::new())
        .with_visibility(Visibility::Shared)
        .with_ontology(HMemOntology::from_json_str(
            r#"{"dc_type":"bibo:Note","dc_source":"test"}"#,
        )?);
    store.insert(&original)?;
    store.update(&original.id, serde_json::json!("replacement"), 0.7)?;

    assert!(store.get_by_id(&original.id)?.is_none());
    assert_eq!(
        store.count()?,
        1,
        "replacement must not retain prior versions"
    );
    let rows = store.query_all(10)?;
    let replacement = rows
        .first()
        .ok_or_else(|| anyhow::anyhow!("missing replacement"))?;
    assert_ne!(replacement.id, original.id);
    assert_eq!(replacement.entity, original.entity);
    assert_eq!(replacement.attribute, original.attribute);
    assert_eq!(replacement.value, serde_json::json!("replacement"));
    assert_eq!(replacement.confidence, Confidence::new(0.7));
    assert_eq!(replacement.access.perspective, original.access.perspective);
    assert_eq!(replacement.access.visibility, original.access.visibility);
    assert_eq!(replacement.access.owner_webid, original.access.owner_webid);
    assert_eq!(
        replacement
            .ontology
            .as_ref()
            .map(HMemOntology::to_json_string)
            .transpose()?,
        original
            .ontology
            .as_ref()
            .map(HMemOntology::to_json_string)
            .transpose()?,
    );
    assert!(replacement.observed_at >= original.observed_at);
    assert_eq!(replacement.recalled_at, replacement.observed_at);
    Ok(())
}

#[test]
fn update_rolls_back_deletion_when_replacement_insert_fails() -> anyhow::Result<()> {
    let store = HMemStore::from_driver(SqliteDriver::in_memory_driver());
    let original = HMem::new_fixture("entity", "fact", serde_json::json!("old"), WebID::new());
    store.insert(&original)?;
    store.driver().execute_batch(
        "CREATE TRIGGER reject_replacement BEFORE INSERT ON hmems
         BEGIN SELECT RAISE(ABORT, 'injected replacement failure'); END;",
    )?;

    let error = store
        .update(&original.id, serde_json::json!("replacement"), 0.7)
        .expect_err("the injected insert failure must reach the caller");
    assert!(error.to_string().contains("injected replacement failure"));
    assert_eq!(store.count()?, 1);
    let retained = store
        .get_by_id(&original.id)?
        .ok_or_else(|| anyhow::anyhow!("failed update deleted the original"))?;
    assert_eq!(retained.value, original.value);
    assert_eq!(retained.confidence, original.confidence);
    assert_eq!(retained.observed_at, original.observed_at);
    assert_eq!(retained.recalled_at, original.recalled_at);
    Ok(())
}

/// `HMemStore::update` must hold the write lock before its metadata read.
/// Under DEFERRED behavior the SELECT opens a WAL read snapshot and the
/// DELETE then upgrades it; any sibling commit in that window returns
/// SQLITE_BUSY_SNAPSHOT immediately — busy_timeout cannot retry a stale
/// snapshot. That was the live "h_mem update failed: database(other):
/// database is locked" failure class on the kanban board (parallel card
/// writes, the regulation connector, concurrent sessions). The trap needs
/// real WAL semantics across pooled connections, so this runs against a
/// file-backed pool, not the in-memory driver.
#[test]
fn concurrent_updates_on_a_wal_pool_do_not_fail_with_stale_snapshot_busy() -> anyhow::Result<()> {
    let (_directory, path) = file_backed_schema_db("concurrent-update.sqlite", None)?;
    let pool = crate::SqlitePool::builder()
        .file(&path)
        .max_size(8)
        .init(crate::init_wal_pragmas)
        .build()?;
    let store = HMemStore::from_driver(Arc::new(SqliteDriver::new(pool)));

    const WRITERS: usize = 8;
    const ROUNDS: usize = 25;
    let owner = WebID::new();
    let failures: Vec<String> = std::thread::scope(|scope| {
        let store = &store;
        let owner = &owner;
        let mut handles = Vec::new();
        for writer in 0..WRITERS {
            handles.push(scope.spawn(move || {
                let mut failures = Vec::new();
                for round in 0..ROUNDS {
                    let record = HMem::new_fixture(
                        &format!("concurrent:{writer}"),
                        "fact",
                        serde_json::json!(round),
                        *owner,
                    );
                    if let Err(error) = store.insert(&record) {
                        failures.push(format!("insert {writer}/{round}: {error}"));
                        continue;
                    }
                    if let Err(error) =
                        store.update(&record.id, serde_json::json!(round + 1000), 0.7)
                    {
                        failures.push(format!("update {writer}/{round}: {error}"));
                    }
                }
                failures
            }));
        }
        handles
            .into_iter()
            .flat_map(|handle| handle.join().expect("writer thread panicked"))
            .collect()
    });
    assert!(
        failures.is_empty(),
        "concurrent updates must not fail under WAL contention: {failures:#?}"
    );
    Ok(())
}

/// expect: Prefix deletion treats wildcards and case as literal entity identity.
/// [P1] Motivating: deleting one corpus must not delete a similarly named corpus.
#[test]
fn delete_prefix_matches_literal_entities() -> anyhow::Result<()> {
    let store = HMemStore::from_driver(SqliteDriver::in_memory_driver());
    for prefix in ["corpus:a_", "corpus:a%", "corpus:a\\", "Corpus:Case"] {
        let target = HMem::new_fixture(
            &format!("{prefix}:target"),
            "fact",
            serde_json::json!(1),
            WebID::new(),
        );
        let retained = HMem::new_fixture(
            "corpus:ab:retained",
            "fact",
            serde_json::json!(2),
            WebID::new(),
        );
        let lower = HMem::new_fixture(
            "corpus:case:retained",
            "fact",
            serde_json::json!(3),
            WebID::new(),
        );
        for memory in [&target, &retained, &lower] {
            if crate::is_canonical_entity_key(memory.entity.as_str()) {
                store.insert(memory)?;
            } else {
                insert_legacy(&store, memory)?;
            }
        }
        assert_eq!(
            store.delete_by_entity_prefix_with_entities(prefix)?.0,
            1,
            "{prefix}"
        );
        assert!(store.get_by_id(&target.id)?.is_none());
        assert!(store.get_by_id(&retained.id)?.is_some());
        assert!(store.get_by_id(&lower.id)?.is_some());
    }
    Ok(())
}

#[test]
fn deletion_removes_rows_without_hiding_them() -> anyhow::Result<()> {
    let store = HMemStore::from_driver(SqliteDriver::in_memory_driver());
    let owner = WebID::new();
    let first = HMem::new_fixture("thread:first", "chunk:0", serde_json::json!("one"), owner);
    let second = HMem::new_fixture("thread:second", "chunk:0", serde_json::json!("two"), owner);
    let retained = HMem::new_fixture("knowledge", "fact", serde_json::json!("lesson"), owner);
    for memory in [&first, &second, &retained] {
        store.insert(memory)?;
    }
    store.delete_by_id(&first.id)?;
    assert!(store.get_by_id(&first.id)?.is_none());
    assert_eq!(store.delete_by_entity_prefix_with_entities("thread:")?.0, 1);
    assert_eq!(store.delete_by_entity_prefix_with_entities("thread:")?.0, 0);
    let raw_count = store
        .driver()
        .query_optional("SELECT count(*) FROM hmems", &[])?
        .ok_or_else(|| anyhow::anyhow!("missing count row"))?
        .get_int(0)?;
    assert_eq!(raw_count, 1);
    assert!(store.get_by_id(&retained.id)?.is_some());
    Ok(())
}

#[test]
fn conditional_batch_insert_reports_commit_and_missing_key() -> anyhow::Result<()> {
    let store = HMemStore::from_driver(SqliteDriver::in_memory_driver());
    let owner = WebID::new();
    let parent = HMem::new_fixture("kanban:board", "board-1", serde_json::json!({}), owner);
    store.insert(&parent)?;

    let child = HMem::new_fixture("kanban:task", "task-1", serde_json::json!({}), owner);
    let inserted = store.insert_batch_if_key_exists_atomic(
        &[child],
        &EntityRef::from("kanban:board"),
        "board-1",
    )?;
    assert!(inserted, "a present required key commits the batch");
    assert_eq!(
        store
            .query_by_entity(&EntityRef::from("kanban:task"))?
            .len(),
        1
    );

    let orphan = HMem::new_fixture("kanban:task", "task-2", serde_json::json!({}), owner);
    let inserted = store.insert_batch_if_key_exists_atomic(
        &[orphan],
        &EntityRef::from("kanban:board"),
        "missing-board",
    )?;
    assert!(!inserted, "an absent required key writes nothing");
    assert_eq!(
        store
            .query_by_entity(&EntityRef::from("kanban:task"))?
            .len(),
        1
    );
    Ok(())
}
