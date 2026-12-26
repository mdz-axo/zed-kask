/-
Negative control for `event_tree_marginalization.lean`.

Attempts to prove that single-parent marginalization `p * c1 + (1 - p) * c0 ≤ 1`
holds when a conditional table entry violates `[0, 1]` (`c1 = 2`). Must FAIL
`lean_check`.
-/

namespace EventTreeSpecNegControl

def marginal1 (p c0 c1 : Int) : Int := p * c1 + (1 - p) * c0

theorem invalid_conditional_marginal_bounded_must_fail :
    marginal1 1 0 2 ≤ 1 := by
  decide

end EventTreeSpecNegControl
