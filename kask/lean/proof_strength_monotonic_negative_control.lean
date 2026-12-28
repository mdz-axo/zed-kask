/-
Negative control for `proof_strength_monotonic.lean`.

Relaxes `preservesStrengthBuggy` so a `proved` obligation can downgrade to
`sampled`, and attempts to prove `buggy_proved_cannot_downgrade_must_fail`.
Must FAIL `lean_check` — if this file ever passed, the monotonicity pin would
be vacuous.
-/

namespace ProofStrengthMonotonicNegControl

inductive ProofStrength where
  | unknown
  | sampled
  | bounded
  | proved
  | violated
  deriving DecidableEq, Repr

def passingRank : ProofStrength → Option Nat
  | .unknown  => some 0
  | .sampled  => some 1
  | .bounded  => some 2
  | .proved   => some 3
  | .violated => none

/-- Buggy predicate: allows any passing tier (`ra ≥ 1`), permitting `proved → sampled`. -/
def preservesStrengthBuggy (before after : ProofStrength) : Prop :=
  match passingRank before, passingRank after with
  | some _, some ra => 1 ≤ ra
  | _, _ => False

theorem buggy_proved_cannot_downgrade_must_fail {after : ProofStrength}
    (h : preservesStrengthBuggy .proved after) :
    after = .proved := by
  cases after <;> simp [preservesStrengthBuggy, passingRank] at h ⊢

end ProofStrengthMonotonicNegControl
