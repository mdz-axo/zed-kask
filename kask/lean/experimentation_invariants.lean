/-
zed-kask spec pin (PRF-02 — `hkask-experimentation` preregistration lifecycle,
held-out run disjointness, and checked budget-ceiling preservation).

The Rust side: `kask/crates/hkask-experimentation/src/store.rs`
(`insert_record`, `register_variant`, `seal_experiment`, `reserve_dispatch`,
`record_selection_with_outcomes`). Slice S3 (`EFF-05`) replaced unchecked
`recorded + write.run_count > write.ceiling` with `checked_add`.

This file proves:
1. `resolved_is_absorbing`: once `status = .resolved`, no mutating transition
   succeeds (including `reserveDispatch`).
2. `recordFitness_preserves_invariants`, `recordFinalEval_preserves_invariants`,
   and `reserveDispatch_preserves_invariants`: both held-out run disjointness
   (`∀ r ∈ fitnessRuns, r ∉ finalRuns`) and budget ceiling
   (`recordedRuns ≤ maxRuns`) are preserved across every step.

Check: `lean_check` on this file (pinned Lean 4.34.0); the paired
`experimentation_invariants_negative_control.lean` must FAIL the same check.
-/

namespace ExperimentationInvariants

def U64_MAX : Nat := 2 ^ 64 - 1

inductive ExpStatus where
  | proposed
  | running
  | resolved
deriving DecidableEq

structure ExpState where
  status : ExpStatus
  sealed : Bool
  fitnessRuns : List String
  finalRuns : List String
  recordedRuns : Nat
  maxRuns : Nat

/-- Core state invariant: held-out final evaluation runs are disjoint from
feedback fitness runs, and total recorded runs never exceed `maxRuns`. -/
def ValidState (s : ExpState) : Prop :=
  (∀ r, r ∈ s.fitnessRuns → r ∉ s.finalRuns) ∧ s.recordedRuns ≤ s.maxRuns

def checkedAdd (a b : Nat) : Option Nat :=
  if a + b ≤ U64_MAX then some (a + b) else none

/-- Register a variant (`Proposed -> Running`, or keeps `Running`). -/
def registerVariant (s : ExpState) : Option ExpState :=
  match s.status with
  | .resolved => none
  | .proposed | .running => some { s with status := .running }

/-- Seal an already-running unsealed experiment (`seal_experiment`). -/
def sealExp (s : ExpState) : Option ExpState :=
  match s.status with
  | .running => if s.sealed then none else some { s with sealed := true }
  | .proposed | .resolved => none

/-- Record one fitness run ref (`fitness_record`). -/
def recordFitness (s : ExpState) (runRef : String) (runCount : Nat) : Option ExpState :=
  match s.status with
  | .resolved => none
  | .proposed | .running =>
      if runRef ∈ s.finalRuns then none
      else
        match checkedAdd s.recordedRuns runCount with
        | none => none
        | some total =>
            if total ≤ s.maxRuns then
              some { s with fitnessRuns := runRef :: s.fitnessRuns, recordedRuns := total }
            else none

/-- Record one held-out final evaluation run ref (`final_evaluation_record`). -/
def recordFinalEval (s : ExpState) (runRef : String) (runCount : Nat) : Option ExpState :=
  match s.status with
  | .resolved => none
  | .proposed => none
  | .running =>
      if !s.sealed then none
      else if runRef ∈ s.fitnessRuns ∨ runRef ∈ s.finalRuns then none
      else
        match checkedAdd s.recordedRuns runCount with
        | none => none
        | some total =>
            if total ≤ s.maxRuns then
              some { s with finalRuns := runRef :: s.finalRuns, recordedRuns := total }
            else none

/-- Reserve one inference dispatch step (`reserve_dispatch`).
    Shares the `maxRuns` budget ceiling with fitness/final evaluations and
    requires either an active seal or a baseline-role variant. -/
def reserveDispatch (s : ExpState) (isBaseline : Bool) (runCount : Nat) : Option ExpState :=
  match s.status with
  | .resolved => none
  | .proposed | .running =>
      if !(s.sealed || isBaseline) then none
      else
        match checkedAdd s.recordedRuns runCount with
        | none => none
        | some total =>
            if total ≤ s.maxRuns then
              some { s with recordedRuns := total }
            else none

/-- Resolve an experiment (`selection_record`). -/
def resolve (s : ExpState) : Option ExpState :=
  match s.status with
  | .resolved => none
  | .proposed | .running => some { s with status := .resolved }

theorem resolved_is_absorbing (s : ExpState) (h : s.status = .resolved) (r : String) (isBaseline : Bool) (n : Nat) :
    registerVariant s = none ∧ sealExp s = none ∧ recordFitness s r n = none ∧ recordFinalEval s r n = none ∧ reserveDispatch s isBaseline n = none ∧ resolve s = none := by
  simp [registerVariant, sealExp, recordFitness, recordFinalEval, reserveDispatch, resolve, h]

theorem registerVariant_preserves_invariants
    {s s' : ExpState}
    (hvalid : ValidState s)
    (hstep : registerVariant s = some s') :
    ValidState s' := by
  unfold registerVariant at hstep
  cases hst : s.status <;> simp only [hst, Option.some.injEq] at hstep
  · subst hstep; exact hvalid
  · subst hstep; exact hvalid
  · contradiction

theorem recordFitness_preserves_invariants
    {s s' : ExpState} {r : String} {n : Nat}
    (hvalid : ValidState s)
    (hstep : recordFitness s r n = some s') :
    ValidState s' := by
  rcases hvalid with ⟨hdisj, hbud⟩
  unfold recordFitness checkedAdd at hstep
  cases hst : s.status <;> simp only [hst] at hstep
  case resolved => simp at hstep
  all_goals
    by_cases hmem : r ∈ s.finalRuns
    · simp [hmem] at hstep
    · simp only [hmem, ↓reduceIte] at hstep
      by_cases hov : s.recordedRuns + n ≤ U64_MAX
      · simp only [hov, ↓reduceIte] at hstep
        by_cases hcap : s.recordedRuns + n ≤ s.maxRuns
        · simp only [hcap, ↓reduceIte, Option.some.injEq] at hstep
          subst hstep
          refine ⟨?_, hcap⟩
          intro x hx
          simp only [List.mem_cons] at hx
          rcases hx with rfl | hx'
          · exact hmem
          · exact hdisj x hx'
        · simp [hcap] at hstep
      · simp [hov] at hstep

theorem recordFinalEval_preserves_invariants
    {s s' : ExpState} {r : String} {n : Nat}
    (hvalid : ValidState s)
    (hstep : recordFinalEval s r n = some s') :
    ValidState s' := by
  rcases hvalid with ⟨hdisj, hbud⟩
  unfold recordFinalEval checkedAdd at hstep
  cases hst : s.status <;> simp only [hst] at hstep
  · simp at hstep
  · cases hseal : s.sealed
    · simp [hseal] at hstep
    · simp only [hseal, Bool.not_true, Bool.false_eq_true, ↓reduceIte] at hstep
      by_cases hmem : r ∈ s.fitnessRuns ∨ r ∈ s.finalRuns
      · simp [hmem] at hstep
      · simp only [hmem, ↓reduceIte] at hstep
        by_cases hov : s.recordedRuns + n ≤ U64_MAX
        · simp only [hov, ↓reduceIte] at hstep
          by_cases hcap : s.recordedRuns + n ≤ s.maxRuns
          · simp only [hcap, ↓reduceIte, Option.some.injEq] at hstep
            subst hstep
            refine ⟨?_, hcap⟩
            intro x hx hxfin
            simp only [List.mem_cons] at hxfin
            rcases hxfin with rfl | hxfin'
            · exact hmem (Or.inl hx)
            · exact hdisj x hx hxfin'
          · simp [hcap] at hstep
        · simp [hov] at hstep
  · simp at hstep

theorem reserveDispatch_preserves_invariants
    {s s' : ExpState} {isBaseline : Bool} {n : Nat}
    (hvalid : ValidState s)
    (hstep : reserveDispatch s isBaseline n = some s') :
    ValidState s' := by
  rcases hvalid with ⟨hdisj, hbud⟩
  unfold reserveDispatch checkedAdd at hstep
  cases hst : s.status <;> simp only [hst] at hstep
  case resolved => simp at hstep
  all_goals
    cases hadm : (s.sealed || isBaseline)
    · simp [hadm] at hstep
    · simp only [hadm, Bool.not_true, Bool.false_eq_true, ↓reduceIte] at hstep
      by_cases hov : s.recordedRuns + n ≤ U64_MAX
      · simp only [hov, ↓reduceIte] at hstep
        by_cases hcap : s.recordedRuns + n ≤ s.maxRuns
        · simp only [hcap, ↓reduceIte, Option.some.injEq] at hstep
          subst hstep
          exact ⟨hdisj, hcap⟩
        · simp [hcap] at hstep
      · simp [hov] at hstep

end ExperimentationInvariants

#print axioms ExperimentationInvariants.resolved_is_absorbing
#print axioms ExperimentationInvariants.registerVariant_preserves_invariants
#print axioms ExperimentationInvariants.recordFitness_preserves_invariants
#print axioms ExperimentationInvariants.recordFinalEval_preserves_invariants
#print axioms ExperimentationInvariants.reserveDispatch_preserves_invariants
