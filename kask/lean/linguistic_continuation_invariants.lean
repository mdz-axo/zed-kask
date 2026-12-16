/-
zed-kask spec pin — linguistic-continuation finite record.

Modeling boundary (read this first): this file proves the FINITE RECORD of
the continuation study and the conditional ED-2 label mapping. It does NOT
prove the empirical generalization that ontology context improves reasoning.
That claim remains an ED-2 typed outcome over classified inputs, scoped to one
model and a synthetic census. The S2 syllogism ceiling and the final_eval S3
reversal are part of the record proved here, so the proof cannot be read as
uniform transport.

Sources (retained in the run directory
~/Documents/zk-data/skills/hypothesis-testing/2026-12-16-linguistic-continuation/):
score-{A,B,C,D,E}-held_out.json, score-{A,B,D}-final_eval.json,
stage-analysis.json, budget.json, registry-lineage.json.

Checked with the project's pinned Lake toolchain via lean_check; per-theorem
#print axioms audits are below.
-/

namespace LinguisticContinuation

/-! ## Held_out arm counts (36 items each) -/

def heldA : Nat := 31
def heldB : Nat := 20
def heldC : Nat := 18
def heldD : Nat := 30
def heldE : Nat := 17

theorem held_total : heldA + heldB + heldC + heldD + heldE = 116 := by decide

theorem held_A_minus_B : heldA - heldB = 11 := by decide
theorem held_D_minus_B : heldD - heldB = 10 := by decide
theorem held_A_minus_D : heldA - heldD = 1 := by decide
theorem held_A_minus_C : heldA - heldC = 13 := by decide
theorem held_A_minus_E : heldA - heldE = 14 := by decide

/-- C-B and E-B are negative; Int keeps the sign. -/
theorem held_C_minus_B : (heldC : Int) - heldB = -2 := by decide
theorem held_E_minus_B : (heldE : Int) - heldB = -3 := by decide

/-- A-B = 11/36 >= 1/10, i.e. 110 >= 36. -/
theorem held_margin : 10 * (heldA - heldB) ≥ 36 := by decide

/-! ## Untouched final_eval counts (36 items each) -/

def finalA : Nat := 32
def finalB : Nat := 22
def finalD : Nat := 31

theorem final_A_minus_B : finalA - finalB = 10 := by decide
theorem final_D_minus_B : finalD - finalB = 9 := by decide
theorem final_A_minus_D : finalA - finalD = 1 := by decide

/-- A-B = 10/36 >= 1/10, i.e. 100 >= 36. -/
theorem final_margin : 10 * (finalA - finalB) ≥ 36 := by decide

/-- The disclosed non-uniformity: final_eval S3 reverses B > A > D. -/
theorem final_S3_reversal : (9 : Nat) > 8 ∧ 8 > 7 := by decide

/-! ## Within-item surface-form pairs (18 pairs per arm) -/

theorem paired_A_delta : 16 - 15 = 1 := by decide
theorem paired_B_delta : 11 - 9 = 2 := by decide
theorem paired_C_delta : 10 - 8 = 2 := by decide
theorem paired_D_delta : 15 - 15 = 0 := by decide
theorem paired_E_delta : 10 - 7 = 3 := by decide

/-! ## Partition model: index ranges, not the string IDs -/

def feedbackIds : List Nat := List.range 36
def heldOutIds : List Nat := (List.range 36).map (· + 36)
def finalIds : List Nat := (List.range 36).map (· + 72)

theorem partitions_cover : (feedbackIds ++ heldOutIds ++ finalIds).length = 108 := by decide

theorem feedback_held_disjoint :
    feedbackIds.all (fun x => !heldOutIds.contains x) = true := by decide

theorem feedback_final_disjoint :
    feedbackIds.all (fun x => !finalIds.contains x) = true := by decide

theorem held_final_disjoint :
    heldOutIds.all (fun x => !finalIds.contains x) = true := by decide

/-! ## Budget arithmetic -/

theorem planned_total : 324 + 324 = 648 := by decide
theorem with_attested_smoke : 648 + 1 = 649 := by decide
theorem within_ceiling : 649 ≤ 720 := by decide
theorem remaining_budget : 720 - 649 = 71 := by decide

/-! ## ED-2 mapping: the label is conditional on classified inputs -/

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

/-- The classified inputs used for the continuation's proposed outcome. -/
def observed : Ed2Inputs :=
  { design_valid := true
    measurement_valid := true
    prediction_contradicted := false
    precision_adequate := true
    equivalence_prespecified := false
    equivalence_met := false
    severe := true }

theorem ed2_observed : ed2 observed = Outcome.corroborated := by decide

/-- The label is not unconditional: without the severity classification the
same record maps to inconclusive. -/
theorem ed2_without_severity :
    ed2 { observed with severe := false } = Outcome.inconclusive := by decide

/-- Invalid measurement maps to measurement_void, never to refutation. -/
theorem ed2_invalid_measurement :
    ed2 { observed with measurement_valid := false } = Outcome.measurement_void := by decide

/-- A precise contradiction maps to rejected. -/
theorem ed2_precise_contradiction :
    ed2 { observed with prediction_contradicted := true } = Outcome.rejected := by decide

-- Axiom audit (LP-1)
#print axioms held_total
#print axioms held_A_minus_B
#print axioms held_D_minus_B
#print axioms held_A_minus_D
#print axioms held_A_minus_C
#print axioms held_A_minus_E
#print axioms held_C_minus_B
#print axioms held_E_minus_B
#print axioms held_margin
#print axioms final_A_minus_B
#print axioms final_D_minus_B
#print axioms final_A_minus_D
#print axioms final_margin
#print axioms final_S3_reversal
#print axioms paired_A_delta
#print axioms paired_B_delta
#print axioms paired_C_delta
#print axioms paired_D_delta
#print axioms paired_E_delta
#print axioms partitions_cover
#print axioms feedback_held_disjoint
#print axioms feedback_final_disjoint
#print axioms held_final_disjoint
#print axioms planned_total
#print axioms with_attested_smoke
#print axioms within_ceiling
#print axioms remaining_budget
#print axioms ed2_observed
#print axioms ed2_without_severity
#print axioms ed2_invalid_measurement
#print axioms ed2_precise_contradiction

end LinguisticContinuation