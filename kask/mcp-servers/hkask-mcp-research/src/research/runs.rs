//! Research-run ledger — the server's non-repudiable record of what its
//! tools actually returned under a run, and (Commit 3) the agent's declared
//! verification states validated against that record.
//!
//! Feynman's `ResearchRun` manifest is agent-authored and can claim
//! anything; this design cannot be lied to about the server's own output:
//! rows with `recorded_by='server'` are written only by the server's tools,
//! from the results those tools actually returned (C2, the zed-kask
//! strengthening). The ledger is the research database's only content.

use rusqlite::Connection;
use rusqlite::OptionalExtension;

use crate::research::evidence::{DEFAULT_PROFILE, score_evidence_set};
use crate::research::types::EvaluateArtifact;
use hkask_types::time::now_rfc3339;

/// Cap for the `excerpt` audit copy: enough to identify the content (and to
/// shingle-cluster it in the manifest's confidence recompute), not a
/// content store — the `corpus_ref` seam carries the durable copy.
pub(crate) const RUN_SOURCE_EXCERPT_MAX_CHARS: usize = 512;

/// A begun run, as returned to the tool layer.
pub(crate) struct NewResearchRun {
    pub run_id: String,
}

/// Begin a run: `run_id` is `blake3(question || began_at)[..16]`, so the
/// identifier is deterministic in its inputs and collision-safe at operator
/// scale (16 hex chars).
pub(crate) fn begin_research_run(
    connection: &Connection,
    question: &str,
) -> Result<NewResearchRun, anyhow::Error> {
    let began_at = now_rfc3339();
    let mut hasher = blake3::Hasher::new();
    hasher.update(question.as_bytes());
    hasher.update(began_at.as_bytes());
    let run_id = hasher.finalize().to_hex().to_string()[..16].to_string();
    connection.execute(
        "INSERT INTO research_runs (run_id, question, status, began_at, updated_at) \
         VALUES (?1, ?2, 'planned', ?3, ?3)",
        rusqlite::params![run_id, question, began_at],
    )?;
    Ok(NewResearchRun { run_id })
}

/// One server-observed source to append to a run's ledger. Owned strings:
/// the append crosses into `spawn_db` and must be `Send + 'static`.
pub(crate) struct RunSourceRecord {
    pub url: String,
    pub provider: Option<String>,
    pub title: Option<String>,
    pub published: Option<String>,
    pub source: Option<String>,
    pub excerpt: Option<String>,
}

/// Append server-observed sources (`recorded_by='server'`). An existing
/// server row wins outright — first observation wins — so a re-serve in
/// the same run never clobbers the audit copy. An agent-declared row is
/// upgraded: the server-observed fields and `recorded_by` replace the
/// agent's empty placeholders while its verification annotations and
/// original `recorded_at` are preserved (F089). Returns the number of rows
/// inserted or upgraded. A nonexistent `run_id` fails the foreign key and
/// surfaces to the caller.
///
/// One transaction: the records of one tool call are recorded together or
/// not at all. They were separate statements, so a failure partway left
/// the earlier rows in the ledger while the caller was told `recorded: 0`.
pub(crate) fn append_run_sources(
    connection: &Connection,
    run_id: &str,
    sources: &[RunSourceRecord],
) -> Result<usize, anyhow::Error> {
    let recorded_at = now_rfc3339();
    let mut inserted = 0usize;
    let transaction = connection.unchecked_transaction()?;
    for record in sources {
        let excerpt = record.excerpt.as_deref().map(|text| {
            if text.chars().count() > RUN_SOURCE_EXCERPT_MAX_CHARS {
                text.chars()
                    .take(RUN_SOURCE_EXCERPT_MAX_CHARS)
                    .collect::<String>()
            } else {
                text.to_string()
            }
        });
        // F089: `INSERT OR IGNORE` discarded the server observation when
        // an agent annotation had already created the (run_id, url) row,
        // leaving recorded_by='agent' and blocking completed/partial
        // finishes. Upgrade agent-only rows with the server-observed
        // fields; the WHERE clause keeps first-observation-wins for rows
        // the server already recorded. Verification fields, corpus_ref and
        // recorded_at are deliberately absent from the SET list — the
        // agent's annotations and the row's original timestamp survive.
        inserted += transaction.execute(
            "INSERT INTO run_sources \
             (run_id, url, provider, title, published, source, excerpt, \
              corpus_ref, recorded_by, verification_state, verification_basis, recorded_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, NULL, 'server', NULL, NULL, ?8) \
             ON CONFLICT(run_id, url) DO UPDATE SET \
               provider = excluded.provider, \
               title = excluded.title, \
               published = excluded.published, \
               source = excluded.source, \
               excerpt = excluded.excerpt, \
               recorded_by = 'server' \
             WHERE run_sources.recorded_by = 'agent'",
            rusqlite::params![
                run_id,
                record.url,
                record.provider,
                record.title,
                record.published,
                record.source,
                excerpt,
                recorded_at
            ],
        )?;
    }
    transaction.commit()?;
    Ok(inserted)
}

/// The terminal statuses a run can be finished with. `planned`/`running`
/// are not finishes — they are the states a finish moves FROM.
pub(crate) const FINISH_STATUSES: &[&str] = &["completed", "partial", "blocked", "failed"];

/// Mark a research run finished (operator ruling 2026-09-29, D6). The
/// sources ledger is never touched — the transition appends one row to
/// `research_run_status_history` (the audit trail) and updates the run
/// row's latest-status fields. Enforces the record-level rule already
/// pinned by `validate_research_run`: `completed`/`partial` require at
/// least one server-recorded source. `None` when the run does not exist.
pub(crate) fn finish_research_run(
    connection: &Connection,
    run_id: &str,
    status: &str,
    note: Option<&str>,
) -> Result<Option<serde_json::Value>, FinishRunError> {
    if !FINISH_STATUSES.contains(&status) {
        return Err(FinishRunError::InvalidStatus(status.to_string()));
    }
    // One write transaction: the terminal-status check, the conditional
    // status update, and the history row commit together. The UPDATE's
    // `status NOT IN (...)` predicate is the concurrency guard — a second
    // finisher that read `planned` before the first commit updates zero
    // rows and is refused instead of overwriting the terminal status.
    let transaction = connection
        .unchecked_transaction()
        .map_err(|e| FinishRunError::Db(e.into()))?;
    let Some((question, from_status, began_at)) = transaction
        .query_row(
            "SELECT question, status, began_at FROM research_runs WHERE run_id = ?1",
            [run_id],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            },
        )
        .optional()
        .map_err(|e| FinishRunError::Db(e.into()))?
    else {
        return Ok(None);
    };
    // S-08: a finished run is terminal — refuse re-finishing it.
    if FINISH_STATUSES.contains(&from_status.as_str()) {
        return Err(FinishRunError::AlreadyFinished(from_status));
    }
    let has_server_recorded: bool = transaction
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM run_sources WHERE run_id = ?1 \
             AND recorded_by = 'server')",
            [run_id],
            |row| row.get(0),
        )
        .map_err(|e| FinishRunError::Db(e.into()))?;
    if (status == "completed" || status == "partial") && !has_server_recorded {
        return Err(FinishRunError::RequiresServerSource(status.to_string()));
    }
    let at = now_rfc3339();
    let updated = transaction
        .execute(
            "UPDATE research_runs SET status = ?2, updated_at = ?3 \
             WHERE run_id = ?1 \
             AND status NOT IN ('completed','partial','blocked','failed')",
            rusqlite::params![run_id, status, at],
        )
        .map_err(|e| FinishRunError::Db(e.into()))?;
    if updated != 1 {
        return Err(FinishRunError::AlreadyFinished(from_status));
    }
    transaction
        .execute(
            "INSERT INTO research_run_status_history \
             (run_id, from_status, to_status, note, at) VALUES (?1, ?2, ?3, ?4, ?5)",
            rusqlite::params![run_id, from_status, status, note, at],
        )
        .map_err(|e| FinishRunError::Db(e.into()))?;
    transaction
        .commit()
        .map_err(|e| FinishRunError::Db(e.into()))?;
    Ok(Some(serde_json::json!({
        "run_id": run_id,
        "question": question,
        "status": status,
        "from_status": from_status,
        "began_at": began_at,
        "finished_at": at,
        "note": note,
    })))
}

/// Errors from [`finish_research_run`], classified per variant.
#[derive(Debug, thiserror::Error)]
pub(crate) enum FinishRunError {
    #[error("invalid finish status '{0}' — must be one of completed|partial|blocked|failed")]
    InvalidStatus(String),
    #[error(
        "status '{0}' requires at least one server-recorded source — finish as blocked or failed instead"
    )]
    RequiresServerSource(String),
    #[error("research run is already finished with status '{0}'")]
    AlreadyFinished(String),
    #[error("research run store failure: {0}")]
    Db(#[from] anyhow::Error),
}

/// The run manifest: question, status, timestamps, every source row (the
/// audit trail), and per-source confidence recomputed server-side from the
/// ledger's own excerpt copies (Commit 1's scorer — deterministic, G3
/// contract). `None` when the run does not exist.
pub(crate) fn get_research_run(
    connection: &Connection,
    run_id: &str,
) -> Result<Option<serde_json::Value>, anyhow::Error> {
    let Some((question, status, began_at, updated_at)) = connection
        .query_row(
            "SELECT question, status, began_at, updated_at FROM research_runs \
             WHERE run_id = ?1",
            [run_id],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                ))
            },
        )
        .optional()?
    else {
        return Ok(None);
    };

    let mut statement = connection.prepare(
        "SELECT url, provider, title, published, source, excerpt, corpus_ref, \
         recorded_by, verification_state, verification_basis, recorded_at \
         FROM run_sources WHERE run_id = ?1 ORDER BY recorded_at, url",
    )?;
    let rows: Vec<(
        String,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
        String,
        Option<String>,
        Option<String>,
        String,
    )> = statement
        .query_map([run_id], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
                row.get(5)?,
                row.get(6)?,
                row.get(7)?,
                row.get(8)?,
                row.get(9)?,
                row.get(10)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;

    // Server-side confidence recompute from the ledger's own copies — the
    // manifest's scores are the server's, not the agent's claim.
    let artifacts: Vec<EvaluateArtifact> = rows
        .iter()
        .map(|row| EvaluateArtifact {
            url: row.0.clone(),
            title: row.2.clone(),
            published: row.3.clone(),
            source: row.4.clone(),
            content: row.5.clone(),
        })
        .collect();
    let scored = if artifacts.is_empty() {
        None
    } else {
        Some(score_evidence_set(&artifacts, &DEFAULT_PROFILE, None))
    };

    let sources: Vec<serde_json::Value> = rows
        .iter()
        .zip(
            scored
                .as_ref()
                .map_or(&Vec::new(), |report| &report.artifacts)
                .iter(),
        )
        .map(|(row, score)| {
            serde_json::json!({
                "url": row.0,
                "provider": row.1,
                "title": row.2,
                "published": row.3,
                "source": row.4,
                "excerpt": row.5,
                "corpus_ref": row.6,
                "recorded_by": row.7,
                "verification_state": row.8,
                "verification_basis": row.9,
                "recorded_at": row.10,
                "confidence": score.confidence,
            })
        })
        .collect();

    // The validation block: the pure validator's verdict over the
    // manifest's own data, surfaced — never silent.
    let record = ResearchRunRecord {
        question: question.clone(),
        status: status.clone(),
        sources: rows
            .iter()
            .map(|row| RunSourceState {
                url: row.0.clone(),
                recorded_by: row.7.clone(),
                verification_state: row.8.clone(),
                verification_basis: row.9.clone(),
            })
            .collect(),
    };
    let validation = match validate_research_run(&record) {
        Ok(()) => serde_json::json!({ "valid": true }),
        Err(violations) => serde_json::json!({
            "valid": false,
            "violations": violations,
        }),
    };

    // The status-transition history (D6): every finish appends one row; the
    // manifest surfaces the full audit trail so a terminal status is
    // readable WITH its provenance, not just its latest value. Empty for a
    // run that was never finished.
    let mut statement = connection.prepare(
        "SELECT from_status, to_status, note, at FROM research_run_status_history \
         WHERE run_id = ?1 ORDER BY at",
    )?;
    let status_history: Vec<serde_json::Value> = statement
        .query_map([run_id], |row| {
            Ok(serde_json::json!({
                "from_status": row.get::<_, String>(0)?,
                "to_status": row.get::<_, String>(1)?,
                "note": row.get::<_, Option<String>>(2)?,
                "at": row.get::<_, String>(3)?,
            }))
        })?
        .collect::<Result<Vec<_>, _>>()?;

    Ok(Some(serde_json::json!({
        "run_id": run_id,
        "question": question,
        "status": status,
        "began_at": began_at,
        "updated_at": updated_at,
        "sources": sources,
        "status_history": status_history,
        "validation": validation,
    })))
}

/// The verification states an agent may declare (Feynman's
/// `verificationStateValues`). `verified` is special: it requires a
/// server-recorded row and a basis (the fail-closed gate).
pub(crate) const VERIFICATION_STATES: &[&str] = &[
    "not_checked",
    "inferred",
    "partial",
    "verified",
    "blocked",
    "failed",
];

/// Run lifecycle statuses.
pub(crate) const RUN_STATUSES: &[&str] = &[
    "planned",
    "running",
    "completed",
    "partial",
    "blocked",
    "failed",
];

/// The manifest data the pure validator reasons over.
pub(crate) struct ResearchRunRecord {
    pub question: String,
    pub status: String,
    pub sources: Vec<RunSourceState>,
}

pub(crate) struct RunSourceState {
    pub url: String,
    pub recorded_by: String,
    pub verification_state: Option<String>,
    pub verification_basis: Option<String>,
}

/// Feynman's `validateResearchRun`, adapted: every rule names its violated
/// invariant in the returned message. The `verified` gate is the zed-kask
/// strengthening — the server refuses verification claims about sources it
/// never served under the run (Decision 4, strict / fail-closed).
pub(crate) fn validate_research_run(record: &ResearchRunRecord) -> Result<(), Vec<String>> {
    let mut violations: Vec<String> = Vec::new();
    if record.question.trim().is_empty() {
        violations.push("question must not be empty".to_string());
    }
    if !RUN_STATUSES.contains(&record.status.as_str()) {
        violations.push(format!(
            "status '{}' is not one of {}",
            record.status,
            RUN_STATUSES.join("|")
        ));
    }
    let has_server_recorded = record
        .sources
        .iter()
        .any(|source| source.recorded_by == "server");
    if (record.status == "completed" || record.status == "partial") && !has_server_recorded {
        violations.push(format!(
            "status '{}' requires at least one server-recorded source",
            record.status
        ));
    }
    for source in &record.sources {
        let Some(state) = source.verification_state.as_deref() else {
            continue;
        };
        if !VERIFICATION_STATES.contains(&state) {
            violations.push(format!(
                "verification_state '{}' for {} is not one of {}",
                state,
                source.url,
                VERIFICATION_STATES.join("|")
            ));
            continue;
        }
        if state == "verified" {
            if source.recorded_by != "server" {
                violations.push(format!(
                    "verified annotation for {} requires a server-recorded \
                     source — the server never served it under this run",
                    source.url
                ));
            }
            if source
                .verification_basis
                .as_deref()
                .map(str::trim)
                .unwrap_or("")
                .is_empty()
            {
                violations.push(format!(
                    "verified annotation for {} requires a basis",
                    source.url
                ));
            }
        }
    }
    if violations.is_empty() {
        Ok(())
    } else {
        Err(violations)
    }
}

/// Typed failures for annotation — the tool maps each to its MCP error
/// kind (not_found / invalid_argument / db classification).
#[derive(Debug)]
pub(crate) enum AnnotateError {
    RunNotFound,
    Invalid(String),
    Db(anyhow::Error),
}

/// Annotate a run's source with an agent-declared verification state.
/// Upsert-idempotent on the PRIMARY KEY (run_id, url): an existing row
/// (server-recorded or agent-declared) has its verification fields
/// updated; a URL the ledger has never seen is inserted as an
/// agent-declared row. `verified` is accepted only for an existing
/// server-recorded row and only with a basis — otherwise `Invalid`, the
/// fail-closed gate.
pub(crate) fn annotate_run_source(
    connection: &Connection,
    run_id: &str,
    url: &str,
    verification_state: &str,
    verification_basis: Option<&str>,
) -> Result<(), AnnotateError> {
    if !VERIFICATION_STATES.contains(&verification_state) {
        return Err(AnnotateError::Invalid(format!(
            "verification_state '{verification_state}' is not one of {}",
            VERIFICATION_STATES.join("|")
        )));
    }
    let run_exists: bool = connection
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM research_runs WHERE run_id = ?1)",
            [run_id],
            |row| row.get(0),
        )
        .map_err(|error| AnnotateError::Db(error.into()))?;
    if !run_exists {
        return Err(AnnotateError::RunNotFound);
    }
    if verification_state == "verified" {
        let server_recorded: bool = connection
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM run_sources \
                 WHERE run_id = ?1 AND url = ?2 AND recorded_by = 'server')",
                rusqlite::params![run_id, url],
                |row| row.get(0),
            )
            .map_err(|error| AnnotateError::Db(error.into()))?;
        if !server_recorded {
            return Err(AnnotateError::Invalid(format!(
                "verified requires a server-recorded source — \
                 the server never served {url} under this run"
            )));
        }
        if verification_basis.map(str::trim).unwrap_or("").is_empty() {
            return Err(AnnotateError::Invalid(format!(
                "verified annotation for {url} requires a basis"
            )));
        }
    }
    let recorded_at = now_rfc3339();
    let updated = connection
        .execute(
            "UPDATE run_sources SET verification_state = ?1, verification_basis = ?2 \
             WHERE run_id = ?3 AND url = ?4",
            rusqlite::params![verification_state, verification_basis, run_id, url],
        )
        .map_err(|error| AnnotateError::Db(error.into()))?;
    if updated == 0 {
        connection
            .execute(
                "INSERT INTO run_sources \
                 (run_id, url, provider, title, published, source, excerpt, corpus_ref, \
                  recorded_by, verification_state, verification_basis, recorded_at) \
                 VALUES (?1, ?2, NULL, NULL, NULL, NULL, NULL, NULL, 'agent', ?3, ?4, ?5)",
                rusqlite::params![
                    run_id,
                    url,
                    verification_state,
                    verification_basis,
                    recorded_at
                ],
            )
            .map_err(|error| AnnotateError::Db(error.into()))?;
    }
    Ok(())
}

#[cfg(test)]
mod run_validation_tests {
    use super::*;

    fn source(
        url: &str,
        recorded_by: &str,
        verification_state: Option<&str>,
        verification_basis: Option<&str>,
    ) -> RunSourceState {
        RunSourceState {
            url: url.to_string(),
            recorded_by: recorded_by.to_string(),
            verification_state: verification_state.map(str::to_string),
            verification_basis: verification_basis.map(str::to_string),
        }
    }

    fn record(status: &str, sources: Vec<RunSourceState>) -> ResearchRunRecord {
        ResearchRunRecord {
            question: "is the claim corroborated?".to_string(),
            status: status.to_string(),
            sources,
        }
    }

    #[test]
    fn valid_manifest_passes() {
        let record = record(
            "running",
            vec![source("https://a.example/1", "server", None, None)],
        );
        assert_eq!(validate_research_run(&record), Ok(()));
    }

    #[test]
    fn empty_question_is_a_violation() {
        let mut record = record("planned", Vec::new());
        record.question = "   ".to_string();
        assert!(
            validate_research_run(&record)
                .err()
                .is_some_and(|violations| violations
                    .iter()
                    .any(|violation| violation.contains("question")))
        );
    }

    #[test]
    fn unknown_status_is_a_violation() {
        let record = record("finished", Vec::new());
        assert!(
            validate_research_run(&record)
                .err()
                .is_some_and(|violations| violations
                    .iter()
                    .any(|violation| violation.contains("status")))
        );
    }

    #[test]
    fn completed_without_server_sources_is_a_violation() {
        let record = record(
            "completed",
            vec![source(
                "https://agent.example/1",
                "agent",
                Some("inferred"),
                None,
            )],
        );
        assert!(
            validate_research_run(&record)
                .err()
                .is_some_and(|violations| {
                    violations
                        .iter()
                        .any(|violation| violation.contains("server-recorded"))
                })
        );
    }

    #[test]
    fn completed_with_server_source_passes() {
        let record = record(
            "completed",
            vec![source(
                "https://a.example/1",
                "server",
                Some("verified"),
                Some("checked against the primary source"),
            )],
        );
        assert_eq!(validate_research_run(&record), Ok(()));
    }

    #[test]
    fn verified_without_server_row_is_a_violation() {
        // The fail-closed gate: an agent may not verify a source the
        // server never served under this run.
        let record = record(
            "running",
            vec![source(
                "https://invented.example/1",
                "agent",
                Some("verified"),
                Some("trust me"),
            )],
        );
        assert!(
            validate_research_run(&record)
                .err()
                .is_some_and(|violations| {
                    violations
                        .iter()
                        .any(|violation| violation.contains("server-recorded"))
                })
        );
    }

    #[test]
    fn verified_without_basis_is_a_violation() {
        let record = record(
            "running",
            vec![source(
                "https://a.example/1",
                "server",
                Some("verified"),
                Some("   "),
            )],
        );
        assert!(
            validate_research_run(&record)
                .err()
                .is_some_and(|violations| violations
                    .iter()
                    .any(|violation| violation.contains("basis")))
        );
    }

    #[test]
    fn unknown_verification_state_is_a_violation() {
        let record = record(
            "running",
            vec![source(
                "https://a.example/1",
                "server",
                Some("double-checked"),
                None,
            )],
        );
        assert!(
            validate_research_run(&record)
                .err()
                .is_some_and(|violations| {
                    violations
                        .iter()
                        .any(|violation| violation.contains("verification_state"))
                })
        );
    }
}

#[cfg(test)]
mod annotate_timestamp_tests {
    use super::*;

    /// An annotation must not rewrite history: `recorded_at` is when the
    /// row was first recorded (server observation or agent declaration) —
    /// the annotation updates the verification fields only. Overwriting it
    /// would destroy the audit trail's original timestamp.
    #[test]
    fn annotation_preserves_the_original_recorded_at() {
        let manager = hkask_storage::SqliteConnectionManager::memory();
        let pool = r2d2::Pool::builder()
            .max_size(1)
            .build(manager)
            .expect("r2d2 pool build");
        let connection = pool.get().expect("r2d2 pool get");
        connection
            .execute_batch(crate::research::db::RESEARCH_SCHEMA_DDL)
            .expect("research schema init");

        let run = begin_research_run(&connection, "audit trail").expect("begin run");
        connection
            .execute(
                "INSERT INTO run_sources (run_id, url, recorded_by, recorded_at) \
                 VALUES (?1, ?2, 'server', '2020-01-01T00:00:00Z')",
                rusqlite::params![run.run_id, "https://a.example/1"],
            )
            .expect("seed server row");

        annotate_run_source(
            &connection,
            &run.run_id,
            "https://a.example/1",
            "verified",
            Some("cross-checked against the primary source"),
        )
        .expect("annotate");

        let recorded_at: String = connection
            .query_row(
                "SELECT recorded_at FROM run_sources WHERE run_id = ?1 AND url = ?2",
                rusqlite::params![run.run_id, "https://a.example/1"],
                |row| row.get(0),
            )
            .expect("select recorded_at");
        assert_eq!(
            recorded_at, "2020-01-01T00:00:00Z",
            "annotation must preserve the original recorded_at"
        );
    }
}

#[cfg(test)]
mod ledger_atomicity_tests {
    use super::*;

    /// expect: finishing a run writes the history row and the run's status
    /// together or not at all. The status update is made to fail with a
    /// trigger; no history row may remain and the run keeps its status.
    /// Before, the history row was committed on its own and recorded a
    /// transition the run never made.
    #[test]
    fn a_failed_finish_leaves_no_history_row() {
        let manager = hkask_storage::SqliteConnectionManager::memory();
        let pool = r2d2::Pool::builder()
            .max_size(1)
            .build(manager)
            .expect("r2d2 pool build");
        let connection = pool.get().expect("r2d2 pool get");
        connection
            .execute_batch(crate::research::db::RESEARCH_SCHEMA_DDL)
            .expect("research schema init");
        let run = begin_research_run(&connection, "atomic finish").expect("begin run");
        connection
            .execute_batch(
                "CREATE TRIGGER zz_refuse_status_update BEFORE UPDATE ON research_runs \
                 BEGIN SELECT RAISE(ABORT, 'status update refused'); END;",
            )
            .expect("trigger");

        let error = finish_research_run(&connection, &run.run_id, "blocked", Some("note"))
            .expect_err("the status update fails");
        assert!(matches!(error, FinishRunError::Db(_)), "{error}");

        let history: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM research_run_status_history WHERE run_id = ?1",
                [&run.run_id],
                |row| row.get(0),
            )
            .expect("count");
        assert_eq!(
            history, 0,
            "no transition is recorded for a finish that failed"
        );
        let status: String = connection
            .query_row(
                "SELECT status FROM research_runs WHERE run_id = ?1",
                [&run.run_id],
                |row| row.get(0),
            )
            .expect("status");
        assert_eq!(status, "planned");

        // With the obstacle gone the same finish succeeds and records once.
        connection
            .execute_batch("DROP TRIGGER zz_refuse_status_update;")
            .expect("drop trigger");
        finish_research_run(&connection, &run.run_id, "blocked", Some("note"))
            .expect("finishes")
            .expect("the run exists");
        let history: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM research_run_status_history WHERE run_id = ?1",
                [&run.run_id],
                |row| row.get(0),
            )
            .expect("count");
        assert_eq!(history, 1);
    }

    /// expect: a status-history row that fails to decode fails the manifest
    /// read instead of silently truncating the audit trail. Before, the
    /// history rows were collected with `filter_map(|row| row.ok())`, so a
    /// decode failure (schema drift or an external writer) dropped that
    /// transition from the manifest without a trace — the sources query in
    /// the same function already propagated.
    #[test]
    fn an_undecodable_history_row_fails_the_manifest_read() {
        let manager = hkask_storage::SqliteConnectionManager::memory();
        let pool = r2d2::Pool::builder()
            .max_size(1)
            .build(manager)
            .expect("r2d2 pool build");
        let connection = pool.get().expect("r2d2 pool get");
        connection
            .execute_batch(crate::research::db::RESEARCH_SCHEMA_DDL)
            .expect("research schema init");
        let run = begin_research_run(&connection, "decode failure").expect("begin run");
        finish_research_run(&connection, &run.run_id, "blocked", None).expect("finish run");
        // SQLite's dynamic typing keeps a BLOB in a TEXT-affinity column
        // (numeric literals are coerced to TEXT; BLOBs are not), so a schema
        // drift or an external writer can produce a row the reader cannot
        // decode.
        connection
            .execute(
                "UPDATE research_run_status_history SET to_status = CAST('blocked' AS BLOB) WHERE run_id = ?1",
                [&run.run_id],
            )
            .expect("corrupt the history row");

        let error = get_research_run(&connection, &run.run_id)
            .expect_err("an undecodable row must fail the read, not truncate it");
        assert!(
            error.downcast_ref::<rusqlite::Error>().is_some(),
            "the failure is the row decode: {error}"
        );
    }

    #[test]
    fn concurrent_finishes_record_exactly_one_transition() {
        let directory = tempfile::tempdir().expect("tempdir");
        let path = directory.path().join("runs.db");
        let run_id = {
            let connection = rusqlite::Connection::open(&path).expect("open");
            connection
                .execute_batch(crate::research::db::RESEARCH_SCHEMA_DDL)
                .expect("schema");
            begin_research_run(&connection, "concurrent finish")
                .expect("begin run")
                .run_id
        };

        let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
        let mut handles = Vec::new();
        for status in ["blocked", "failed"] {
            let path = path.clone();
            let run_id = run_id.clone();
            let barrier = std::sync::Arc::clone(&barrier);
            handles.push(std::thread::spawn(move || {
                let connection = rusqlite::Connection::open(&path).expect("open");
                connection
                    .busy_timeout(std::time::Duration::from_secs(5))
                    .expect("busy timeout");
                barrier.wait();
                finish_research_run(&connection, &run_id, status, None)
            }));
        }
        let results: Vec<_> = handles
            .into_iter()
            .map(|handle| handle.join().expect("finisher thread"))
            .collect();
        let successes = results
            .iter()
            .filter(|result| matches!(result, Ok(Some(_))))
            .count();
        assert_eq!(successes, 1, "exactly one finish may win: {results:?}");

        let connection = rusqlite::Connection::open(&path).expect("open");
        let history: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM research_run_status_history WHERE run_id = ?1",
                [&run_id],
                |row| row.get(0),
            )
            .expect("count");
        assert_eq!(history, 1, "one transition is recorded: {results:?}");
        let status: String = connection
            .query_row(
                "SELECT status FROM research_runs WHERE run_id = ?1",
                [&run_id],
                |row| row.get(0),
            )
            .expect("status");
        assert!(
            status == "blocked" || status == "failed",
            "the winner's status is stored: {status}"
        );
    }

    /// expect: the sources of one tool call are recorded together or not
    /// at all. The third insert is made to fail with a trigger; the first
    /// two must not remain. Before, they did, while the caller was told
    /// nothing had been recorded.
    #[test]
    fn a_failed_append_records_none_of_the_call() {
        let manager = hkask_storage::SqliteConnectionManager::memory();
        let pool = r2d2::Pool::builder()
            .max_size(1)
            .build(manager)
            .expect("r2d2 pool build");
        let connection = pool.get().expect("r2d2 pool get");
        connection
            .execute_batch(crate::research::db::RESEARCH_SCHEMA_DDL)
            .expect("research schema init");
        let run = begin_research_run(&connection, "atomic append").expect("begin run");
        connection
            .execute_batch(
                "CREATE TRIGGER zz_refuse_third BEFORE INSERT ON run_sources \
                 WHEN NEW.url = 'https://example.org/3' \
                 BEGIN SELECT RAISE(ABORT, 'insert refused'); END;",
            )
            .expect("trigger");
        let records: Vec<RunSourceRecord> = (1..=3)
            .map(|n| RunSourceRecord {
                url: format!("https://example.org/{n}"),
                provider: Some("stub".to_string()),
                title: None,
                published: None,
                source: None,
                excerpt: None,
            })
            .collect();
        let count = |connection: &Connection| -> i64 {
            connection
                .query_row(
                    "SELECT COUNT(*) FROM run_sources WHERE run_id = ?1",
                    [&run.run_id],
                    |row| row.get(0),
                )
                .expect("count")
        };

        append_run_sources(&connection, &run.run_id, &records).expect_err("the third fails");
        assert_eq!(count(&connection), 0, "none of the call is recorded");

        connection
            .execute_batch("DROP TRIGGER zz_refuse_third;")
            .expect("drop trigger");
        let inserted = append_run_sources(&connection, &run.run_id, &records).expect("appends");
        assert_eq!(inserted, 3);
        assert_eq!(count(&connection), 3);
    }

    /// F089: an agent annotation may precede the server observation. The
    /// server append must upgrade the agent-only row (recorded_by='server',
    /// observed fields) while preserving the verification annotation, so
    /// `verified` and a completed finish become possible. Existing server
    /// rows keep first-observation-wins.
    #[test]
    fn server_observation_upgrades_an_agent_declared_row() {
        let manager = hkask_storage::SqliteConnectionManager::memory();
        let pool = r2d2::Pool::builder()
            .max_size(1)
            .build(manager)
            .expect("r2d2 pool build");
        let connection = pool.get().expect("r2d2 pool get");
        connection
            .execute_batch(crate::research::db::RESEARCH_SCHEMA_DDL)
            .expect("research schema init");
        let run = begin_research_run(&connection, "agent first").expect("begin run");
        let url = "https://a.example/1";

        annotate_run_source(
            &connection,
            &run.run_id,
            url,
            "inferred",
            Some("agent saw it"),
        )
        .expect("agent annotation");

        let records = vec![RunSourceRecord {
            url: url.to_string(),
            provider: Some("stub".to_string()),
            title: Some("server title".to_string()),
            published: Some("2026-01-01".to_string()),
            source: Some("example".to_string()),
            excerpt: Some("server excerpt".to_string()),
        }];
        let written = append_run_sources(&connection, &run.run_id, &records).expect("append");
        assert_eq!(written, 1, "the agent row is upgraded");

        let (recorded_by, title, excerpt, state, basis): (
            String,
            Option<String>,
            Option<String>,
            Option<String>,
            Option<String>,
        ) = connection
            .query_row(
                "SELECT recorded_by, title, excerpt, verification_state, verification_basis \
                 FROM run_sources WHERE run_id = ?1 AND url = ?2",
                rusqlite::params![run.run_id, url],
                |row| {
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get(4)?,
                    ))
                },
            )
            .expect("row");
        assert_eq!(recorded_by, "server");
        assert_eq!(title.as_deref(), Some("server title"));
        assert_eq!(excerpt.as_deref(), Some("server excerpt"));
        assert_eq!(state.as_deref(), Some("inferred"), "annotation preserved");
        assert_eq!(basis.as_deref(), Some("agent saw it"), "basis preserved");

        // `verified` is now accepted and the run can finish completed.
        annotate_run_source(
            &connection,
            &run.run_id,
            url,
            "verified",
            Some("cross-checked"),
        )
        .expect("verified annotation");
        let finished = finish_research_run(&connection, &run.run_id, "completed", None)
            .expect("finish")
            .expect("run exists");
        assert_eq!(finished["status"], "completed");

        // First observation wins for an existing server row.
        let run2 = begin_research_run(&connection, "server first").expect("begin run");
        let first = vec![RunSourceRecord {
            url: "https://b.example/1".to_string(),
            provider: Some("stub".to_string()),
            title: Some("first title".to_string()),
            published: None,
            source: None,
            excerpt: None,
        }];
        assert_eq!(
            append_run_sources(&connection, &run2.run_id, &first).expect("first append"),
            1
        );
        let second = vec![RunSourceRecord {
            url: "https://b.example/1".to_string(),
            provider: Some("other".to_string()),
            title: Some("second title".to_string()),
            published: None,
            source: None,
            excerpt: None,
        }];
        assert_eq!(
            append_run_sources(&connection, &run2.run_id, &second).expect("second append"),
            0,
            "an existing server row is not rewritten"
        );
        let title: Option<String> = connection
            .query_row(
                "SELECT title FROM run_sources WHERE run_id = ?1 AND url = ?2",
                rusqlite::params![run2.run_id, "https://b.example/1"],
                |row| row.get(0),
            )
            .expect("title");
        assert_eq!(title.as_deref(), Some("first title"));
    }
}
