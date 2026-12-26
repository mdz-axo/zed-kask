/-
Negative control for `td_governance_invariants.lean` (TD-GOV-01).

Models a buggy triage classifier (`classifyTierBuggy`) that ignores
`InterestProb.low` and promotes a `guideline` item to `p1Hotspot`. Attempting
to prove that `low` non-prohibition items cannot reach `p1Hotspot` must FAIL
`lean_check` with a counterexample goal.
-/

namespace TdGovernanceNegControl

inductive ConstraintForce where
  | prohibition
  | guardrail
  | guideline
deriving DecidableEq

inductive InterestProb where
  | high
  | low
deriving DecidableEq

inductive PriorityTier where
  | p0Immediate
  | p1Hotspot
  | p3MonitorOrAccept
deriving DecidableEq

def classifyTierBuggy (force : ConstraintForce) (_interest : InterestProb) : PriorityTier :=
  match force with
  | .prohibition => .p0Immediate
  | .guardrail | .guideline => .p1Hotspot

theorem buggy_low_interest_capped_must_fail :
    classifyTierBuggy .guideline .low ≠ .p1Hotspot := by
  decide

end TdGovernanceNegControl
