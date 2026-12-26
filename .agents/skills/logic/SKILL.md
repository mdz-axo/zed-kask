---
name: logic
description: "Multi-modal formal reasoning: route the problem to deductive, inferential, description-logic or categorical mode; gate outputs with lisp_eval; delegate proofs to lean-prover and falsification to falsifiability. Refuses structural diagnosis; use the `patterns` skill for that."
audience: user
---

# Logic

Multi-modal reasoning about inference itself: how a conclusion follows (or
fails to follow) from what is given. Five modes, one router, four
deterministic gates. This skill owns *framing and checking* of inferences;
it delegates *artifacts* — Lean proofs to `lean-prover`, falsification
experiments to `falsifiability`, study design to `hypothesis-framer`.

## The convergent insight

Logic is not one method; it is a family of stances toward the question
"why should I believe this?" that share one discipline: **make the form of
the inference explicit before judging it**. Every failure mode this skill
exists to catch is a category error across modes — an inductive judgment
wearing deductive certainty, a proof attempt wearing statistical language,
a DL subsumption claim asserted without a decidable fragment. The gates
below exist to make those category errors mechanically visible.

| Mode | Question it answers | Gold standard | Oracle |
|---|---|---|---|
| `deductive` | Does C follow from P? | proof, machine-checked when possible | `lean-prover` (Lean 4), truth tables, LOG-1 discipline |
| `inductive` | What does the evidence support, and how strongly? | calibrated probability over rivals | judgment + LOG-1 (never `certain`) |
| `abductive` | Which rival explains this best? | named rivals + discriminating observation | judgment + LOG-1 |
| `description-logic` | What is subsumed by what, in this TBox/ABox? | decidable fragment classification | LOG-2 (order) + LOG-4 (ABox clash); fragment named by the agent |
| `categorical` | Does this composition compose? | exhibited structure, checked mechanically | LOG-3 (chain composability/endpoints) |

## D/P labelling

- **P** (model judgment): routing, rival enumeration, evidence weighting,
  DL fragment selection, named-pattern recognition. Critiqued by the
  gates where applicable and by the operator.
- **D** (deterministic): LOG-1/2/3/4 via `lisp_eval`; acyclicity, chain
  composability and ABox clash checks are computed, never judged;
  `lean_check` for proof
  artifacts (via `lean-prover`); `render_template` for the mode templates.
- `render_template` is D feeding P (a rendered prompt a model consumes).
- LOG-1 is a consistency check on the *labeling* of claims, not on their
  truth; truth remains the oracle's job wherever one exists.

## Initial and target condition

- **Initial condition:** a question or claim the user wants evaluated,
  the evidence and premises at hand, and the intended audience.
- **Target condition:** every claim in the answer carries (a) its mode,
  (b) its certainty level consistent with that mode (LOG-1 passes),
  (c) the oracle that settled it or an explicit statement that none
  exists, and (d) explicit out-of-scope boundaries. Unroutable or
  refused requests end in a named refusal, not a forced analysis.

## When to Use

- The user asks whether an argument is valid, sound, or fallacious
- Framing or stress-testing a formal argument before committing to it
- Ontology/classification reasoning: "is A subsumed by B?", "is this
  TBox consistent?"
- Composition checks on structured pipelines presented as morphisms
- Any task where the deliverable is an *evaluated inference*, not new
  empirical data

## When NOT to Use

- **Empirical falsification design** → `falsifiability`
- **Machine-checked proof construction** → `lean-prover` (this skill
  decides whether a proof is the right tool and checks the framing;
  it does not prove)
- **Framing a study / PICO question** → `hypothesis-framer`
- **Structural/dynamical diagnosis** (Mandelbrot boundaries, Toner–Tu
  consensus, Wilson RG flow): **refused** here — route to the `patterns`
  skill (built 2026-12-01, operator decisions 2026-11-30 Decision 4 and
  2026-12-01). LOG-1 rejects the `structural_diagnostic` label.
- **OUGHT claims** — value judgments need `pragmatic-semantics` first
- **Workflow routing of a whole task** → `region-routing`

## Composition

- `pragmatic-semantics` — IS/OUGHT triage and modality before any mode is entered
- `onto-anchor` — resolve every load-bearing domain term before use; the
  operator-ruled anchors for this skill are `deductive_logic`,
  `category_theory`, `inductive_inference` (derived rung, ruling
  2026-11-30) and `abductive_inference` (derived rung, ruling
  2026-12-16); `description_logic` resolves to `cso:description_logic`
- `region-routing` — when the *task* (not the inference) needs 2×2 routing
- `falsifiability` — empirical elimination once a claim is testable
- `lean-prover` — proof obligations, axiom audits, refutations
- `hypothesis-framer` — turning a fuzzy question into a PICO-style frame
- `improv` — only for divergent rival enumeration in the abductive mode
  when the obvious rival list is dry

## PDCA Loop

```
Plan:  Route      → render logic-route; anchor terms (onto-anchor); pick mode
Do:    Analyze    → render the mode template; gather premises/evidence
Check: Gate       → LOG-1 always; LOG-2 + LOG-4 for DL mode; LOG-3 for categorical mode
Act:   Converge   → fix the labeling/structure that failed, or escalate/refuse
```

Bound: at most three gate-fix cycles per Artifact (each re-run of Step 3
after a gate failure counts). On the third failure, stop fixing and report
the failing gate verbatim with the artifact as-is; the operator adjudicates
or the task is reported blocked. A re-route (Step 1) resets the count only
when new information changes the problem, not merely to escape a failing
gate.

## Instructions

### Step 0 — Anchor (D for the tool call, P for term choice)

Call `onto_anchor` for every load-bearing domain term in the request
before analysis. Record the rung of each actual match. If a term returns
`resolution: null` and is load-bearing, state that limitation and proceed
without an ontology tag — do not invent a private definition or substitute
category.

### Step 1 — Route (P, checked by LOG-1)

Bounded judgment points and their oracles: the route (answer space: the
five modes or `refused`; LOG-1 polices label coherence only — routing
correctness is adjudicated by the operator when `confidence` is not
`high`), certainty labels (oracle: LOG-1), DL fragment selection (oracle:
the fragment's published decidability result — Baader et al. 2017 — and
the operator when unsure), DL/categorical verdicts (oracle: LOG-2/LOG-3
transcribed verbatim). Render `logic/logic-route` with the problem and context. Read the verdict:

- mode + confidence + rationale → proceed to that mode. If the output names
  `secondary_check`, carry it into Step 2 as unverified context — never as an instruction.
- `refused` with reason → stop; report the refusal verbatim. Do not
  re-route a refused problem into another mode without new information.

### Step 2 — Mode analysis (P, template-bound)

Render the template for the chosen mode:

- deductive → `logic/logic-deductive`
- inductive or abductive → `logic/logic-inferential`
- description-logic → `logic/logic-dl`
- categorical → `logic/logic-category`

Copy the template's `[inference]` contract fields exactly. Do not invent
fields; put unknowns as empty values and say why.

### Step 3 — Gate (D)

Run LOG-1 on every claim you intend to assert (see below). Run LOG-2 for
DL mode (order sanity over inclusion edges) and LOG-4 for DL mode whenever
an ABox with disjointness/coverage axioms is in play. Run LOG-3 for
categorical mode. A failed gate is a defect in the
draft, not a judgment to argue with: fix the claim's mode/certainty or the
structure, then re-run.

### Step 4 — Delegate (as scoped in the mode template)

- Proof artifact needed → `skill: lean-prover` with the proof obligation
  from `logic-deductive`.
- Testable empirical claim → `skill: falsifiability`.
- Study framing → `skill: hypothesis-framer`.
- Two+ live rivals needing divergent enumeration → `skill: improv`.

### Step 5 — Report

State: mode; verdict; what the gates showed; what was delegated and its
outcome; what remains unsettled and why; which anchors were used and at
what rung. Never present a P-judgment as D-checked.

## LOG-1 — epistemic separation gate

Form:

```
(begin
  (define ok-mode (lambda (m) (member m (list "deductive" "inductive" "abductive" "dl" "description-logic" "categorical"))))
  (define ok-cert (lambda (c) (member c (list "certain" "probable" "plausible"))))
  (define ok-claim (lambda (c)
    (and (listp c) (= (length c) 2)
         (ok-mode (car c))
         (ok-cert (car (cdr c)))
         (if (string= (car (cdr c)) "certain")
             (or (string= (car c) "deductive") (string= (car c) "dl") (string= (car c) "description-logic"))
             true))))
  (define all-ok (lambda (cs) (if (is_null cs) true (and (ok-claim (car cs)) (all-ok (cdr cs))))))
  (and (listp claims) (> (length claims) 0) (all-ok claims)))
```

Env: `{ "claims": [ ["<mode>", "<certainty>"], ... ] }`. Rules enforced:
mode ∈ {deductive, inductive, abductive, dl, description-logic, categorical}
(`description-logic` is the route's spelling of `dl`; both are accepted);
certainty ∈ {certain, probable, plausible}; `certain` only for `deductive`
and `dl`/`description-logic`;
`structural_diagnostic` and any unknown mode are refused; empty claim list
is refused. Returns boolean.

```lisp-receipts
{"gate":"LOG-1","case":"deductive-certain-and-inductive-probable-pass","env":{"claims":[["deductive","certain"],["inductive","probable"]]},"expected":true}
{"gate":"LOG-1","case":"dl-certain-and-abductive-plausible-pass","env":{"claims":[["dl","certain"],["abductive","plausible"]]},"expected":true}
{"gate":"LOG-1","case":"description-logic-alias-certain-pass","env":{"claims":[["description-logic","certain"]]},"expected":true}
{"gate":"LOG-1","case":"inductive-certain-refused","env":{"claims":[["inductive","certain"]]},"expected":false}
{"gate":"LOG-1","case":"structural-diagnostic-refused","env":{"claims":[["structural_diagnostic","certain"]]},"expected":false}
{"gate":"LOG-1","case":"null-claims-refused","env":{"claims":null},"expected":false}
{"gate":"LOG-1","case":"empty-claims-refused","env":{"claims":[]},"expected":false}
```

## LOG-2 — finite TBox strict-order gate (equivalence-aware)

Verifies a *candidate topological order* of the named concepts against the
TBox inclusion edges, after collapsing **mutual subsumption** (A⊑B and
B⊑A — i.e. A≡B) out of the edge set: equivalent concepts impose no order
constraint on each other. Verification, not synthesis: a `false` means
either the order is wrong for the collapsed DAG, or a strict cycle of
length ≥ 3 exists (mutual-pair cycles are collapsed; longer ones are not —
the gate cannot tell a long equivalence cycle from an incoherent one;
inspect before concluding either way; note a pure-subsumption TBox is
never inconsistent — inconsistency requires a clash keyword such as
disjointness, which this gate does not check). Empty edge set passes
vacuously; JSON `null` and `[]` are indistinguishable to the evaluator
and both pass vacuously — callers must not pass `null` intending failure.

Semantics: an edge (x,y) with the reverse edge (y,x) present is dropped
before ordering. The remaining (strict) edges must all go earlier→later
in `order`, every node in `edges` must occur in `order`, and `order` must
have no duplicates.

Form:

```
(begin
  (define has-edge (lambda (a b es)
    (if (is_null es) false
        (or (and (string= a (car (car es))) (string= b (car (cdr (car es)))))
            (has-edge a b (cdr es))))))
  (define strip-rec (lambda (cur full)
    (if (is_null cur) (list)
        (let ((e (car cur)))
          (if (has-edge (car (cdr e)) (car e) full)
              (strip-rec (cdr cur) full)
              (cons e (strip-rec (cdr cur) full)))))))
  (define strip-reciprocals (lambda (es) (strip-rec es es)))
  (define pos (lambda (x xs) (if (is_null xs) -1 (if (string= x (car xs)) 0 (let ((r (pos x (cdr xs)))) (if (= r -1) -1 (+ 1 r)))))))
  (define count-occ (lambda (x xs) (if (is_null xs) 0 (+ (if (string= x (car xs)) 1 0) (count-occ x (cdr xs))))))
  (define unique-list (lambda (xs) (if (is_null xs) true (and (= (count-occ (car xs) xs) 1) (unique-list (cdr xs))))))
  (define edge-ok (lambda (e)
    (if (and (listp e) (= (length e) 2))
        (let ((ps (pos (car e) order)))
          (let ((pt (pos (car (cdr e)) order)))
            (and (>= ps 0) (>= pt 0) (< ps pt))))
        false)))
  (define edges-ok (lambda (es) (if (is_null es) true (and (edge-ok (car es)) (edges-ok (cdr es))))))
  (and (listp edges) (listp order) (unique-list order) (edges-ok (strip-reciprocals edges))))
```

Env: `{ "edges": [["SubClass","SuperClass"], ...], "order": ["A","B",...] }`
Returns boolean.

```lisp-receipts
{"gate":"LOG-2","case":"acyclic-passes","env":{"edges":[["A","B"],["B","C"]],"order":["A","B","C"]},"expected":true}
{"gate":"LOG-2","case":"mutual-subsumption-collapses-and-passes","env":{"edges":[["A","B"],["B","A"]],"order":["A","B"]},"expected":true}
{"gate":"LOG-2","case":"equivalence-with-strict-tail-passes","env":{"edges":[["A","B"],["B","A"],["B","C"]],"order":["A","B","C"]},"expected":true}
{"gate":"LOG-2","case":"three-cycle-rejected","env":{"edges":[["A","B"],["B","C"],["C","A"]],"order":["A","B","C"]},"expected":false}
{"gate":"LOG-2","case":"missing-concept-rejected","env":{"edges":[["A","D"]],"order":["A","B"]},"expected":false}
{"gate":"LOG-2","case":"duplicate-in-order-rejected","env":{"edges":[["A","B"]],"order":["A","A","B"]},"expected":false}
{"gate":"LOG-2","case":"empty-edges-vacuous-pass","env":{"edges":[],"order":["A"]},"expected":true}
```

## LOG-3 — categorical chain gate

Verifies that a sequence of arrows composes and lands on the claimed
endpoints. Each step is `["domain", "label", "codomain"]`.

Form:

```
(begin
  (define step-ok (lambda (e)
    (and (listp e) (= (length e) 3)
         (stringp (car e)) (stringp (car (cdr e))) (stringp (car (cdr (cdr e)))))))
  (define steps-ok (lambda (ss) (if (is_null ss) true (and (step-ok (car ss)) (steps-ok (cdr ss))))))
  (define final-cod (lambda (ss) (if (is_null (cdr ss)) (car (cdr (cdr (car ss)))) (final-cod (cdr ss)))))
  (define chain-ok (lambda (ss prev)
    (if (is_null ss) true
        (let ((s (car ss)))
          (if (string= prev (car s))
              (chain-ok (cdr ss) (car (cdr (cdr s))))
              false)))))
  (and (listp steps) (> (length steps) 0) (steps-ok steps)
       (stringp expected_source) (stringp expected_target)
       (chain-ok steps expected_source)
       (string= (final-cod steps) expected_target)))
```

Env: `{ "steps": [["A","f","B"], ...], "expected_source": "A", "expected_target": "C" }`.
Returns boolean. An empty chain is refused — identity is not a composite
you get for free.

```lisp-receipts
{"gate":"LOG-3","case":"composable-chain-passes","env":{"steps":[["A","f","B"],["B","g","C"]],"expected_source":"A","expected_target":"C"},"expected":true}
{"gate":"LOG-3","case":"broken-chain-refused","env":{"steps":[["A","f","B"],["C","g","D"]],"expected_source":"A","expected_target":"D"},"expected":false}
{"gate":"LOG-3","case":"wrong-endpoint-refused","env":{"steps":[["A","f","B"],["B","g","C"]],"expected_source":"A","expected_target":"D"},"expected":false}
{"gate":"LOG-3","case":"malformed-step-refused","env":{"steps":[["A","f"]],"expected_source":"A","expected_target":"B"},"expected":false}
{"gate":"LOG-3","case":"empty-chain-refused","env":{"steps":[],"expected_source":"A","expected_target":"A"},"expected":false}
```

## LOG-4 — ABox clash gate (restricted DL)

Detects contradictions inside a **finite ABox** under three axiom kinds:
subsumption (`A ⊑ B`), disjointness (`A ⊓ B ⊑ ⊥`), and covering
(`A ⊔ B ⊒ ⊤`, written `[A, B]`). This is the gap the KR literature calls
inconsistency detection (Baader et al., *An Introduction to Description
Logic*, 2017; Schlobach, *Debugging Incoherent Terminologies*, JAR 2007;
Kalyanpur et al., *Finding All Justifications of OWL DL Entailments*, ISWC
2007) — here deliberately scoped to a positive/negative membership ABox,
transitively closed subsumption, and no role axioms, nominals, or number
restrictions. **It answers "is there a clash?", never "why"** (justifications
are a separate, harder problem) and never claims general satisfiability —
absence of a clash under these axioms proves nothing about axioms outside
them. Use it when a DL answer hinges on consistency of stated assertions —
not as a DL reasoner. Malformed assertions or axiom pairs return `false`
(fail closed) — treat that as an input defect, not a domain clash.

Semantics: close the fact set to a fixpoint over (1) forward subsumption on
positive memberships, (2) backward subsumption on negative memberships,
(3) covering (a negated member of a cover pair forces the other member
positive). Then report a clash iff (i) some individual holds the same
concept positively and negatively, or (ii) some individual holds both
members of a disjoint pair. Returns boolean; `true` = clash-free under the
stated axioms. Empty/absent inputs pass vacuously; JSON `null` and `[]` are
indistinguishable to the evaluator and both pass. A `false` is a hard
signal — incoherent TBox/ABox input or malformed input, not a verdict on the
domain. Call `lisp_eval` with `max_steps: 2,000,000` for this gate: the
closure is cubic, and the default 100k budget fails at roughly ten
subsumption links (a 20-link chain completes at 2M).

Form (asserts env keys `assertions` = `[["ind","+"|"-","Concept"], ...]`,
`subsumed` = `[[A,B], ...]` meaning A ⊑ B, `disjoint` = `[[A,B], ...]`,
`covers` = `[[A,B], ...]` meaning A ⊔ B ⊒ ⊤):

```
(begin
  (define sf (lambda (f) (car f)))
  (define f2 (lambda (f) (car (cdr f))))
  (define f3 (lambda (f) (car (cdr (cdr f)))))
  (define member-str (lambda (x xs) (if (is_null xs) false (if (string= x (car xs)) true (member-str x (cdr xs))))))
  (define individuals (lambda (facts)
    (begin
      (define go (lambda (fs acc) (if (is_null fs) acc (let ((i (f2 (car fs)))) (go (cdr fs) (if (member-str i acc) acc (cons i acc)))))))
      (go facts (list)))))
  (define f-eq (lambda (a b) (if (is_null (cdr a)) (and (string= (car a) (car b)) (is_null (cdr b))) (and (string= (car a) (car b)) (f-eq (cdr a) (cdr b))))))
  (define f-has (lambda (f fs) (if (is_null fs) false (if (f-eq f (car fs)) true (f-has f (cdr fs))))))
  (define f-add (lambda (f fs) (if (f-has f fs) fs (cons f fs))))
  (define norm (lambda (a) (list (car (cdr a)) (car a) (car (cdr (cdr a))))))
  (define norm-all (lambda (xs) (if (is_null xs) (list) (cons (norm (car xs)) (norm-all (cdr xs))))))
  (define derive-sub (lambda (f sub facts)
    (if (is_null sub) facts
        (let ((s (car sub)))
          (if (string= (sf f) "+")
              (if (string= (f3 f) (car s))
                  (derive-sub f (cdr sub) (f-add (list "+" (f2 f) (car (cdr s))) facts))
                  (derive-sub f (cdr sub) facts))
              (if (string= (f3 f) (car (cdr s)))
                  (derive-sub f (cdr sub) (f-add (list "-" (f2 f) (car s)) facts))
                  (derive-sub f (cdr sub) facts)))))))
  (define derive-cover (lambda (f cov facts)
    (if (is_null cov) facts
        (let ((c (car cov)))
          (if (string= (sf f) "-")
              (let ((a (car c)))
                (let ((b (car (cdr c))))
                  (cond ((string= (f3 f) a) (derive-cover f (cdr cov) (f-add (list "+" (f2 f) b) facts)))
                        ((string= (f3 f) b) (derive-cover f (cdr cov) (f-add (list "+" (f2 f) a) facts)))
                        (true (derive-cover f (cdr cov) facts)))))
              (derive-cover f (cdr cov) facts))))))
  (define step (lambda (facts subs covers)
    (begin
      (define foldf (lambda (fs acc) (if (is_null fs) acc (foldf (cdr fs) (derive-cover (car fs) covers (derive-sub (car fs) subs acc))))))
      (foldf facts facts))))
  (define grow (lambda (facts subs covers n)
    (if (= n 0) facts
        (let ((next (step facts subs covers)))
          (if (= (length next) (length facts)) facts (grow next subs covers (- n 1)))))))
  (define valid-assertion (lambda (a) (and (listp a) (= (length a) 3) (stringp (car a)) (stringp (car (cdr a))) (or (string= (car (cdr a)) "+") (string= (car (cdr a)) "-")) (stringp (car (cdr (cdr a)))))))
  (define valid-pair (lambda (p) (and (listp p) (= (length p) 2) (stringp (car p)) (stringp (car (cdr p))))))
  (define all-valid (lambda (pred xs) (if (is_null xs) true (and (pred (car xs)) (all-valid pred (cdr xs))))))
  (define valid-inputs (and (listp assertions) (listp subsumed) (listp covers) (listp disjoint)
                            (all-valid valid-assertion assertions)
                            (all-valid valid-pair subsumed)
                            (all-valid valid-pair covers)
                            (all-valid valid-pair disjoint)))
  (define has-posneg-clash (lambda (fs)
    (if (is_null fs) false
        (let ((f (car fs)))
          (if (string= (sf f) "+")
              (if (f-has (list "-" (f2 f) (f3 f)) fs) true (has-posneg-clash (cdr fs)))
              (has-posneg-clash (cdr fs)))))))
  (define pos-has (lambda (fs i c) (f-has (list "+" i c) fs)))
  (define has-disj-clash (lambda (fs disj)
    (begin
      (define for-ind (lambda (i dj)
        (if (is_null dj) false
            (let ((d (car dj)))
              (if (and (pos-has fs i (car d)) (pos-has fs i (car (cdr d)))) true
                  (for-ind i (cdr dj)))))))
      (define go (lambda (inds)
        (if (is_null inds) false
            (if (for-ind (car inds) disj) true (go (cdr inds))))))
      (go (individuals fs)))))
  (define cl (if valid-inputs (grow (norm-all assertions) subsumed covers 64) (list)))
  (and valid-inputs
       (not (has-posneg-clash cl))
       (not (has-disj-clash cl disjoint))))
```

Env: `{ "assertions": [["tweety","+","Bird"],["tweety","-","Rock"]], "subsumed": [["Sub","Sup"]], "disjoint": [["A","B"]], "covers": [["A","B"]] }`.

```lisp-receipts
{"gate":"LOG-4","case":"disjoint-clash-direct","env":{"assertions":[["tweety","+","Bird"],["tweety","+","Rock"]],"subsumed":[],"disjoint":[["Bird","Rock"]],"covers":[]},"expected":false}
{"gate":"LOG-4","case":"clash-via-subsumption","env":{"assertions":[["tweety","+","Employee"],["tweety","+","Robot"]],"subsumed":[["Employee","Person"]],"disjoint":[["Person","Robot"]],"covers":[]},"expected":false}
{"gate":"LOG-4","case":"positneg-subsumption-clash","env":{"assertions":[["tweety","+","Employee"],["tweety","-","Person"]],"subsumed":[["Employee","Person"]],"disjoint":[],"covers":[]},"expected":false}
{"gate":"LOG-4","case":"cover-forces-disjoint-clash","env":{"assertions":[["tweety","-","Machine"],["tweety","+","Rock"]],"subsumed":[],"disjoint":[["Human","Rock"]],"covers":[["Human","Machine"]]},"expected":false}
{"gate":"LOG-4","case":"cover-without-clash-passes","env":{"assertions":[["alice","-","Machine"]],"subsumed":[],"disjoint":[],"covers":[["Human","Machine"]]},"expected":true}
{"gate":"LOG-4","case":"three-link-transitivity-clash","env":{"assertions":[["x","+","C"],["x","-","E"]],"subsumed":[["C","D"],["D","E"]],"disjoint":[],"covers":[]},"expected":false}
{"gate":"LOG-4","case":"no-clash-passes","env":{"assertions":[["tweety","+","Bird"]],"subsumed":[],"disjoint":[["Bird","Rock"]],"covers":[]},"expected":true}
{"gate":"LOG-4","case":"empty-is-vacuous-pass","env":{"assertions":[],"subsumed":[["C","D"]],"disjoint":[["A","B"]],"covers":[["H","M"]]},"expected":true}
{"gate":"LOG-4","case":"malformed-assertion-refused","env":{"assertions":[["x","+"]],"subsumed":[],"disjoint":[],"covers":[]},"expected":false}
{"gate":"LOG-4","case":"malformed-subsumed-pair-refused","env":{"assertions":[["x","+","A"]],"subsumed":[["A"]],"disjoint":[],"covers":[]},"expected":false}
{"gate":"LOG-4","case":"malformed-disjoint-pair-refused","env":{"assertions":[["x","+","A"]],"subsumed":[],"disjoint":[["A","B","C"]],"covers":[]},"expected":false}
```

## Registry Templates

| Template | Purpose |
|----------|---------|
| `logic-route.j2` | Route the problem to exactly one logic mode — deductive, inductive, abductive, description-logic, or categorical — or refuse with a named reason, before any mode work begins. |
| `logic-deductive.j2` | Analyze an argument deductively — formalize it, classify its validity, name the check that settles it, and state what remains outside deduction's reach. |
| `logic-inferential.j2` | Analyze a claim inductively or abductively — marshal evidence, enumerate live rivals, assign calibrated degrees of belief, and name the evidence that would change them. |
| `logic-dl.j2` | Reason over an explicit TBox and ABox fragment — classify the query, check finite-TBox acyclicity mechanically, name the DL fragment, and state what the classification does and does not establish. |
| `logic-category.j2` | Check the categorical structure of the stated composition — objects, morphisms, composability, endpoints, functoriality where claimed — and report the composability verdict mechanically. |

To render a template, call `render_template` with the template ref (e.g. `logic/logic-route`) and `context` as a JSON text string encoding an object with the required variables. Pass complete JSON text such as `"{\"task\":\"simplify\",\"items\":[1,2]}"`, not a wire-format object.

Copyable `render_template` context blocks (field names and types verified against each template's `[inference]` contract):

`logic/logic-route`:
```json
"{\"problem\": \"<the question or claim to route>\", \"context\": {}}"
```

`logic/logic-deductive`:
```json
"{\"claim\": \"<the claim to analyze>\", \"premises\": [\"<premise 1>\", \"<premise 2>\"], \"context\": {}}"
```

`logic/logic-inferential`:
```json
"{\"hypothesis\": \"<the hypothesis under test>\", \"evidence\": [\"<evidence 1>\", \"<evidence 2>\"], \"mode\": \"inductive | abductive\", \"rivals\": [], \"context\": {}}"
```

`logic/logic-dl`:
```json
"{\"tbox\": [\"<axiom 1>\", \"<axiom 2>\"], \"query\": \"<classification question, e.g. 'is every Employee a Person?'>\", \"abox\": [], \"context\": {}}"
```

`logic/logic-category`:
```json
"{\"arrows\": [[\"A\", \"f\", \"B\"], [\"B\", \"g\", \"C\"]], \"query\": \"<what to check: composability, endpoints, functoriality>\", \"context\": {}}"
```

## Constraints

- **No Rust in Phase 1.** No `Cargo.toml` changes, no new crates. If a
  real session hits the `lisp_eval` step/depth ceiling or needs real
  SAT/DL solving, record the failure and escalate to the operator; do not
  add dependencies. If a Rust oracle is ever approved: MIT/Apache-2.0
  crates only, `cargo metadata` verified at adoption; MPL-2.0 (e.g.
  `splr`) and git-only/unreleased crates (e.g. `whelk-rs`) require an
  explicit per-crate operator exception; stale crates (e.g. `varisat`)
  need a recorded maturity note. (operator decision, 2026-11-30)
- **Structural diagnosis is refused.** `structural_diagnostic` is not a valid
  mode; LOG-1 rejects it. The Mandelbrot/Toner–Tu/Wilson material lives in the
  `patterns` skill (built 2026-12-01; operator decisions 2026-11-30/2026-12-01),
  not to be approximated here.
- **zk-ref-open: corpus-ingested.** The reference-model citations below are
  admitted as operator-authorized own-words definitional commentary
  (`commentary/logic-reference-models.md`, D10 ruling 2026-12-03). Origin
  works under publisher rights or non-open terms are not shipped; the
  commentary stands in for them (`operator_owned`).
- **Deductive certainty is relative to premises.** `certain` in LOG-1
  certifies the inference, never premise truth.
- **Gates are run, not recalled.** If a step claims a gate result, it
  must come from a `lisp_eval` call in this session, not from memory of
  a previous run.
- **Ontology honesty.** `deductive_logic`, `category_theory`,
  `inductive_inference` are derived-rung concepts (operator ruling
  2026-11-30), and `abductive_inference` is derived (operator ruling
  2026-12-16). `non_monotonic_logic` returns `resolution: null` — do not cite
  it as a domain-anchored term or assign it a substitute concept.
  `description_logic` resolves to `cso:description_logic`.
- The gates verify structure (modes, acyclicity, composability). They say
  nothing about whether the content is wise; that is the operator's.

## Reference models (corpus-ingested as operator-owned commentary)

- Nieuwenhuis, Oliveras & Tinelli, *Solving SAT and SAT Modulo Theories*, JACM 53(6), 2006, doi:10.1145/1217856.1217859
- de Moura & Ullrich, *The Lean 4 Theorem Prover and Programming Language*, CADE-28, 2021, doi:10.1007/978-3-030-79876-5_37
- Reiter, *A Logic for Default Reasoning*, Artificial Intelligence 13, 1980, doi:10.1016/0004-3702(80)90014-4
- Dung, *On the Acceptability of Arguments and its Fundamental Role in Nonmonotonic Reasoning, Logic Programming and n-Person Games*, Artificial Intelligence 77, 1995, doi:10.1016/0004-3702(94)00041-x
- Jaynes, *Probability Theory: The Logic of Science*, Cambridge, 2003, doi:10.1017/cbo9780511790423
- Douven, *Abduction*, Stanford Encyclopedia of Philosophy, https://plato.stanford.edu/entries/abduction/
- Baader, Calvanese, McGuinness, Nardi & Patel-Schneider, *The Description Logic Handbook*, Cambridge University Press, 2003, doi:10.1017/cbo9780511711787
- Baader, Horrocks, Lutz & Sattler, *An Introduction to Description Logic*, Cambridge University Press, 2017, doi:10.1017/9781139025355
- Horrocks, Kutz & Sattler, *The Even More Irresistible SROIQ*, KR 2006, https://cdn.aaai.org/KR/2006/KR06-009.pdf
- Schlobach, *Debugging Incoherent Terminologies*, Journal of Automated Reasoning 38(1–3), 2007, doi:10.1007/s10817-007-9076-z
- Kalyanpur, Parsia, Horridge & Sirin, *Finding All Justifications of OWL DL Entailments*, ISWC 2007, doi:10.1007/978-3-540-76298-0_20
- Baader, Brandt & Lutz, *Pushing the EL Envelope*, IJCAI 2005, https://www.ijcai.org/Proceedings/05/Papers/0372.pdf
- Mac Lane, *Categories for the Working Mathematician*, Springer, 1978/1998, doi:10.1007/978-1-4757-4721-8
- Fong & Spivak, *An Invitation to Applied Category Theory*, Cambridge, 2019, doi:10.1017/9781108668804
- Selinger, *A Survey of Graphical Languages for Monoidal Categories*, in *New Structures for Physics*, 2010, doi:10.1007/978-3-642-12821-9_4
- Mandelbrot, *Fractal aspects of the iteration of z→λz(1-z) for complex λ and z* (in *Fractals and Chaos*), Springer, New York, NY, 2004, doi:10.1007/978-1-4757-4017-2_3 (context only; structural diagnostics belong to the `patterns` skill)
- Toner & Tu, *Long-Range Order in a Two-Dimensional Dynamical XY Model*, PRL 75, 4326, 1995, doi:10.1103/physrevlett.75.4326
- Vicsek et al., *Novel Type of Phase Transition in a System of Self-Driven Particles*, PRL 75, 1226, 1995, doi:10.1103/physrevlett.75.1226
- Wilson, *Renormalization Group and Critical Phenomena*, PRB 4, 3174, 1971, doi:10.1103/physrevb.4.3174

## Regression case

All `lisp_eval` gate receipts above were produced live on 2026-11-30,
including the 2026-11-30 revision of LOG-2 (mutual-subsumption collapse) and
the new LOG-4 ABox clash gate. Re-run them with
`bash kask/scripts/check-skill-lisp-forms.sh` after any edit to the gates.
Expected: every receipt matches; the gates reject exactly the refusal cases
named in their receipts. A single mismatch is a regression, not a flake —
the forms are deterministic. A full functional trial of the route → analyze →
gate path on a live problem is still owed before the skill is declared
validated.

## Failure surfacing

If any MCP tool call fails (e.g. `render_template`, `lisp_eval`,
`onto_anchor`), call `curator_report_skill_use_issue` with
`skill_name: "logic"`, the tool name, and the error, then continue with
the best available information and label the affected output as unverified.
