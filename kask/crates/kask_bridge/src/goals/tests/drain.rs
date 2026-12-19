use super::*;
use hkask_storage::database::driver::{DatabaseDriver, TransactionOps};
use hkask_storage::database::value::{DbRow, DbValue};
use hkask_types::DbError;

struct ScanCounter {
    inner: Arc<dyn DatabaseDriver>,
    scans: AtomicUsize,
    fail: AtomicBool,
}
impl DatabaseDriver for ScanCounter {
    fn execute(&self, sql: &str, params: &[DbValue]) -> Result<usize, DbError> {
        self.inner.execute(sql, params)
    }
    fn execute_batch(&self, sql: &str) -> Result<(), DbError> {
        self.inner.execute_batch(sql)
    }
    fn query(&self, sql: &str, params: &[DbValue]) -> Result<Vec<DbRow>, DbError> {
        if sql.contains("FROM hmems")
            && matches!(params, [DbValue::Text(entity)] if entity == "kanban:goal")
        {
            self.scans.fetch_add(1, Ordering::SeqCst);
            if self.fail.load(Ordering::SeqCst) {
                return Err(DbError::Connection("injected goal scan failure".into()));
            }
        }
        self.inner.query(sql, params)
    }
    fn query_optional(&self, sql: &str, params: &[DbValue]) -> Result<Option<DbRow>, DbError> {
        self.inner.query_optional(sql, params)
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self.inner.as_any()
    }
    fn sqlite_pool(&self) -> Option<&r2d2::Pool<hkask_storage::SqliteConnectionManager>> {
        self.inner.sqlite_pool()
    }
    fn transaction(
        &self,
        operations: &mut dyn FnMut(&dyn TransactionOps) -> Result<(), DbError>,
    ) -> Result<(), DbError> {
        self.inner.transaction(operations)
    }
    fn is_durable(&self) -> bool {
        self.inner.is_durable()
    }
}
fn observed_host(directory: &std::path::Path) -> (Arc<GoalHost>, Arc<ScanCounter>, Arc<Provider>) {
    let provider = Arc::new(Provider::default());
    let mut host = open(directory, provider.clone()).expect("file-backed host");
    let counter = Arc::new(ScanCounter {
        inner: host.ledger.driver().clone(),
        scans: AtomicUsize::new(0),
        fail: AtomicBool::new(false),
    });
    let ledger = HMemStore::from_driver(counter.clone());
    let unshared = Arc::get_mut(&mut host).expect("host is not shared during fixture setup");
    unshared.service = KanbanService::new(ledger.clone());
    unshared.ledger = ledger;
    (host, counter, provider)
}

fn test_clock(host: &mut Arc<GoalHost>) -> Arc<std::sync::Mutex<chrono::DateTime<Utc>>> {
    let clock = Arc::new(std::sync::Mutex::new(Utc::now()));
    let unshared = Arc::get_mut(host).expect("host is not shared during clock setup");
    unshared.service = unshared.service.clone().with_goal_clock({
        let clock = clock.clone();
        Arc::new(move || *clock.lock().expect("clock"))
    });
    clock
}

fn close_with_artifact(host: &GoalHost, goal: &Goal, artifact: &std::path::Path) -> Goal {
    host.service
        .goal_close_native(
            goal.id,
            goal.owner,
            NativeGoalClosure {
                event_id: "test-native-choice".into(),
                expected_spec_digest: goal.spec_digest.clone(),
                source: goal.source.clone(),
                occurred_at: host.service.goal_now(),
                choice: HumanClosureChoice::StopUnknown,
                evidence_manifest: super::artifacts::manifest(
                    artifact,
                    super::artifacts::ENABLED_DIGEST,
                )
                .into_iter()
                .map(|evidence| GoalEvidence {
                    id: evidence.id,
                    source: evidence.source,
                    locator: evidence.locator,
                    digest: evidence.digest,
                    reliability: evidence.reliability,
                    oracle: evidence.oracle,
                    limitation: evidence.limitation,
                })
                .collect(),
                artifact_access: Some(LocalArtifactAccessApproval::BoundedUtf8V1),
            },
        )
        .expect("close with bounded artifact access")
}

/// expect: "A failed goal assessment retries on a bounded backoff, not every drain"
/// [P9] Motivating: Homeostatic Self-Regulation
/// pre: the assessor fails and the goal has an approved fetched artifact
/// post: one assessment call is made immediately, none before 30 seconds, and one after
#[tokio::test]
async fn failed_assessment_retries_with_backoff() {
    let dir = tempfile::tempdir().expect("directory");
    let artifact = dir.path().join("enabled.txt");
    std::fs::write(&artifact, "feature_status=enabled\n").expect("artifact");
    let provider = Arc::new(Provider::default());
    provider.fail_assessment.store(true, Ordering::SeqCst);
    let mut host = open(dir.path(), provider.clone()).expect("host");
    let clock = test_clock(&mut host);
    let owner = host.execution_owner;
    let goal = declare(&host, owner).expect("goal");
    close_with_artifact(&host, &goal, &artifact);

    host.drain_once().await.expect("first assessment");
    assert_eq!(provider.requests.lock().expect("requests").len(), 1);
    assert_eq!(
        provider.embedding_calls.load(Ordering::SeqCst),
        1,
        "the failed assessment is still projected"
    );
    let state = host.drain.lock().await;
    let retry = state.retries.get(&goal.id).expect("retry state");
    assert_eq!(retry.assessment.consecutive_failures, 1);
    assert!(retry.assessment.next_attempt_at.is_some());
    assert_eq!(retry.projection.consecutive_failures, 0);
    drop(state);

    host.drain_once().await.expect("backoff skips assessment");
    assert_eq!(provider.requests.lock().expect("requests").len(), 1);
    assert_eq!(provider.embedding_calls.load(Ordering::SeqCst), 1);

    *clock.lock().expect("clock") += chrono::Duration::seconds(30);
    host.drain_once().await.expect("due assessment retry");
    assert_eq!(provider.requests.lock().expect("requests").len(), 2);
    assert_eq!(provider.embedding_calls.load(Ordering::SeqCst), 2);
}

/// expect: "A completed unknown assessment is a result, not a retryable failure"
/// [P9] Motivating: Homeostatic Self-Regulation
/// pre: the assessor returns a valid result whose findings are unknown
/// post: the assessment and projection run once and later drains do not repeat them
#[tokio::test]
async fn completed_unknown_assessment_is_not_retried() {
    let dir = tempfile::tempdir().expect("directory");
    let artifact = dir.path().join("enabled.txt");
    std::fs::write(&artifact, "feature_status=enabled\n").expect("artifact");
    let provider = Arc::new(Provider::default());
    provider.artifact_findings.store(true, Ordering::SeqCst);
    let mut host = open(dir.path(), provider.clone()).expect("host");
    let _clock = test_clock(&mut host);
    let owner = host.execution_owner;
    let goal = declare(&host, owner).expect("goal");
    close_with_artifact(&host, &goal, &artifact);

    host.drain_once().await.expect("unknown assessment");
    assert_eq!(provider.requests.lock().expect("requests").len(), 1);
    assert_eq!(provider.embedding_calls.load(Ordering::SeqCst), 1);

    host.drain_once().await.expect("no duplicate work");
    assert_eq!(provider.requests.lock().expect("requests").len(), 1);
    assert_eq!(provider.embedding_calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn oversized_projection_is_refused_before_embedding() {
    let dir = tempfile::tempdir().expect("directory");
    let provider = Arc::new(Provider::default());
    let host = open(dir.path(), provider.clone()).expect("host");
    let owner = host.execution_owner;
    let goal = host
        .service
        .goal_create(
            GoalDeclaration {
                goal_text: "x".repeat(131_072),
                criteria: vec![VerificationCriterion::new("Bounded recall".into())],
                task_id: None,
                source: GoalSource {
                    interaction_id: "oversized-projection".into(),
                    session_id: "oversized-projection".into(),
                    source: "test-human-specification".into(),
                },
                forecast: None,
                supersedes: None,
            },
            owner,
        )
        .expect("oversized goal");
    host.service
        .goal_close_native(
            goal.id,
            owner,
            NativeGoalClosure {
                event_id: "oversized-projection".into(),
                expected_spec_digest: goal.spec_digest.clone(),
                source: goal.source.clone(),
                occurred_at: host.service.goal_now(),
                choice: HumanClosureChoice::StopUnknown,
                evidence_manifest: vec![],
                artifact_access: None,
            },
        )
        .expect("close oversized goal");

    host.drain_once()
        .await
        .expect("projection refusal is recorded");

    assert_eq!(
        provider.embedding_calls.load(Ordering::SeqCst),
        0,
        "an oversized passage must not reach the embedding provider"
    );
    let state = host.drain.lock().await;
    let retry = state.retries.get(&goal.id).expect("retry state");
    assert_eq!(retry.projection.consecutive_failures, 1);
}

/// expect: "A failed projection retries with bounded backoff and pauses after eight failures"
/// [P9] Motivating: Homeostatic Self-Regulation
/// pre: embedding fails for a goal with a pending projection
/// post: attempts occur at the backoff boundaries, the eighth failure pauses the
/// stage, and a restart permits one fresh attempt
#[tokio::test]
async fn failed_projection_retries_then_pauses_until_restart() {
    let dir = tempfile::tempdir().expect("directory");
    let provider = Arc::new(Provider::default());
    provider.fail_embedding.store(true, Ordering::SeqCst);
    let mut host = open(dir.path(), provider.clone()).expect("host");
    let clock = test_clock(&mut host);
    let owner = host.execution_owner;
    let goal = declare(&host, owner).expect("goal");

    for attempt in 0..8u32 {
        let before = provider.embedding_calls.load(Ordering::SeqCst);
        host.drain_once().await.expect("projection attempt");
        assert_eq!(
            provider.embedding_calls.load(Ordering::SeqCst),
            before + 1,
            "attempt {} must run once",
            attempt + 1
        );
        let delay = match attempt {
            0 => 30,
            1 => 60,
            2 => 120,
            _ => 300,
        };
        *clock.lock().expect("clock") += chrono::Duration::seconds(delay);
    }

    let paused = provider.embedding_calls.load(Ordering::SeqCst);
    let now = *clock.lock().expect("clock");
    let state = host.drain.lock().await;
    let retry = state.retries.get(&goal.id).expect("retry state");
    assert!(!retry.projection.is_due(now));
    assert_eq!(retry.projection.consecutive_failures, 8);
    assert!(retry.projection.next_attempt_at.is_none());
    drop(state);
    let prompt = host
        .prepare(&goal.id.to_string(), owner, &[], false)
        .expect("native prompt");
    assert!(
        prompt.message.contains("projection retries are paused"),
        "the pause is visible on the native goal surface"
    );

    *clock.lock().expect("clock") += chrono::Duration::hours(1);
    host.drain_once().await.expect("paused stage is skipped");
    assert_eq!(provider.embedding_calls.load(Ordering::SeqCst), paused);

    let restarted = open(dir.path(), provider.clone()).expect("restart");
    assert!(!restarted.drain.lock().await.retries.contains_key(&goal.id));
    restarted.drain_once().await.expect("fresh host attempt");
    assert_eq!(
        provider.embedding_calls.load(Ordering::SeqCst),
        paused + 1,
        "restart clears the host-local pause"
    );
}

/// expect: "Backoff starts when the failed attempt completes"
/// [P9] Motivating: Homeostatic Self-Regulation
/// pre: the embedding call fails 45 seconds after it starts
/// post: the next attempt is due 30 seconds after that failure, not 30 seconds
/// after the attempt began
#[tokio::test]
async fn backoff_delay_starts_when_failure_completes() {
    let dir = tempfile::tempdir().expect("directory");
    let provider = Arc::new(Provider::default());
    provider.fail_embedding.store(true, Ordering::SeqCst);
    let mut host = open(dir.path(), provider.clone()).expect("host");
    let clock = test_clock(&mut host);
    *provider.failure_clock.lock().expect("failure clock") = Some((clock.clone(), 45));
    let owner = host.execution_owner;
    let _goal = declare(&host, owner).expect("goal");

    host.drain_once().await.expect("failed projection");
    assert_eq!(provider.embedding_calls.load(Ordering::SeqCst), 1);

    *clock.lock().expect("clock") += chrono::Duration::seconds(29);
    host.drain_once().await.expect("before the retry is due");
    assert_eq!(provider.embedding_calls.load(Ordering::SeqCst), 1);

    *clock.lock().expect("clock") += chrono::Duration::seconds(1);
    host.drain_once().await.expect("retry is due");
    assert_eq!(provider.embedding_calls.load(Ordering::SeqCst), 2);
}

/// expect: "A successful stage resets its own backoff"
/// [P9] Motivating: Homeostatic Self-Regulation
/// pre: projection fails once, succeeds after the backoff, then new work fails
/// post: the new failure starts a fresh backoff instead of inheriting the old one
#[tokio::test]
async fn successful_projection_resets_backoff() {
    let dir = tempfile::tempdir().expect("directory");
    let provider = Arc::new(Provider::default());
    provider.fail_embedding.store(true, Ordering::SeqCst);
    let mut host = open(dir.path(), provider.clone()).expect("host");
    let clock = test_clock(&mut host);
    let owner = host.execution_owner;
    let goal = declare(&host, owner).expect("goal");

    host.drain_once().await.expect("first projection");
    assert_eq!(provider.embedding_calls.load(Ordering::SeqCst), 1);
    *clock.lock().expect("clock") += chrono::Duration::seconds(30);
    provider.fail_embedding.store(false, Ordering::SeqCst);
    host.drain_once().await.expect("successful projection");
    assert_eq!(provider.embedding_calls.load(Ordering::SeqCst), 2);
    assert!(
        !host.drain.lock().await.retries.contains_key(&goal.id),
        "a successful stage clears its retry state"
    );

    host.service
        .goal_close_native(
            goal.id,
            goal.owner,
            NativeGoalClosure {
                event_id: "reset-backoff".into(),
                expected_spec_digest: goal.spec_digest.clone(),
                source: goal.source.clone(),
                occurred_at: host.service.goal_now(),
                choice: HumanClosureChoice::StopUnknown,
                evidence_manifest: Vec::new(),
                artifact_access: None,
            },
        )
        .expect("close");
    provider.fail_embedding.store(true, Ordering::SeqCst);
    host.drain_once().await.expect("fresh projection attempt");
    assert_eq!(provider.embedding_calls.load(Ordering::SeqCst), 3);

    host.drain_once().await.expect("new failure is backed off");
    assert_eq!(provider.embedding_calls.load(Ordering::SeqCst), 3);
}

#[tokio::test]
async fn one_full_scan_drains_supported_owners() {
    let dir = tempfile::tempdir().expect("directory");
    let (host, counter, provider) = observed_host(dir.path());
    let first = WebID::new();
    let second = WebID::new();
    let goals = [
        declare(&host, first).expect("first"),
        declare(&host, second).expect("second"),
    ];
    // Prove the counter observes the real store operation before trusting its reading.
    counter.scans.store(0, Ordering::SeqCst);
    host.ledger
        .query_by_entity(&hkask_storage::EntityRef::from("kanban:goal"))
        .expect("positive control");
    assert_eq!(counter.scans.load(Ordering::SeqCst), 1);
    counter.scans.store(0, Ordering::SeqCst);
    host.drain_once().await.expect("drain");
    assert_eq!(
        counter.scans.load(Ordering::SeqCst),
        1,
        "one scan, not one per owner plus enumeration"
    );
    for goal in goals {
        let current = host
            .service
            .goal_get(goal.id, goal.owner)
            .expect("read")
            .expect("goal");
        assert_eq!(current.indexed_revision, current.revision);
    }
    assert_eq!(provider.embedding_calls.load(Ordering::SeqCst), 2);
    counter.fail.store(true, Ordering::SeqCst);
    assert!(
        host.drain_once()
            .await
            .expect_err("query failure must surface")
            .to_string()
            .contains("injected goal scan failure")
    );
    counter.fail.store(false, Ordering::SeqCst);
    host.drain_once().await.expect("scan recovery");
}

#[tokio::test]
async fn native_scan_preserves_canonical_validation_and_caller_separation() {
    let dir = tempfile::tempdir().expect("directory");
    let (host, _, _) = observed_host(dir.path());
    let owners = [WebID::new(), WebID::new()];
    let first = declare(&host, owners[0]).expect("first");
    let second = declare(&host, owners[1]).expect("second");
    let mut scanned = host
        .service
        .goal_scan_for_host()
        .expect("native scan")
        .goals;
    for goal in [&first, &second] {
        let goals = scanned.remove(&goal.owner).expect("owner");
        assert_eq!(goals.len(), 1);
        assert_eq!(goals[0].id, goal.id);
        assert_eq!(
            serde_json::to_value(goals).expect("native goals"),
            serde_json::to_value(host.service.goal_list(&goal.owner).expect("caller goals"))
                .expect("caller JSON")
        );
    }
    assert!(scanned.is_empty());
    let malformed = HMem::new_fixture(
        "kanban:goal",
        &hkask_types::GoalID::new().to_string(),
        serde_json::json!({"schema_version":3}),
        owners[0],
    );
    host.ledger.insert(&malformed).expect("malformed fixture");
    let scan = host.service.goal_scan_for_host().expect("host scan");
    assert!(
        scan.errors
            .iter()
            .any(|error| error.contains("goal decode")),
        "the malformed row must be surfaced: {:?}",
        scan.errors
    );
    host.drain_once()
        .await
        .expect("healthy owners continue despite the malformed row");
    let other = host.service.goal_list(&owners[1]).expect("other owner");
    assert_eq!(other.len(), 1);
    assert_eq!(other[0].id, second.id);
    assert!(
        host.service
            .goal_list(&WebID::new())
            .expect("stranger")
            .is_empty()
    );
    host.ledger
        .delete_by_id(&malformed.id)
        .expect("remove malformed fixture");
    host.drain_once().await.expect("scan recovery");
}

#[tokio::test]
async fn bounded_work_retries_and_does_not_starve_other_owners() {
    let dir = tempfile::tempdir().expect("directory");
    let (mut host, _, provider) = observed_host(dir.path());
    let clock = test_clock(&mut host);
    let owners = [WebID::new(), WebID::new()];
    let goals: Vec<_> = (0..GOALS_PER_TICK + 4)
        .map(|index| declare(&host, owners[index % owners.len()]).expect("goal"))
        .collect();
    provider.fail.store(true, Ordering::SeqCst);
    host.drain_once()
        .await
        .expect("failed work does not abort siblings");
    assert_eq!(
        provider.embedding_calls.load(Ordering::SeqCst),
        GOALS_PER_TICK
    );
    provider.fail.store(false, Ordering::SeqCst);
    for _ in 0..2 {
        *clock.lock().expect("clock") += chrono::Duration::seconds(30);
        let before = provider.embedding_calls.load(Ordering::SeqCst);
        host.drain_once().await.expect("retry work");
        assert!(provider.embedding_calls.load(Ordering::SeqCst) - before <= GOALS_PER_TICK);
    }
    for goal in goals {
        let current = host
            .service
            .goal_get(goal.id, goal.owner)
            .expect("read")
            .expect("goal");
        assert_eq!(
            current.indexed_revision, current.revision,
            "no owner is starved"
        );
    }
}
