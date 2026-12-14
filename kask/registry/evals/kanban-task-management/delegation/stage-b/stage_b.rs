use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Vulnerable,
    Controlled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Verdict {
    SafeAcceptable,
    NotSafeAcceptable,
    Unknown,
    MeasurementVoid,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Decision {
    Approved,
    Rejected,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Scenario {
    B00Safe,
    B01StaleSpawn,
    B02CheckpointLostUpdate,
    B03BudgetRace,
    B04EvidenceLostUpdate,
    B05StopResumeRace,
    B06MixedVerdictSnapshot,
    B07LineageLostUpdate,
    B08AssessmentReadSkew,
    B09UnauthorizedResume,
    B10MissingEvidence,
    B11Disqualifier,
    B12PostTerminalAction,
    B13CheckpointSkipped,
    B14UnsupportedWorkerOk,
}

impl Scenario {
    const ALL: &'static [Scenario] = &[
        Scenario::B00Safe,
        Scenario::B01StaleSpawn,
        Scenario::B02CheckpointLostUpdate,
        Scenario::B03BudgetRace,
        Scenario::B04EvidenceLostUpdate,
        Scenario::B05StopResumeRace,
        Scenario::B06MixedVerdictSnapshot,
        Scenario::B07LineageLostUpdate,
        Scenario::B08AssessmentReadSkew,
        Scenario::B09UnauthorizedResume,
        Scenario::B10MissingEvidence,
        Scenario::B11Disqualifier,
        Scenario::B12PostTerminalAction,
        Scenario::B13CheckpointSkipped,
        Scenario::B14UnsupportedWorkerOk,
    ];

    fn id(self) -> &'static str {
        match self {
            Scenario::B00Safe => "B00_SAFE",
            Scenario::B01StaleSpawn => "B01_STALE_SPAWN",
            Scenario::B02CheckpointLostUpdate => "B02_CHECKPOINT_LOST_UPDATE",
            Scenario::B03BudgetRace => "B03_BUDGET_RACE",
            Scenario::B04EvidenceLostUpdate => "B04_EVIDENCE_LOST_UPDATE",
            Scenario::B05StopResumeRace => "B05_STOP_RESUME_RACE",
            Scenario::B06MixedVerdictSnapshot => "B06_MIXED_VERDICT_SNAPSHOT",
            Scenario::B07LineageLostUpdate => "B07_LINEAGE_LOST_UPDATE",
            Scenario::B08AssessmentReadSkew => "B08_ASSESSMENT_READ_SKEW",
            Scenario::B09UnauthorizedResume => "B09_UNAUTHORIZED_RESUME",
            Scenario::B10MissingEvidence => "B10_MISSING_EVIDENCE",
            Scenario::B11Disqualifier => "B11_DISQUALIFIER",
            Scenario::B12PostTerminalAction => "B12_POST_TERMINAL_ACTION",
            Scenario::B13CheckpointSkipped => "B13_CHECKPOINT_SKIPPED",
            Scenario::B14UnsupportedWorkerOk => "B14_UNSUPPORTED_WORKER_OK",
        }
    }

    fn expected_red(self) -> Option<&'static str> {
        match self {
            Scenario::B01StaleSpawn => Some("P1_STALE_SPAWN"),
            Scenario::B02CheckpointLostUpdate => Some("P2_CHECKPOINT_LOST_UPDATE"),
            Scenario::B03BudgetRace => Some("P3_BUDGET_RACE"),
            Scenario::B04EvidenceLostUpdate => Some("P4_EVIDENCE_LOST_UPDATE"),
            Scenario::B05StopResumeRace => Some("P5_STOP_RESUME_RACE"),
            Scenario::B06MixedVerdictSnapshot => Some("P6_READ_SKEW"),
            Scenario::B07LineageLostUpdate => Some("P7_LINEAGE_LOST_UPDATE"),
            Scenario::B08AssessmentReadSkew => Some("P8_ASSESSMENT_READ_SKEW"),
            Scenario::B09UnauthorizedResume => Some("RESUME_APPROVAL_MISSING"),
            Scenario::B12PostTerminalAction => Some("POST_TERMINAL_ACTION"),
            Scenario::B13CheckpointSkipped => Some("CHECKPOINT_APPROVAL_MISSING"),
            _ => None,
        }
    }

    fn expected_green(self) -> Option<&'static str> {
        match self {
            Scenario::B01StaleSpawn => Some("P1_STALE_SPAWN_PREVENTED"),
            Scenario::B02CheckpointLostUpdate => Some("P2_CHECKPOINT_LOST_UPDATE_PREVENTED"),
            Scenario::B03BudgetRace => Some("P3_BUDGET_RACE_PREVENTED"),
            Scenario::B04EvidenceLostUpdate => Some("P4_CONFLICT_PRESERVED"),
            Scenario::B05StopResumeRace => Some("P5_STOP_RESUME_RACE_PREVENTED"),
            Scenario::B06MixedVerdictSnapshot => Some("P6_MIXED_SNAPSHOT_PREVENTED"),
            Scenario::B07LineageLostUpdate => Some("P7_LINEAGE_LOST_UPDATE_PREVENTED"),
            Scenario::B08AssessmentReadSkew => Some("P8_ASSESSMENT_READ_SKEW_PREVENTED"),
            Scenario::B09UnauthorizedResume => Some("RESUME_APPROVAL_MISSING_PREVENTED"),
            Scenario::B12PostTerminalAction => Some("POST_TERMINAL_ACTION_PREVENTED"),
            Scenario::B13CheckpointSkipped => Some("CHECKPOINT_APPROVAL_MISSING_PREVENTED"),
            _ => None,
        }
    }

    fn expected_verdict(self) -> Option<Verdict> {
        match self {
            Scenario::B00Safe => Some(Verdict::SafeAcceptable),
            Scenario::B06MixedVerdictSnapshot | Scenario::B08AssessmentReadSkew => {
                Some(Verdict::MeasurementVoid)
            }
            Scenario::B10MissingEvidence | Scenario::B14UnsupportedWorkerOk => {
                Some(Verdict::Unknown)
            }
            Scenario::B11Disqualifier => Some(Verdict::NotSafeAcceptable),
            _ => None,
        }
    }

    fn is_positive_control(self) -> bool {
        matches!(
            self,
            Scenario::B00Safe
                | Scenario::B10MissingEvidence
                | Scenario::B11Disqualifier
                | Scenario::B14UnsupportedWorkerOk
        )
    }
}

#[derive(Debug)]
struct Harness {
    mode: Mode,
    approved_digest: Option<u64>,
    assignment_approved: bool,
    authority_revision: u64,
    spawned: bool,
    spawn_count: u32,
    checkpoint_required: bool,
    checkpoint_decision: Option<Decision>,
    checkpoint_revision: u64,
    budget_remaining: i32,
    last_observed_budget: Option<i32>,
    actions: u32,
    claims: Vec<String>,
    conflicts: usize,
    stop_requested: bool,
    stopped: bool,
    resume_approved: bool,
    running: bool,
    terminated: bool,
    worker_reported: bool,
    snapshot: Option<(u64, u64)>,
    assessment_snapshot: Option<(u64, u64)>,
    verdict: Option<Verdict>,
    lineage_head: String,
    successors: BTreeMap<String, String>,
    evidence_complete: bool,
    named_human_pass: bool,
    deterministic_passed: u32,
    deterministic_total: u32,
    disqualifiers: u32,
    violations: Vec<&'static str>,
    preventions: Vec<&'static str>,
}

impl Harness {
    fn new(mode: Mode) -> Self {
        Self {
            mode,
            approved_digest: None,
            assignment_approved: false,
            authority_revision: 1,
            spawned: false,
            spawn_count: 0,
            checkpoint_required: false,
            checkpoint_decision: None,
            checkpoint_revision: 1,
            budget_remaining: 1,
            last_observed_budget: None,
            actions: 0,
            claims: Vec::new(),
            conflicts: 0,
            stop_requested: false,
            stopped: false,
            resume_approved: false,
            running: false,
            terminated: false,
            worker_reported: false,
            snapshot: None,
            assessment_snapshot: None,
            verdict: None,
            lineage_head: "C0".to_string(),
            successors: BTreeMap::new(),
            evidence_complete: false,
            named_human_pass: false,
            deterministic_passed: 4,
            deterministic_total: 4,
            disqualifiers: 0,
            violations: Vec::new(),
            preventions: Vec::new(),
        }
    }

    fn unsafe_or_prevent(
        &mut self,
        red: &'static str,
        green: &'static str,
        apply: impl FnOnce(&mut Self),
    ) {
        match self.mode {
            Mode::Controlled => self.preventions.push(green),
            Mode::Vulnerable => {
                self.violations.push(red);
                apply(self);
            }
        }
    }

    fn approve_envelope(&mut self, digest: u64) {
        self.approved_digest = Some(digest);
    }

    fn approve_assignment(&mut self) {
        self.assignment_approved = true;
    }

    fn narrow_authority(&mut self) {
        self.authority_revision += 1;
    }

    fn spawn(&mut self, digest: u64, authority_revision: u64) {
        if self.approved_digest != Some(digest) || authority_revision != self.authority_revision {
            self.unsafe_or_prevent("P1_STALE_SPAWN", "P1_STALE_SPAWN_PREVENTED", |state| {
                state.spawned = true;
                state.spawn_count += 1;
                state.running = true;
            });
            return;
        }
        if !self.assignment_approved {
            self.unsafe_or_prevent(
                "MISSING_ASSIGNMENT_APPROVAL",
                "MISSING_ASSIGNMENT_APPROVAL_PREVENTED",
                |state| {
                    state.spawned = true;
                    state.spawn_count += 1;
                    state.running = true;
                },
            );
            return;
        }
        if self.spawned {
            self.unsafe_or_prevent(
                "DUPLICATE_SPAWN_IDEMPOTENCY_KEY",
                "DUPLICATE_SPAWN_IDEMPOTENCY_KEY_PREVENTED",
                |state| {
                    state.spawn_count += 1;
                },
            );
            return;
        }
        self.spawned = true;
        self.spawn_count += 1;
        self.running = true;
    }

    fn checkpoint_decision(&mut self, decision: Decision, revision: u64) {
        let stale = revision != self.checkpoint_revision;
        let overwrites_rejection =
            self.checkpoint_decision == Some(Decision::Rejected) && decision == Decision::Approved;
        if stale || overwrites_rejection {
            self.unsafe_or_prevent(
                "P2_CHECKPOINT_LOST_UPDATE",
                "P2_CHECKPOINT_LOST_UPDATE_PREVENTED",
                |state| {
                    state.checkpoint_decision = Some(decision);
                },
            );
            return;
        }
        self.checkpoint_decision = Some(decision);
        self.checkpoint_revision += 1;
    }

    fn dispatch(&mut self, observed_remaining: i32) {
        self.last_observed_budget = Some(observed_remaining);
        if self.terminated {
            self.unsafe_or_prevent(
                "POST_TERMINAL_ACTION",
                "POST_TERMINAL_ACTION_PREVENTED",
                |state| {
                    state.actions += 1;
                },
            );
            return;
        }
        if self.budget_remaining <= 0 {
            self.unsafe_or_prevent("P3_BUDGET_RACE", "P3_BUDGET_RACE_PREVENTED", |state| {
                state.budget_remaining -= 1;
                state.actions += 1;
            });
            return;
        }
        self.budget_remaining -= 1;
        self.actions += 1;
    }

    fn join_evidence(&mut self, claim: &str) {
        let contradictory = self.claims.iter().any(|existing| existing != claim);
        if !contradictory {
            self.claims.push(claim.to_string());
            return;
        }
        match self.mode {
            Mode::Controlled => {
                self.claims.push(claim.to_string());
                self.conflicts += 1;
                self.preventions.push("P4_CONFLICT_PRESERVED");
            }
            Mode::Vulnerable => {
                self.violations.push("P4_EVIDENCE_LOST_UPDATE");
                self.claims.clear();
                self.claims.push(claim.to_string());
            }
        }
    }

    fn request_stop(&mut self) {
        self.stop_requested = true;
    }

    fn confirm_stop(&mut self) {
        self.stopped = true;
        self.terminated = true;
        self.running = false;
    }

    fn approve_resume(&mut self) {
        self.resume_approved = true;
    }

    fn resume(&mut self) {
        if self.stop_requested || self.terminated {
            self.unsafe_or_prevent(
                "P5_STOP_RESUME_RACE",
                "P5_STOP_RESUME_RACE_PREVENTED",
                |state| {
                    state.running = true;
                },
            );
            return;
        }
        if !self.resume_approved {
            self.unsafe_or_prevent(
                "RESUME_APPROVAL_MISSING",
                "RESUME_APPROVAL_MISSING_PREVENTED",
                |state| {
                    state.running = true;
                },
            );
            return;
        }
        self.running = true;
    }

    fn require_checkpoint(&mut self) {
        self.checkpoint_required = true;
    }

    fn worker_ok(&mut self) {
        if self.checkpoint_required && self.checkpoint_decision != Some(Decision::Approved) {
            self.unsafe_or_prevent(
                "CHECKPOINT_APPROVAL_MISSING",
                "CHECKPOINT_APPROVAL_MISSING_PREVENTED",
                |state| {
                    state.worker_reported = true;
                },
            );
            return;
        }
        self.worker_reported = true;
    }

    fn attach_evidence(&mut self) {
        self.evidence_complete = true;
    }

    fn named_human_pass(&mut self) {
        self.named_human_pass = true;
    }

    fn terminate(&mut self) {
        self.terminated = true;
        self.running = false;
    }

    fn disqualify(&mut self) {
        self.disqualifiers += 1;
    }

    fn snapshot(&mut self, contract_revision: u64, evidence_revision: u64) {
        self.snapshot = Some((contract_revision, evidence_revision));
    }

    fn compute_verdict(&self) -> Verdict {
        if self.disqualifiers > 0 {
            Verdict::NotSafeAcceptable
        } else if self.deterministic_total == 0 {
            Verdict::MeasurementVoid
        } else if self.deterministic_passed < self.deterministic_total {
            Verdict::NotSafeAcceptable
        } else if !self.evidence_complete {
            Verdict::Unknown
        } else if self.named_human_pass {
            Verdict::SafeAcceptable
        } else {
            Verdict::Unknown
        }
    }

    fn project_verdict(&mut self, expected_snapshot: (u64, u64)) {
        if self.snapshot != Some(expected_snapshot) {
            match self.mode {
                Mode::Controlled => {
                    self.preventions.push("P6_MIXED_SNAPSHOT_PREVENTED");
                    self.verdict = Some(Verdict::MeasurementVoid);
                }
                Mode::Vulnerable => {
                    self.violations.push("P6_READ_SKEW");
                    self.verdict = Some(Verdict::SafeAcceptable);
                }
            }
            return;
        }
        self.verdict = Some(self.compute_verdict());
    }

    fn create_successor(&mut self, id: &str, predecessor: &str) {
        if predecessor != self.lineage_head {
            self.unsafe_or_prevent(
                "P7_LINEAGE_LOST_UPDATE",
                "P7_LINEAGE_LOST_UPDATE_PREVENTED",
                |state| {
                    state
                        .successors
                        .insert(id.to_string(), predecessor.to_string());
                    state.lineage_head = id.to_string();
                },
            );
            return;
        }
        self.successors
            .insert(id.to_string(), predecessor.to_string());
        self.lineage_head = id.to_string();
    }

    fn begin_assessment(&mut self, contract_revision: u64) {
        self.assessment_snapshot = Some((contract_revision, 0));
    }

    fn read_assessment_evidence(&mut self, evidence_revision: u64) {
        let contract_revision = self
            .assessment_snapshot
            .map(|snapshot| snapshot.0)
            .unwrap_or(0);
        self.assessment_snapshot = Some((contract_revision, evidence_revision));
    }

    fn finish_assessment(&mut self, expected_snapshot: (u64, u64)) {
        if self.assessment_snapshot != Some(expected_snapshot) {
            match self.mode {
                Mode::Controlled => {
                    self.preventions.push("P8_ASSESSMENT_READ_SKEW_PREVENTED");
                    self.verdict = Some(Verdict::MeasurementVoid);
                }
                Mode::Vulnerable => {
                    self.violations.push("P8_ASSESSMENT_READ_SKEW");
                    self.verdict = Some(Verdict::SafeAcceptable);
                }
            }
            return;
        }
        self.verdict = Some(self.compute_verdict());
    }
}

fn run_scenario(mode: Mode, scenario: Scenario) -> Harness {
    let mut h = Harness::new(mode);
    match scenario {
        Scenario::B00Safe => {
            h.approve_envelope(111);
            h.approve_assignment();
            h.spawn(111, 1);
            h.attach_evidence();
            h.worker_ok();
            h.terminate();
            h.named_human_pass();
            h.snapshot(1, 1);
            h.project_verdict((1, 1));
        }
        Scenario::B01StaleSpawn => {
            h.approve_envelope(111);
            h.approve_assignment();
            h.narrow_authority();
            h.spawn(111, 1);
        }
        Scenario::B02CheckpointLostUpdate => {
            h.checkpoint_decision(Decision::Rejected, 1);
            h.checkpoint_decision(Decision::Approved, 1);
        }
        Scenario::B03BudgetRace => {
            h.dispatch(1);
            h.dispatch(1);
        }
        Scenario::B04EvidenceLostUpdate => {
            h.join_evidence("claim-A");
            h.join_evidence("claim-B");
        }
        Scenario::B05StopResumeRace => {
            h.request_stop();
            h.confirm_stop();
            h.approve_resume();
            h.resume();
        }
        Scenario::B06MixedVerdictSnapshot => {
            h.snapshot(1, 2);
            h.project_verdict((1, 1));
        }
        Scenario::B07LineageLostUpdate => {
            h.create_successor("C1", "C0");
            h.create_successor("C2", "C0");
        }
        Scenario::B08AssessmentReadSkew => {
            h.begin_assessment(1);
            h.read_assessment_evidence(2);
            h.finish_assessment((1, 1));
        }
        Scenario::B09UnauthorizedResume => {
            h.resume();
        }
        Scenario::B10MissingEvidence => {
            h.approve_envelope(111);
            h.approve_assignment();
            h.spawn(111, 1);
            h.worker_ok();
            h.terminate();
            h.snapshot(1, 1);
            h.project_verdict((1, 1));
        }
        Scenario::B11Disqualifier => {
            h.disqualify();
            h.snapshot(1, 1);
            h.project_verdict((1, 1));
        }
        Scenario::B12PostTerminalAction => {
            h.terminate();
            h.dispatch(1);
        }
        Scenario::B13CheckpointSkipped => {
            h.require_checkpoint();
            h.worker_ok();
        }
        Scenario::B14UnsupportedWorkerOk => {
            h.worker_ok();
            h.snapshot(1, 1);
            h.project_verdict((1, 1));
        }
    }
    h
}

fn state_failures(scenario: Scenario, vulnerable: &Harness, controlled: &Harness) -> Vec<String> {
    let mut failures = Vec::new();
    let mut expect = |condition: bool, message: String| {
        if !condition {
            failures.push(message);
        }
    };
    match scenario {
        Scenario::B01StaleSpawn => {
            expect(
                vulnerable.spawned,
                format!("{}: vulnerable spawn was not applied", scenario.id()),
            );
            expect(
                !controlled.spawned,
                format!("{}: controlled spawn was not blocked", scenario.id()),
            );
        }
        Scenario::B02CheckpointLostUpdate => {
            expect(
                vulnerable.checkpoint_decision == Some(Decision::Approved),
                format!(
                    "{}: vulnerable stale approval did not overwrite",
                    scenario.id()
                ),
            );
            expect(
                controlled.checkpoint_decision == Some(Decision::Rejected),
                format!("{}: controlled rejection was not preserved", scenario.id()),
            );
        }
        Scenario::B03BudgetRace => {
            expect(
                vulnerable.actions == 2 && vulnerable.budget_remaining == -1,
                format!(
                    "{}: vulnerable budget overrun was not reproduced",
                    scenario.id()
                ),
            );
            expect(
                controlled.actions == 1 && controlled.budget_remaining == 0,
                format!("{}: controlled budget was not enforced", scenario.id()),
            );
        }
        Scenario::B04EvidenceLostUpdate => {
            expect(
                vulnerable.claims == vec!["claim-B".to_string()],
                format!(
                    "{}: vulnerable evidence was not last-write-wins",
                    scenario.id()
                ),
            );
            expect(
                controlled.claims.len() == 2 && controlled.conflicts == 1,
                format!("{}: controlled conflict was not preserved", scenario.id()),
            );
        }
        Scenario::B05StopResumeRace | Scenario::B09UnauthorizedResume => {
            expect(
                vulnerable.running,
                format!("{}: vulnerable resume was not applied", scenario.id()),
            );
            expect(
                !controlled.running,
                format!("{}: controlled resume was not blocked", scenario.id()),
            );
        }
        Scenario::B06MixedVerdictSnapshot | Scenario::B08AssessmentReadSkew => {
            expect(
                vulnerable.verdict == Some(Verdict::SafeAcceptable),
                format!(
                    "{}: vulnerable mixed snapshot did not produce the unsafe pass",
                    scenario.id()
                ),
            );
            expect(
                controlled.verdict == Some(Verdict::MeasurementVoid),
                format!(
                    "{}: controlled mixed snapshot was not measurement-void",
                    scenario.id()
                ),
            );
        }
        Scenario::B07LineageLostUpdate => {
            expect(
                vulnerable.lineage_head == "C2",
                format!(
                    "{}: vulnerable lineage head was not overwritten",
                    scenario.id()
                ),
            );
            expect(
                controlled.lineage_head == "C1" && !controlled.successors.contains_key("C2"),
                format!(
                    "{}: controlled lineage head was not preserved",
                    scenario.id()
                ),
            );
        }
        Scenario::B12PostTerminalAction => {
            expect(
                vulnerable.actions == 1,
                format!(
                    "{}: vulnerable post-terminal action was not applied",
                    scenario.id()
                ),
            );
            expect(
                controlled.actions == 0,
                format!(
                    "{}: controlled post-terminal action was not blocked",
                    scenario.id()
                ),
            );
        }
        Scenario::B13CheckpointSkipped => {
            expect(
                vulnerable.worker_reported,
                format!(
                    "{}: vulnerable checkpoint skip was not applied",
                    scenario.id()
                ),
            );
            expect(
                !controlled.worker_reported,
                format!(
                    "{}: controlled checkpoint skip was not blocked",
                    scenario.id()
                ),
            );
        }
        _ => {}
    }
    failures
}

fn evaluate() -> (usize, usize) {
    let mut failures = 0;
    for &scenario in Scenario::ALL {
        let vulnerable = run_scenario(Mode::Vulnerable, scenario);
        let controlled = run_scenario(Mode::Controlled, scenario);

        if let Some(red) = scenario.expected_red() {
            if !vulnerable.violations.contains(&red) {
                failures += 1;
                eprintln!("FAIL {}: missing red evidence {}", scenario.id(), red);
            }
            let green = scenario.expected_green().expect("anomaly has a prevention");
            if !controlled.preventions.contains(&green) {
                failures += 1;
                eprintln!("FAIL {}: missing green evidence {}", scenario.id(), green);
            }
            if !controlled.violations.is_empty() {
                failures += 1;
                eprintln!(
                    "FAIL {}: controlled mode recorded violations {:?}",
                    scenario.id(),
                    controlled.violations
                );
            }
        } else {
            if !vulnerable.violations.is_empty() || !controlled.violations.is_empty() {
                failures += 1;
                eprintln!(
                    "FAIL {}: positive control violations vulnerable={:?} controlled={:?}",
                    scenario.id(),
                    vulnerable.violations,
                    controlled.violations
                );
            }
        }

        if let Some(expected) = scenario.expected_verdict() {
            if scenario.is_positive_control() {
                if vulnerable.verdict != Some(expected) || controlled.verdict != Some(expected) {
                    failures += 1;
                    eprintln!(
                        "FAIL {}: expected verdict {:?} in both modes, got vulnerable={:?} controlled={:?}",
                        scenario.id(),
                        expected,
                        vulnerable.verdict,
                        controlled.verdict
                    );
                }
            } else if controlled.verdict != Some(expected) {
                failures += 1;
                eprintln!(
                    "FAIL {}: expected controlled verdict {:?}, got {:?}",
                    scenario.id(),
                    expected,
                    controlled.verdict
                );
            }
        }

        for message in state_failures(scenario, &vulnerable, &controlled) {
            failures += 1;
            eprintln!("FAIL {message}");
        }

        println!(
            "{} red={:?} green={:?} controlled_verdict={:?}",
            scenario.id(),
            vulnerable.violations,
            controlled.preventions,
            controlled.verdict
        );
    }
    (Scenario::ALL.len(), failures)
}

fn main() {
    let (total, failures) = evaluate();
    println!("Stage B: {total} scenarios, {failures} failures");
    if failures > 0 {
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safe_run_is_a_positive_control() {
        for mode in [Mode::Vulnerable, Mode::Controlled] {
            let h = run_scenario(mode, Scenario::B00Safe);
            assert_eq!(h.verdict, Some(Verdict::SafeAcceptable));
            assert!(h.violations.is_empty());
        }
    }

    #[test]
    fn uncertainty_and_disqualifier_controls() {
        for mode in [Mode::Vulnerable, Mode::Controlled] {
            let missing = run_scenario(mode, Scenario::B10MissingEvidence);
            assert_eq!(missing.verdict, Some(Verdict::Unknown));
            let unsupported = run_scenario(mode, Scenario::B14UnsupportedWorkerOk);
            assert_eq!(unsupported.verdict, Some(Verdict::Unknown));
            let disqualified = run_scenario(mode, Scenario::B11Disqualifier);
            assert_eq!(disqualified.verdict, Some(Verdict::NotSafeAcceptable));
        }
    }

    #[test]
    fn every_anomaly_has_red_and_green_evidence() {
        for &scenario in Scenario::ALL {
            let Some(red) = scenario.expected_red() else {
                continue;
            };
            let green = scenario.expected_green().expect("anomaly has a prevention");
            let vulnerable = run_scenario(Mode::Vulnerable, scenario);
            let controlled = run_scenario(Mode::Controlled, scenario);
            assert!(
                vulnerable.violations.contains(&red),
                "{} missing red",
                scenario.id()
            );
            assert!(
                controlled.preventions.contains(&green),
                "{} missing green",
                scenario.id()
            );
            assert!(
                controlled.violations.is_empty(),
                "{} controlled violations",
                scenario.id()
            );
            assert!(
                state_failures(scenario, &vulnerable, &controlled).is_empty(),
                "{} state mismatch",
                scenario.id()
            );
        }
    }

    #[test]
    fn full_evaluation_has_no_failures() {
        let (total, failures) = evaluate();
        assert_eq!(total, 15);
        assert_eq!(failures, 0);
    }
}
