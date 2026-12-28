//! Fail-first mutation checks and 5-state proof-strength taxonomy.
//!
//! Grounded in Jia & Harman (2011) (`mutation_testing`) and Blood's `pkg/verify/break_gate.blood`:
//! *"a check you have never seen fail proves nothing."*
//!
//! Every verification harness should be run against at least one deliberately broken mutant:
//! a mutant that leaves the harness `Proved`, `Bounded`, `Sampled`, or `Unknown` has `Survived`,
//! exposing a vacuous or incomplete oracle. Optional `(op, kind)` pinning prevents a mutant
//! from passing by accidentally tripping an unrelated failure (`WrongFailure`).

use std::fmt;

/// Closed 5-state verification strength taxonomy.
///
/// `Bounded` and `Sampled` are explicitly distinct from `Proved`: a bounded model check or
/// randomized sample is evidence within its bound/sample, never an unbounded proof.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ProofStrength {
    /// Exhaustive proof (e.g., Lean 4 theorem or exhaustive finite-state exploration).
    Proved,
    /// Exhaustive up to an explicit bound (e.g., Kani unwind bound or max states/depth).
    Bounded,
    /// Randomized/property-tested sample (e.g., `proptest` trials).
    Sampled,
    /// Concrete counterexample or invariant violation observed.
    Violated,
    /// Inconclusive (no trials, all rejected, budget exceeded, drifted replay, etc.).
    Unknown,
}

impl ProofStrength {
    /// Ordinal rank for monotonicity checks (`verification-compression`):
    /// `Proved (3) > Bounded (2) > Sampled (1) > Unknown (0)`.
    /// `Violated` returns `None` because a counterexample is not a passing proof tier.
    #[must_use]
    pub const fn passing_rank(self) -> Option<u8> {
        match self {
            Self::Proved => Some(3),
            Self::Bounded => Some(2),
            Self::Sampled => Some(1),
            Self::Unknown => Some(0),
            Self::Violated => None,
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Proved => "proved",
            Self::Bounded => "bounded",
            Self::Sampled => "sampled",
            Self::Violated => "violated",
            Self::Unknown => "unknown",
        }
    }
}

impl fmt::Display for ProofStrength {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Stable failure identity kept separate from payload formatting so shrinking does not shift it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FailureId {
    pub suite: String,
    pub op: String,
    pub kind: String,
}

impl FailureId {
    #[must_use]
    pub fn new(suite: impl Into<String>, op: impl Into<String>, kind: impl Into<String>) -> Self {
        Self {
            suite: suite.into(),
            op: op.into(),
            kind: kind.into(),
        }
    }
}

impl fmt::Display for FailureId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}:{}", self.suite, self.op, self.kind)
    }
}

/// Typed outcome of a verification run across all five proof-strength states.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProofOutcome {
    Proved {
        states: u64,
        edges: u64,
    },
    Bounded {
        states: u64,
        edges: u64,
        reason: String,
    },
    Sampled {
        accepted: u64,
        rejected: u64,
    },
    Violated {
        id: FailureId,
        detail: String,
        replay_token: Option<String>,
    },
    Unknown {
        reason: String,
        detail: String,
    },
}

impl ProofOutcome {
    #[must_use]
    pub const fn strength(&self) -> ProofStrength {
        match self {
            Self::Proved { .. } => ProofStrength::Proved,
            Self::Bounded { .. } => ProofStrength::Bounded,
            Self::Sampled { .. } => ProofStrength::Sampled,
            Self::Violated { .. } => ProofStrength::Violated,
            Self::Unknown { .. } => ProofStrength::Unknown,
        }
    }
}

/// Which non-violated verdict a surviving mutant escaped with.
/// `Violated` is unrepresentable here by construction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SurvivedKind {
    Proved,
    Bounded,
    Sampled,
    Unknown,
}

impl fmt::Display for SurvivedKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s = match self {
            Self::Proved => "proved",
            Self::Bounded => "bounded",
            Self::Sampled => "sampled",
            Self::Unknown => "unknown",
        };
        f.write_str(s)
    }
}

/// Optional filters pinning which `FailureId.op` and/or `FailureId.kind` a mutant must trip.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BreakOptions {
    pub op: Option<String>,
    pub kind: Option<String>,
}

impl BreakOptions {
    #[must_use]
    pub fn any() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn with_op(mut self, op: impl Into<String>) -> Self {
        self.op = Some(op.into());
        self
    }

    #[must_use]
    pub fn with_kind(mut self, kind: impl Into<String>) -> Self {
        self.kind = Some(kind.into());
        self
    }
}

/// Verdict of one fail-first mutation check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BreakVerdict {
    Caught {
        mutant: String,
        id: FailureId,
        replay_token: Option<String>,
        detail: String,
    },
    WrongFailure {
        mutant: String,
        id: FailureId,
        replay_token: Option<String>,
        why: String,
    },
    Survived {
        mutant: String,
        kind: SurvivedKind,
        why: String,
    },
}

impl BreakVerdict {
    #[must_use]
    pub fn render(&self) -> String {
        match self {
            Self::Caught {
                mutant,
                id,
                replay_token,
                detail,
            } => match replay_token {
                Some(tok) if !tok.is_empty() => {
                    format!("CAUGHT {mutant} -> {id}: {detail}\n  replay token: {tok}\n")
                }
                _ => format!("CAUGHT {mutant} -> {id}: {detail}\n"),
            },
            Self::WrongFailure {
                why, replay_token, ..
            } => match replay_token {
                Some(tok) if !tok.is_empty() => {
                    format!("WRONG_FAILURE {why}\n  replay token: {tok}\n")
                }
                _ => format!("WRONG_FAILURE {why}\n"),
            },
            Self::Survived { why, .. } => format!("SURVIVED {why}\n"),
        }
    }
}

/// Check that `mutant` breaks the specification (`ProofOutcome::Violated`), optionally pinning
/// `options.op` and/or `options.kind` so a mutant cannot pass by tripping an unrelated bug.
/// Any non-`Violated` outcome (`Proved`, `Bounded`, `Sampled`, `Unknown`) counts as `Survived`.
#[must_use]
pub fn breaks(mutant: &str, proof: &ProofOutcome, options: &BreakOptions) -> BreakVerdict {
    match proof {
        ProofOutcome::Violated {
            id,
            detail,
            replay_token,
        } => {
            let op_ok = options.op.as_deref().is_none_or(|want| id.op == want);
            let kind_ok = options.kind.as_deref().is_none_or(|want| id.kind == want);
            if op_ok && kind_ok {
                BreakVerdict::Caught {
                    mutant: mutant.to_string(),
                    id: id.clone(),
                    replay_token: replay_token.clone(),
                    detail: detail.clone(),
                }
            } else {
                let want_op = options.op.as_deref().unwrap_or("*");
                let want_kind = options.kind.as_deref().unwrap_or("*");
                BreakVerdict::WrongFailure {
                    mutant: mutant.to_string(),
                    id: id.clone(),
                    replay_token: replay_token.clone(),
                    why: format!(
                        "{mutant} tripped {} {}, expected {want_op} {want_kind}",
                        id.op, id.kind
                    ),
                }
            }
        }
        ProofOutcome::Proved { states, edges } => BreakVerdict::Survived {
            mutant: mutant.to_string(),
            kind: SurvivedKind::Proved,
            why: format!(
                "{mutant} survived (proved {states} states, {edges} edges): a check you have never seen fail proves nothing"
            ),
        },
        ProofOutcome::Bounded { states, reason, .. } => BreakVerdict::Survived {
            mutant: mutant.to_string(),
            kind: SurvivedKind::Bounded,
            why: format!(
                "{mutant} survived (bounded at {states} states: {reason}): a check you have never seen fail proves nothing"
            ),
        },
        ProofOutcome::Sampled { accepted, rejected } => BreakVerdict::Survived {
            mutant: mutant.to_string(),
            kind: SurvivedKind::Sampled,
            why: format!(
                "{mutant} survived ({accepted} accepted, {rejected} rejected): a check you have never seen fail proves nothing"
            ),
        },
        ProofOutcome::Unknown { reason, detail } => BreakVerdict::Survived {
            mutant: mutant.to_string(),
            kind: SurvivedKind::Unknown,
            why: format!(
                "{mutant} undecided ({reason}: {detail}): a check you have never seen fail proves nothing"
            ),
        },
    }
}

/// Failure returned by [`all_break`] when a fail-first mutation batch does not pass.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BreakGateError {
    /// No mutants were supplied to [`all_break`].
    EmptyMutants,
    /// A mutant either survived or failed for the wrong reason.
    MutantNotCaught { why: String },
}

impl std::fmt::Display for BreakGateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::EmptyMutants => {
                f.write_str("no mutants checked: a check you have never seen fail proves nothing")
            }
            Self::MutantNotCaught { why } => f.write_str(why),
        }
    }
}

impl std::error::Error for BreakGateError {}

/// Fold a batch of fail-first checks: `Ok(count)` only when at least one mutant was checked and
/// every single one was `Caught`; `Err(err)` on an empty slice or at the first surviving or
/// wrong-failure mutant.
pub fn all_break(checks: &[BreakVerdict]) -> Result<usize, BreakGateError> {
    if checks.is_empty() {
        return Err(BreakGateError::EmptyMutants);
    }
    for check in checks {
        match check {
            BreakVerdict::Caught { .. } => {}
            BreakVerdict::WrongFailure { why, .. } | BreakVerdict::Survived { why, .. } => {
                return Err(BreakGateError::MutantNotCaught { why: why.clone() });
            }
        }
    }
    Ok(checks.len())
}

/// Asserting shell over [`all_break`] for ordinary test suites.
pub fn assert_all_break(checks: &[BreakVerdict]) {
    if let Err(why) = all_break(checks) {
        panic!("fail-first mutation gate failed: {why}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_mutants_fails_closed() {
        let err = all_break(&[]).expect_err("empty mutant slice must fail closed");
        assert!(err.to_string().contains("no mutants checked"));
    }

    #[test]
    fn violated_matching_pin_is_caught() {
        let outcome = ProofOutcome::Violated {
            id: FailureId::new("wallet", "reserve", "daily_cap_exceeded"),
            detail: "projected 150 > cap 100".into(),
            replay_token: Some("seed:42".into()),
        };
        let v = breaks(
            "omit_cap_guard",
            &outcome,
            &BreakOptions::any()
                .with_op("reserve")
                .with_kind("daily_cap_exceeded"),
        );
        assert!(matches!(v, BreakVerdict::Caught { .. }));
        assert!(v.render().contains("CAUGHT omit_cap_guard"));
        assert!(v.render().contains("replay token: seed:42"));
        assert_eq!(all_break(&[v]).unwrap(), 1);
    }

    #[test]
    fn violated_wrong_kind_is_wrong_failure() {
        let outcome = ProofOutcome::Violated {
            id: FailureId::new("wallet", "reserve", "timeout"),
            detail: "unrelated timeout".into(),
            replay_token: None,
        };
        let v = breaks(
            "omit_cap_guard",
            &outcome,
            &BreakOptions::any().with_kind("daily_cap_exceeded"),
        );
        assert!(matches!(v, BreakVerdict::WrongFailure { .. }));
        assert!(all_break(&[v]).is_err());
    }

    #[test]
    fn every_non_violated_outcome_is_survived() {
        let cases = [
            (
                ProofOutcome::Proved {
                    states: 10,
                    edges: 20,
                },
                SurvivedKind::Proved,
            ),
            (
                ProofOutcome::Bounded {
                    states: 10,
                    edges: 20,
                    reason: "max_depth".into(),
                },
                SurvivedKind::Bounded,
            ),
            (
                ProofOutcome::Sampled {
                    accepted: 64,
                    rejected: 0,
                },
                SurvivedKind::Sampled,
            ),
            (
                ProofOutcome::Unknown {
                    reason: "no_trials".into(),
                    detail: "0 trials".into(),
                },
                SurvivedKind::Unknown,
            ),
        ];
        for (outcome, expected_kind) in cases {
            let v = breaks("weak_oracle", &outcome, &BreakOptions::any());
            assert!(
                matches!(v, BreakVerdict::Survived { kind, .. } if kind == expected_kind),
                "expected Survived({expected_kind:?}), got {v:?}"
            );
            assert!(all_break(&[v]).is_err());
        }
    }

    #[test]
    fn proof_strength_passing_ranks_are_strictly_ordered() {
        assert!(ProofStrength::Proved.passing_rank() > ProofStrength::Bounded.passing_rank());
        assert!(ProofStrength::Bounded.passing_rank() > ProofStrength::Sampled.passing_rank());
        assert!(ProofStrength::Sampled.passing_rank() > ProofStrength::Unknown.passing_rank());
        assert_eq!(ProofStrength::Violated.passing_rank(), None);
    }
}
