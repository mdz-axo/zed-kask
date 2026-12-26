/-
zed-kask spec pin (TD-GOV-01 — Technical debt triage non-compensatory priority
and repeat-run ledger conservation invariants for `tech-debt-audit` `TD-1`/`TD-2`).

This file proves properties of the finite governance policy (not of arbitrary
Rust source code):
1. `prohibition_always_p0`: any cited `prohibition` item receives `p0Immediate`
   regardless of churn or effort (non-compensatory dominance).
2. `low_or_unmeasured_non_prohibition_capped`: a non-`prohibition` item with
   `low` or `unmeasured` interest probability never reaches `p0Immediate` or
   `p1Hotspot`.
3. `valid_step_preserves_open_ids`: any ledger transition accepted by the
   conservation predicate preserves every prior open ID (no silent drops) and
   requires a witness for `resolved` (`verified = true`) and `acceptedFine`
   (`hasRationale = true`).
-/

namespace TdGovernance

inductive ConstraintForce where
  | prohibition
  | guardrail
  | guideline
  | evidence
deriving DecidableEq

inductive InterestProb where
  | high
  | medium
  | low
  | unmeasured
deriving DecidableEq

inductive Effort where
  | small
  | medium
  | large
deriving DecidableEq

inductive PriorityTier where
  | rejectMissingCitation
  | p0Immediate
  | p1Hotspot
  | p2QuickWin
  | p3MonitorOrAccept
deriving DecidableEq

/-- Pure model of `TD-1` triage tiering. -/
def classifyTier (hasCitation : Bool) (force : ConstraintForce)
    (interest : InterestProb) (effort : Effort) : PriorityTier :=
  if !hasCitation then
    .rejectMissingCitation
  else
    match force with
    | .prohibition => .p0Immediate
    | .guardrail =>
        match interest with
        | .high => .p1Hotspot
        | _ => if effort == .small then .p2QuickWin else .p3MonitorOrAccept
    | .guideline =>
        match interest with
        | .high => .p1Hotspot
        | .medium => if effort == .small then .p2QuickWin else .p3MonitorOrAccept
        | .low | .unmeasured => .p3MonitorOrAccept
    | .evidence =>
        match interest with
        | .high | .medium => if effort == .small then .p2QuickWin else .p3MonitorOrAccept
        | .low | .unmeasured => .p3MonitorOrAccept

/-- Theorem 1: Non-compensatory dominance of cited Prohibitions. -/
theorem prohibition_always_p0 (interest : InterestProb) (effort : Effort) :
    classifyTier true .prohibition interest effort = .p0Immediate := by
  rfl

/-- Theorem 2: Non-Prohibition items with low or unmeasured interest probability
never reach `p0Immediate` or `p1Hotspot`. -/
theorem low_or_unmeasured_non_prohibition_capped
    (force : ConstraintForce) (interest : InterestProb) (effort : Effort)
    (h_non_proh : force ≠ .prohibition)
    (h_low : interest = .low ∨ interest = .unmeasured) :
    classifyTier true force interest effort ≠ .p0Immediate ∧
    classifyTier true force interest effort ≠ .p1Hotspot := by
  cases force <;> cases interest <;> cases effort <;> simp [classifyTier] at *

inductive LedgerStatus where
  | newItem
  | openItem
  | resolved
  | acceptedFine
deriving DecidableEq

structure LedgerRow where
  id : Nat
  status : LedgerStatus
  verified : Bool
  hasRationale : Bool
deriving DecidableEq

def rowWellFormed (r : LedgerRow) : Prop :=
  (r.status = .resolved → r.verified = true) ∧
  (r.status = .acceptedFine → r.hasRationale = true)

def idPresent (id : Nat) (rows : List LedgerRow) : Prop :=
  ∃ r ∈ rows, r.id = id

def validLedgerTransition (priorOpenIds : List Nat) (currentRows : List LedgerRow) : Prop :=
  (∀ r ∈ currentRows, rowWellFormed r) ∧
  (∀ id ∈ priorOpenIds, idPresent id currentRows)

/-- Theorem 3: Under any valid `TD-2` transition, every prior open ID survives
in `currentRows` and satisfies its status witness invariant. -/
theorem valid_step_preserves_open_ids
    (priorOpenIds : List Nat) (currentRows : List LedgerRow)
    (h_valid : validLedgerTransition priorOpenIds currentRows)
    (id : Nat) (h_mem : id ∈ priorOpenIds) :
    ∃ r ∈ currentRows, r.id = id ∧ rowWellFormed r := by
  rcases h_valid with ⟨h_wf, h_pres⟩
  rcases h_pres id h_mem with ⟨r, h_in, h_eq⟩
  exact ⟨r, h_in, h_eq, h_wf r h_in⟩

end TdGovernance

#print axioms TdGovernance.prohibition_always_p0
#print axioms TdGovernance.low_or_unmeasured_non_prohibition_capped
#print axioms TdGovernance.valid_step_preserves_open_ids
