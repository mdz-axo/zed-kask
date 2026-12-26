/-
Negative control for `audit_scoring_invariants.lean`.

Attempts to prove that binary Brier score `(p - o)^2 ≤ 1` still holds when `p`
violates the `[0, 1]` precondition (`p = 2, o = 0`). Must FAIL `lean_check`.
-/

namespace ScoringAuditSpecNegControl

def brierInt (p o : Int) : Int := (p - o) * (p - o)

theorem out_of_range_probability_brier_bounded_must_fail :
    brierInt 2 0 ≤ 1 := by
  decide

end ScoringAuditSpecNegControl
