/-
Machine-checked spec pin for the 5-state ProofStrength lattice and fail-first
BreakVerdict soundness (Plan 1, `verification-compression` VER-PROOF gate and
`hkask-mcp-test-support::break_gate`).

Proves:
  1. Monotonic compression (`rank after ≥ rank before`) never downgrades a
     `proved` obligation to `bounded`, `sampled`, or `unknown`, and never
     downgrades `bounded` to `sampled` or `unknown`.
  2. Fail-first mutation soundness: `breakVerdict` returns `caught` ONLY when
     the mutant outcome is `violated`; every non-violated tier (`proved`,
     `bounded`, `sampled`, `unknown`) maps to `survived`.

Core Lean 4 only (no Mathlib). Every theorem carries `#print axioms`.
-/

namespace ProofStrengthMonotonic

inductive ProofStrength where
  | unknown
  | sampled
  | bounded
  | proved
  | violated
  deriving DecidableEq, Repr

/-- Passing tier rank (`proved = 3 > bounded = 2 > sampled = 1 > unknown = 0`).
    `violated` is not a passing tier (`none`). -/
def passingRank : ProofStrength → Option Nat
  | .unknown  => some 0
  | .sampled  => some 1
  | .bounded  => some 2
  | .proved   => some 3
  | .violated => none

/-- A compression preserves proof strength iff both before and after are passing
    tiers and `rank after ≥ rank before`. -/
def preservesStrength (before after : ProofStrength) : Prop :=
  match passingRank before, passingRank after with
  | some rb, some ra => rb ≤ ra
  | _, _ => False

theorem proved_cannot_downgrade {after : ProofStrength}
    (h : preservesStrength .proved after) :
    after = .proved := by
  cases after <;> simp [preservesStrength, passingRank] at h ⊢

theorem bounded_cannot_downgrade_to_sampled_or_unknown {after : ProofStrength}
    (h : preservesStrength .bounded after) :
    after = .bounded ∨ after = .proved := by
  cases after <;> simp [preservesStrength, passingRank] at h ⊢

inductive BreakKind where
  | caught
  | wrongFailure
  | survived
  deriving DecidableEq, Repr

/-- Fail-first mutation gate classification. -/
def classifyBreak (outcome : ProofStrength) (pinMatches : Bool) : BreakKind :=
  match outcome with
  | .violated => if pinMatches then .caught else .wrongFailure
  | _         => .survived

theorem only_violated_can_be_caught {outcome : ProofStrength} {pinMatches : Bool}
    (h : classifyBreak outcome pinMatches = .caught) :
    outcome = .violated ∧ pinMatches = true := by
  cases outcome <;> cases pinMatches <;> simp [classifyBreak] at h ⊢

theorem non_violated_always_survives {outcome : ProofStrength} {pinMatches : Bool}
    (h : outcome ≠ .violated) :
    classifyBreak outcome pinMatches = .survived := by
  cases outcome <;> simp [classifyBreak] at h ⊢

#print axioms proved_cannot_downgrade
#print axioms bounded_cannot_downgrade_to_sampled_or_unknown
#print axioms only_violated_can_be_caught
#print axioms non_violated_always_survives

end ProofStrengthMonotonic
