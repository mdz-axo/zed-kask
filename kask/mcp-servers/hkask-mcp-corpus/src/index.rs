//! One owner for passage identity, durable publication, and invalidation.
//! Store operations are synchronous and serialized with cache mutations. Inference
//! runs outside the lock; scoped publication permits let clear/purge cancel old work.
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Weak};

use hkask_mcp_server::server::{McpToolError, map_io_error};
use hkask_memory::MemoryStore;
use hkask_storage::DatabaseRegistry;
use serde_json::{Value, json};

use crate::helpers::{map_memory_store_error, open_existing_memory_store, open_memory_store};

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Origin {
    Database(PathBuf),
    Ephemeral(String),
}

#[derive(Clone, Debug)]
pub(crate) struct IndexedPassage {
    pub text: Option<String>,
    pub metadata: Value,
    pub embedding: Vec<f32>,
    /// The embedding model that produced this row's vector — the model gate
    /// in `retrieve` compares it against the query's model identity so a
    /// model change degrades loudly instead of ranking cross-model cosine
    /// distances. Durable rows record the provider-confirmed actual form
    /// when the provider echoes one (matching what `corpus_embed` stores).
    pub model: String,
}

pub(crate) enum PublicationScope {
    Entities(Vec<String>),
}

impl PublicationScope {
    fn overlaps(&self, prefix: &str) -> bool {
        match self {
            Self::Entities(references) => references
                .iter()
                .any(|reference| reference.starts_with(prefix)),
        }
    }
}

pub(crate) struct Publication {
    origin: Origin,
    scope: PublicationScope,
    cancelled: AtomicBool,
}

impl Publication {
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed)
    }
}

pub(crate) struct DurableWrite {
    store: MemoryStore,
    writer: hkask_types::WebID,
    publication: Arc<Publication>,
}

impl DurableWrite {
    pub fn is_cancelled(&self) -> bool {
        self.publication.is_cancelled()
    }

    pub fn embedding_models_for_refs(
        &self,
        refs: &[String],
    ) -> Result<std::collections::BTreeMap<String, String>, McpToolError> {
        self.store
            .embedding_models_for_refs(refs)
            .map(|rows| rows.into_iter().collect())
            .map_err(|error| map_memory_store_error(error, "Cannot inspect existing embeddings"))
    }
}

#[derive(Default)]
struct IndexState {
    passages: BTreeMap<(Origin, String), IndexedPassage>,
    active: Vec<Weak<Publication>>,
}

#[derive(Default)]
pub(crate) struct PassageIndex {
    state: Mutex<IndexState>,
}

fn database_origin(path: &str) -> Result<Origin, McpToolError> {
    std::fs::canonicalize(path)
        .map(Origin::Database)
        .map_err(|error| map_io_error(error, "Cannot canonicalize corpus database"))
}

/// One passage item for `PassageIndex::publish_durable_batch`.
pub struct DurableBatchItem<'a> {
    pub entity_ref: hkask_storage::EntityRef,
    pub text: &'a str,
    pub embedding: &'a [f32],
    pub model: &'a str,
    pub origin_provider: Option<&'a str>,
    /// Raw corpus source (the JSONL `source`), preserved as `dc_source`
    /// provenance. `None` falls back to `entity_ref`.
    pub source: Option<&'a str>,
}

impl PassageIndex {
    fn lock(&self) -> Result<MutexGuard<'_, IndexState>, McpToolError> {
        self.state
            .lock()
            .map_err(|_| McpToolError::internal("Passage index mutex poisoned"))
    }

    fn begin(state: &mut IndexState, origin: Origin, scope: PublicationScope) -> Arc<Publication> {
        let publication = Arc::new(Publication {
            origin,
            scope,
            cancelled: AtomicBool::new(false),
        });
        state.active.retain(|entry| entry.strong_count() > 0);
        state.active.push(Arc::downgrade(&publication));
        publication
    }

    pub fn begin_durable(
        &self,
        registry: &DatabaseRegistry,
        path: &str,
        passphrase: &str,
        scope: PublicationScope,
        writer: hkask_types::WebID,
    ) -> Result<DurableWrite, McpToolError> {
        let mut state = self.lock()?;
        let store = open_memory_store(registry, path, passphrase)?;
        let publication = Self::begin(&mut state, database_origin(path)?, scope);
        Ok(DurableWrite {
            store,
            writer,
            publication,
        })
    }

    pub fn begin_ephemeral(
        &self,
        source: &str,
        references: Vec<String>,
    ) -> Result<Arc<Publication>, McpToolError> {
        let mut state = self.lock()?;
        Ok(Self::begin(
            &mut state,
            Origin::Ephemeral(source.into()),
            PublicationScope::Entities(references),
        ))
    }

    /// expect: Completed writes are searchable once, with their original passage text.
    /// [P8] Motivating: durable and warm retrieval agree.
    /// Publish a batch of corpus passages + vectors + optional origin metadata
    /// into durable storage in a single atomic SQLite transaction, then update
    /// the warm in-memory cache.
    pub fn publish_durable_batch(
        &self,
        write: &DurableWrite,
        items: &[DurableBatchItem<'_>],
        write_hmems: bool,
    ) -> Result<(), McpToolError> {
        if items.is_empty() {
            return Ok(());
        }
        for item in items {
            if item.text.is_empty() {
                return Err(McpToolError::invalid_argument(
                    "Corpus passage text must be nonempty so its precomputed vector matches the canonical passage",
                ));
            }
        }
        let mut state = self.lock()?;
        Self::check_publication(&write.publication)?;

        let mut prepared_hmems = Vec::with_capacity(if write_hmems { items.len() } else { 0 });
        for item in items {
            if write_hmems {
                let signals =
                    serde_json::to_value(hkask_memory::salience::compute_method_signals(item.text))
                        .map_err(|error| {
                            McpToolError::internal(format!(
                                "Cannot serialize method signals: {error}"
                            ))
                        })?;

                // Preserve the raw corpus source as dc_source provenance;
                // entity_ref is only the fallback when no source was supplied.
                let dc_source = item
                    .source
                    .map(str::trim)
                    .filter(|source| !source.is_empty())
                    .unwrap_or_else(|| item.entity_ref.as_str());
                let make_ontology = |proc_name: &str| {
                    let mut ontology = hkask_types::HMemOntology::state(
                        hkask_bridge_ontology::dc_bibo::DOCUMENT,
                        Vec::new(),
                        dc_source,
                    );
                    ontology.pko_procedure = Some(proc_name.to_string());
                    ontology.pko_step = Some(item.entity_ref.to_string());
                    ontology
                };

                let text_h_mem = hkask_storage::HMem::new(
                    &item.entity_ref,
                    "text",
                    json!(item.text),
                    write.writer,
                )
                .with_ontology(make_ontology("PassageIndex::publish_durable_batch"));
                let signals_h_mem = hkask_storage::HMem::new(
                    &item.entity_ref,
                    "method_signals",
                    signals,
                    write.writer,
                )
                .with_ontology(make_ontology("PassageIndex::publish_durable_batch"));
                let origin_h_mem = item
                    .origin_provider
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(|provider| {
                        hkask_storage::HMem::new(
                            &item.entity_ref,
                            "origin_provider",
                            json!(provider),
                            write.writer,
                        )
                        .with_ontology(make_ontology("PassageIndex::publish_origin_provider"))
                    });
                prepared_hmems.push((text_h_mem, signals_h_mem, origin_h_mem));
            }
        }

        let entries: Vec<hkask_storage::CorpusPassageBatchEntry<'_>> = if write_hmems {
            items
                .iter()
                .zip(prepared_hmems.iter())
                .map(|(item, (text_h_mem, signals_h_mem, origin_h_mem))| {
                    hkask_storage::CorpusPassageBatchEntry {
                        entity_ref: &item.entity_ref,
                        text_h_mem: Some(text_h_mem),
                        signals_h_mem: Some(signals_h_mem),
                        origin_h_mem: origin_h_mem.as_ref(),
                        vector: item.embedding,
                        model: item.model,
                        passage: item.text,
                    }
                })
                .collect()
        } else {
            items
                .iter()
                .map(|item| hkask_storage::CorpusPassageBatchEntry {
                    entity_ref: &item.entity_ref,
                    text_h_mem: None,
                    signals_h_mem: None,
                    origin_h_mem: None,
                    vector: item.embedding,
                    model: item.model,
                    passage: item.text,
                })
                .collect()
        };

        write
            .store
            .publish_corpus_batch(&entries)
            .map_err(|error| {
                map_memory_store_error(error, "Cannot publish corpus passage batch and embeddings")
            })?;

        // The durable write succeeded: only now may the warm cache drop the
        // previous rows. A failed transaction keeps the old passages
        // searchable (the DB still has them).
        for item in items {
            let key = (
                write.publication.origin.clone(),
                item.entity_ref.to_string(),
            );
            state.passages.remove(&key);
        }
        for item in items {
            let key = (
                write.publication.origin.clone(),
                item.entity_ref.to_string(),
            );
            state.passages.insert(
                key,
                IndexedPassage {
                    text: Some(item.text.into()),
                    metadata: json!({"entity_ref": item.entity_ref}),
                    embedding: item.embedding.to_vec(),
                    model: item.model.to_string(),
                },
            );
        }
        Ok(())
    }

    pub fn publish_ephemeral(
        &self,
        publication: &Publication,
        passages: &[(String, String)],
        vectors: Vec<Vec<f32>>,
        model: &str,
    ) -> Result<usize, McpToolError> {
        let mut state = self.lock()?;
        Self::check_publication(publication)?;
        let Origin::Ephemeral(source) = &publication.origin else {
            return Err(McpToolError::invalid_argument(
                "Ephemeral publication requires an ephemeral origin",
            ));
        };
        // Replace-set semantics: a re-chunked source may have fewer
        // passages, so drop every prior entry for this ephemeral origin
        // before inserting the new set. Otherwise trailing passages from
        // the previous publish stay searchable.
        state
            .passages
            .retain(|(origin, _), _| origin != &publication.origin);
        for (position, ((entity_ref, text), embedding)) in passages.iter().zip(vectors).enumerate()
        {
            state.passages.insert(
                (publication.origin.clone(), entity_ref.clone()),
                IndexedPassage {
                    text: Some(text.clone()),
                    metadata: json!({"entity_ref":entity_ref,"source":source,"position":position}),
                    embedding,
                    model: model.to_string(),
                },
            );
        }
        Ok(passages.len())
    }

    fn check_publication(publication: &Publication) -> Result<(), McpToolError> {
        if publication.is_cancelled() {
            return Err(McpToolError::failed_precondition(
                "Passage publication cancelled by corpus_clear_index or an overlapping corpus_purge_qa; rerun the operation to publish new data",
            ));
        }
        Ok(())
    }

    pub fn retrieve(
        &self,
        query: &[f32],
        k: usize,
        min_score: f32,
        query_model: &str,
        query_actual_model: Option<&str>,
    ) -> Result<Retrieval, McpToolError> {
        let state = self.lock()?;
        let total_indexed = state.passages.len();
        let dimension_mismatch = state
            .passages
            .values()
            .filter(|passage| passage.embedding.len() != query.len())
            .count();
        if total_indexed > 0 && dimension_mismatch == total_indexed {
            let stored = state
                .passages
                .values()
                .next()
                .map_or(0, |passage| passage.embedding.len());
            return Err(McpToolError::unavailable(format!(
                "Query embedding has dimension {} but all {total_indexed} stored embeddings have \
                 dimension {stored}; no stored passage can match. The configured embedding model \
                 or HKASK_EMBEDDING_DIM changed — re-embed the corpus or clear the index.",
                query.len()
            )));
        }
        // Model gate, mirroring the dimension gate: same-width vectors from
        // different embedding models produce meaningless cosine distances.
        // Dimension-compatible rows whose recorded model matches neither the
        // query's requested model nor its provider-confirmed actual model
        // are skipped and counted — a model change degrades loudly, never
        // silently poisons rankings.
        let model_mismatch = state
            .passages
            .values()
            .filter(|passage| {
                passage.embedding.len() == query.len()
                    && passage.model != query_model
                    && !query_actual_model.is_some_and(|actual| actual == passage.model)
            })
            .count();
        if total_indexed > 0 && model_mismatch == total_indexed {
            return Err(McpToolError::unavailable(format!(
                "Query model '{query_model}' matches none of the {model_mismatch} stored \
                 embeddings (all recorded under a different embedding model); no stored \
                 passage can match. The configured embedding model changed — re-embed the \
                 corpus or clear the index."
            )));
        }
        Ok(Retrieval {
            total_indexed,
            missing_text: state
                .passages
                .values()
                .filter(|passage| passage.text.is_none())
                .count(),
            dimension_mismatch,
            model_mismatch,
            matches: search_passages(
                state
                    .passages
                    .values()
                    .filter(|passage| passage.embedding.len() == query.len())
                    .filter(|passage| {
                        passage.model == query_model
                            || query_actual_model.is_some_and(|actual| actual == passage.model)
                    }),
                query,
                k,
                min_score,
            ),
        })
    }

    pub fn clear(&self) -> Result<usize, McpToolError> {
        let mut state = self.lock()?;
        for publication in state.active.iter().filter_map(Weak::upgrade) {
            publication.cancelled.store(true, Ordering::Relaxed);
        }
        let count = state.passages.len();
        state.passages.clear();
        Ok(count)
    }

    /// Signal cancellation to in-flight publications for one DB/prefix
    /// without opening the database. `corpus_purge_qa` calls this before it
    /// waits for the operation scope: the in-flight writer must learn it is
    /// cancelled, finish, and release the scope, or the purge would deadlock
    /// behind the very work it is trying to stop.
    pub fn cancel_for_purge(&self, path: &str, prefix: &str) -> Result<(), McpToolError> {
        let mut state = self.lock()?;
        let origin = database_origin(path)?;
        Self::cancel_matching(&mut state, &origin, prefix);
        Ok(())
    }

    fn cancel_matching(state: &mut IndexState, origin: &Origin, prefix: &str) {
        for publication in state.active.iter().filter_map(Weak::upgrade) {
            if &publication.origin == origin && publication.scope.overlaps(prefix) {
                publication.cancelled.store(true, Ordering::Relaxed);
            }
        }
    }

    /// expect: Purging one DB/prefix stops its warm results without losing other corpora.
    /// [P8] Motivating: provenance-aware invalidation.
    /// pre: DB opens; post: matching cache and pending publications are invalidated
    /// even when subsequent durable deletion fails; failures never claim zero counts.
    pub fn purge(
        &self,
        registry: &DatabaseRegistry,
        path: &str,
        passphrase: &str,
        prefix: &str,
    ) -> Result<Value, McpToolError> {
        let mut state = self.lock()?;
        let store = open_existing_memory_store(registry, path, passphrase)?;
        let origin = database_origin(path)?;
        state.passages.retain(|(entry_origin, entity_ref), _| {
            entry_origin != &origin || !entity_ref.starts_with(prefix)
        });
        Self::cancel_matching(&mut state, &origin, prefix);
        let before = store.embedding_count().map_err(|error| {
            map_memory_store_error(
                error,
                "Embedding count before purge failed; cache invalidated",
            )
        })?;
        let references = store.embeddings_by_prefix(prefix).map_err(|error| {
            map_memory_store_error(error, "Embedding query for purge failed; cache invalidated")
        })?;
        let mut purged = 0;
        // Unlike MemoryStore::purge_by_prefix, the per-entity API propagates
        // deletion errors. Exact starts_with also excludes SQL LIKE wildcards.
        for (entity_ref, _) in references {
            if entity_ref.starts_with(prefix) {
                purged += store
                    .delete_embeddings_by_entity(&entity_ref)
                    .map_err(|error| {
                        map_memory_store_error(
                            error,
                            "Embedding purge partially applied; cache invalidated",
                        )
                    })?;
            }
        }
        // Bulk literal-prefix deletion has no recall-query cap or SQL wildcard
        // expansion, so unrelated newer rows cannot hide matching older rows.
        let purged_h_mems = store
            .delete_h_mems_by_entity_prefix(prefix)
            .map_err(|error| {
                map_memory_store_error(
                    error,
                    "h_mem purge failed; embeddings already purged and cache invalidated",
                )
            })?;
        let after = store.embedding_count().map_err(|error| {
            map_memory_store_error(
                error,
                "Embedding count after purge failed; cache invalidated",
            )
        })?;
        Ok(
            json!({"prefix":prefix,"embeddings_before":before,"embeddings_purged":purged,"embeddings_after":after,"h_mems_purged":purged_h_mems}),
        )
    }
}

pub(crate) fn validate_vectors(vectors: &[Vec<f32>], expected: usize) -> Result<(), McpToolError> {
    if vectors.len() != expected
        || vectors.iter().any(|vector| {
            vector.len() != hkask_storage::embedding_dim()
                || vector.iter().any(|value| !value.is_finite())
        })
    {
        return Err(McpToolError::unavailable(format!(
            "Embedding response must contain {expected} finite vectors of dimension {}; got {} vectors",
            hkask_storage::embedding_dim(),
            vectors.len()
        )));
    }
    Ok(())
}

/// Only selected matches are cloned; large corpus vectors stay under the owner.
#[derive(Debug)]
pub(crate) struct RetrievedPassage {
    pub score: f32,
    pub passage: IndexedPassage,
}

#[derive(Debug)]
pub(crate) struct Retrieval {
    pub total_indexed: usize,
    pub missing_text: usize,
    /// Stored embeddings whose vector length differs from the query's — they
    /// cannot be scored and are excluded from `matches`.
    pub dimension_mismatch: usize,
    /// Dimension-compatible stored embeddings whose recorded model matches
    /// neither the query's requested nor its provider-confirmed actual
    /// model — excluded from `matches` and counted, so an embedding-model
    /// change reads as loud degradation, never as silent cross-model
    /// ranking or as an empty index.
    pub model_mismatch: usize,
    pub matches: Vec<RetrievedPassage>,
}

pub(crate) fn search_passages<'a>(
    passages: impl Iterator<Item = &'a IndexedPassage>,
    query: &[f32],
    k: usize,
    min_score: f32,
) -> Vec<RetrievedPassage> {
    let mut scored: Vec<_> = passages
        .map(|passage| {
            // Retrieval ranking treats anti-correlated passages as equally
            // irrelevant rather than actively penalized: clamp to [0, 1] here
            // (the shared similarity fn is deliberately unclamped; see
            // hkask_types::similarity). NOTE: this clamp masks genuine
            // negative correlations — flagged in the 2026-12-01 audit (S-05)
            // for an operator ruling before changing.
            let sim = hkask_types::similarity::cosine_similarity(query, &passage.embedding)
                .clamp(0.0, 1.0) as f32;
            (sim, passage)
        })
        .filter(|(score, _)| min_score <= 0.0 || *score >= min_score)
        .collect();
    scored.sort_by(|left, right| right.0.total_cmp(&left.0));
    scored.truncate(k);
    scored
        .into_iter()
        .map(|(score, passage)| RetrievedPassage {
            score,
            passage: passage.clone(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Insert one indexed passage row — the shared insertion spine of the
    /// index fixtures: the (Ephemeral("test"), chunk:{position}) key with
    /// the passage text, entity_ref metadata, and the caller's embedding
    /// and model. The lock scope and the row iteration stay per-test.
    fn seed_row(state: &mut IndexState, position: usize, embedding: Vec<f32>, model: &str) {
        let entity_ref = format!("chunk:{position}");
        state.passages.insert(
            (Origin::Ephemeral("test".into()), entity_ref.clone()),
            IndexedPassage {
                text: Some("passage".into()),
                metadata: json!({"entity_ref": entity_ref}),
                embedding,
                model: model.to_string(),
            },
        );
    }

    fn index_with(embeddings: &[&[f32]]) -> PassageIndex {
        let index = PassageIndex::default();
        {
            let mut state = index.lock().expect("index lock");
            for (position, embedding) in embeddings.iter().enumerate() {
                seed_row(&mut state, position, embedding.to_vec(), "test-model");
            }
        }
        index
    }

    #[test]
    fn ephemeral_republish_replaces_the_source_set() -> anyhow::Result<()> {
        let index = PassageIndex::default();
        let first = index.begin_ephemeral("source", vec!["a".into(), "b".into()])?;
        index.publish_ephemeral(
            &first,
            &[("a".into(), "A".into()), ("b".into(), "B".into())],
            vec![vec![1.0], vec![1.0]],
            "test-model",
        )?;
        assert_eq!(index.state.lock().expect("lock").passages.len(), 2);

        let second = index.begin_ephemeral("source", vec!["a".into()])?;
        index.publish_ephemeral(
            &second,
            &[("a".into(), "A2".into())],
            vec![vec![1.0]],
            "test-model",
        )?;
        let state = index.state.lock().expect("lock");
        assert_eq!(state.passages.len(), 1, "the trailing passage is gone");
        assert!(
            state
                .passages
                .contains_key(&(Origin::Ephemeral("source".into()), "a".into()))
        );
        Ok(())
    }

    #[test]
    fn durable_revision_keeps_passage_and_embedding_in_agreement() -> anyhow::Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("corpus.db");
        let path = path.to_str().expect("UTF-8 fixture path");
        let index = PassageIndex::default();
        let registry = hkask_storage::DatabaseRegistry::new();
        let entity = "corpus:test:passage";
        let write = index.begin_durable(
            &registry,
            path,
            "semantic-fixture-key",
            PublicationScope::Entities(vec![entity.into()]),
            hkask_types::WebID::new(),
        )?;
        let vector = vec![1.0; hkask_storage::embedding_dim()];
        let publish_one = |text: &str, emb: &[f32]| {
            index.publish_durable_batch(
                &write,
                &[DurableBatchItem {
                    entity_ref: hkask_storage::EntityRef::from(entity),
                    text,
                    embedding: emb,
                    model: "test-model",
                    origin_provider: None,
                    source: None,
                }],
                true,
            )
        };
        let error = publish_one("", &vector)
            .expect_err("empty precomputed passage cannot be normalized after embedding");
        assert_eq!(error.kind, hkask_types::McpErrorKind::InvalidArgument);
        assert!(write.store.query_deduped_untouched(entity)?.is_empty());
        publish_one("original passage", &vector)?;
        publish_one("revised passage", &vector)?;
        let rows = write.store.query_deduped_untouched(entity)?;
        let row = rows
            .iter()
            .find(|row| row.attribute == "text")
            .expect("passage row");
        assert_eq!(rows.len(), 2, "one passage plus its raw method metadata");
        assert_eq!(
            hkask_memory::semantic_passage_for_h_mem(row).as_deref(),
            Some("revised passage")
        );
        assert!(
            write
                .store
                .has_embedding_for_passage(entity, "revised passage")?
        );
        assert!(
            !write
                .store
                .has_embedding_for_passage(entity, "original passage")?
        );
        assert_eq!(write.store.embedding_count()?, 1);
        let warm = index.retrieve(&vector, 5, 0.0, "test-model", None)?;
        assert_eq!(
            warm.matches[0].passage.text.as_deref(),
            Some("revised passage")
        );
        assert!(publish_one("failed revision", &[]).is_err());
        assert!(
            write.store.get_by_id(&row.id)?.is_some(),
            "invalid vector cannot replace the passage row"
        );
        let warm_after_failure = index.retrieve(&vector, 5, 0.0, "test-model", None)?;
        assert_eq!(
            warm_after_failure.matches[0].passage.text.as_deref(),
            Some("revised passage"),
            "a failed durable write must not evict the warm passage"
        );
        let cold = MemoryStore::open_existing(
            &registry,
            path,
            "semantic-fixture-key",
            hkask_storage::embedding_dim(),
        )?;
        let hits = cold.search_similar(&vector, 5, "test-model", None)?;
        assert_eq!(hits.results.len(), 1);
        assert_eq!(
            hits.results[0].embedding.passage_text.as_deref(),
            Some("revised passage")
        );
        Ok(())
    }

    /// BH-008: a query whose dimension matches no stored embedding must fail
    /// visibly, never return score-0.0 matches that read as irrelevant content.
    #[test]
    fn query_dimension_mismatch_is_surfaced() {
        let index = index_with(&[&[0.1, 0.2, 0.3], &[0.4, 0.5, 0.6]]);

        let error = index
            .retrieve(&[1.0, 0.0], 5, 0.0, "test-model", None)
            .expect_err("a dimension mismatch must be surfaced");
        let message = error.to_string();
        assert!(
            message.contains("dimension 2"),
            "must name the query dimension: {message}"
        );
        assert!(
            message.contains("dimension 3"),
            "must name the stored dimension: {message}"
        );
    }

    /// A partial mismatch returns only the dimension-compatible matches and
    /// reports how many stored embeddings were skipped.
    #[test]
    fn partial_dimension_mismatch_is_reported() {
        let index = index_with(&[&[0.1, 0.2, 0.3], &[1.0, 0.0]]);

        let retrieval = index
            .retrieve(&[1.0, 0.0], 5, 0.0, "test-model", None)
            .expect("a matching-dimension passage exists");
        assert_eq!(retrieval.dimension_mismatch, 1);
        assert_eq!(
            retrieval.matches.len(),
            1,
            "only the matching-dimension passage is scored"
        );
    }

    /// The model gate: same-width rows from a different embedding model are
    /// skipped and counted, never silently ranked — the 0.6B→8B migration
    /// class where both models emit the same vector width. A row stored
    /// under the provider-confirmed actual form matches a query carrying
    /// that actual identity (the requested/actual echo divergence).
    #[test]
    fn partial_model_mismatch_is_reported() {
        let index = PassageIndex::default();
        {
            let mut state = index.lock().expect("index lock");
            for (position, model) in [
                (0, "OpenRouter/qwen/qwen3-embedding-8b"),
                (1, "qwen3-embedding:0.6b"),
                (2, "Qwen/Qwen3-Embedding-8B"),
            ] {
                seed_row(&mut state, position, vec![1.0, 0.0], model);
            }
        }

        let retrieval = index
            .retrieve(
                &[1.0, 0.0],
                5,
                0.0,
                "OpenRouter/qwen/qwen3-embedding-8b",
                Some("Qwen/Qwen3-Embedding-8B"),
            )
            .expect("matching-model passages exist");
        assert_eq!(retrieval.model_mismatch, 1, "the legacy row is counted");
        assert_eq!(
            retrieval.matches.len(),
            2,
            "requested-form and actual-form rows both match; the legacy row is skipped"
        );
    }

    /// All dimension-compatible rows from another model must fail visibly,
    /// never return score-0.0 matches that read as irrelevant content.
    #[test]
    fn total_model_mismatch_is_surfaced() {
        let index = PassageIndex::default();
        {
            let mut state = index.lock().expect("index lock");
            for position in 0..2 {
                seed_row(&mut state, position, vec![1.0, 0.0], "qwen3-embedding:0.6b");
            }
        }

        let error = index
            .retrieve(&[1.0, 0.0], 5, 0.0, "test-model", None)
            .expect_err("a total model mismatch must be surfaced");
        let message = error.to_string();
        assert!(
            message.contains("different embedding model"),
            "must name the model-change cause: {message}"
        );
    }
}
