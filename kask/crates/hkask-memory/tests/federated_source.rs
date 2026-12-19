use hkask_memory::test_support::{reseal_fixture_identity, sha256_file};
use hkask_memory::{
    BundleAsset, BundleManifest, ExternalPassageBatch, FederatedHit, FederatedRecallError,
    FederatedSourceKind, FederatedSourcesManifest, MaterializationReceipt, MaterializedProvenance,
    RankedSourceBatch, ReadOnlyPassageSource, interleave_ranked_batches,
};

const PASSPHRASE: &str = "test-passphrase";
const SOURCE_ID: &str = "fixture-reference";
const ENTITY_PREFIX: &str = "calibration:fixture:sealed-v1:reference:";
const REQUESTED_MODEL: &str = "provider/fixture-model";
const ACTUAL_MODEL: &str = "fixture-model";

fn fixture(directory: &std::path::Path) -> anyhow::Result<std::path::PathBuf> {
    hkask_memory::test_support::sealed_federated_fixture(
        directory,
        SOURCE_ID,
        "Fixture research library",
        "fixture.txt",
        "grounded fixture passage",
        REQUESTED_MODEL,
        ACTUAL_MODEL,
    )
}

fn fixture_vector() -> Vec<f32> {
    let mut vector = vec![0.0; hkask_storage::embedding_dim()];
    vector[0] = 1.0;
    vector
}

/// Load the sealed fixture's run identity as JSON.
fn load_run_identity(directory: &std::path::Path) -> anyhow::Result<serde_json::Value> {
    Ok(serde_json::from_slice(&std::fs::read(
        directory.join("run-identity.json"),
    )?)?)
}

/// Persist the (possibly re-sealed) run identity back into the fixture.
fn write_run_identity(
    directory: &std::path::Path,
    identity: &serde_json::Value,
) -> anyhow::Result<()> {
    std::fs::write(
        directory.join("run-identity.json"),
        serde_json::to_vec_pretty(identity)?,
    )?;
    Ok(())
}

/// Open the fixture's first sealed source under the test passphrase.
fn open_source(manifest_path: &std::path::Path) -> anyhow::Result<ReadOnlyPassageSource> {
    let manifest = FederatedSourcesManifest::load(manifest_path)?;
    Ok(ReadOnlyPassageSource::open(
        &manifest.sources[0],
        PASSPHRASE,
    )?)
}

/// The rejection shape: opening the fixture's first sealed source must
/// fail. `accepted` names what would have been wrong with the accepted
/// case; the surfaced error is the caller's to assert on.
fn open_source_error(
    manifest_path: &std::path::Path,
    accepted: &str,
) -> anyhow::Result<FederatedRecallError> {
    let manifest = FederatedSourcesManifest::load(manifest_path)?;
    match ReadOnlyPassageSource::open(&manifest.sources[0], PASSPHRASE) {
        Ok(_) => anyhow::bail!("{accepted}"),
        Err(error) => Ok(error),
    }
}

/// Run one SQL batch against the fixture's sealed database (opened under
/// the test passphrase). Callers checkpoint inside the batch when the file
/// digest must stabilize.
fn mutate_fixture_database(directory: &std::path::Path, sql: &str) -> anyhow::Result<()> {
    let database_path = directory.join("reference.db");
    let database_str = database_path
        .to_str()
        .ok_or_else(|| anyhow::anyhow!("non-UTF-8 database path"))?;
    let database = hkask_storage::open_database(database_str, PASSPHRASE)?;
    let pool = database.sqlite_pool()?;
    let connection = pool.get()?;
    connection.execute_batch(sql)?;
    Ok(())
}

/// Rewrite the fixture's sealed index digest: set `indexes.reference` to
/// `digest` (the real re-hash when the database mutated; a corrupt pin
/// otherwise), re-seal the identity, and persist it.
fn reseal_index_digest(directory: &std::path::Path, digest: &str) -> anyhow::Result<()> {
    let mut identity = load_run_identity(directory)?;
    identity["indexes"]["reference"] = serde_json::json!(digest);
    reseal_fixture_identity(&mut identity)?;
    write_run_identity(directory, &identity)
}

/// The admission tail shared by every admitting test: one passage indexed,
/// and the fixture passage is the one semantic search returns. The batch is
/// returned for the caller's test-specific asserts.
fn search_fixture(source: &ReadOnlyPassageSource) -> anyhow::Result<ExternalPassageBatch> {
    assert_eq!(source.identity().passage_count, 1);
    let batch = source.search(REQUESTED_MODEL, "fixture passage", &fixture_vector(), 3)?;
    assert_eq!(batch.hits.len(), 1);
    assert_eq!(batch.hits[0].text, "grounded fixture passage");
    Ok(batch)
}

/// A provider routing prefix and model-ID casing are compatibility details,
/// not different embedding spaces: the sealed bare identity still answers.
#[test]
fn provider_qualified_query_model_matches_bare_source_identity() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let manifest_path = hkask_memory::test_support::sealed_federated_fixture(
        directory.path(),
        SOURCE_ID,
        "Fixture research library",
        "fixture.txt",
        "grounded fixture passage",
        "OpenRouter/Qwen/Qwen3-Embedding-8B",
        "Qwen/Qwen3-Embedding-8B",
    )?;
    let source = open_source(&manifest_path)?;
    let batch = source.search(
        "openrouter/qwen/qwen3-embedding-8b",
        "fixture passage",
        &fixture_vector(),
        3,
    )?;
    assert_eq!(batch.hits.len(), 1);
    assert_eq!(batch.hits[0].text, "grounded fixture passage");
    Ok(())
}

/// Normalization stays narrow: an unregistered provider prefix or a
/// different model ID must not be admitted as the sealed identity.
#[test]
fn unknown_provider_or_different_model_remains_incompatible() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let manifest_path = hkask_memory::test_support::sealed_federated_fixture(
        directory.path(),
        SOURCE_ID,
        "Fixture research library",
        "fixture.txt",
        "grounded fixture passage",
        "OpenRouter/Qwen/Qwen3-Embedding-8B",
        "Qwen/Qwen3-Embedding-8B",
    )?;
    let source = open_source(&manifest_path)?;
    for query_model in [
        "unregistered/qwen/qwen3-embedding-8b",
        "openrouter/different/model",
    ] {
        let error = source
            .search(query_model, "fixture passage", &fixture_vector(), 3)
            .err()
            .expect("a different model identity must be refused");
        assert!(
            matches!(error, FederatedRecallError::IncompatibleEmbedding { .. }),
            "{query_model}: {error}"
        );
    }
    Ok(())
}

/// expect: "A configured external source is identity-bound and returns only passage text." [P8]
#[test]
fn bound_source_returns_provenance_without_method_signals() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let manifest_path = fixture(directory.path())?;
    let before = std::fs::read(directory.path().join("reference.db"))?;

    let source = open_source(&manifest_path)?;
    assert_eq!(source.identity().source_id, SOURCE_ID);
    let run_identity: serde_json::Value =
        serde_json::from_slice(&std::fs::read(directory.path().join("run-identity.json"))?)?;
    assert_eq!(
        source.identity().run_id,
        run_identity["run_id"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("missing run ID"))?
    );
    assert_eq!(source.identity().entity_ref_prefix, ENTITY_PREFIX);
    assert_eq!(source.identity().actual_embedding_model, ACTUAL_MODEL);
    assert_eq!(source.identity().dimensions, hkask_storage::embedding_dim());
    let batch = search_fixture(&source)?;
    assert_eq!(batch.hits[0].source_id, SOURCE_ID);
    assert_eq!(batch.hits[0].run_id, source.identity().run_id);
    assert_eq!(batch.missing_text, 0);
    assert!(!batch.hits[0].text.contains("parataxis_ratio"));
    drop(source);

    assert_eq!(
        std::fs::read(directory.path().join("reference.db"))?,
        before
    );
    for suffix in [".maintenance-lock", "-wal", "-shm"] {
        assert!(
            !directory
                .path()
                .join(format!("reference.db{suffix}"))
                .exists()
        );
    }
    Ok(())
}

/// expect: "A trailing-colon manifest prefix composes the producer's double-colon index prefix and still admits." [P8]
/// The real calibration builder seals refs from the manifest prefix verbatim
/// (`corpus:researcher:` + `:fine:` → `corpus:researcher::fine:`); the consumer
/// must mirror that composition, never normalize it.
#[test]
fn bound_source_admits_trailing_colon_manifest_prefix() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let manifest_path = hkask_memory::test_support::sealed_federated_fixture_indexed(
        directory.path(),
        SOURCE_ID,
        "Fixture research library",
        "fixture.txt",
        "grounded fixture passage",
        REQUESTED_MODEL,
        ACTUAL_MODEL,
        "corpus:researcher:",
        "fine",
    )?;

    let source = open_source(&manifest_path)?;
    assert_eq!(
        source.identity().entity_ref_prefix,
        "corpus:researcher::fine:"
    );
    let batch = search_fixture(&source)?;
    assert_eq!(
        batch.hits[0].entity_ref,
        "corpus:researcher::fine:utf8-666978747572652e747874:0"
    );
    Ok(())
}

/// expect: "A self-hashed partial identity cannot impersonate the current producer seal." [P8]
#[test]
fn bound_source_rejects_partial_schema_three_identity() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let manifest_path = fixture(directory.path())?;
    let mut identity = load_run_identity(directory.path())?;
    identity
        .as_object_mut()
        .ok_or_else(|| anyhow::anyhow!("run identity must be an object"))?
        .remove("preseal_run_id");
    reseal_fixture_identity(&mut identity)?;
    write_run_identity(directory.path(), &identity)?;
    let error = open_source_error(&manifest_path, "partial producer identity was accepted")?;
    assert!(error.to_string().contains("run identity"));
    Ok(())
}

/// expect: a tampered filter attestation cannot be substituted for the sealed manifest.
#[test]
fn bound_source_rejects_tampered_filter_attestation() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let manifest_path = fixture(directory.path())?;
    let representations_path = directory.path().join("representations-manifest.json");
    let mut representations: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&representations_path)?)?;
    representations["boilerplate_exclusion_reports"]["fixture.txt"]["retained_words"] =
        serde_json::json!(2);
    std::fs::write(&representations_path, serde_json::to_vec(&representations)?)?;
    let error = open_source_error(&manifest_path, "tampered manifest unexpectedly opened")?;
    assert!(error.to_string().contains("digest mismatch"));
    Ok(())
}

/// expect: "A pre-filter representation manifest cannot enter federated retrieval." [P8]
#[test]
fn bound_source_rejects_pre_filter_representation_manifest() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let manifest_path = fixture(directory.path())?;
    let representations_path = directory.path().join("representations-manifest.json");
    std::fs::write(
        &representations_path,
        serde_json::to_vec_pretty(&serde_json::json!({
            "schema_version": 1,
            "entity_ref_prefix": "calibration:fixture:sealed-v1"
        }))?,
    )?;

    let error = open_source_error(
        &manifest_path,
        "pre-filter representation manifest unexpectedly opened",
    )?;
    assert!(error.to_string().contains("digest mismatch"));
    Ok(())
}

/// expect: "A source whose embeddings table lacks a column the reader
/// projects is rejected even when its sealed digest is valid." [P8]
#[test]
fn bound_source_rejects_non_current_schema_without_a_shim() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let manifest_path = fixture(directory.path())?;
    mutate_fixture_database(
        directory.path(),
        "ALTER TABLE embeddings RENAME COLUMN passage_text TO passage_text_legacy;
         PRAGMA wal_checkpoint(TRUNCATE);",
    )?;
    reseal_index_digest(
        directory.path(),
        &sha256_file(&directory.path().join("reference.db"))?,
    )?;

    let error = open_source_error(&manifest_path, "non-current schema unexpectedly opened")?;
    assert!(error.to_string().contains("non-current database schema"));
    assert!(error.to_string().contains("passage_text"));
    Ok(())
}

/// expect: "A corpus database sealed before a later `hmems` storage migration
/// still admits — `hmems` is producer-owned and never read by retrieval." [P8]
/// The former exact-match `hmems` check rejected the sealed zk-ref-open
/// charter source for lacking the `provenance` column (2026-10-11) while the
/// read-write path migrates the same legacy shape in place; the extra
/// embeddings column pins the subset check's forward tolerance.
#[test]
fn bound_source_admits_legacy_hmems_schema() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let manifest_path = fixture(directory.path())?;
    mutate_fixture_database(
        directory.path(),
        "ALTER TABLE hmems DROP COLUMN provenance;
         ALTER TABLE embeddings ADD COLUMN future_extension TEXT;
         PRAGMA wal_checkpoint(TRUNCATE);",
    )?;
    reseal_index_digest(
        directory.path(),
        &sha256_file(&directory.path().join("reference.db"))?,
    )?;

    let source = open_source(&manifest_path)?;
    search_fixture(&source)?;
    Ok(())
}

/// expect: "An altered run ID cannot label unchanged sealed evidence as another run." [P8]
#[test]
fn bound_source_rejects_run_id_that_does_not_match_identity() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let manifest_path = fixture(directory.path())?;
    let mut identity = load_run_identity(directory.path())?;
    identity["run_id"] = serde_json::json!("0".repeat(64));
    write_run_identity(directory.path(), &identity)?;

    let error = open_source_error(&manifest_path, "altered run ID was accepted")?;
    assert!(error.to_string().contains("run identity"));
    Ok(())
}

/// expect: "A sealed source with WAL-resident writes is rejected before immutable reads." [P8]
#[test]
fn bound_source_rejects_nonempty_wal() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let manifest_path = fixture(directory.path())?;
    let path = directory.path().join("reference.db");
    let database_path = path
        .to_str()
        .ok_or_else(|| anyhow::anyhow!("non-UTF-8 database path"))?;
    let database = hkask_storage::open_database(database_path, PASSPHRASE)?;
    let pool = database.sqlite_pool()?;
    let connection = pool.get()?;
    connection.execute_batch("PRAGMA wal_autocheckpoint = 0;")?;
    connection.execute(
        "UPDATE hmems SET value = '\"uncheckpointed\"' WHERE attribute = 'text'",
        [],
    )?;
    let wal = std::path::Path::new(&format!("{database_path}-wal")).to_path_buf();
    assert!(
        std::fs::metadata(&wal)?.len() > 0,
        "fixture must contain WAL-resident writes"
    );

    let error = open_source_error(&manifest_path, "uncheckpointed source was accepted")?;
    assert!(error.to_string().contains("WAL"));
    Ok(())
}

/// expect: "A source whose sealed index no longer matches its run identity is rejected." [P8]
#[test]
fn bound_source_rejects_index_digest_mismatch() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let manifest_path = fixture(directory.path())?;
    reseal_index_digest(directory.path(), &"0".repeat(64))?;

    let error = open_source_error(&manifest_path, "digest mismatch unexpectedly opened")?;
    assert!(error.to_string().contains("digest"));
    Ok(())
}

fn hit(source_id: &str, kind: FederatedSourceKind, record_id: &str, text: &str) -> FederatedHit {
    FederatedHit {
        source_id: source_id.to_string(),
        source_kind: kind,
        record_id: record_id.to_string(),
        entity_ref: format!("{source_id}:{record_id}"),
        text: text.to_string(),
        run_id: None,
        model: "fixture-model".to_string(),
        confidence: None,
        distance: 0.1,
        source_rank: 1,
        fused_rank: 0,
    }
}

/// expect: "Federation reserves turns for every source and keeps Curator on exact duplicates." [P8]
#[test]
fn ranked_interleave_is_balanced_and_curator_wins_exact_duplicates() {
    let curator = RankedSourceBatch {
        source_id: "curator".to_string(),
        hits: vec![
            hit("curator", FederatedSourceKind::Curator, "c1", "duplicate"),
            hit("curator", FederatedSourceKind::Curator, "c2", "curator two"),
            hit(
                "curator",
                FederatedSourceKind::Curator,
                "c3",
                "curator three",
            ),
        ],
    };
    let corpus = RankedSourceBatch {
        source_id: "corpus".to_string(),
        hits: vec![
            hit("corpus", FederatedSourceKind::Corpus, "p1", "duplicate"),
            hit("corpus", FederatedSourceKind::Corpus, "p2", "corpus two"),
            hit("corpus", FederatedSourceKind::Corpus, "p3", "corpus three"),
        ],
    };

    let fused = interleave_ranked_batches(vec![curator, corpus], 5);
    assert_eq!(
        fused
            .iter()
            .map(|result| result.record_id.as_str())
            .collect::<Vec<_>>(),
        vec!["c1", "p2", "c2", "p3", "c3"]
    );
    assert_eq!(
        fused
            .iter()
            .map(|result| result.fused_rank)
            .collect::<Vec<_>>(),
        vec![1, 2, 3, 4, 5]
    );
}

// ── Materialized-provenance admission (the shipped-bundle path) ──

/// Build a provenance-carrying spec over the sealed fixture: a bundle
/// manifest (declaring `bundle_key` — the key the fixture database is
/// actually locked with) and materialization receipt written into
/// `directory`, carrying the given pins, with the receipt naming
/// `receipt_database_path`.
fn materialized_spec(
    directory: &std::path::Path,
    manifest_path: &std::path::Path,
    run_id: &str,
    expected_dimensions: usize,
    expected_passage_count: usize,
    asset_sha256: &str,
    bundle_key: &str,
    receipt_database_path: &std::path::Path,
) -> anyhow::Result<hkask_memory::FederatedSourceSpec> {
    let manifest = FederatedSourcesManifest::load(manifest_path)?;
    let mut spec = manifest.sources[0].clone();
    let bundle = BundleManifest {
        schema_version: 1,
        source_id: SOURCE_ID.to_string(),
        display_name: "Fixture research library".to_string(),
        run_id: run_id.to_string(),
        // Legacy-shaped fixture: no per-run release tag. Admission must keep
        // accepting manifests written before per-run tags.
        release_tag: None,
        expected_dimensions,
        expected_passage_count,
        index_name: "fine".to_string(),
        database_sha256: Some(sha256_file(receipt_database_path)?),
        bundle_key: bundle_key.to_string(),
        assets: vec![BundleAsset {
            name: "zk-ref-open-part-000".to_string(),
            sha256: asset_sha256.to_string(),
        }],
    };
    let bundle_path = directory.join("bundle.json");
    std::fs::write(&bundle_path, serde_json::to_vec_pretty(&bundle)?)?;
    let receipt = MaterializationReceipt {
        schema_version: 1,
        asset_sha256: vec![asset_sha256.to_string()],
        database_path: receipt_database_path.display().to_string(),
    };
    let receipt_path = directory.join("materialization-receipt.json");
    std::fs::write(&receipt_path, serde_json::to_vec_pretty(&receipt)?)?;
    spec.materialized_provenance = Some(MaterializedProvenance {
        bundle_manifest_path: bundle_path,
        receipt_path,
    });
    Ok(spec)
}

fn fixture_run_id(directory: &std::path::Path) -> anyhow::Result<String> {
    let identity = load_run_identity(directory)?;
    Ok(identity["run_id"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("missing run ID"))?
        .to_string())
}

/// expect: "A materialized source admits by provenance chain — bundle pins,
/// verified receipt, live content — without the passphrase-bound byte
/// digest." [P8]
/// The shipped-bundle case: the database is re-keyed under the target
/// machine's passphrase, so the sealed digest can never match again; the
/// seal's index digest here is deliberately corrupted (and re-sealed) to
/// prove the materialized path never consults it.
#[test]
fn materialized_provenance_admits_without_the_sealed_byte_digest() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let manifest_path = fixture(directory.path())?;
    reseal_index_digest(directory.path(), &"f".repeat(64))?;

    let spec = materialized_spec(
        directory.path(),
        &manifest_path,
        &fixture_run_id(directory.path())?,
        hkask_storage::embedding_dim(),
        1,
        &"a".repeat(64),
        PASSPHRASE,
        &directory.path().join("reference.db"),
    )?;
    let source = ReadOnlyPassageSource::open(&spec, PASSPHRASE)?;
    assert_eq!(source.identity().source_id, SOURCE_ID);
    search_fixture(&source)?;
    Ok(())
}

/// expect: "A bundle manifest may pin its per-run release tag; an unsafe or
/// empty tag fails closed, and a manifest without one stays valid (the
/// pre-versioning shape)." [P8]
#[test]
fn bundle_release_tag_is_optional_and_validated() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("bundle.json");
    let base = serde_json::json!({
        "schema_version": 1,
        "source_id": SOURCE_ID,
        "display_name": "Fixture research library",
        "run_id": "a".repeat(64),
        "expected_dimensions": hkask_storage::embedding_dim(),
        "expected_passage_count": 1,
        "bundle_key": PASSPHRASE,
        "assets": [{"name": "zk-ref-open-part-000", "sha256": "a".repeat(64)}],
    });

    // Legacy shape: no release_tag.
    std::fs::write(&path, serde_json::to_vec_pretty(&base)?)?;
    assert_eq!(BundleManifest::load(&path)?.release_tag, None);

    // Per-run tag round-trips.
    let tag = format!("corpus-{SOURCE_ID}-{}", "a".repeat(64));
    let mut tagged = base.clone();
    tagged["release_tag"] = serde_json::json!(tag);
    std::fs::write(&path, serde_json::to_vec_pretty(&tagged)?)?;
    assert_eq!(
        BundleManifest::load(&path)?.release_tag.as_deref(),
        Some(tag.as_str())
    );

    // Unsafe, over-long, or empty tags fail closed.
    let over_long = "a".repeat(101);
    for bad in ["", "corpus-x/y", "has space", over_long.as_str()] {
        let mut invalid = base.clone();
        invalid["release_tag"] = serde_json::json!(bad);
        std::fs::write(&path, serde_json::to_vec_pretty(&invalid)?)?;
        assert!(
            BundleManifest::load(&path).is_err(),
            "tag {bad:?} must be refused"
        );
    }
    Ok(())
}

/// expect: "A materialized database whose bytes change after the bundle was
/// sealed fails closed, even when model, dimensions and passage count are
/// unchanged." [P8]
#[test]
fn materialized_database_byte_change_is_rejected() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let manifest_path = fixture(directory.path())?;
    let spec = materialized_spec(
        directory.path(),
        &manifest_path,
        &fixture_run_id(directory.path())?,
        hkask_storage::embedding_dim(),
        1,
        &"a".repeat(64),
        PASSPHRASE,
        &directory.path().join("reference.db"),
    )?;

    // Same row count, same dimensions, different passage bytes.
    mutate_fixture_database(
        directory.path(),
        "UPDATE embeddings SET passage_text = 'tampered passage';
         PRAGMA wal_checkpoint(TRUNCATE);",
    )?;

    let error = ReadOnlyPassageSource::open(&spec, PASSPHRASE)
        .err()
        .expect("a mutated materialized database must fail closed");
    assert!(
        matches!(error, FederatedRecallError::DigestMismatch { .. }),
        "{error}"
    );
    Ok(())
}

/// A legacy bundle with one database part is still byte-verifiable: the part
/// is the whole assembled database, so its hash is the whole-database pin.
#[test]
fn legacy_single_part_bundle_binds_the_whole_database() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let manifest_path = fixture(directory.path())?;
    let spec = materialized_spec(
        directory.path(),
        &manifest_path,
        &fixture_run_id(directory.path())?,
        hkask_storage::embedding_dim(),
        1,
        &"a".repeat(64),
        PASSPHRASE,
        &directory.path().join("reference.db"),
    )?;
    let bundle_path = directory.path().join("bundle.json");
    let mut bundle: serde_json::Value = serde_json::from_slice(&std::fs::read(&bundle_path)?)?;
    let digest = sha256_file(&directory.path().join("reference.db"))?;
    bundle
        .as_object_mut()
        .expect("object")
        .remove("database_sha256");
    bundle["assets"] = serde_json::json!([{
        "name": format!("{SOURCE_ID}.db.part-000"),
        "sha256": digest,
    }]);
    std::fs::write(&bundle_path, serde_json::to_vec_pretty(&bundle)?)?;
    let receipt_path = directory.path().join("materialization-receipt.json");
    let mut receipt: serde_json::Value = serde_json::from_slice(&std::fs::read(&receipt_path)?)?;
    receipt["asset_sha256"] = serde_json::json!([digest]);
    std::fs::write(&receipt_path, serde_json::to_vec_pretty(&receipt)?)?;

    let source = ReadOnlyPassageSource::open(&spec, PASSPHRASE)?;
    search_fixture(&source)?;

    mutate_fixture_database(
        directory.path(),
        "UPDATE embeddings SET passage_text = 'tampered passage';
         PRAGMA wal_checkpoint(TRUNCATE);",
    )?;
    let error = ReadOnlyPassageSource::open(&spec, PASSPHRASE)
        .err()
        .expect("the single-part legacy pin must still bind the live bytes");
    assert!(
        matches!(error, FederatedRecallError::DigestMismatch { .. }),
        "{error}"
    );
    Ok(())
}

/// A legacy multi-part bundle has no whole-database pin (part hashes cannot
/// be combined into one), so admission fails closed instead of trusting
/// path/count metadata.
#[test]
fn legacy_multipart_bundle_without_whole_digest_fails_closed() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let manifest_path = fixture(directory.path())?;
    let spec = materialized_spec(
        directory.path(),
        &manifest_path,
        &fixture_run_id(directory.path())?,
        hkask_storage::embedding_dim(),
        1,
        &"a".repeat(64),
        PASSPHRASE,
        &directory.path().join("reference.db"),
    )?;
    let bundle_path = directory.path().join("bundle.json");
    let mut bundle: serde_json::Value = serde_json::from_slice(&std::fs::read(&bundle_path)?)?;
    bundle
        .as_object_mut()
        .expect("object")
        .remove("database_sha256");
    bundle["assets"] = serde_json::json!([
        {"name": format!("{SOURCE_ID}.db.part-000"), "sha256": "a".repeat(64)},
        {"name": format!("{SOURCE_ID}.db.part-001"), "sha256": "b".repeat(64)},
    ]);
    std::fs::write(&bundle_path, serde_json::to_vec_pretty(&bundle)?)?;
    let receipt_path = directory.path().join("materialization-receipt.json");
    let mut receipt: serde_json::Value = serde_json::from_slice(&std::fs::read(&receipt_path)?)?;
    receipt["asset_sha256"] = serde_json::json!(["a".repeat(64), "b".repeat(64)]);
    std::fs::write(&receipt_path, serde_json::to_vec_pretty(&receipt)?)?;

    let error = ReadOnlyPassageSource::open(&spec, PASSPHRASE)
        .err()
        .expect("an unbound legacy multi-part bundle must fail closed");
    assert!(
        matches!(error, FederatedRecallError::InvalidManifest(_)),
        "{error}"
    );
    assert!(
        error.to_string().contains("whole-database digest"),
        "{error}"
    );
    Ok(())
}

/// expect: "A receipt whose asset hashes do not match the bundle manifest
/// fails closed." [P8]
#[test]
fn materialized_receipt_hash_mismatch_is_rejected() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let manifest_path = fixture(directory.path())?;
    let spec = materialized_spec(
        directory.path(),
        &manifest_path,
        &fixture_run_id(directory.path())?,
        hkask_storage::embedding_dim(),
        1,
        &"a".repeat(64),
        PASSPHRASE,
        &directory.path().join("reference.db"),
    )?;
    let receipt_path = directory.path().join("materialization-receipt.json");
    let mut receipt: serde_json::Value = serde_json::from_slice(&std::fs::read(&receipt_path)?)?;
    receipt["asset_sha256"][0] = serde_json::json!("b".repeat(64));
    std::fs::write(&receipt_path, serde_json::to_vec_pretty(&receipt)?)?;
    let error = ReadOnlyPassageSource::open(&spec, PASSPHRASE)
        .err()
        .expect("a receipt that does not match the bundle must fail closed");
    assert!(
        matches!(error, FederatedRecallError::DigestMismatch { .. }),
        "{error}"
    );
    Ok(())
}

/// The receipt schema is a JSON integer, not a numeric value that merely
/// compares equal to one after parsing.
#[test]
fn materialization_receipt_rejects_non_integer_schema_tokens() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let receipt_path = directory.path().join("materialization-receipt.json");
    let write_receipt = |schema_token: &str| -> anyhow::Result<()> {
        std::fs::write(
            &receipt_path,
            format!(
                "{{\"schema_version\": {schema_token}, \"asset_sha256\": [\"a\"], \"database_path\": \"reference.db\"}}"
            ),
        )?;
        Ok(())
    };

    write_receipt("1")?;
    MaterializationReceipt::load(&receipt_path)?;
    for schema_token in ["1.0", "1e0", "\"1\""] {
        write_receipt(schema_token)?;
        let error = MaterializationReceipt::load(&receipt_path)
            .err()
            .expect("a non-integer schema token must fail deserialization");
        assert!(
            matches!(error, FederatedRecallError::ParseArtifact { .. }),
            "{schema_token}: {error}"
        );
    }
    Ok(())
}

/// expect: "A materialized database whose live passage count differs from
/// the bundle pin fails closed." [P8]
#[test]
fn materialized_content_pin_mismatch_is_rejected() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let manifest_path = fixture(directory.path())?;
    let spec = materialized_spec(
        directory.path(),
        &manifest_path,
        &fixture_run_id(directory.path())?,
        hkask_storage::embedding_dim(),
        2,
        &"a".repeat(64),
        PASSPHRASE,
        &directory.path().join("reference.db"),
    )?;
    let error = ReadOnlyPassageSource::open(&spec, PASSPHRASE)
        .err()
        .expect("a passage count that differs from the bundle pin must fail closed");
    assert!(
        matches!(error, FederatedRecallError::SchemaMismatch { .. }),
        "{error}"
    );
    Ok(())
}

/// expect: "A bundle manifest naming a different sealed run than the run
/// identity fails closed." [P8]
#[test]
fn materialized_run_id_mismatch_is_rejected() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let manifest_path = fixture(directory.path())?;
    let spec = materialized_spec(
        directory.path(),
        &manifest_path,
        &"0".repeat(64),
        hkask_storage::embedding_dim(),
        1,
        &"a".repeat(64),
        PASSPHRASE,
        &directory.path().join("reference.db"),
    )?;
    let error = ReadOnlyPassageSource::open(&spec, PASSPHRASE)
        .err()
        .expect("a bundle pinning a different run must fail closed");
    assert!(
        matches!(error, FederatedRecallError::RunIdentityMismatch { .. }),
        "{error}"
    );
    Ok(())
}

/// expect: "A re-keyed database — the exact production materialization —
/// fails the sealed byte check but admits through the provenance chain
/// under the BUNDLE's declared key, not the caller's passphrase." [P8]
#[test]
fn rekeyed_database_admits_via_provenance_not_the_sealed_digest() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let manifest_path = fixture(directory.path())?;
    let database = directory.path().join("reference.db");
    {
        let opened = hkask_storage::open_database(&database.display().to_string(), PASSPHRASE)?;
        let pool = opened.sqlite_pool()?;
        pool.get()?
            .execute_batch("PRAGMA rekey='materialized-passphrase';")?;
    }
    for suffix in [".maintenance-lock", "-wal", "-shm"] {
        let sidecar = directory.path().join(format!("reference.db{suffix}"));
        if sidecar.exists() {
            std::fs::remove_file(sidecar)?;
        }
    }
    let manifest = FederatedSourcesManifest::load(&manifest_path)?;
    let error = ReadOnlyPassageSource::open(&manifest.sources[0], "materialized-passphrase")
        .err()
        .expect("a re-keyed database cannot reproduce the sealed bytes");
    assert!(
        matches!(error, FederatedRecallError::DigestMismatch { .. }),
        "{error}"
    );

    let spec = materialized_spec(
        directory.path(),
        &manifest_path,
        &fixture_run_id(directory.path())?,
        hkask_storage::embedding_dim(),
        1,
        &"a".repeat(64),
        // The bundle declares the key the database is actually locked with.
        "materialized-passphrase",
        &database,
    )?;
    // The caller passes the OLD passphrase — a key this database no longer
    // accepts. Admission must open via the bundle's declared key anyway:
    // the machine passphrase is never used for a materialized source.
    let source = ReadOnlyPassageSource::open(&spec, PASSPHRASE)?;
    search_fixture(&source)?;
    Ok(())
}
