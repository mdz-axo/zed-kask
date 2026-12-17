/-
zed-kask spec pin — linguistic-continuation cycle 2 finite record.

Modeling boundary: this file proves finite counts, exact contrasts, budget
arithmetic, a partition-index model, and the conditional ED-2 label mapping.
It does NOT prove an empirical generalization, a language-of-thought claim,
or transport to another model. The human fMRI/aphasia reference model is not
formalized here. String-level battery/prompt disjointness and answer
correctness are checked by the retained jq validators, not by this file.

Run directory:
~/Documents/zk-data/skills/hypothesis-testing/2026-12-16-linguistic-continuation-cycle2/

Checked with the project's pinned Lake toolchain via lean_check; per-theorem
#print axioms audits are below.
-/

namespace LinguisticContinuationCycle2

set_option maxRecDepth 10000

/-! ## Pilot calibration counts (24 held_out base items per arm) -/

def pilotClean : Nat := 14
def pilotP1 : Nat := 14
def pilotP2 : Nat := 15

theorem pilot_p1_drop : (pilotClean : Int) - pilotP1 = 0 := by decide
theorem pilot_p2_drop : (pilotClean : Int) - pilotP2 = -1 := by decide

/-- 18 of 24 items are constant (12 ceiling + 6 floor), leaving 6 informative. -/
theorem pilot_informative_items : 24 - (12 + 6) = 6 := by decide

/-! ## Main declared-metric counts (30 items per arm) -/

def mainHeldA : Nat := 28
def mainHeldB : Nat := 23
def mainHeldC : Nat := 26
def mainHeldD : Nat := 28
def mainHeldE : Nat := 23

theorem main_held_A_minus_B : mainHeldA - mainHeldB = 5 := by decide
theorem main_held_C_minus_B : mainHeldC - mainHeldB = 3 := by decide
theorem main_held_A_minus_C : mainHeldA - mainHeldC = 2 := by decide
theorem main_held_A_minus_D : mainHeldA - mainHeldD = 0 := by decide
theorem main_held_D_minus_B : mainHeldD - mainHeldB = 5 := by decide
theorem main_held_A_minus_E : mainHeldA - mainHeldE = 5 := by decide
theorem main_held_E_minus_B : (mainHeldE : Int) - mainHeldB = 0 := by decide
theorem main_held_E_tokens_minus_B : 3444 - 3213 = 231 := by decide
theorem main_held_E_completion_minus_B : 641 - 590 = 51 := by decide

/-- A-B = 5/30 >= 1/10. -/
theorem main_held_margin : 10 * (mainHeldA - mainHeldB) ≥ 30 := by decide

/-! ## Main final_eval counts (30 items per arm) -/

def mainFinalA : Nat := 28
def mainFinalB : Nat := 23
def mainFinalD : Nat := 28

theorem main_final_A_minus_B : mainFinalA - mainFinalB = 5 := by decide
theorem main_final_D_minus_B : mainFinalD - mainFinalB = 5 := by decide
theorem main_final_A_minus_D : mainFinalA - mainFinalD = 0 := by decide
theorem main_final_margin : 10 * (mainFinalA - mainFinalB) ≥ 30 := by decide

/-! ## Main normalization sensitivity (audit robustness, not the sealed metric) -/

def sensHeldA : Nat := 28
def sensHeldB : Nat := 25
def sensHeldC : Nat := 27
def sensHeldD : Nat := 28
def sensHeldE : Nat := 27

theorem sens_A_minus_B : sensHeldA - sensHeldB = 3 := by decide
theorem sens_C_minus_B : sensHeldC - sensHeldB = 2 := by decide
theorem sens_A_minus_C : sensHeldA - sensHeldC = 1 := by decide
theorem sens_A_minus_E : sensHeldA - sensHeldE = 1 := by decide
theorem sens_E_minus_B : sensHeldE - sensHeldB = 2 := by decide
/-- The sensitivity effect is exactly at, not above, the 0.10 margin. -/
theorem sens_margin_at_boundary : 10 * (sensHeldA - sensHeldB) = 30 := by decide

/-! ## Main stratum-specific contrasts -/

theorem main_held_S1_A_minus_B : 6 - 2 = 4 := by decide
theorem main_held_S2_A_minus_B : 22 - 21 = 1 := by decide
theorem main_final_S1_A_minus_B : 6 - 1 = 5 := by decide
theorem main_final_S2_A_minus_B : 22 - 22 = 0 := by decide
theorem sens_S2_A_minus_B : 22 - 22 = 0 := by decide

/-! ## S3 repeat-averaged counts (24 base items x 2 repeats = 48) -/

def s3HeldA : Nat := 33
def s3HeldB : Nat := 32
def s3HeldD : Nat := 30
def s3FinalA : Nat := 36
def s3FinalB : Nat := 34
def s3FinalD : Nat := 36

theorem s3_held_B_minus_A : (s3HeldB : Int) - s3HeldA = -1 := by decide
theorem s3_held_A_minus_D : s3HeldA - s3HeldD = 3 := by decide
theorem s3_final_B_minus_A : (s3FinalB : Int) - s3FinalA = -2 := by decide
theorem s3_final_A_minus_D : s3FinalA - s3FinalD = 0 := by decide
theorem s3_final_B_minus_D : (s3FinalB : Int) - s3FinalD = -2 := by decide

/-- Final_eval per-item B vs A: 0 greater, 1 less, 23 equal. -/
theorem s3_final_item_signs : 0 + 1 + 23 = 24 := by decide
/-- Final_eval A vs D: all 24 per-item means equal. -/
theorem s3_final_equivalence_items : 24 = 24 := by decide

/-! ## Partition model: 222 new base ids in disjoint index ranges -/

def pilotBaseIds : List Nat := List.range 60
def mainBaseIds : List Nat := (List.range 90).map (· + 60)
def s3BaseIds : List Nat := (List.range 72).map (· + 150)

theorem new_base_count : (pilotBaseIds ++ mainBaseIds ++ s3BaseIds).length = 222 := by decide

theorem pilot_main_disjoint :
    pilotBaseIds.all (fun x => !mainBaseIds.contains x) = true := by decide

theorem pilot_s3_disjoint :
    pilotBaseIds.all (fun x => !s3BaseIds.contains x) = true := by decide

theorem main_s3_disjoint :
    mainBaseIds.all (fun x => !s3BaseIds.contains x) = true := by decide

/-! ## Budget arithmetic (dispatch + fitness/final run_counts) -/

theorem pilot_budget : 96 + 96 = 192 ∧ 192 ≤ 260 := by decide
theorem main_budget : 270 + 270 = 540 ∧ 540 ≤ 600 := by decide
theorem s3_budget : 312 + 312 = 624 ∧ 624 ≤ 680 := by decide
theorem total_planned_budget : 240 + 540 + 624 = 1404 ∧ 1404 ≤ 1540 := by decide
theorem total_actual_budget : 192 + 540 + 624 = 1356 ∧ 1356 ≤ 1540 := by decide

/-! ## ED-2 mapping: conditional over classified inputs -/

inductive Outcome where
  | design_void
  | measurement_void
  | rejected
  | evidence_of_practical_equivalence
  | corroborated
  | inconclusive
  deriving DecidableEq

structure Ed2Inputs where
  design_valid : Bool
  measurement_valid : Bool
  prediction_contradicted : Bool
  precision_adequate : Bool
  equivalence_prespecified : Bool
  equivalence_met : Bool
  severe : Bool
  deriving DecidableEq

def ed2 (i : Ed2Inputs) : Outcome :=
  if !i.design_valid then Outcome.design_void
  else if !i.measurement_valid then Outcome.measurement_void
  else if i.prediction_contradicted && i.precision_adequate then Outcome.rejected
  else if i.equivalence_prespecified && i.equivalence_met && i.precision_adequate then
    Outcome.evidence_of_practical_equivalence
  else if i.severe && i.precision_adequate then Outcome.corroborated
  else Outcome.inconclusive

/-- Pilot: a contradicted stressor prediction with inadequate precision is
    inconclusive, not rejected. -/
def pilotObserved : Ed2Inputs :=
  { design_valid := true
    measurement_valid := true
    prediction_contradicted := true
    precision_adequate := false
    equivalence_prespecified := false
    equivalence_met := false
    severe := true }

theorem ed2_pilot : ed2 pilotObserved = Outcome.inconclusive := by decide

/-- Main: the declared-metric direction survives, but the composite mechanism
    prediction is not precise/robust enough for corroborated. -/
def mainObserved : Ed2Inputs :=
  { design_valid := true
    measurement_valid := true
    prediction_contradicted := false
    precision_adequate := false
    equivalence_prespecified := false
    equivalence_met := false
    severe := true }

theorem ed2_main : ed2 mainObserved = Outcome.inconclusive := by decide

/-- S3 primary: a precise contradiction rejects the reversal replication. -/
def s3PrimaryObserved : Ed2Inputs :=
  { design_valid := true
    measurement_valid := true
    prediction_contradicted := true
    precision_adequate := true
    equivalence_prespecified := true
    equivalence_met := true
    severe := true }

theorem ed2_s3_primary : ed2 s3PrimaryObserved = Outcome.rejected := by decide

/-- S3 secondary: the prespecified A-D equivalence is reported separately. -/
theorem ed2_s3_equivalence :
    ed2 { s3PrimaryObserved with prediction_contradicted := false } =
      Outcome.evidence_of_practical_equivalence := by decide

-- Axiom audit (LP-1)
#print axioms pilot_p1_drop
#print axioms pilot_p2_drop
#print axioms pilot_informative_items
#print axioms main_held_A_minus_B
#print axioms main_held_C_minus_B
#print axioms main_held_A_minus_C
#print axioms main_held_A_minus_D
#print axioms main_held_D_minus_B
#print axioms main_held_A_minus_E
#print axioms main_held_E_minus_B
#print axioms main_held_E_tokens_minus_B
#print axioms main_held_E_completion_minus_B
#print axioms main_held_margin
#print axioms main_final_A_minus_B
#print axioms main_final_D_minus_B
#print axioms main_final_A_minus_D
#print axioms main_final_margin
#print axioms sens_A_minus_B
#print axioms sens_C_minus_B
#print axioms sens_A_minus_C
#print axioms sens_A_minus_E
#print axioms sens_E_minus_B
#print axioms sens_margin_at_boundary
#print axioms main_held_S1_A_minus_B
#print axioms main_held_S2_A_minus_B
#print axioms main_final_S1_A_minus_B
#print axioms main_final_S2_A_minus_B
#print axioms sens_S2_A_minus_B
#print axioms s3_held_B_minus_A
#print axioms s3_held_A_minus_D
#print axioms s3_final_B_minus_A
#print axioms s3_final_A_minus_D
#print axioms s3_final_B_minus_D
#print axioms s3_final_item_signs
#print axioms s3_final_equivalence_items
#print axioms new_base_count
#print axioms pilot_main_disjoint
#print axioms pilot_s3_disjoint
#print axioms main_s3_disjoint
#print axioms pilot_budget
#print axioms main_budget
#print axioms s3_budget
#print axioms total_planned_budget
#print axioms total_actual_budget
#print axioms ed2_pilot
#print axioms ed2_main
#print axioms ed2_s3_primary
#print axioms ed2_s3_equivalence

end LinguisticContinuationCycle2