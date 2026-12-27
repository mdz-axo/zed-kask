//! Algedonic alerts on the operator's Gemba walk kanban board.
//! Dispatch stays on the governed panel tool channel; the kanban service owns
//! storage, transitions and verification.

use std::sync::Arc;

pub use hkask_ipc_wire::kanban_wire::GEMBA_WALK_BOARD_NAME;
use hkask_ipc_wire::kanban_wire::{
    KANBAN_SERVER_NAME, KANBAN_TASK_MOVE_TOOL, is_gemba_walk_board_name,
};
use hkask_regulation::{
    AlertDeliveryOutcome, AlertEscalationSink, AlertPersistError, ObservedOutcome,
    OpenConditionCard, OutcomeEvidence, OutcomeObservation, OutcomeProbe, Reconciliation, Signal,
};
use hkask_tool_invoker::ToolInvoker;
use hkask_types::TaskStatus;
use hkask_types::tool_response::{parse_tool_error, parse_tool_response};
use serde_json::{Value, json};

const CONDITION_MARKER: &str = "algedonic-condition: ";
const CONTEXT_MARKER: &str = "algedonic-context: ";

/// Board recovery reconciliation cadence. The cybernetics tick calls
/// `reconcile` every 10s, but board cards change on human/review
/// cadence; a full board read is only useful once a minute. New alerts and
/// re-degradation bypass this throttle (see `force_reconcile`).
const RECONCILE_INTERVAL: std::time::Duration = std::time::Duration::from_secs(60);

/// One condition card read from the board. `recovery_signal` is parsed only
/// for open cards — a Done card is terminal and needs no recovery parse.
struct AlertCard {
    task_id: String,
    status: TaskStatus,
    condition: String,
    recovery_signal: Option<Signal>,
}

/// The delivery path's read model: one condition's card, without the
/// recovery-signal parse only reconciliation needs.
struct ConditionCard {
    task_id: String,
    status: TaskStatus,
}

/// The card a condition was last seen open on. `last_open_at` guards against
/// resolving a new intervention against a prior episode's Done card.
#[derive(Debug, Clone)]
struct TrackedCard {
    task_id: String,
    last_open_at: chrono::DateTime<chrono::Utc>,
}

pub struct BoardAlertEscalationSink {
    invoker: Arc<dyn ToolInvoker>,
    /// The resolved review-board id, cached after its first resolution. The
    /// kanban service refuses duplicate review identities at its write boundary,
    /// so the cached id remains unique; first resolution and fetch-failure
    /// recovery still re-read the board set and fail closed on any duplicate
    /// already present. Reset by `list_board_tasks` when a fetch fails, so a
    /// deleted board re-resolves (and re-creates) on the next call.
    board_id: tokio::sync::Mutex<Option<String>>,
    /// Last successful recovery reconciliation. `None` forces the next
    /// call to run: startup, a failed read or recovery write, a new alert,
    /// or re-degradation.
    last_reconcile_at: tokio::sync::Mutex<Option<tokio::time::Instant>>,
    /// condition -> last card seen open for it. Populated at delivery and
    /// refreshed from board reads so an unbound probe can bind to the card
    /// that actually holds its condition.
    condition_cards: tokio::sync::Mutex<std::collections::HashMap<String, TrackedCard>>,
}

impl BoardAlertEscalationSink {
    pub fn new(invoker: Arc<dyn ToolInvoker>) -> Self {
        Self {
            invoker,
            board_id: tokio::sync::Mutex::new(None),
            last_reconcile_at: tokio::sync::Mutex::new(None),
            condition_cards: tokio::sync::Mutex::new(std::collections::HashMap::new()),
        }
    }

    /// Force the next `reconcile` call to read the board.
    async fn force_reconcile(&self) {
        *self.last_reconcile_at.lock().await = None;
    }

    async fn call(&self, tool: &str, args: Value) -> Result<Value, String> {
        let output = self
            .invoker
            .invoke_tool(KANBAN_SERVER_NAME, tool, args)
            .await
            .map_err(|error| format!("{tool}: not delivered: {error}"))?;
        if let Some(error) = parse_tool_error(&output) {
            return Err(format!("{tool}: {}", error.message));
        }
        parse_tool_response(&output).ok_or_else(|| format!("{tool}: unparsable response"))
    }

    async fn board_id(&self) -> Result<String, String> {
        let mut cached = self.board_id.lock().await;
        if let Some(id) = cached.as_ref() {
            return Ok(id.clone());
        }
        let boards = self.call("kanban_board_list", json!({})).await?;
        let entries = boards["boards"]
            .as_array()
            .ok_or_else(|| "kanban_board_list: missing boards".to_string())?;
        let mut matching = entries
            .iter()
            .filter(|board| board["name"].as_str().is_some_and(is_gemba_walk_board_name));
        let id = if let Some(board) = matching.next() {
            if matching.next().is_some() {
                return Err(
                    "kanban_board_list: multiple Gemba walk identities (canonical or legacy-named); cannot choose a worklist"
                        .into(),
                );
            }
            board["board_id"]
                .as_str()
                .map(str::to_string)
                .ok_or_else(|| "kanban_board_list: matching board has no board_id".to_string())?
        } else {
            let created = self
                .call(
                    "kanban_board_create",
                    // First-use status reads and alerts may race. The kanban
                    // service atomically reserves this key across both callers.
                    json!({ "name": GEMBA_WALK_BOARD_NAME, "done_requires_verification": true, "idempotency_key": "gemba-walk-board" }),
                )
                .await?;
            created["board_id"]
                .as_str()
                .map(str::to_string)
                .ok_or_else(|| "kanban_board_create: missing board_id".to_string())?
        };
        *cached = Some(id.clone());
        Ok(id)
    }

    /// Fetch the Gemba walk board's task list — the one fetch both consumers
    /// (`open_cards`, `awaiting_review_count`) read. A failed fetch resets
    /// the cached board id: the board may have been deleted, and the next
    /// call must re-resolve (and re-create) it rather than erroring until
    /// restart.
    async fn list_board_tasks(&self) -> Result<Vec<Value>, String> {
        let board_id = self.board_id().await?;
        let listed = match self
            .call(
                "kanban_task_list",
                json!({ "board_id": board_id, "view": "full" }),
            )
            .await
        {
            Ok(listed) => listed,
            Err(error) => {
                *self.board_id.lock().await = None;
                return Err(error);
            }
        };
        listed["tasks"]
            .as_array()
            .cloned()
            .ok_or_else(|| "kanban_task_list: missing tasks".to_string())
    }

    /// Parse every condition card on the board, open and Done. Recovery
    /// signals are parsed only for open cards: a Done card is terminal, and
    /// parsing its context would warn on every reconciliation forever.
    fn parse_condition_cards(&self, tasks: &[Value]) -> Result<Vec<AlertCard>, String> {
        let mut cards = Vec::new();
        for task in tasks {
            let status = card_status(task)?;
            let task_id = card_task_id(task)?;
            let description = task["description"].as_str().unwrap_or_default();
            let Some(condition) = marker_value(description, CONDITION_MARKER) else {
                continue; // Skill proposals and manually added cards are not alert conditions.
            };
            let recovery_signal = if status == TaskStatus::Done {
                None
            } else {
                match marker_value(description, CONTEXT_MARKER) {
                    None => None,
                    Some(raw) => match serde_json::from_str::<Value>(raw) {
                        Err(error) => {
                            tracing::warn!(
                                target: "reg.alert",
                                task_id,
                                %error,
                                "Malformed algedonic-context JSON; card is manual-review-only"
                            );
                            None
                        }
                        Ok(context) => match parse_recovery_signal(&context) {
                            Ok(signal) => signal,
                            Err(error) => {
                                tracing::warn!(
                                    target: "reg.alert",
                                    task_id,
                                    %error,
                                    "Malformed recovery_signal in algedonic-context; card is manual-review-only"
                                );
                                None
                            }
                        },
                    },
                }
            };
            cards.push(AlertCard {
                task_id: task_id.to_string(),
                status,
                condition: condition.to_string(),
                recovery_signal,
            });
        }
        Ok(cards)
    }

    /// Find the open card carrying `condition` for the delivery path.
    ///
    /// Unlike `open_cards`, this never parses `algedonic-context`: delivery
    /// needs only identity and status, so a malformed recovery signal cannot
    /// warn on the alert-delivery path.
    async fn find_condition_card(&self, condition: &str) -> Result<Option<ConditionCard>, String> {
        let tasks = self.list_board_tasks().await?;
        for task in &tasks {
            let status = card_status(task)?;
            if status == TaskStatus::Done {
                continue;
            }
            let task_id = card_task_id(task)?;
            let description = task["description"].as_str().unwrap_or_default();
            if marker_value(description, CONDITION_MARKER) != Some(condition) {
                continue;
            }
            return Ok(Some(ConditionCard {
                task_id: task_id.to_string(),
                status,
            }));
        }
        Ok(None)
    }

    /// Count every work item on the board that has not reached verified Done,
    /// including skill proposals and manually added cards.
    pub async fn awaiting_review_count(&self) -> Result<usize, String> {
        let tasks = self.list_board_tasks().await?;
        tasks.iter().try_fold(0, |count, task| {
            let status = task["status"]
                .as_str()
                .and_then(TaskStatus::parse_str)
                .ok_or_else(|| "kanban_task_list: missing or invalid status".to_string())?;
            Ok(count + usize::from(status != TaskStatus::Done))
        })
    }

    async fn comment(&self, task_id: &str, body: String) -> Result<(), String> {
        self.call(
            "kanban_task_comment",
            json!({ "task_id": task_id, "body": body }),
        )
        .await
        .map(|_| ())
    }

    async fn move_to_review(&self, card: &AlertCard) -> Result<(), String> {
        let mut status = card.status;
        while status != TaskStatus::Review {
            let next = status
                .next()
                .ok_or_else(|| "cannot advance Done card".to_string())?;
            self.call(
                KANBAN_TASK_MOVE_TOOL,
                json!({ "task_id": card.task_id, "target_status": next.as_str() }),
            )
            .await?;
            status = next;
        }
        Ok(())
    }

    async fn reconcile_at(
        &self,
        observations: &[Signal],
        pending: &[OutcomeProbe],
        now: chrono::DateTime<chrono::Utc>,
    ) -> Result<Reconciliation, AlertPersistError> {
        let tasks = self
            .list_board_tasks()
            .await
            .map_err(AlertPersistError::BoardRead)?;
        let mut cards = self
            .parse_condition_cards(&tasks)
            .map_err(AlertPersistError::BoardRead)?;

        // Refresh the correlation map from cards observed open now. A Done
        // card keeps its last open timestamp, so a later intervention cannot
        // resolve against a prior episode's terminal card.
        {
            let mut tracked = self.condition_cards.lock().await;
            for card in cards.iter().filter(|card| card.status != TaskStatus::Done) {
                tracked.insert(
                    card.condition.clone(),
                    TrackedCard {
                        task_id: card.task_id.clone(),
                        last_open_at: now,
                    },
                );
            }
        }

        // Self-recovery: unchanged semantics over open cards.
        let mut first_write_error = None;
        for card in cards
            .iter_mut()
            .filter(|card| card.status != TaskStatus::Done)
        {
            let Some(trigger) = card.recovery_signal.as_ref() else {
                continue;
            };
            let Some(current) = observations.iter().find(|signal| {
                signal.metric == trigger.metric
                    && signal.is_fresh_at(now)
                    && trigger.recovered_by(signal)
            }) else {
                continue;
            };
            if card.status == TaskStatus::Review {
                continue;
            }
            let evidence = format!(
                "Self-recovered: {} is {} against set point {} (observed {}). Awaiting verification.",
                current.metric.as_str(),
                current.value,
                current.set_point,
                current.timestamp.to_rfc3339(),
            );
            // A failed comment leaves the card in place to retry on the next tick.
            let recorded = match self.comment(&card.task_id, evidence).await {
                Ok(()) => self.move_to_review(card).await,
                Err(error) => Err(error),
            };
            match recorded {
                Ok(()) => {
                    card.status = TaskStatus::Review;
                }
                Err(error) => {
                    tracing::warn!(target: "reg.alert", %error, task_id = %card.task_id,
                        "Recovery not delivered to board Review; retrying next tick");
                    if first_write_error.is_none() {
                        first_write_error = Some(error);
                    }
                }
            }
        }
        if let Some(error) = first_write_error {
            return Err(AlertPersistError::BoardWrite(error));
        }

        // Outcome observation. A bound probe resolves against its card; an
        // unbound probe may bind only to a card seen open at or after the
        // intervention began, never to a prior episode's terminal card.
        let tracked = self.condition_cards.lock().await.clone();
        let mut outcomes = Vec::new();
        for probe in pending {
            let inferred = tracked.get(&probe.condition).and_then(|card| {
                (card.last_open_at >= probe.created_at).then(|| card.task_id.clone())
            });
            let has_inferred = inferred.is_some();
            let Some(task_id) = probe.card_task_id.clone().or(inferred) else {
                continue;
            };
            let card = cards.iter().find(|card| card.task_id == task_id);
            let observation = match card {
                Some(card) if card.status == TaskStatus::Done => OutcomeObservation {
                    intervention_id: probe.intervention_id,
                    outcome: Some(ObservedOutcome::Verified),
                    card_task_id: Some(task_id.clone()),
                    evidence: OutcomeEvidence {
                        source: "gemba_walk_card".to_string(),
                        card_task_id: Some(task_id.clone()),
                        card_status: Some("done".to_string()),
                        observed_at: now,
                        detail: "card reached Done on the verification-gated Gemba walk board"
                            .to_string(),
                    },
                },
                Some(card) => {
                    if probe.card_task_id.is_some() {
                        continue;
                    }
                    OutcomeObservation {
                        intervention_id: probe.intervention_id,
                        outcome: None,
                        card_task_id: Some(task_id.clone()),
                        evidence: OutcomeEvidence {
                            source: "gemba_walk_card".to_string(),
                            card_task_id: Some(task_id.clone()),
                            card_status: Some(card.status.as_str().to_string()),
                            observed_at: now,
                            detail: "bound to open review card".to_string(),
                        },
                    }
                }
                None => {
                    // Only a probe with a card identity can be declared
                    // unknown: an unbound, untracked probe may simply not
                    // have reached the board yet.
                    if probe.card_task_id.is_none() && !has_inferred {
                        continue;
                    }
                    OutcomeObservation {
                        intervention_id: probe.intervention_id,
                        outcome: Some(ObservedOutcome::Unknown),
                        card_task_id: Some(task_id.clone()),
                        evidence: OutcomeEvidence {
                            source: "gemba_walk_card".to_string(),
                            card_task_id: Some(task_id.clone()),
                            card_status: None,
                            observed_at: now,
                            detail: "bound card absent from a successfully-read Gemba walk board"
                                .to_string(),
                        },
                    }
                }
            };
            outcomes.push(observation);
        }
        let open_cards = cards
            .iter()
            .filter(|card| card.status != TaskStatus::Done)
            .map(|card| OpenConditionCard {
                condition: card.condition.clone(),
                task_id: card.task_id.clone(),
                status: card.status.as_str().to_string(),
            })
            .collect();
        Ok(Reconciliation {
            outcomes,
            open_cards,
        })
    }
}

fn marker_value<'a>(text: &'a str, marker: &str) -> Option<&'a str> {
    text.lines()
        .find_map(|line| line.strip_prefix(marker))
        .map(str::trim)
}

fn card_status(task: &Value) -> Result<TaskStatus, String> {
    task["status"]
        .as_str()
        .and_then(TaskStatus::parse_str)
        .ok_or_else(|| "kanban_task_list: missing or invalid status".to_string())
}

fn card_task_id(task: &Value) -> Result<&str, String> {
    task["task_id"]
        .as_str()
        .ok_or_else(|| "kanban_task_list: missing task_id".to_string())
}

/// Parse the `recovery_signal` member of an algedonic-context object.
///
/// The writer (`deliver_alert_to_board`) serializes a missing recovery
/// signal as an explicit `null`, so both an absent key and `null` mean
/// "manual-review-only". Only a present, non-null value that fails to
/// deserialize is malformed.
fn parse_recovery_signal(context: &Value) -> Result<Option<Signal>, serde_json::Error> {
    match context.get("recovery_signal") {
        None | Some(Value::Null) => Ok(None),
        Some(signal) => serde_json::from_value::<Signal>(signal.clone())
            .map(|signal| Some(signal).filter(Signal::is_recovery_trigger)),
    }
}

#[async_trait::async_trait]
impl AlertEscalationSink for BoardAlertEscalationSink {
    async fn reconcile(
        &self,
        observations: &[Signal],
        pending: &[OutcomeProbe],
    ) -> Result<Reconciliation, AlertPersistError> {
        let now = tokio::time::Instant::now();
        {
            let last = self.last_reconcile_at.lock().await;
            if let Some(last_at) = *last
                && now.duration_since(last_at) < RECONCILE_INTERVAL
            {
                return Ok(Reconciliation::default());
            }
        }
        // Record success only: a failed read or recovery write must retry on
        // the next tick rather than wait out the interval.
        let reconciliation = self
            .reconcile_at(observations, pending, chrono::Utc::now())
            .await?;
        *self.last_reconcile_at.lock().await = Some(now);
        Ok(reconciliation)
    }

    async fn try_persist_alert(
        &self,
        output: &str,
        confidence: f64,
        error_context: &str,
    ) -> Result<AlertDeliveryOutcome, AlertPersistError> {
        let condition = hkask_regulation::alert_condition(output);
        let board_id = self
            .board_id()
            .await
            .map_err(AlertPersistError::BoardRead)?;
        if let Some(card) = self
            .find_condition_card(&condition)
            .await
            .map_err(AlertPersistError::BoardRead)?
        {
            self.condition_cards.lock().await.insert(
                condition.to_string(),
                TrackedCard {
                    task_id: card.task_id.clone(),
                    last_open_at: chrono::Utc::now(),
                },
            );
            // The open card already holds this condition and stays its one
            // record until the operator decides: a persisting condition adds
            // no repeat comment, even as the observed value changes
            // (operator ruling 2026-12-13).
            if card.status == TaskStatus::Review {
                // Re-degradation is a different event: a fresh bad observation
                // invalidates the unverified recovery, so it is recorded at once.
                self.comment(
                    &card.task_id,
                    format!("Re-degraded before verification: {output}"),
                )
                .await
                .map_err(AlertPersistError::BoardWrite)?;
                // Review → In Progress is one standard backward transition.
                self.call(
                    KANBAN_TASK_MOVE_TOOL,
                    json!({
                        "task_id": card.task_id, "target_status": TaskStatus::InProgress.as_str(),
                    }),
                )
                .await
                .map_err(AlertPersistError::BoardWrite)?;
                // Re-degradation is an immediate transition; the next
                // recovery reconciliation must observe it promptly.
                self.force_reconcile().await;
            }
            return Ok(AlertDeliveryOutcome::Confirmed(None));
        }
        let context = serde_json::from_str::<Value>(error_context)
            .unwrap_or_else(|_| json!({ "raw": error_context }));
        let description = format!(
            "{output}\n\nConfidence: {confidence}\n\n{CONDITION_MARKER}{condition}\n{CONTEXT_MARKER}{context}"
        );
        let created = self
            .call(
                "kanban_task_create",
                json!({
                    "board_id": board_id, "title": output, "description": description,
                }),
            )
            .await
            .map_err(AlertPersistError::BoardWrite)?;
        let task_id = created["task_id"].as_str().ok_or_else(|| {
            AlertPersistError::BoardWrite("kanban_task_create: missing task_id".into())
        })?;
        self.condition_cards.lock().await.insert(
            condition.to_string(),
            TrackedCard {
                task_id: task_id.to_string(),
                last_open_at: chrono::Utc::now(),
            },
        );
        // A new condition is new information; do not make its first
        // recovery check wait out the reconciliation interval.
        self.force_reconcile().await;
        Ok(AlertDeliveryOutcome::Confirmed(Some(task_id.to_string())))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hkask_ipc_wire::kanban_wire::LEGACY_ALGEDONIC_REVIEW_BOARD_NAME;
    use hkask_tool_invoker::InvokeError;
    use std::sync::Mutex;

    // A call recorder, not a kanban implementation: fixed responses expose the
    // shape of the real server's board/task list to the connector.
    #[derive(Default)]
    struct Recorder {
        calls: Mutex<Vec<(String, Value)>>,
        replies: Mutex<Vec<Result<Value, InvokeError>>>,
    }

    impl Recorder {
        fn with_replies(replies: Vec<Value>) -> Arc<Self> {
            Self::with_results(replies.into_iter().map(Ok).collect())
        }

        /// Fixed replies, including failing ones — a failing reply stands in
        /// for a board-scoped call the server rejects (e.g. a deleted board).
        fn with_results(replies: Vec<Result<Value, InvokeError>>) -> Arc<Self> {
            Arc::new(Self {
                calls: Mutex::new(Vec::new()),
                replies: Mutex::new(replies),
            })
        }
        fn names(&self) -> Vec<String> {
            self.calls
                .lock()
                .expect("calls")
                .iter()
                .map(|(name, _)| name.clone())
                .collect()
        }
    }

    impl ToolInvoker for Recorder {
        fn invoke_tool(
            &self,
            server: &str,
            tool: &str,
            args: Value,
        ) -> gpui::Task<Result<String, InvokeError>> {
            assert_eq!(server, KANBAN_SERVER_NAME);
            self.calls
                .lock()
                .expect("calls")
                .push((tool.to_string(), args));
            let reply = self.replies.lock().expect("replies").remove(0);
            match reply {
                Ok(reply) => gpui::Task::ready(Ok(json!({ "content": reply }).to_string())),
                Err(error) => gpui::Task::ready(Err(error)),
            }
        }
    }

    fn board() -> Value {
        json!({ "boards": [{ "board_id": "b", "name": GEMBA_WALK_BOARD_NAME }] })
    }

    fn outcome_condition_task(task_id: &str, status: &str, condition: &str) -> Value {
        json!({
            "task_id": task_id,
            "status": status,
            "description": format!(
                "alert\n\n{CONDITION_MARKER}{condition}\n{CONTEXT_MARKER}{}",
                json!({ "recovery_signal": null })
            ),
        })
    }

    fn outcome_probe(
        intervention_id: u64,
        condition: &str,
        card_task_id: Option<&str>,
        created_at: chrono::DateTime<chrono::Utc>,
    ) -> OutcomeProbe {
        OutcomeProbe {
            intervention_id,
            condition: condition.to_string(),
            card_task_id: card_task_id.map(str::to_string),
            created_at,
        }
    }

    async fn reconcile_probe(
        sink: &BoardAlertEscalationSink,
        probe: &OutcomeProbe,
    ) -> Reconciliation {
        sink.reconcile(&[], std::slice::from_ref(probe))
            .await
            .expect("read")
    }

    #[tokio::test]
    async fn new_alert_creates_a_card_on_the_existing_board() {
        let recorder = Recorder::with_replies(vec![
            board(),
            json!({ "tasks": [] }),
            json!({ "task_id": "t" }),
        ]);
        let sink = BoardAlertEscalationSink::new(recorder.clone());
        assert_eq!(
            sink.try_persist_alert("degraded — reading", 0.5, "{}")
                .await
                .expect("create"),
            AlertDeliveryOutcome::Confirmed(Some("t".into()))
        );
        assert_eq!(
            recorder.names(),
            [
                "kanban_board_list",
                "kanban_task_list",
                "kanban_task_create"
            ]
        );
        assert_eq!(recorder.calls.lock().expect("calls")[2].1["board_id"], "b");
    }

    #[tokio::test]
    async fn existing_legacy_board_is_reused_without_creating_a_duplicate() {
        let recorder = Recorder::with_replies(vec![
            json!({ "boards": [{ "board_id": "legacy", "name": LEGACY_ALGEDONIC_REVIEW_BOARD_NAME }] }),
            json!({ "tasks": [] }),
        ]);
        let sink = BoardAlertEscalationSink::new(recorder.clone());
        assert_eq!(
            sink.awaiting_review_count()
                .await
                .expect("legacy board read"),
            0
        );
        assert_eq!(
            recorder.names(),
            ["kanban_board_list", "kanban_task_list"],
            "a legacy record satisfies lookup; no canonical create is issued"
        );
        assert_eq!(
            recorder.calls.lock().expect("calls")[1].1["board_id"],
            "legacy"
        );
    }

    #[tokio::test]
    async fn duplicate_gemba_walk_identities_fail_instead_of_splitting_the_worklist() {
        let recorder = Recorder::with_replies(vec![json!({ "boards": [
            { "board_id": "b1", "name": GEMBA_WALK_BOARD_NAME },
            { "board_id": "b2", "name": LEGACY_ALGEDONIC_REVIEW_BOARD_NAME },
        ] })]);
        let sink = BoardAlertEscalationSink::new(recorder.clone());
        assert!(sink.awaiting_review_count().await.is_err());
        assert_eq!(recorder.names(), ["kanban_board_list"]);
    }

    /// expect: "Concurrent first-use requests cannot create multiple review boards" [P9]
    #[tokio::test]
    async fn first_alert_creates_the_one_review_board_with_replay_protection() {
        let recorder = Recorder::with_replies(vec![
            json!({ "boards": [] }),
            json!({ "board_id": "b" }),
            json!({ "tasks": [] }),
            json!({ "task_id": "t" }),
        ]);
        let sink = BoardAlertEscalationSink::new(recorder.clone());
        assert_eq!(
            sink.try_persist_alert("degraded — first", 0.5, "{}")
                .await
                .expect("create"),
            AlertDeliveryOutcome::Confirmed(Some("t".into()))
        );
        assert_eq!(
            recorder.names(),
            [
                "kanban_board_list",
                "kanban_board_create",
                "kanban_task_list",
                "kanban_task_create"
            ]
        );
        assert_eq!(
            recorder.calls.lock().expect("calls")[1].1["idempotency_key"],
            "gemba-walk-board"
        );
    }

    /// An alert message whose tail carries the observed value. The condition
    /// is the text before " — ", so every such message is one condition.
    fn drift_message(observed: &str) -> String {
        format!("skill_feedback_drift:demo-skill — outcome success rate {observed}")
    }

    fn comment_count(names: &[String]) -> usize {
        names
            .iter()
            .filter(|name| *name == "kanban_task_comment")
            .count()
    }

    /// expect: "A persisting condition keeps one card and adds no repeat
    /// comment, even when the observed value changes" [P9]
    #[tokio::test]
    async fn persisting_condition_keeps_one_card_without_repeat_comments() {
        let condition = "skill_feedback_drift:demo-skill";
        let recorder = Recorder::with_replies(vec![
            board(),
            json!({ "tasks": [] }),
            json!({ "task_id": "t" }),
            json!({ "tasks": [condition_task("backlog", condition)] }),
            json!({ "tasks": [condition_task("in_progress", condition)] }),
            json!({ "tasks": [condition_task("backlog", condition)] }),
        ]);
        let sink = BoardAlertEscalationSink::new(recorder.clone());

        assert_eq!(
            sink.try_persist_alert(&drift_message("0%"), 0.5, "{}")
                .await
                .expect("first report"),
            AlertDeliveryOutcome::Confirmed(Some("t".into()))
        );
        for observed in ["0%", "0%", "40%"] {
            assert_eq!(
                sink.try_persist_alert(&drift_message(observed), 0.5, "{}")
                    .await
                    .expect("persisting condition"),
                AlertDeliveryOutcome::Confirmed(None)
            );
            assert_eq!(
                comment_count(&recorder.names()),
                0,
                "a persisting condition adds no comment as the value changes"
            );
        }
        assert_eq!(
            recorder.names(),
            [
                "kanban_board_list",
                "kanban_task_list",
                "kanban_task_create",
                "kanban_task_list",
                "kanban_task_list",
                "kanban_task_list",
            ],
            "one card; a persisting condition opens no second card"
        );
    }

    /// expect: "An alert card stays open with its first text until the
    /// operator records a decision" [P9]
    #[tokio::test]
    async fn alert_card_stays_open_with_its_first_text_until_dispositioned() {
        let condition = "skill_feedback_drift:demo-skill";
        let recorder = Recorder::with_replies(vec![
            board(),
            json!({ "tasks": [] }),
            json!({ "task_id": "t" }),
            json!({ "tasks": [condition_task("backlog", condition)] }),
            json!({ "tasks": [condition_task("backlog", condition)] }),
            json!({ "tasks": [condition_task("backlog", condition)] }),
        ]);
        let sink = BoardAlertEscalationSink::new(recorder.clone());

        sink.try_persist_alert(&drift_message("0%"), 0.5, "{}")
            .await
            .expect("first report");
        sink.try_persist_alert(&drift_message("40%"), 0.5, "{}")
            .await
            .expect("persisting condition");
        assert_eq!(
            recorder.names(),
            [
                "kanban_board_list",
                "kanban_task_list",
                "kanban_task_create",
                "kanban_task_list",
            ],
            "nothing moves, comments on or rewrites the card before a decision"
        );
        assert_eq!(
            recorder.calls.lock().expect("calls")[2].1["title"],
            drift_message("0%"),
            "the card keeps the text of its first report"
        );
        let card = sink
            .find_condition_card(condition)
            .await
            .expect("read")
            .expect("the card stays open");
        assert_eq!(card.status, TaskStatus::Backlog);
        assert_eq!(sink.awaiting_review_count().await.expect("status count"), 1);
    }

    /// expect: "A condition that cleared and was decided, then deviates
    /// again, is reported once" [P9]
    #[tokio::test]
    async fn condition_that_clears_then_deviates_again_is_reported_once() {
        let condition = "skill_feedback_drift:demo-skill";
        let recorder = Recorder::with_replies(vec![
            board(),
            json!({ "tasks": [] }),
            json!({ "task_id": "first" }),
            json!({ "tasks": [condition_task("backlog", condition)] }),
            // The operator decided the first card; the condition cleared.
            json!({ "tasks": [condition_task("done", condition)] }),
            json!({ "task_id": "second" }),
            json!({ "tasks": [condition_task("backlog", condition)] }),
        ]);
        let sink = BoardAlertEscalationSink::new(recorder.clone());

        assert_eq!(
            sink.try_persist_alert(&drift_message("0%"), 0.5, "{}")
                .await
                .expect("first report"),
            AlertDeliveryOutcome::Confirmed(Some("first".into()))
        );
        assert_eq!(
            sink.try_persist_alert(&drift_message("0%"), 0.5, "{}")
                .await
                .expect("persisting condition"),
            AlertDeliveryOutcome::Confirmed(None)
        );
        assert_eq!(
            sink.try_persist_alert(&drift_message("20%"), 0.5, "{}")
                .await
                .expect("renewed deviation"),
            AlertDeliveryOutcome::Confirmed(Some("second".into()))
        );
        assert_eq!(
            sink.try_persist_alert(&drift_message("30%"), 0.5, "{}")
                .await
                .expect("persisting again"),
            AlertDeliveryOutcome::Confirmed(None)
        );
        assert_eq!(
            recorder.names(),
            [
                "kanban_board_list",
                "kanban_task_list",
                "kanban_task_create",
                "kanban_task_list",
                "kanban_task_list",
                "kanban_task_create",
                "kanban_task_list",
            ],
            "the renewed deviation is reported once"
        );
    }

    #[tokio::test]
    async fn status_counts_all_non_done_cards_including_proposals() {
        let recorder = Recorder::with_replies(vec![
            board(),
            json!({ "tasks": [
            { "status": "backlog" }, { "status": "review" }, { "status": "done" }
        ] }),
        ]);
        assert_eq!(
            BoardAlertEscalationSink::new(recorder)
                .awaiting_review_count()
                .await
                .expect("count"),
            2
        );
    }

    /// The board id is resolved once per sink and cached: a second operation
    /// must not re-issue `kanban_board_list` — the per-tick re-resolution was
    /// the 7,245 calls/day waste this cache deletes.
    #[tokio::test]
    async fn board_id_is_resolved_once_across_operations() {
        let recorder = Recorder::with_replies(vec![
            board(),
            json!({ "tasks": [] }),
            json!({ "tasks": [{ "status": "backlog" }] }),
        ]);
        let sink = BoardAlertEscalationSink::new(recorder.clone());
        sink.reconcile(&[], &[]).await.expect("reconcile");
        assert_eq!(sink.awaiting_review_count().await.expect("count"), 1);
        assert_eq!(
            recorder.names(),
            ["kanban_board_list", "kanban_task_list", "kanban_task_list"]
        );
    }

    /// A failed board-scoped fetch resets the cached id: the next operation
    /// re-resolves the board (and would re-create it) instead of erroring
    /// against a stale id until restart.
    #[tokio::test]
    async fn a_failed_fetch_re_resolves_the_board_on_the_next_call() {
        let recorder = Recorder::with_results(vec![
            Ok(board()),
            Err(InvokeError::NotWired),
            Ok(board()),
            Ok(json!({ "tasks": [] })),
        ]);
        let sink = BoardAlertEscalationSink::new(recorder.clone());
        assert!(sink.awaiting_review_count().await.is_err());
        sink.reconcile(&[], &[]).await.expect("re-resolved");
        assert_eq!(
            recorder.names(),
            [
                "kanban_board_list",
                "kanban_task_list",
                "kanban_board_list",
                "kanban_task_list"
            ]
        );
    }

    #[tokio::test]
    async fn missing_board_delivery_is_not_silently_empty() {
        struct Unwired;
        impl ToolInvoker for Unwired {
            fn invoke_tool(
                &self,
                _: &str,
                _: &str,
                _: Value,
            ) -> gpui::Task<Result<String, InvokeError>> {
                gpui::Task::ready(Err(InvokeError::NotWired))
            }
        }
        let sink = BoardAlertEscalationSink::new(Arc::new(Unwired));
        assert!(sink.try_persist_alert("degraded", 0.5, "{}").await.is_err());
        assert!(sink.reconcile(&[], &[]).await.is_err());
    }

    fn condition_task(status: &str, condition: &str) -> Value {
        let context = json!({ "kind": "skill_feedback_drift", "skill_id": "demo-skill" });
        let description = format!(
            "Skill 'demo-skill' feedback drift — outcome success rate declined\n\n\
             Confidence: 0.5\n\n\
             {CONDITION_MARKER}{condition}\n\
             {CONTEXT_MARKER}{context}"
        );
        json!({ "task_id": "t", "status": status, "description": description })
    }

    #[test]
    fn null_recovery_signal_is_manual_review_only_not_malformed() {
        // `deliver_alert_to_board` writes `"recovery_signal": null` for
        // escalations with no measurable recovery trigger.
        let context = json!({ "recovery_signal": null });
        assert!(matches!(parse_recovery_signal(&context), Ok(None)));
    }

    #[test]
    fn missing_recovery_signal_is_manual_review_only() {
        assert!(matches!(parse_recovery_signal(&json!({})), Ok(None)));
    }

    #[test]
    fn malformed_recovery_signal_is_an_error() {
        let context = json!({ "recovery_signal": { "unexpected": true } });
        assert!(parse_recovery_signal(&context).is_err());
    }

    #[test]
    fn valid_recovery_signal_still_parses() {
        let context = json!({ "recovery_signal": {
            "source": "cybernetics",
            "metric": "tool_reliability",
            "value": 0.5,
            "set_point": 0.8,
            "timestamp": "2026-12-09T00:00:00Z",
        }});
        let signal = parse_recovery_signal(&context)
            .expect("valid signal")
            .expect("recovery trigger");
        assert_eq!(signal.metric.as_str(), "tool_reliability");
    }

    #[tokio::test]
    async fn find_condition_card_returns_only_the_matching_open_card() {
        let condition = "skill_feedback_drift:demo-skill";
        let recorder = Recorder::with_replies(vec![
            board(),
            json!({ "tasks": [
                condition_task("backlog", condition),
                condition_task("done", "another_condition"),
                json!({ "task_id": "manual", "status": "backlog", "description": "no markers" }),
            ]}),
        ]);
        let sink = BoardAlertEscalationSink::new(recorder);
        let card = sink
            .find_condition_card(condition)
            .await
            .expect("read")
            .expect("card");
        assert_eq!(card.task_id, "t");
        assert_eq!(card.status, TaskStatus::Backlog);
    }

    #[tokio::test]
    async fn find_condition_card_does_not_parse_algedonic_context() {
        let condition = "skill_feedback_drift:demo-skill";
        let description =
            format!("Skill drift\n\n{CONDITION_MARKER}{condition}\n{CONTEXT_MARKER}{{not json");
        let recorder = Recorder::with_replies(vec![
            board(),
            json!({ "tasks": [json!({
                "task_id": "t", "status": "backlog", "description": description,
            })]}),
        ]);
        let sink = BoardAlertEscalationSink::new(recorder);
        let card = sink
            .find_condition_card(condition)
            .await
            .expect("read")
            .expect("card");
        assert_eq!(card.task_id, "t");
    }

    #[tokio::test]
    async fn find_condition_card_returns_none_for_an_unknown_condition() {
        let recorder = Recorder::with_replies(vec![
            board(),
            json!({ "tasks": [condition_task("backlog", "some_other_condition")] }),
        ]);
        let sink = BoardAlertEscalationSink::new(recorder);
        assert!(
            sink.find_condition_card("missing")
                .await
                .expect("read")
                .is_none()
        );
    }

    /// expect: "A repeated skill condition reuses one card; re-degradation
    /// from Review is recorded once, immediately"
    #[tokio::test]
    async fn repeated_skill_condition_reuses_card_and_redegrades_once() {
        let condition = "skill_feedback_drift:demo-skill";
        let output = "skill_feedback_drift:demo-skill — Skill 'demo-skill' outcome success rate declined from 100% to 0% (prior window → current window); review the skill's feedback trend and rubric";
        let context = json!({ "kind": "skill_feedback_drift", "skill_id": "demo-skill" });
        let recorder = Recorder::with_replies(vec![
            board(),
            json!({ "tasks": [] }),
            json!({ "task_id": "t" }),
            json!({ "tasks": [condition_task("backlog", condition)] }),
            json!({ "tasks": [condition_task("review", condition)] }),
            json!({}),
            json!({}),
            json!({ "tasks": [condition_task("in_progress", condition)] }),
        ]);
        let sink = BoardAlertEscalationSink::new(recorder.clone());

        let created = sink
            .try_persist_alert(output, 0.5, &context.to_string())
            .await;
        assert_eq!(
            created.expect("create"),
            AlertDeliveryOutcome::Confirmed(Some("t".into()))
        );

        let repeated = sink
            .try_persist_alert(output, 0.5, &context.to_string())
            .await;
        assert_eq!(
            repeated.expect("persisting condition"),
            AlertDeliveryOutcome::Confirmed(None),
            "the existing card retains the condition; no new card"
        );
        assert_eq!(
            recorder.names(),
            [
                "kanban_board_list",
                "kanban_task_list",
                "kanban_task_create",
                "kanban_task_list",
            ],
            "a persisting condition adds no repeat comment and no second card"
        );

        let redegraded = sink
            .try_persist_alert(output, 0.5, &context.to_string())
            .await;
        assert_eq!(
            redegraded.expect("re-degrade"),
            AlertDeliveryOutcome::Confirmed(None)
        );
        {
            let calls = recorder.calls.lock().expect("calls");
            let names: Vec<_> = calls.iter().map(|(name, _)| name.as_str()).collect();
            assert_eq!(
                &names[names.len() - 2..],
                ["kanban_task_comment", "kanban_task_move"],
                "re-degradation comments once and moves the unverified card"
            );
            assert_eq!(
                calls[calls.len() - 2].1["body"],
                json!(format!("Re-degraded before verification: {output}"))
            );
            assert_eq!(
                calls.last().expect("move").1["target_status"],
                json!("in_progress")
            );
        }

        assert_eq!(
            sink.try_persist_alert(output, 0.5, &context.to_string())
                .await
                .expect("persisting after re-degradation"),
            AlertDeliveryOutcome::Confirmed(None)
        );
        assert_eq!(
            comment_count(&recorder.names()),
            1,
            "re-degradation is recorded once, then the condition persists quietly"
        );
    }

    #[tokio::test]
    async fn reconcile_binds_open_card_then_verifies_done_card() {
        let condition = "tool_reliability_degraded";
        let recorder = Recorder::with_replies(vec![
            board(),
            json!({ "tasks": [outcome_condition_task("card-1", "in_progress", condition)] }),
            json!({ "tasks": [outcome_condition_task("card-1", "done", condition)] }),
        ]);
        let sink = BoardAlertEscalationSink::new(recorder);
        let probe = outcome_probe(
            1,
            condition,
            None,
            chrono::Utc::now() - chrono::Duration::seconds(1),
        );

        let bound = reconcile_probe(&sink, &probe).await;
        assert_eq!(bound.outcomes.len(), 1);
        assert_eq!(bound.outcomes[0].outcome, None);
        assert_eq!(bound.outcomes[0].card_task_id.as_deref(), Some("card-1"));

        sink.force_reconcile().await;
        let verified = reconcile_probe(&sink, &probe).await;
        assert_eq!(
            verified.outcomes[0].outcome,
            Some(ObservedOutcome::Verified)
        );
        assert_eq!(
            verified.outcomes[0].evidence.card_status.as_deref(),
            Some("done")
        );
    }

    #[tokio::test]
    async fn reconcile_returns_open_condition_cards_and_excludes_done() {
        let recorder = Recorder::with_replies(vec![
            board(),
            json!({ "tasks": [
                outcome_condition_task("open-card", "ready", "memory_store_growth"),
                outcome_condition_task("done-card", "done", "tool_reliability_degraded"),
            ]}),
        ]);
        let sink = BoardAlertEscalationSink::new(recorder);
        let result = sink.reconcile(&[], &[]).await.expect("read");
        assert_eq!(result.open_cards.len(), 1);
        assert_eq!(result.open_cards[0].condition, "memory_store_growth");
        assert_eq!(result.open_cards[0].task_id, "open-card");
        assert_eq!(result.open_cards[0].status, "ready");
        assert!(
            result.outcomes.is_empty(),
            "Done history must not produce outcome observations"
        );
    }

    #[tokio::test]
    async fn reconcile_bound_card_ignores_stale_open_tracking() {
        let condition = "tool_reliability_degraded";
        let recorder = Recorder::with_replies(vec![
            board(),
            json!({ "tasks": [outcome_condition_task("card-1", "done", condition)] }),
        ]);
        let sink = BoardAlertEscalationSink::new(recorder);
        sink.condition_cards.lock().await.insert(
            condition.to_string(),
            TrackedCard {
                task_id: "card-1".to_string(),
                last_open_at: chrono::Utc::now() - chrono::Duration::seconds(60),
            },
        );
        let probe = outcome_probe(1, condition, Some("card-1"), chrono::Utc::now());

        let result = reconcile_probe(&sink, &probe).await;

        assert_eq!(
            result.outcomes[0].outcome,
            Some(ObservedOutcome::Verified),
            "direct card binding must not be blocked by the stale-open guard"
        );
    }

    #[tokio::test]
    async fn reconcile_marks_bound_card_absent_as_unknown() {
        let recorder = Recorder::with_replies(vec![board(), json!({ "tasks": [] })]);
        let sink = BoardAlertEscalationSink::new(recorder);
        let probe = outcome_probe(
            1,
            "tool_reliability_degraded",
            Some("card-1"),
            chrono::Utc::now(),
        );
        let result = reconcile_probe(&sink, &probe).await;
        assert_eq!(result.outcomes[0].outcome, Some(ObservedOutcome::Unknown));
    }

    #[tokio::test]
    async fn reconcile_does_not_resolve_new_probe_against_stale_done_card() {
        let condition = "tool_reliability_degraded";
        let recorder = Recorder::with_replies(vec![
            board(),
            json!({ "tasks": [outcome_condition_task("old-card", "done", condition)] }),
        ]);
        let sink = BoardAlertEscalationSink::new(recorder);
        sink.condition_cards.lock().await.insert(
            condition.to_string(),
            TrackedCard {
                task_id: "old-card".to_string(),
                last_open_at: chrono::Utc::now() - chrono::Duration::seconds(60),
            },
        );
        let probe = outcome_probe(1, condition, None, chrono::Utc::now());
        let result = reconcile_probe(&sink, &probe).await;
        assert!(
            result.outcomes.is_empty(),
            "a prior episode's Done card must not resolve a new intervention"
        );
    }

    /// expect: "An idle hour of 10-second ticks performs 60 recovery reads, not 360"
    #[tokio::test(start_paused = true)]
    async fn recovery_reconciliation_is_throttled_to_one_board_read_per_minute() {
        let mut replies = vec![board(), json!({ "tasks": [] })];
        replies.extend(std::iter::repeat_with(|| json!({ "tasks": [] })).take(59));
        let recorder = Recorder::with_replies(replies);
        let sink = BoardAlertEscalationSink::new(recorder.clone());

        for _ in 0..360 {
            tokio::time::advance(std::time::Duration::from_secs(10)).await;
            sink.reconcile(&[], &[]).await.expect("reconcile");
        }

        let task_lists = recorder
            .names()
            .iter()
            .filter(|name| *name == "kanban_task_list")
            .count();
        assert_eq!(task_lists, 60, "one board read per minute, not per tick");
    }

    /// expect: "A new alert forces reconciliation on the next tick"
    #[tokio::test(start_paused = true)]
    async fn new_alert_forces_next_tick_reconciliation() {
        let recorder = Recorder::with_replies(vec![
            board(),
            json!({ "tasks": [] }),
            json!({ "tasks": [] }),
            json!({ "task_id": "t" }),
            json!({ "tasks": [] }),
        ]);
        let sink = BoardAlertEscalationSink::new(recorder.clone());
        let context = json!({ "kind": "skill_feedback_drift" });

        tokio::time::advance(std::time::Duration::from_secs(10)).await;
        sink.reconcile(&[], &[]).await.expect("first read");
        tokio::time::advance(std::time::Duration::from_secs(10)).await;
        sink.try_persist_alert(
            "skill_feedback_drift:demo-skill — new condition",
            0.5,
            &context.to_string(),
        )
        .await
        .expect("new alert");
        tokio::time::advance(std::time::Duration::from_secs(10)).await;
        sink.reconcile(&[], &[]).await.expect("forced read");

        let task_lists = recorder
            .names()
            .iter()
            .filter(|name| *name == "kanban_task_list")
            .count();
        assert_eq!(
            task_lists, 3,
            "the new alert's own read plus the forced next-tick read"
        );
    }

    fn recovery_task(status: &str) -> Value {
        let recovery_signal = json!({
            "source": "cybernetics",
            "metric": "tool_reliability",
            "value": 0.5,
            "set_point": 0.8,
            "timestamp": chrono::Utc::now().to_rfc3339(),
        });
        let context = json!({ "recovery_signal": recovery_signal });
        let description = format!(
            "Tool reliability degraded\n{CONDITION_MARKER}tool_reliability\n{CONTEXT_MARKER}{context}"
        );
        json!({ "task_id": "recovery", "status": status, "description": description })
    }

    fn recovered_observation() -> Signal {
        serde_json::from_value(json!({
            "source": "cybernetics",
            "metric": "tool_reliability",
            "value": 0.9,
            "set_point": 0.8,
            "timestamp": chrono::Utc::now().to_rfc3339(),
        }))
        .expect("valid recovered observation")
    }

    /// expect: "A failed recovery write is returned and retried on the next tick"
    #[tokio::test]
    async fn failed_recovery_write_retries_on_the_next_tick() {
        let recorder = Recorder::with_results(vec![
            Ok(board()),
            Ok(json!({ "tasks": [recovery_task("backlog")] })),
            Err(InvokeError::NotWired),
            Ok(json!({ "tasks": [recovery_task("backlog")] })),
            Ok(json!({})),
            Ok(json!({})),
            Ok(json!({})),
            Ok(json!({})),
        ]);
        let sink = BoardAlertEscalationSink::new(recorder.clone());

        sink.reconcile(&[recovered_observation()], &[])
            .await
            .expect_err("the failed comment is not a successful reconciliation");
        sink.reconcile(&[recovered_observation()], &[])
            .await
            .expect("the next tick retries without waiting for the interval");

        assert_eq!(
            recorder.names(),
            [
                "kanban_board_list",
                "kanban_task_list",
                "kanban_task_comment",
                "kanban_task_list",
                "kanban_task_comment",
                "kanban_task_move",
                "kanban_task_move",
                "kanban_task_move",
            ]
        );
    }
}
