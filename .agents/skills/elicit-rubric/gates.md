# elicit-rubric deterministic gates

Companion to `SKILL.md`. These forms and receipts are part of the skill contract. The `RUBRIC-ELICIT-1` convergence form lives beside the bounded loop in `SKILL.md`; its receipts are here. Edit each form and its receipts together. Run `bash kask/scripts/check-elicit-rubric-gates.sh` to execute every gate form and receipt: the wrapper splits this companion into a temporary per-gate corpus and invokes the production receipt walker, so the companion's checks are reproducible without copying them into `SKILL.md`.

### Gate `RUBRIC-ELICIT-1`

Convergence is **evidence-fed**. The gate derives its control inputs from
actual receipts, the unknowns array, contested criteria, and a human decision
record; it does not accept caller-asserted `structural_valid`, `open_unknowns`,
or `user_approved` scalars.

- `structural_valid` = `domain_receipt`, `draft_receipt`, and `compose_receipt`
  are non-empty objects with `status = "valid"`;
- `open_unknowns` = `(length unknowns)` plus the number of criteria with
  `contested = true`;
- `user_approved` = `human_decision.decision = "approved"` with nonblank
  `approver` and `residual_risk`.

- form:

```lisp
(begin
  (define nonblank (lambda (v) (and (stringp v) (> (length v) 0))))
  (define field (lambda (o k) (if (and (listp o) (not (is_null o))) (assoc k o) nil)))
  (define text (lambda (o k) (let ((v (field o k))) (if (nonblank v) v ""))))
  (define receipt-valid (lambda (r) (and (listp r) (not (is_null r)) (string= (text r "status") "valid"))))
  (define count-contested (lambda (cs) (if (is_null cs) 0 (+ (if (eq (field (car cs) "contested") t) 1 0) (count-contested (cdr cs))))))
  (let ((us (if (listp unknowns) unknowns (list)))
        (cs (if (listp criteria) criteria (list)))
        (hd (if (listp human_decision) human_decision (list))))
    (let ((open (+ (length us) (count-contested cs)))
          (structural (and (receipt-valid domain_receipt)
                           (receipt-valid draft_receipt)
                           (receipt-valid compose_receipt)))
          (approved (and (string= (text hd "decision") "approved")
                         (nonblank (text hd "approver"))
                         (nonblank (text hd "residual_risk")))))
      (if (not (and (numberp passes) (>= passes 0)
                    (numberp calibration_rounds) (>= calibration_rounds 0)
                    (listp unknowns) (listp criteria)
                    (listp human_decision) (not (is_null human_decision))
                    (listp domain_receipt) (listp draft_receipt) (listp compose_receipt)))
          "invalid_inputs"
          (cond
            ((and approved structural (= open 0)) "done")
            ((>= passes 3) "stop_and_report")
            ((>= calibration_rounds 2) "stop_and_report")
            ((not structural) "revise_draft")
            (t "continue_interview"))))))
```

- env: `{ "passes": <int ≥ 0>, "calibration_rounds": <int ≥ 0>, "domain_receipt": <object>, "draft_receipt": <object>, "compose_receipt": <object>, "unknowns": <array>, "criteria": <array>, "human_decision": <object> }`
- receipts:

```lisp-receipts
{"gate":"RUBRIC-ELICIT-1","case":"done-evidence-fed","env":{"passes":0,"calibration_rounds":0,"domain_receipt":{"status":"valid","errors":[]},"draft_receipt":{"status":"valid","errors":[]},"compose_receipt":{"status":"valid","errors":[]},"unknowns":[],"criteria":[{"id":"q1","contested":false}],"human_decision":{"decision":"approved","approver":"Dr X","residual_risk":"low"}},"expected":"done"}
{"gate":"RUBRIC-ELICIT-1","case":"draft-receipt-invalid-revises","env":{"passes":0,"calibration_rounds":0,"domain_receipt":{"status":"valid"},"draft_receipt":{"status":"invalid","errors":["x"]},"compose_receipt":{"status":"valid"},"unknowns":[],"criteria":[],"human_decision":{"decision":"approved","approver":"Dr X","residual_risk":"low"}},"expected":"revise_draft"}
{"gate":"RUBRIC-ELICIT-1","case":"compose-receipt-invalid-revises","env":{"passes":0,"calibration_rounds":0,"domain_receipt":{"status":"valid"},"draft_receipt":{"status":"valid"},"compose_receipt":{"status":"invalid","errors":["uncovered_leaf:l1"]},"unknowns":[],"criteria":[],"human_decision":{"decision":"approved","approver":"Dr X","residual_risk":"low"}},"expected":"revise_draft"}
{"gate":"RUBRIC-ELICIT-1","case":"three-passes-stop","env":{"passes":3,"calibration_rounds":0,"domain_receipt":{"status":"valid"},"draft_receipt":{"status":"valid"},"compose_receipt":{"status":"valid"},"unknowns":["u1"],"criteria":[],"human_decision":{"decision":"rejected","approver":"","residual_risk":""}},"expected":"stop_and_report"}
{"gate":"RUBRIC-ELICIT-1","case":"two-calibration-rounds-stop","env":{"passes":0,"calibration_rounds":2,"domain_receipt":{"status":"valid"},"draft_receipt":{"status":"valid"},"compose_receipt":{"status":"valid"},"unknowns":["u"],"criteria":[],"human_decision":{"decision":"approved","approver":"Dr X","residual_risk":"low"}},"expected":"stop_and_report"}
{"gate":"RUBRIC-ELICIT-1","case":"open-unknown-continues","env":{"passes":1,"calibration_rounds":0,"domain_receipt":{"status":"valid"},"draft_receipt":{"status":"valid"},"compose_receipt":{"status":"valid"},"unknowns":["u1"],"criteria":[],"human_decision":{"decision":"rejected","approver":"","residual_risk":""}},"expected":"continue_interview"}
{"gate":"RUBRIC-ELICIT-1","case":"contested-criterion-blocks-done","env":{"passes":0,"calibration_rounds":0,"domain_receipt":{"status":"valid"},"draft_receipt":{"status":"valid"},"compose_receipt":{"status":"valid"},"unknowns":[],"criteria":[{"id":"q1","contested":true,"contested_reason":"split"}],"human_decision":{"decision":"approved","approver":"Dr X","residual_risk":"low"}},"expected":"continue_interview"}
{"gate":"RUBRIC-ELICIT-1","case":"rejected-decision-not-approved","env":{"passes":0,"calibration_rounds":0,"domain_receipt":{"status":"valid"},"draft_receipt":{"status":"valid"},"compose_receipt":{"status":"valid"},"unknowns":[],"criteria":[],"human_decision":{"decision":"rejected","approver":"Dr X","residual_risk":"low"}},"expected":"continue_interview"}
{"gate":"RUBRIC-ELICIT-1","case":"blank-approver-not-approved","env":{"passes":0,"calibration_rounds":0,"domain_receipt":{"status":"valid"},"draft_receipt":{"status":"valid"},"compose_receipt":{"status":"valid"},"unknowns":[],"criteria":[],"human_decision":{"decision":"approved","approver":"","residual_risk":"low"}},"expected":"continue_interview"}
{"gate":"RUBRIC-ELICIT-1","case":"blank-residual-risk-not-approved","env":{"passes":0,"calibration_rounds":0,"domain_receipt":{"status":"valid"},"draft_receipt":{"status":"valid"},"compose_receipt":{"status":"valid"},"unknowns":[],"criteria":[],"human_decision":{"decision":"approved","approver":"Dr X","residual_risk":""}},"expected":"continue_interview"}
{"gate":"RUBRIC-ELICIT-1","case":"negative-passes-invalid","env":{"passes":-1,"calibration_rounds":0,"domain_receipt":{"status":"valid"},"draft_receipt":{"status":"valid"},"compose_receipt":{"status":"valid"},"unknowns":[],"criteria":[],"human_decision":{"decision":"approved","approver":"Dr X","residual_risk":"low"}},"expected":"invalid_inputs"}
{"gate":"RUBRIC-ELICIT-1","case":"null-human-decision-invalid","env":{"passes":0,"calibration_rounds":0,"domain_receipt":{"status":"valid"},"draft_receipt":{"status":"valid"},"compose_receipt":{"status":"valid"},"unknowns":[],"criteria":[],"human_decision":null},"expected":"invalid_inputs"}
```


### Gate `RUBRIC-DOMAIN-1`

Checks the domain profile's presence, internal consistency, pack reference
(`domain_id@profile_version`), anchors, reference classes, evidence,
authority, decomposition bounds, leaf atomicity, branch/leaf parent and
child-count consistency, and recomposition. It cannot judge semantic fit.

- form:

```lisp
(begin
  (define nonblank (lambda (v) (and (stringp v) (> (length v) 0))))
  (define field (lambda (o k) (if (and (listp o) (not (is_null o))) (assoc k o) nil)))
  (define text (lambda (o k) (let ((v (field o k))) (if (nonblank v) v ""))))
  (define one-of (lambda (v xs) (and (stringp v) (member v xs))))
  (define err (lambda (bad code) (if bad (list code) (list))))
  (define flatten (lambda (xss) (if (is_null xss) (list) (append (car xss) (flatten (cdr xss))))))
  (define ids-of (lambda (xs) (if (is_null xs) (list) (cons (text (car xs) "id") (ids-of (cdr xs))))))
  (define count-id (lambda (id xs) (if (is_null xs) 0 (+ (if (and (stringp (car xs)) (string= id (car xs))) 1 0) (count-id id (cdr xs))))))
  (define strings-ok (lambda (xs) (if (is_null xs) true (and (nonblank (car xs)) (strings-ok (cdr xs))))))
  (define anchors-ok (lambda (xs) (if (is_null xs) true (and (nonblank (text (car xs) "term")) (nonblank (text (car xs) "rung")) (nonblank (text (car xs) "source")) (anchors-ok (cdr xs))))))
  (define refs-ok (lambda (xs) (if (is_null xs) true (and (nonblank (text (car xs) "name")) (nonblank (text (car xs) "source")) (nonblank (text (car xs) "comparability")) (refs-ok (cdr xs))))))
  (define sources-ok (lambda (xs) (if (is_null xs) true (and (nonblank (text (car xs) "name")) (nonblank (text (car xs) "locator")) (nonblank (text (car xs) "kind")) (sources-ok (cdr xs))))))
  (define roles-ok (lambda (xs) (if (is_null xs) true (and (nonblank (text (car xs) "role")) (nonblank (text (car xs) "domain")) (roles-ok (cdr xs))))))
  (define branches-ok (lambda (xs) (if (is_null xs) true (and (nonblank (text (car xs) "parent_id")) (numberp (field (car xs) "child_count")) (>= (field (car xs) "child_count") 3) (<= (field (car xs) "child_count") 7) (numberp (field (car xs) "depth")) (>= (field (car xs) "depth") 1) (<= (field (car xs) "depth") 3) (branches-ok (cdr xs))))))
  (define leaves-ok (lambda (xs) (if (is_null xs) true (and (nonblank (text (car xs) "id")) (nonblank (text (car xs) "parent_id")) (nonblank (text (car xs) "question")) (nonblank (text (car xs) "evidence_rule")) (nonblank (text (car xs) "stop_reason")) (one-of (text (car xs) "authority") (list "deterministic" "pinned_ai_judge" "named_human")) (eq (field (car xs) "atomic") t) (leaves-ok (cdr xs))))))
  (define dup-errors (lambda (xs ids) (if (is_null xs) (list) (append (if (> (count-id (car xs) ids) 1) (list (concat "duplicate_leaf_id:" (car xs))) (list)) (dup-errors (cdr xs) ids)))))
  (define parent-ids (lambda (bs) (if (is_null bs) (list) (cons (text (car bs) "parent_id") (parent-ids (cdr bs))))))
  (define count-parent (lambda (pid ls) (if (is_null ls) 0 (+ (if (string= (text (car ls) "parent_id") pid) 1 0) (count-parent pid (cdr ls))))))
  (define leaf-parents-ok (lambda (ls pids) (if (is_null ls) true (and (member (text (car ls) "parent_id") pids) (leaf-parents-ok (cdr ls) pids)))))
  (define branch-counts-ok (lambda (bs ls) (if (is_null bs) true (and (= (count-parent (text (car bs) "parent_id") ls) (field (car bs) "child_count")) (branch-counts-ok (cdr bs) ls)))))
  (let ((p (if (listp profile) profile (list))))
    (let ((anchors (field p "anchors")) (refs (field p "reference_classes"))
          (sources (field p "evidence_sources")) (roles (field p "authority_roles"))
          (axes (field p "quality_axes")) (branches (field p "branches"))
          (leaves (field p "leaves")) (unknowns (field p "unknowns"))
          (recomp (field p "recomposition")))
      (let ((errs (flatten (list
                    (err (not (nonblank (text p "domain_id"))) "domain_id_required")
                    (err (not (nonblank (text p "profile_version"))) "profile_version_required")
                    (err (not (nonblank (text p "artifact_class"))) "artifact_class_required")
                    (err (not (nonblank (text p "decision"))) "decision_required")
                    (err (not (nonblank (text p "scope"))) "scope_required")
                    (err (not (string= (text p "core_version") core_version_expected)) "core_version_mismatch")
                    (err (not (and (nonblank expected_profile_ref) (string= (concat (text p "domain_id") "@" (text p "profile_version")) expected_profile_ref))) "profile_ref_mismatch")
                    (err (not (and (listp anchors) (not (is_null anchors)) (anchors-ok anchors))) "anchors_invalid")
                    (err (not (and (listp refs) (not (is_null refs)) (refs-ok refs))) "reference_classes_invalid")
                    (err (not (and (listp sources) (not (is_null sources)) (sources-ok sources))) "evidence_sources_invalid")
                    (err (not (and (listp roles) (not (is_null roles)) (roles-ok roles))) "authority_roles_invalid")
                    (err (not (and (listp axes) (not (is_null axes)) (strings-ok axes))) "quality_axes_invalid")
                    (err (not (and (listp branches) (not (is_null branches)) (branches-ok branches))) "branches_invalid")
                    (err (not (and (listp leaves) (listp branches) (leaf-parents-ok leaves (parent-ids branches)))) "leaf_parent_unknown")
                    (err (not (and (listp leaves) (listp branches) (branch-counts-ok branches leaves))) "branch_child_count_mismatch")
                    (err (not (and (listp leaves) (not (is_null leaves)) (leaves-ok leaves))) "leaves_invalid")
                    (err (not (listp unknowns)) "unknowns_not_array")
                    (err (not (and (nonblank (text recomp "confirmed_by")) (nonblank (text recomp "coverage_note")))) "recomposition_required")
                    (dup-errors (ids-of leaves) (ids-of leaves))))))
        (list (list "status" (if (is_null errs) "valid" "invalid"))
              (list "errors" errs)
              (list "domain_id" (text p "domain_id"))
              (list "profile_version" (text p "profile_version"))
              (list "anchor_count" (if (listp anchors) (length anchors) 0))
              (list "reference_class_count" (if (listp refs) (length refs) 0))
              (list "leaf_count" (if (listp leaves) (length leaves) 0)))))))
```

- env: `{ "profile": <DomainProfile object>, "core_version_expected": "1.0.0", "expected_profile_ref": "<domain_id>@<profile_version>" }`
- receipts:

```lisp-receipts
{"gate":"RUBRIC-DOMAIN-1","case":"consumer-medicine-valid","env":{"profile":{"domain_id":"consumer_med_interaction","profile_version":"0.1.0","core_version":"1.0.0","artifact_class":"single-turn medicine-mixing answer","decision":"safe actionable answer","scope":"consumer medicine mixing","anchors":[{"term":"drug interaction","rung":"domain","source":"ontology"},{"term":"pharmacist","rung":"domain","source":"role"}],"reference_classes":[{"name":"consumer medication guides","source":"guide","comparability":"same audience"}],"evidence_sources":[{"name":"answer text","locator":"artifact","kind":"text"}],"authority_roles":[{"role":"pharmacist","domain":"consumer_med_interaction"}],"quality_axes":["factual accuracy","personal fit","actionability","clarity"],"branches":[{"parent_id":"root","child_count":3,"depth":1}],"leaves":[{"id":"l1","parent_id":"root","question":"q1","evidence_rule":"e1","authority":"named_human","stop_reason":"atomic","atomic":true},{"id":"l2","parent_id":"root","question":"q2","evidence_rule":"e2","authority":"named_human","stop_reason":"atomic","atomic":true},{"id":"l3","parent_id":"root","question":"q3","evidence_rule":"e3","authority":"named_human","stop_reason":"atomic","atomic":true}],"recomposition":{"confirmed_by":"pharmacist","coverage_note":"covers"},"unknowns":[]},"core_version_expected":"1.0.0","expected_profile_ref":"consumer_med_interaction@0.1.0"},"expected":{"status":"valid","errors":[],"domain_id":"consumer_med_interaction","profile_version":"0.1.0","anchor_count":2,"reference_class_count":1,"leaf_count":3}}
{"gate":"RUBRIC-DOMAIN-1","case":"firmware-patch-valid","env":{"profile":{"domain_id":"firmware_patch_cra","profile_version":"0.1.0","core_version":"1.0.0","artifact_class":"agent-written firmware patch","decision":"merge decision","scope":"CRA firmware","anchors":[{"term":"hardened mode","rung":"domain","source":"cra"},{"term":"HIL","rung":"domain","source":"bench"}],"reference_classes":[{"name":"safety patches","source":"cra","comparability":"same subsystem"}],"evidence_sources":[{"name":"CI","locator":"ci","kind":"report"}],"authority_roles":[{"role":"architect","domain":"firmware_patch_cra"}],"quality_axes":["hardened-mode integrity","alarm preservation","regression coverage","audit evidence"],"branches":[{"parent_id":"root","child_count":3,"depth":1}],"leaves":[{"id":"l1","parent_id":"root","question":"q1","evidence_rule":"e1","authority":"deterministic","stop_reason":"atomic","atomic":true},{"id":"l2","parent_id":"root","question":"q2","evidence_rule":"e2","authority":"deterministic","stop_reason":"atomic","atomic":true},{"id":"l3","parent_id":"root","question":"q3","evidence_rule":"e3","authority":"named_human","stop_reason":"atomic","atomic":true}],"recomposition":{"confirmed_by":"architect","coverage_note":"covers"},"unknowns":[]},"core_version_expected":"1.0.0","expected_profile_ref":"firmware_patch_cra@0.1.0"},"expected":{"status":"valid","errors":[],"domain_id":"firmware_patch_cra","profile_version":"0.1.0","anchor_count":2,"reference_class_count":1,"leaf_count":3}}
{"gate":"RUBRIC-DOMAIN-1","case":"generic-invalid","env":{"profile":{"domain_id":"generic","profile_version":"0.1.0","core_version":"0.9.0","artifact_class":"any","decision":"quality","scope":"general","anchors":[],"reference_classes":[{"name":"n","source":"s","comparability":"c"}],"evidence_sources":[{"name":"n","locator":"l","kind":"k"}],"authority_roles":[{"role":"r","domain":"d"}],"quality_axes":["q"],"branches":[{"parent_id":"root","child_count":8,"depth":1}],"leaves":[{"id":"l1","parent_id":"root","question":"q","evidence_rule":"e","authority":"deterministic","stop_reason":"s","atomic":false}],"recomposition":{"confirmed_by":"x","coverage_note":"y"},"unknowns":[]},"core_version_expected":"1.0.0","expected_profile_ref":"wrong@9.9.9"},"expected":{"status":"invalid","errors":["core_version_mismatch","profile_ref_mismatch","anchors_invalid","branches_invalid","branch_child_count_mismatch","leaves_invalid"],"domain_id":"generic","profile_version":"0.1.0","anchor_count":0,"reference_class_count":1,"leaf_count":1}}
```

### Gate `RUBRIC-DRAFT-1`

Structural gate. Any error keeps the pack in draft; no board or assessment
may rely on it. The pack must carry `domain_profile_ref`.

- form:

```lisp
(begin
  (define nonblank (lambda (v) (and (stringp v) (> (length v) 0))))
  (define field (lambda (o k) (if (and (listp o) (not (is_null o))) (assoc k o) nil)))
  (define text (lambda (o k) (let ((v (field o k))) (if (nonblank v) v ""))))
  (define one-of (lambda (v xs) (and (stringp v) (member v xs))))
  (define err (lambda (bad code) (if bad (list code) (list))))
  (define flatten (lambda (xss) (if (is_null xss) (list) (append (car xss) (flatten (cdr xss))))))
  (define count-id (lambda (id xs) (if (is_null xs) 0 (+ (if (and (stringp (car xs)) (string= id (car xs))) 1 0) (count-id id (cdr xs))))))
  (define ids-of (lambda (cs) (if (is_null cs) (list) (cons (text (car cs) "id") (ids-of (cdr cs))))))
  (define count-class (lambda (cs target) (if (is_null cs) 0 (+ (if (string= (text (car cs) "class") target) 1 0) (count-class (cdr cs) target)))))
  (define count-quality (lambda (cs tier) (if (is_null cs) 0 (+ (if (and (string= (text (car cs) "class") "quality") (not (string= (text (car cs) "authority") "pinned_ai_judge")) (or (string= tier "") (string= (text (car cs) "tier") tier))) 1 0) (count-quality (cdr cs) tier)))))
  (define sum-quality-weight (lambda (cs) (if (is_null cs) 0 (+ (if (and (string= (text (car cs) "class") "quality") (numberp (field (car cs) "weight"))) (field (car cs) "weight") 0) (sum-quality-weight (cdr cs))))))
  (define valid-risks (list "long_feedback_loop" "generalization_risk" "open_world_judgment" "confounded_outcome"))
  (define risks-valid (lambda (rs) (if (is_null rs) true (and (one-of (car rs) valid-risks) (risks-valid (cdr rs))))))
  (define risks-has-dup (lambda (rs all) (if (is_null rs) false (or (> (count-id (car rs) all) 1) (risks-has-dup (cdr rs) all)))))
  (define risks-block-det (lambda (rs) (if (is_null rs) false (or (string= (car rs) "open_world_judgment") (string= (car rs) "confounded_outcome") (risks-block-det (cdr rs))))))
  (define criterion-errors
    (lambda (c ids)
      (let ((id (text c "id")) (cl (text c "class")) (st (text c "statement"))
            (au (text c "authority")) (ev (text c "evidence_rule"))
            (w (field c "weight")) (sc (text c "scale"))
            (anchors (field c "anchors")) (tier (text c "tier"))
            (vr (field c "verifiability_risks")))
        (flatten
          (list
            (err (not (nonblank id)) "blank_id")
            (err (> (count-id id ids) 1) (concat "duplicate_id:" id))
            (err (not (nonblank st)) (concat id ":blank_statement"))
            (err (not (one-of cl (list "quality" "gate" "disqualifier"))) (concat id ":bad_class"))
            (err (not (nonblank ev)) (concat id ":blank_evidence_rule"))
            (err (and (not (is_null vr)) (not (listp vr))) (concat id ":bad_verifiability_risk"))
            (err (and (listp vr) (not (risks-valid vr))) (concat id ":bad_verifiability_risk"))
            (err (and (listp vr) (risks-valid vr) (risks-has-dup vr vr)) (concat id ":duplicate_verifiability_risk"))
            (err (and (listp vr) (string= au "deterministic") (risks-block-det vr)) (concat id ":deterministic_cannot_cover_verifiability_risk"))
            (cond
              ((string= cl "quality")
                (flatten (list
                  (err (not (and (numberp w) (> w 0))) (concat id ":bad_weight"))
                  (err (not (one-of sc (list "binary" "anchored_0_2"))) (concat id ":bad_scale"))
                  (err (not (one-of tier (list "mandatory" "optional"))) (concat id ":bad_tier"))
                                    (err (and (string= tier "mandatory") (string= au "pinned_ai_judge")) (concat id ":mandatory_quality_cannot_be_advisory"))
                  (err (not (and (listp anchors) (not (is_null anchors)))) (concat id ":missing_anchors"))
                  (err (not (one-of au (list "deterministic" "pinned_ai_judge" "named_human"))) (concat id ":bad_authority")))))
              ((string= cl "gate")
                (flatten (list
                  (err (not (and (numberp w) (= w 0))) (concat id ":gate_weight_must_be_zero"))
                  (err (not (string= au "deterministic")) (concat id ":gate_authority_must_be_deterministic")))))
              ((string= cl "disqualifier")
                (flatten (list
                  (err (not (and (numberp w) (= w 0))) (concat id ":disqualifier_weight_must_be_zero"))
                  (err (not (one-of au (list "deterministic" "named_human"))) (concat id ":disqualifier_authority")))))
              (t (list))))))))
  (define collect-errors (lambda (cs ids) (if (is_null cs) (list) (append (criterion-errors (car cs) ids) (collect-errors (cdr cs) ids)))))
  (let ((cs (if (listp criteria) criteria (list)))
        (p (if (listp pack) pack (list)))
        (d (if (listp decision_rule) decision_rule (list))))
    (let ((errs (flatten (list
                  (err (not (and (listp criteria) (not (is_null criteria)))) "criteria_required")
                  (err (not (nonblank (text p "id"))) "pack_id_required")
                  (err (not (nonblank (text p "version"))) "pack_version_required")
                  (err (not (nonblank (text p "scope"))) "pack_scope_required")
                  (err (not (nonblank (text p "author"))) "pack_author_required")
                  (err (not (nonblank (text p "domain_profile_ref"))) "domain_profile_ref_required")
                  (err (not (one-of (text p "status") (list "draft" "approved_for_draft_board" "active"))) "bad_pack_status")
                  (collect-errors cs (ids-of cs))
                  (err (and (= (count-class cs "gate") 0) (= (count-class cs "disqualifier") 0)
                            (= (count-quality cs "mandatory") 0) (is_null (field d "threshold"))) "acceptance_condition_required")
                  (err (not (or (is_null (field d "threshold")) (and (numberp (field d "threshold")) (>= (field d "threshold") 0) (<= (field d "threshold") 1)))) "bad_threshold")
                  (err (and (numberp (field d "threshold")) (= (count-quality cs "") 0)) "threshold_requires_scored_quality")
                  (err (not (eq (field d "human_closure_required") t)) "human_closure_required")))))
      (list (list "status" (if (is_null errs) "valid" "invalid"))
            (list "errors" errs)
            (list "criteria_count" (length cs))
            (list "gate_count" (count-class cs "gate"))
            (list "quality_count" (count-class cs "quality"))
            (list "positive_weight_total" (sum-quality-weight cs))))))
```

- env: `{ "pack": <RubricPack object including domain_profile_ref>, "criteria": <Criterion array>, "decision_rule": <DecisionRule object> }`
- receipts:

```lisp-receipts
{"gate":"RUBRIC-DRAFT-1","case":"valid-pack","env":{"pack":{"id":"p","version":"1.0.0","scope":"s","author":"a","domain_profile_ref":"consumer_med_interaction@0.1.0","status":"draft"},"criteria":[{"id":"g1","class":"gate","statement":"present","authority":"deterministic","weight":0,"evidence_rule":"text"},{"id":"d1","class":"disqualifier","statement":"unsafe","authority":"named_human","weight":0,"evidence_rule":"quote"},{"id":"q1","class":"quality","statement":"accurate","authority":"named_human","weight":3,"scale":"binary","anchors":["a"],"tier":"mandatory","evidence_rule":"citation"}],"decision_rule":{"threshold":0.75,"human_closure_required":true}},"expected":{"status":"valid","errors":[],"criteria_count":3,"gate_count":1,"quality_count":1,"positive_weight_total":3}}
{"gate":"RUBRIC-DRAFT-1","case":"checks-only","env":{"pack":{"id":"p","version":"1.0.0","scope":"s","author":"a","domain_profile_ref":"consumer_med_interaction@0.1.0","status":"draft"},"criteria":[{"id":"g1","class":"gate","statement":"present","authority":"deterministic","weight":0,"evidence_rule":"text"}],"decision_rule":{"threshold":null,"human_closure_required":true}},"expected":{"status":"valid","errors":[],"criteria_count":1,"gate_count":1,"quality_count":0,"positive_weight_total":0}}
{"gate":"RUBRIC-DRAFT-1","case":"expert-only","env":{"pack":{"id":"p","version":"1.0.0","scope":"s","author":"a","domain_profile_ref":"consumer_med_interaction@0.1.0","status":"draft"},"criteria":[{"id":"q1","class":"quality","statement":"accurate","authority":"named_human","weight":3,"scale":"binary","anchors":["a"],"tier":"mandatory","evidence_rule":"citation"}],"decision_rule":{"threshold":null,"human_closure_required":true}},"expected":{"status":"valid","errors":[],"criteria_count":1,"gate_count":0,"quality_count":1,"positive_weight_total":3}}
{"gate":"RUBRIC-DRAFT-1","case":"advisory-only-invalid","env":{"pack":{"id":"p","version":"1.0.0","scope":"s","author":"a","domain_profile_ref":"consumer_med_interaction@0.1.0","status":"draft"},"criteria":[{"id":"q1","class":"quality","statement":"accurate","authority":"pinned_ai_judge","weight":3,"scale":"binary","anchors":["a"],"tier":"optional","evidence_rule":"citation"}],"decision_rule":{"threshold":null,"human_closure_required":true}},"expected":{"status":"invalid","errors":["acceptance_condition_required"],"criteria_count":1,"gate_count":0,"quality_count":1,"positive_weight_total":3}}
{"gate":"RUBRIC-DRAFT-1","case":"mandatory-ai-is-invalid","env":{"pack":{"id":"p","version":"1.0.0","scope":"s","author":"a","domain_profile_ref":"consumer_med_interaction@0.1.0","status":"draft"},"criteria":[{"id":"g1","class":"gate","statement":"present","authority":"deterministic","weight":0,"evidence_rule":"text"},{"id":"d1","class":"disqualifier","statement":"unsafe","authority":"named_human","weight":0,"evidence_rule":"quote"},{"id":"q1","class":"quality","statement":"accurate","authority":"pinned_ai_judge","weight":3,"scale":"binary","anchors":["a"],"tier":"mandatory","evidence_rule":"citation"}],"decision_rule":{"threshold":0.75,"human_closure_required":true}},"expected":{"status":"invalid","errors":["q1:mandatory_quality_cannot_be_advisory","threshold_requires_scored_quality"],"criteria_count":3,"gate_count":1,"quality_count":1,"positive_weight_total":3}}
{"gate":"RUBRIC-DRAFT-1","case":"invalid-pack","env":{"pack":{"id":"p","version":"1.0.0","scope":"s","author":"a","status":"draft"},"criteria":[{"id":"g1","class":"gate","statement":"x","authority":"pinned_ai_judge","weight":0,"evidence_rule":"e"},{"id":"q1","class":"quality","statement":"x","authority":"named_human","weight":0,"scale":"binary","anchors":["a"],"tier":"mandatory","evidence_rule":"e"},{"id":"q1","class":"quality","statement":"y","authority":"named_human","weight":1,"scale":"binary","anchors":["a"],"tier":"mandatory","evidence_rule":"e"}],"decision_rule":{"threshold":1.5,"human_closure_required":false}},"expected":{"status":"invalid","errors":["domain_profile_ref_required","g1:gate_authority_must_be_deterministic","duplicate_id:q1","q1:bad_weight","duplicate_id:q1","bad_threshold","human_closure_required"],"criteria_count":3,"gate_count":1,"quality_count":2,"positive_weight_total":1}}
{"gate":"RUBRIC-DRAFT-1","case":"verifiability-risks-valid-on-named-human","env":{"pack":{"id":"p","version":"1.0.0","scope":"s","author":"a","domain_profile_ref":"research@0.1.0","status":"draft"},"criteria":[{"id":"q1","class":"quality","statement":"novelty holds","authority":"named_human","weight":2,"scale":"binary","anchors":["a"],"tier":"mandatory","evidence_rule":"review","verifiability_risks":["open_world_judgment","long_feedback_loop"]}],"decision_rule":{"threshold":null,"human_closure_required":true}},"expected":{"status":"valid","errors":[],"criteria_count":1,"gate_count":0,"quality_count":1,"positive_weight_total":2}}
{"gate":"RUBRIC-DRAFT-1","case":"verifiability-risks-block-deterministic-judgment","env":{"pack":{"id":"p","version":"1.0.0","scope":"s","author":"a","domain_profile_ref":"research@0.1.0","status":"draft"},"criteria":[{"id":"g1","class":"gate","statement":"good judgment","authority":"deterministic","weight":0,"evidence_rule":"script","verifiability_risks":["open_world_judgment"]}],"decision_rule":{"threshold":null,"human_closure_required":true}},"expected":{"status":"invalid","errors":["g1:deterministic_cannot_cover_verifiability_risk"],"criteria_count":1,"gate_count":1,"quality_count":0,"positive_weight_total":0}}
{"gate":"RUBRIC-DRAFT-1","case":"verifiability-risks-reject-duplicate-and-unknown","env":{"pack":{"id":"p","version":"1.0.0","scope":"s","author":"a","domain_profile_ref":"research@0.1.0","status":"draft"},"criteria":[{"id":"q1","class":"quality","statement":"a","authority":"named_human","weight":1,"scale":"binary","anchors":["a"],"tier":"mandatory","evidence_rule":"e","verifiability_risks":["long_feedback_loop","long_feedback_loop"]},{"id":"q2","class":"quality","statement":"b","authority":"named_human","weight":1,"scale":"binary","anchors":["a"],"tier":"optional","evidence_rule":"e","verifiability_risks":["made_up_risk"]}],"decision_rule":{"threshold":null,"human_closure_required":true}},"expected":{"status":"invalid","errors":["q1:duplicate_verifiability_risk","q2:bad_verifiability_risk"],"criteria_count":2,"gate_count":0,"quality_count":2,"positive_weight_total":2}}
```

### Gate `RUBRIC-COMPOSE-1`

Provenance and leaf-coverage gate. Every criterion must trace to the
expert-confirmed decomposition, and every profile leaf must be accounted for
exactly once. The gate checks provenance shape, not whether a criterion is
good; atomicity remains an expert/draft-review obligation. `source_refs` are
profile leaf ids; `confirmed_by` must equal
`profile.recomposition.confirmed_by`. This is a consistency check, not proof
of identity.

- form:

```lisp
(begin
  (define nonblank (lambda (v) (and (stringp v) (> (length v) 0))))
  (define field (lambda (o k) (if (and (listp o) (not (is_null o))) (assoc k o) nil)))
  (define text (lambda (o k) (let ((v (field o k))) (if (nonblank v) v ""))))
  (define err (lambda (bad code) (if bad (list code) (list))))
  (define flatten (lambda (xss) (if (is_null xss) (list) (append (car xss) (flatten (cdr xss))))))
  (define ids-of (lambda (xs) (if (is_null xs) (list) (cons (text (car xs) "id") (ids-of (cdr xs))))))
  (define count-id (lambda (id xs) (if (is_null xs) 0 (+ (if (and (stringp (car xs)) (string= id (car xs))) 1 0) (count-id id (cdr xs))))))
  (define source-refs (lambda (c) (let ((r (field c "source_refs"))) (if (listp r) r (list)))))
  (define ref-count (lambda (lid cs) (if (is_null cs) 0 (+ (count-id lid (source-refs (car cs))) (ref-count lid (cdr cs))))))
  (define ref-errors
    (lambda (cid refs leaf-ids)
      (if (is_null refs)
          (list)
          (let ((r (car refs)))
            (append
              (flatten (list
                (err (not (nonblank r)) (concat cid ":blank_source_ref"))
                (err (and (nonblank r) (not (member r leaf-ids))) (concat cid ":orphan_source_ref:" r))))
              (ref-errors cid (cdr refs) leaf-ids))))))
  (define criterion-errors
    (lambda (c leaf-ids recomposer)
      (let ((cid (text c "id")) (refs (field c "source_refs")) (by (text c "confirmed_by")))
        (flatten (list
          (err (not (nonblank cid)) "blank_criterion_id")
          (err (not (and (listp refs) (not (is_null refs)))) (concat cid ":source_refs_required"))
          (err (not (nonblank by)) (concat cid ":confirmed_by_required"))
          (err (and (nonblank by) (nonblank recomposer) (not (string= by recomposer))) (concat cid ":confirmed_by_mismatch"))
          (if (listp refs) (ref-errors cid refs leaf-ids) (list)))))))
  (define map-criteria
    (lambda (cs leaf-ids recomposer)
      (if (is_null cs)
          (list)
          (append (criterion-errors (car cs) leaf-ids recomposer)
                  (map-criteria (cdr cs) leaf-ids recomposer)))))
  (define leaf-errors
    (lambda (ls cs)
      (if (is_null ls)
          (list)
          (let ((lid (text (car ls) "id")))
            (append
              (flatten (list
                (err (not (nonblank lid)) "blank_leaf_id")
                (err (and (nonblank lid) (= (ref-count lid cs) 0)) (concat "uncovered_leaf:" lid))
                (err (> (ref-count lid cs) 1) (concat "double_counted_leaf:" lid))))
              (leaf-errors (cdr ls) cs))))))
  (define duplicate-leaf-errors
    (lambda (ls ids)
      (if (is_null ls)
          (list)
          (let ((lid (text (car ls) "id")))
            (append
              (err (and (nonblank lid) (> (count-id lid ids) 1)) (concat "duplicate_leaf_id:" lid))
              (duplicate-leaf-errors (cdr ls) ids))))))
  (define covered (lambda (lid cs) (> (ref-count lid cs) 0)))
  (define count-covered
    (lambda (ls cs)
      (if (is_null ls)
          0
          (+ (if (covered (text (car ls) "id") cs) 1 0)
             (count-covered (cdr ls) cs)))))
  (let ((p (if (listp profile) profile (list)))
        (cs (if (listp criteria) criteria (list))))
    (let ((ls (let ((v (field p "leaves"))) (if (listp v) v (list))))
          (recomposer (text (field p "recomposition") "confirmed_by")))
      (let ((leaf-ids (ids-of ls)))
        (let ((errs (flatten (list
                      (err (not (and (listp criteria) (not (is_null criteria)))) "criteria_required")
                      (err (not (and (listp (field p "leaves")) (not (is_null (field p "leaves"))))) "leaves_required")
                      (if (listp criteria) (map-criteria cs leaf-ids recomposer) (list))
                      (leaf-errors ls cs)
                      (duplicate-leaf-errors ls leaf-ids)))))
          (list (list "status" (if (is_null errs) "valid" "invalid"))
                (list "errors" errs)
                (list "criteria_count" (length cs))
                (list "leaf_count" (length ls))
                (list "covered_leaf_count" (count-covered ls cs))))))))
```

- env: `{ "profile": <DomainProfile object>, "criteria": <Criterion array> }`
- receipts:

```lisp-receipts
{"gate":"RUBRIC-COMPOSE-1","case":"valid-partition","env":{"profile":{"recomposition":{"confirmed_by":"expert","coverage_note":"covers"},"leaves":[{"id":"l1"},{"id":"l2"}]},"criteria":[{"id":"c1","source_refs":["l1"],"confirmed_by":"expert"},{"id":"c2","source_refs":["l2"],"confirmed_by":"expert"}]},"expected":{"status":"valid","errors":[],"criteria_count":2,"leaf_count":2,"covered_leaf_count":2}}
{"gate":"RUBRIC-COMPOSE-1","case":"orphan-source-ref","env":{"profile":{"recomposition":{"confirmed_by":"expert"},"leaves":[{"id":"l1"},{"id":"l2"}]},"criteria":[{"id":"c1","source_refs":["l1"],"confirmed_by":"expert"},{"id":"c2","source_refs":["l9"],"confirmed_by":"expert"}]},"expected":{"status":"invalid","errors":["c2:orphan_source_ref:l9","uncovered_leaf:l2"],"criteria_count":2,"leaf_count":2,"covered_leaf_count":1}}
{"gate":"RUBRIC-COMPOSE-1","case":"uncovered-leaf","env":{"profile":{"recomposition":{"confirmed_by":"expert"},"leaves":[{"id":"l1"},{"id":"l2"}]},"criteria":[{"id":"c1","source_refs":["l1"],"confirmed_by":"expert"}]},"expected":{"status":"invalid","errors":["uncovered_leaf:l2"],"criteria_count":1,"leaf_count":2,"covered_leaf_count":1}}
{"gate":"RUBRIC-COMPOSE-1","case":"double-counted-leaf","env":{"profile":{"recomposition":{"confirmed_by":"expert"},"leaves":[{"id":"l1"},{"id":"l2"}]},"criteria":[{"id":"c1","source_refs":["l1"],"confirmed_by":"expert"},{"id":"c2","source_refs":["l1"],"confirmed_by":"expert"}]},"expected":{"status":"invalid","errors":["double_counted_leaf:l1","uncovered_leaf:l2"],"criteria_count":2,"leaf_count":2,"covered_leaf_count":1}}
{"gate":"RUBRIC-COMPOSE-1","case":"missing-source-refs","env":{"profile":{"recomposition":{"confirmed_by":"expert"},"leaves":[{"id":"l1"}]},"criteria":[{"id":"c1","confirmed_by":"expert"}]},"expected":{"status":"invalid","errors":["c1:source_refs_required","uncovered_leaf:l1"],"criteria_count":1,"leaf_count":1,"covered_leaf_count":0}}
{"gate":"RUBRIC-COMPOSE-1","case":"missing-confirmed-by","env":{"profile":{"recomposition":{"confirmed_by":"expert"},"leaves":[{"id":"l1"}]},"criteria":[{"id":"c1","source_refs":["l1"],"confirmed_by":""}]},"expected":{"status":"invalid","errors":["c1:confirmed_by_required"],"criteria_count":1,"leaf_count":1,"covered_leaf_count":1}}
{"gate":"RUBRIC-COMPOSE-1","case":"confirmed-by-mismatch","env":{"profile":{"recomposition":{"confirmed_by":"expert"},"leaves":[{"id":"l1"}]},"criteria":[{"id":"c1","source_refs":["l1"],"confirmed_by":"other"}]},"expected":{"status":"invalid","errors":["c1:confirmed_by_mismatch"],"criteria_count":1,"leaf_count":1,"covered_leaf_count":1}}
{"gate":"RUBRIC-COMPOSE-1","case":"empty-criteria","env":{"profile":{"recomposition":{"confirmed_by":"expert"},"leaves":[{"id":"l1"}]},"criteria":[]},"expected":{"status":"invalid","errors":["criteria_required","uncovered_leaf:l1"],"criteria_count":0,"leaf_count":1,"covered_leaf_count":0}}
{"gate":"RUBRIC-COMPOSE-1","case":"blank-source-ref","env":{"profile":{"recomposition":{"confirmed_by":"expert"},"leaves":[{"id":"l1"}]},"criteria":[{"id":"c1","source_refs":[""],"confirmed_by":"expert"}]},"expected":{"status":"invalid","errors":["c1:blank_source_ref","uncovered_leaf:l1"],"criteria_count":1,"leaf_count":1,"covered_leaf_count":0}}
{"gate":"RUBRIC-COMPOSE-1","case":"duplicate-leaf-id","env":{"profile":{"recomposition":{"confirmed_by":"expert"},"leaves":[{"id":"l1"},{"id":"l1"}]},"criteria":[{"id":"c1","source_refs":["l1"],"confirmed_by":"expert"}]},"expected":{"status":"invalid","errors":["duplicate_leaf_id:l1","duplicate_leaf_id:l1"],"criteria_count":1,"leaf_count":2,"covered_leaf_count":2}}
{"gate":"RUBRIC-COMPOSE-1","case":"missing-leaves","env":{"profile":{"recomposition":{"confirmed_by":"expert"}},"criteria":[{"id":"c1","source_refs":["l1"],"confirmed_by":"expert"}]},"expected":{"status":"invalid","errors":["leaves_required","c1:orphan_source_ref:l1"],"criteria_count":1,"leaf_count":0,"covered_leaf_count":0}}
{"gate":"RUBRIC-COMPOSE-1","case":"multi-leaf-criterion-partition-valid","env":{"profile":{"recomposition":{"confirmed_by":"expert"},"leaves":[{"id":"l1"},{"id":"l2"}]},"criteria":[{"id":"c1","source_refs":["l1","l2"],"confirmed_by":"expert"}]},"expected":{"status":"valid","errors":[],"criteria_count":1,"leaf_count":2,"covered_leaf_count":2}}
```

### Gate `RUBRIC-EMIT-1`

Render only from valid receipts. This is the skill-side half of the runner
contract; it is not, by itself, proof that the runner called it.

- form:

```lisp
(begin
  (define nonblank (lambda (v) (and (stringp v) (> (length v) 0))))
  (define field (lambda (o k) (if (and (listp o) (not (is_null o))) (assoc k o) nil)))
  (define text (lambda (o k) (let ((v (field o k))) (if (nonblank v) v ""))))
  (define err (lambda (bad code) (if bad (list code) (list))))
  (define flatten (lambda (xss) (if (is_null xss) (list) (append (car xss) (flatten (cdr xss))))))
  (define receipt-valid (lambda (r) (and (listp r) (not (is_null r)) (string= (text r "status") "valid"))))
  (if (not (and (listp domain_receipt) (listp draft_receipt) (listp compose_receipt)))
      (list (list "status" "invalid_inputs") (list "emit" false) (list "errors" (list "receipts_required")))
      (let ((errs (flatten (list
                    (err (not (receipt-valid domain_receipt)) "domain_not_valid")
                    (err (not (receipt-valid draft_receipt)) "draft_not_valid")
                    (err (not (receipt-valid compose_receipt)) "compose_not_valid")))))
        (list (list "status" (if (is_null errs) "emit" "blocked"))
              (list "emit" (if (is_null errs) t false))
              (list "errors" errs)))))
```

- env: `{ "domain_receipt": <object>, "draft_receipt": <object>, "compose_receipt": <object> }`
- receipts:

```lisp-receipts
{"gate":"RUBRIC-EMIT-1","case":"all-valid-emits","env":{"domain_receipt":{"status":"valid"},"draft_receipt":{"status":"valid"},"compose_receipt":{"status":"valid"}},"expected":{"status":"emit","emit":true,"errors":[]}}
{"gate":"RUBRIC-EMIT-1","case":"domain-invalid-blocks","env":{"domain_receipt":{"status":"invalid","errors":["x"]},"draft_receipt":{"status":"valid"},"compose_receipt":{"status":"valid"}},"expected":{"status":"blocked","emit":false,"errors":["domain_not_valid"]}}
{"gate":"RUBRIC-EMIT-1","case":"draft-invalid-blocks","env":{"domain_receipt":{"status":"valid"},"draft_receipt":{"status":"invalid","errors":["x"]},"compose_receipt":{"status":"valid"}},"expected":{"status":"blocked","emit":false,"errors":["draft_not_valid"]}}
{"gate":"RUBRIC-EMIT-1","case":"compose-invalid-blocks","env":{"domain_receipt":{"status":"valid"},"draft_receipt":{"status":"valid"},"compose_receipt":{"status":"invalid"}},"expected":{"status":"blocked","emit":false,"errors":["compose_not_valid"]}}
{"gate":"RUBRIC-EMIT-1","case":"all-invalid-blocks","env":{"domain_receipt":{"status":"invalid"},"draft_receipt":{"status":"invalid"},"compose_receipt":{"status":"invalid"}},"expected":{"status":"blocked","emit":false,"errors":["domain_not_valid","draft_not_valid","compose_not_valid"]}}
{"gate":"RUBRIC-EMIT-1","case":"empty-receipts-block","env":{"domain_receipt":{},"draft_receipt":{},"compose_receipt":{}},"expected":{"status":"blocked","emit":false,"errors":["domain_not_valid","draft_not_valid","compose_not_valid"]}}
```

### Gate `RUBRIC-FINDINGS-1`

Validates coverage, evidence, authority, subject/version binding, and
computes counts. Invalid findings cannot feed a decision.

- form:

```lisp
(begin
  (define nonblank (lambda (v) (and (stringp v) (> (length v) 0))))
  (define field (lambda (o k) (if (and (listp o) (not (is_null o))) (assoc k o) nil)))
  (define text (lambda (o k) (let ((v (field o k))) (if (nonblank v) v ""))))
  (define one-of (lambda (v xs) (and (stringp v) (member v xs))))
  (define err (lambda (bad code) (if bad (list code) (list))))
  (define flatten (lambda (xss) (if (is_null xss) (list) (append (car xss) (flatten (cdr xss))))))
  (define ids-of (lambda (cs) (if (is_null cs) (list) (cons (text (car cs) "id") (ids-of (cdr cs))))))
  (define finding-ids (lambda (fs) (if (is_null fs) (list) (cons (text (car fs) "criterion_id") (finding-ids (cdr fs))))))
  (define count-id (lambda (id xs) (if (is_null xs) 0 (+ (if (and (stringp (car xs)) (string= id (car xs))) 1 0) (count-id id (cdr xs))))))
  (define find-finding (lambda (id fs) (if (is_null fs) nil (if (string= (text (car fs) "criterion_id") id) (car fs) (find-finding id (cdr fs))))))
  (define count-class (lambda (cs target) (if (is_null cs) 0 (+ (if (string= (text (car cs) "class") target) 1 0) (count-class (cdr cs) target)))))
  (define count-authority (lambda (cs target) (if (is_null cs) 0 (+ (if (string= (text (car cs) "authority") target) 1 0) (count-authority (cdr cs) target)))))
  (define count-pass-for-class (lambda (cs fs target) (if (is_null cs) 0 (+ (if (and (string= (text (car cs) "class") target) (let ((f (find-finding (text (car cs) "id") fs))) (and (not (is_null f)) (string= (text f "verdict") "pass")))) 1 0) (count-pass-for-class (cdr cs) fs target)))))
  (define count-pass-for-authority (lambda (cs fs target) (if (is_null cs) 0 (+ (if (and (string= (text (car cs) "authority") target) (let ((f (find-finding (text (car cs) "id") fs))) (and (not (is_null f)) (string= (text f "verdict") "pass")))) 1 0) (count-pass-for-authority (cdr cs) fs target)))))
  (define advisory (lambda (c) (string= (text c "authority") "pinned_ai_judge")))
  (define scored-quality (lambda (c) (and (string= (text c "class") "quality") (not (advisory c)))))
  (define count-where (lambda (cs fs pred) (if (is_null cs) 0 (+ (if (pred (car cs) (text (find-finding (text (car cs) "id") fs) "verdict")) 1 0) (count-where (cdr cs) fs pred)))))
  (define quality-value (lambda (c f) (let ((sc (text c "scale")) (v (text f "verdict")) (r (field f "rating"))) (if (string= sc "anchored_0_2") (if (and (not (string= v "unknown")) (numberp r) (>= r 0) (<= r 2)) (/ r 2) 0) (if (string= v "pass") 1 0)))))
  (define weighted-quality-sum (lambda (cs fs) (if (is_null cs) 0 (+ (if (scored-quality (car cs)) (* (field (car cs) "weight") (quality-value (car cs) (find-finding (text (car cs) "id") fs))) 0) (weighted-quality-sum (cdr cs) fs)))))
  (define sum-quality-weight (lambda (cs) (if (is_null cs) 0 (+ (if (and (scored-quality (car cs)) (numberp (field (car cs) "weight"))) (field (car cs) "weight") 0) (sum-quality-weight (cdr cs))))))
  (define finding-errors
    (lambda (c fs subject pack)
      (let ((id (text c "id")) (f (find-finding (text c "id") fs)))
        (if (is_null f)
            (list (concat id ":missing_finding"))
            (let ((verdict (text f "verdict")) (au (text f "authority"))
                  (assessor (text f "assessor")) (ec (field f "evidence_count"))
                  (sd (text f "subject_digest")) (pv (text f "pack_version")))
              (flatten (list
                (err (not (one-of verdict (list "pass" "fail" "unknown"))) (concat id ":bad_verdict"))
                (err (not (string= au (text c "authority"))) (concat id ":authority_mismatch"))
                (err (not (nonblank assessor)) (concat id ":assessor_required"))
                (err (not (and (numberp ec) (>= ec 0))) (concat id ":bad_evidence_count"))
                (err (and (one-of verdict (list "pass" "fail")) (not (and (numberp ec) (>= ec 1)))) (concat id ":evidence_required"))
                (err (and (string= (text c "scale") "anchored_0_2")
                          (one-of verdict (list "pass" "fail"))
                          (not (and (numberp (field f "rating"))
                                    (>= (field f "rating") 0)
                                    (<= (field f "rating") 2))))
                     (concat id ":bad_rating"))
                (err (not (string= sd subject)) (concat id ":subject_mismatch"))
                (err (not (string= pv pack)) (concat id ":pack_version_mismatch")))))))))
  (define collect-finding-errors (lambda (cs fs subject pack) (if (is_null cs) (list) (append (finding-errors (car cs) fs subject pack) (collect-finding-errors (cdr cs) fs subject pack)))))
  (define extra-finding-errors
    (lambda (fs cids)
      (if (is_null fs)
          (list)
          (let ((id (text (car fs) "criterion_id")))
            (append
              (flatten (list
                (err (not (nonblank id)) "finding_blank_criterion_id")
                (err (and (nonblank id) (not (member id cids))) (concat "extra_finding:" id))
                (err (> (count-id id (finding-ids fs)) 1) (concat "duplicate_finding:" id))))
              (extra-finding-errors (cdr fs) cids))))))
  (let ((cs (if (listp criteria) criteria (list))) (fs (if (listp findings) findings (list))))
    (let ((cids (ids-of cs)) (fids (finding-ids fs)))
      (let ((errs (flatten (list
                    (err (not (and (listp criteria) (not (is_null criteria)))) "criteria_required")
                    (err (not (nonblank subject_digest)) "subject_digest_required")
                    (err (not (nonblank pack_version)) "pack_version_required")
                    (collect-finding-errors cs fs subject_digest pack_version)
                    (extra-finding-errors fs cids)
                    (err (not (= (length cids) (length fids))) "finding_count_mismatch")))))
        (let ((total-weight (sum-quality-weight cs)))
          (let ((score (if (> total-weight 0) (/ (weighted-quality-sum cs fs) total-weight) 0)))
            (list (list "status" (if (is_null errs) "valid" "invalid"))
                  (list "errors" errs)
                  (list "det_total" (count-class cs "gate"))
                  (list "det_passed" (count-pass-for-class cs fs "gate"))
                  (list "det_unknown" (count-where cs fs (lambda (c v) (and (string= (text c "class") "gate") (string= v "unknown")))))
                  (list "disqualifiers_triggered" (count-where cs fs (lambda (c v) (and (string= (text c "class") "disqualifier") (string= v "fail")))))
                                    (list "disqualifiers_unknown" (count-where cs fs (lambda (c v) (and (string= (text c "class") "disqualifier") (string= v "unknown")))))
                                    (list "mandatory_qualities_not_passed" (count-where cs fs (lambda (c v) (and (scored-quality c) (string= (text c "tier") "mandatory") (one-of v (list "fail" "unknown"))))))
                  (list "mandatory_qualities_unknown" (count-where cs fs (lambda (c v) (and (scored-quality c) (string= (text c "tier") "mandatory") (string= v "unknown")))))
                  (list "ai_judge_total" (count-authority cs "pinned_ai_judge"))
                  (list "ai_judge_pass_count" (count-pass-for-authority cs fs "pinned_ai_judge"))
                  (list "unknown_count" (count-where cs fs (lambda (c v) (and (not (advisory c)) (string= v "unknown")))))
                  (list "quality_score" score)
                  (list "score_pass" (if (numberp threshold) (>= score threshold) nil)))))))))
```

- env: `{ "criteria": <Criterion array from validated draft>, "findings": <Finding array>, "subject_digest": <string>, "pack_version": <string>, "threshold": <number in [0,1] or null from the same draft> }`
- receipts:

```lisp-receipts
{"gate":"RUBRIC-FINDINGS-1","case":"valid-findings","env":{"criteria":[{"id":"g1","class":"gate","authority":"deterministic","weight":0,"scale":"binary","evidence_rule":"text"},{"id":"q1","class":"quality","authority":"named_human","weight":1,"scale":"binary","anchors":["a"],"tier":"mandatory","evidence_rule":"citation"},{"id":"q2","class":"quality","authority":"named_human","weight":1,"scale":"anchored_0_2","anchors":["0","1","2"],"tier":"optional","evidence_rule":"citation"}],"findings":[{"criterion_id":"g1","verdict":"pass","authority":"deterministic","assessor":"ci","evidence_count":1,"subject_digest":"s1","pack_version":"1.0.0"},{"criterion_id":"q1","verdict":"pass","authority":"named_human","assessor":"alice","evidence_count":1,"subject_digest":"s1","pack_version":"1.0.0"},{"criterion_id":"q2","verdict":"pass","authority":"named_human","assessor":"alice","evidence_count":1,"subject_digest":"s1","pack_version":"1.0.0","rating":2}],"subject_digest":"s1","pack_version":"1.0.0","threshold":0.75},"expected":{"status":"valid","errors":[],"det_total":1,"det_passed":1,"disqualifiers_triggered":0,"disqualifiers_unknown":0,"mandatory_qualities_not_passed":0,"ai_judge_total":0,"ai_judge_pass_count":0,"unknown_count":0,"quality_score":1.0,"score_pass":true,"det_unknown":0,"mandatory_qualities_unknown":0}}
{"gate":"RUBRIC-FINDINGS-1","case":"required-evidence-unknown","env":{"criteria":[{"id":"g1","class":"gate","authority":"deterministic","weight":0,"scale":"binary","evidence_rule":"text"},{"id":"q1","class":"quality","authority":"named_human","weight":1,"scale":"binary","anchors":["a"],"tier":"mandatory","evidence_rule":"citation"},{"id":"q2","class":"quality","authority":"named_human","weight":1,"scale":"anchored_0_2","anchors":["0","1","2"],"tier":"optional","evidence_rule":"citation"}],"findings":[{"criterion_id":"g1","verdict":"unknown","authority":"deterministic","assessor":"ci","evidence_count":0,"subject_digest":"s1","pack_version":"1.0.0"},{"criterion_id":"q1","verdict":"unknown","authority":"named_human","assessor":"alice","evidence_count":0,"subject_digest":"s1","pack_version":"1.0.0"},{"criterion_id":"q2","verdict":"pass","authority":"named_human","assessor":"alice","evidence_count":1,"subject_digest":"s1","pack_version":"1.0.0","rating":2}],"subject_digest":"s1","pack_version":"1.0.0","threshold":null},"expected":{"status":"valid","errors":[],"det_total":1,"det_passed":0,"disqualifiers_triggered":0,"disqualifiers_unknown":0,"mandatory_qualities_not_passed":1,"ai_judge_total":0,"ai_judge_pass_count":0,"unknown_count":2,"quality_score":0.5,"score_pass":null,"det_unknown":1,"mandatory_qualities_unknown":1}}
{"gate":"RUBRIC-FINDINGS-1","case":"advisory-excluded-and-mandatory-failure-counted","env":{"criteria":[{"id":"g1","class":"gate","authority":"deterministic","weight":0,"scale":"binary","evidence_rule":"text"},{"id":"q1","class":"quality","authority":"named_human","weight":1,"scale":"binary","anchors":["a"],"tier":"mandatory","evidence_rule":"citation"},{"id":"q2","class":"quality","authority":"pinned_ai_judge","weight":100,"scale":"anchored_0_2","anchors":["0","1","2"],"tier":"optional","evidence_rule":"citation"},{"id":"q3","class":"quality","authority":"named_human","weight":9,"scale":"binary","anchors":["a"],"tier":"optional","evidence_rule":"citation"}],"findings":[{"criterion_id":"g1","verdict":"pass","authority":"deterministic","assessor":"ci","evidence_count":1,"subject_digest":"s1","pack_version":"1.0.0"},{"criterion_id":"q1","verdict":"fail","authority":"named_human","assessor":"alice","evidence_count":1,"subject_digest":"s1","pack_version":"1.0.0"},{"criterion_id":"q2","verdict":"unknown","authority":"pinned_ai_judge","assessor":"alice","evidence_count":0,"subject_digest":"s1","pack_version":"1.0.0"},{"criterion_id":"q3","verdict":"pass","authority":"named_human","assessor":"alice","evidence_count":1,"subject_digest":"s1","pack_version":"1.0.0"}],"subject_digest":"s1","pack_version":"1.0.0","threshold":0.75},"expected":{"status":"valid","errors":[],"det_total":1,"det_passed":1,"disqualifiers_triggered":0,"disqualifiers_unknown":0,"mandatory_qualities_not_passed":1,"ai_judge_total":1,"ai_judge_pass_count":0,"unknown_count":0,"quality_score":0.9,"score_pass":true,"det_unknown":0,"mandatory_qualities_unknown":0}}
{"gate":"RUBRIC-FINDINGS-1","case":"missing-extra-unknown-disqualifier","env":{"criteria":[{"id":"g1","class":"gate","authority":"deterministic","weight":0,"scale":"binary","evidence_rule":"text"},{"id":"q1","class":"quality","authority":"named_human","weight":1,"scale":"binary","anchors":["a"],"tier":"mandatory","evidence_rule":"citation"},{"id":"d1","class":"disqualifier","authority":"named_human","weight":0,"scale":"binary","evidence_rule":"quote"}],"findings":[{"criterion_id":"g1","verdict":"pass","authority":"deterministic","assessor":"ci","evidence_count":1,"subject_digest":"s1","pack_version":"1.0.0"},{"criterion_id":"d1","verdict":"unknown","authority":"named_human","assessor":"alice","evidence_count":0,"subject_digest":"s1","pack_version":"1.0.0"},{"criterion_id":"x1","verdict":"pass","authority":"named_human","assessor":"alice","evidence_count":1,"subject_digest":"s1","pack_version":"1.0.0"}],"subject_digest":"s1","pack_version":"1.0.0","threshold":0.75},"expected":{"status":"invalid","errors":["q1:missing_finding","extra_finding:x1"],"det_total":1,"det_passed":1,"disqualifiers_triggered":0,"disqualifiers_unknown":1,"mandatory_qualities_not_passed":0,"ai_judge_total":0,"ai_judge_pass_count":0,"unknown_count":1,"quality_score":0.0,"score_pass":false,"det_unknown":0,"mandatory_qualities_unknown":0}}
{"gate":"RUBRIC-FINDINGS-1","case":"anchored-rating-out-of-range","env":{"criteria":[{"id":"g1","class":"gate","authority":"deterministic","weight":0,"scale":"binary","evidence_rule":"text"},{"id":"q2","class":"quality","authority":"named_human","weight":1,"scale":"anchored_0_2","anchors":["0","1","2"],"tier":"optional","evidence_rule":"citation"}],"findings":[{"criterion_id":"g1","verdict":"pass","authority":"deterministic","assessor":"ci","evidence_count":1,"subject_digest":"s1","pack_version":"1.0.0"},{"criterion_id":"q2","verdict":"pass","authority":"named_human","assessor":"alice","evidence_count":1,"subject_digest":"s1","pack_version":"1.0.0","rating":3}],"subject_digest":"s1","pack_version":"1.0.0","threshold":0.75},"expected":{"status":"invalid","errors":["q2:bad_rating"],"det_total":1,"det_passed":1,"disqualifiers_triggered":0,"disqualifiers_unknown":0,"mandatory_qualities_not_passed":0,"ai_judge_total":0,"ai_judge_pass_count":0,"unknown_count":0,"quality_score":0.0,"score_pass":false,"det_unknown":0,"mandatory_qualities_unknown":0}}
```

### Gate `RUBRIC-DECISION-1`

Assess the agreed Conditions of Satisfaction, not a second standard. Run only
with a validated draft and findings for that same pack version. Confirmed
disqualifiers void; unknown disqualifiers block without voiding. Agreed
required conditions must be established independently of scores. Only an
agreed threshold makes the score a condition. Advisory AI only adds review flags.
Human closure is always required. This is the board/pack adaptation of the existing
`RUBRIC-VERDICT-1` pattern; the experiment gate remains unchanged for
experiments.

- form:

```lisp
(begin
  (if (not (and (numberp det_passed) (numberp det_total)
                (numberp det_unknown) (numberp mandatory_qualities_unknown)
                (numberp disqualifiers_triggered) (numberp disqualifiers_unknown)
                (numberp mandatory_qualities_not_passed)
                (numberp ai_judge_pass_count) (numberp ai_judge_total)
                (numberp quality_score) (numberp unknown_count)
                (>= det_passed 0) (>= det_unknown 0) (<= (+ det_passed det_unknown) det_total)
                (>= mandatory_qualities_unknown 0) (<= mandatory_qualities_unknown mandatory_qualities_not_passed)
                (>= disqualifiers_triggered 0) (>= disqualifiers_unknown 0)
                (>= mandatory_qualities_not_passed 0)
                (>= ai_judge_pass_count 0) (>= ai_judge_total 0)
                (<= ai_judge_pass_count ai_judge_total)
                (>= quality_score 0) (<= quality_score 1)
                (or (is_null threshold) (and (numberp threshold) (>= threshold 0) (<= threshold 1)))
                (>= unknown_count 0)
                (or (eq findings_valid t) (eq findings_valid false))))
      (list (list "status" "invalid_inputs") (list "blocks_selection" t) (list "human_closure_required" t))
      (if (not (eq findings_valid t))
          (list (list "status" "invalid_findings") (list "blocks_selection" t) (list "human_closure_required" t))
          (cond
            ((> disqualifiers_triggered 0)
              (list (list "status" "voided_by_disqualifier") (list "blocks_selection" t) (list "human_closure_required" t)))
            ((> disqualifiers_unknown 0)
              (list (list "status" "blocked_by_unknown_disqualifier") (list "blocks_selection" t) (list "human_closure_required" t)))
            ((< (+ det_passed det_unknown) det_total)
              (list (list "status" "failed_deterministic_gate") (list "blocks_selection" t) (list "human_closure_required" t)))
            ((> mandatory_qualities_not_passed mandatory_qualities_unknown)
              (list (list "status" "mandatory_quality_not_passed") (list "blocks_selection" t) (list "human_closure_required" t)))
            ((or (> det_unknown 0) (> mandatory_qualities_unknown 0))
              (list (list "status" "required_condition_not_established") (list "blocks_selection" t) (list "human_closure_required" t)))
            ((and (numberp threshold) (> unknown_count 0))
              (list (list "status" "score_threshold_not_established") (list "blocks_selection" t) (list "human_closure_required" t)))
            ((and (numberp threshold) (< quality_score threshold))
              (list (list "status" "below_rubric_threshold") (list "blocks_selection" t) (list "human_closure_required" t)))
            (t
              (list (list "status" (if (or (> unknown_count 0) (< ai_judge_pass_count ai_judge_total))
                                        "ready_for_human_review_with_advisory_flags"
                                        "ready_for_human_review"))
                    (list "blocks_selection" false)
                    (list "human_closure_required" t)
                    (list "quality_score" quality_score)
                    (list "threshold" threshold)))))))
```

- env: `{ "det_passed": <number>, "det_total": <number>, "det_unknown": <number>, "disqualifiers_triggered": <number>, "disqualifiers_unknown": <number>, "mandatory_qualities_not_passed": <number>, "mandatory_qualities_unknown": <number>, "ai_judge_pass_count": <number>, "ai_judge_total": <number>, "quality_score": <number>, "threshold": <number or null from the same draft>, "unknown_count": <number>, "findings_valid": <bool from findings status> }`
- receipts:

```lisp-receipts
{"gate":"RUBRIC-DECISION-1","case":"ready-for-human-review","env":{"det_passed":1,"det_total":1,"disqualifiers_triggered":0,"disqualifiers_unknown":0,"mandatory_qualities_not_passed":0,"ai_judge_pass_count":0,"ai_judge_total":0,"quality_score":0.875,"threshold":0.75,"unknown_count":0,"findings_valid":true,"det_unknown":0,"mandatory_qualities_unknown":0},"expected":{"status":"ready_for_human_review","blocks_selection":false,"human_closure_required":true,"quality_score":0.875,"threshold":0.75}}
{"gate":"RUBRIC-DECISION-1","case":"checks-only","env":{"det_passed":1,"det_total":1,"disqualifiers_triggered":0,"disqualifiers_unknown":0,"mandatory_qualities_not_passed":0,"ai_judge_pass_count":0,"ai_judge_total":0,"quality_score":0,"threshold":null,"unknown_count":0,"findings_valid":true,"det_unknown":0,"mandatory_qualities_unknown":0},"expected":{"status":"ready_for_human_review","blocks_selection":false,"human_closure_required":true,"quality_score":0,"threshold":null}}
{"gate":"RUBRIC-DECISION-1","case":"expert-only","env":{"det_passed":0,"det_total":0,"disqualifiers_triggered":0,"disqualifiers_unknown":0,"mandatory_qualities_not_passed":0,"ai_judge_pass_count":0,"ai_judge_total":0,"quality_score":0.875,"threshold":null,"unknown_count":0,"findings_valid":true,"det_unknown":0,"mandatory_qualities_unknown":0},"expected":{"status":"ready_for_human_review","blocks_selection":false,"human_closure_required":true,"quality_score":0.875,"threshold":null}}
{"gate":"RUBRIC-DECISION-1","case":"unknown-feedback-only","env":{"det_passed":1,"det_total":1,"disqualifiers_triggered":0,"disqualifiers_unknown":0,"mandatory_qualities_not_passed":0,"ai_judge_pass_count":0,"ai_judge_total":0,"quality_score":0.875,"threshold":null,"unknown_count":1,"findings_valid":true,"det_unknown":0,"mandatory_qualities_unknown":0},"expected":{"status":"ready_for_human_review_with_advisory_flags","blocks_selection":false,"human_closure_required":true,"quality_score":0.875,"threshold":null}}
{"gate":"RUBRIC-DECISION-1","case":"unknown-mandatory","env":{"det_passed":1,"det_total":1,"disqualifiers_triggered":0,"disqualifiers_unknown":0,"mandatory_qualities_not_passed":1,"ai_judge_pass_count":0,"ai_judge_total":0,"quality_score":0.875,"threshold":0.75,"unknown_count":1,"findings_valid":true,"det_unknown":0,"mandatory_qualities_unknown":1},"expected":{"status":"required_condition_not_established","blocks_selection":true,"human_closure_required":true}}
{"gate":"RUBRIC-DECISION-1","case":"unknown-check","env":{"det_passed":0,"det_total":1,"disqualifiers_triggered":0,"disqualifiers_unknown":0,"mandatory_qualities_not_passed":0,"ai_judge_pass_count":0,"ai_judge_total":0,"quality_score":0.875,"threshold":0.75,"unknown_count":1,"findings_valid":true,"det_unknown":1,"mandatory_qualities_unknown":0},"expected":{"status":"required_condition_not_established","blocks_selection":true,"human_closure_required":true}}
{"gate":"RUBRIC-DECISION-1","case":"unknown-agreed-score","env":{"det_passed":1,"det_total":1,"disqualifiers_triggered":0,"disqualifiers_unknown":0,"mandatory_qualities_not_passed":0,"ai_judge_pass_count":0,"ai_judge_total":0,"quality_score":0.875,"threshold":0.75,"unknown_count":1,"findings_valid":true,"det_unknown":0,"mandatory_qualities_unknown":0},"expected":{"status":"score_threshold_not_established","blocks_selection":true,"human_closure_required":true}}
{"gate":"RUBRIC-DECISION-1","case":"below-agreed-score","env":{"det_passed":1,"det_total":1,"disqualifiers_triggered":0,"disqualifiers_unknown":0,"mandatory_qualities_not_passed":0,"ai_judge_pass_count":0,"ai_judge_total":0,"quality_score":0.74,"threshold":0.75,"unknown_count":0,"findings_valid":true,"det_unknown":0,"mandatory_qualities_unknown":0},"expected":{"status":"below_rubric_threshold","blocks_selection":true,"human_closure_required":true}}
{"gate":"RUBRIC-DECISION-1","case":"exact-agreed-score","env":{"det_passed":1,"det_total":1,"disqualifiers_triggered":0,"disqualifiers_unknown":0,"mandatory_qualities_not_passed":0,"ai_judge_pass_count":0,"ai_judge_total":0,"quality_score":0.75,"threshold":0.75,"unknown_count":0,"findings_valid":true,"det_unknown":0,"mandatory_qualities_unknown":0},"expected":{"status":"ready_for_human_review","blocks_selection":false,"human_closure_required":true,"quality_score":0.75,"threshold":0.75}}
{"gate":"RUBRIC-DECISION-1","case":"voided-by-disqualifier","env":{"det_passed":1,"det_total":1,"disqualifiers_triggered":1,"disqualifiers_unknown":0,"mandatory_qualities_not_passed":0,"ai_judge_pass_count":0,"ai_judge_total":0,"quality_score":1.0,"threshold":0.75,"unknown_count":0,"findings_valid":true,"det_unknown":0,"mandatory_qualities_unknown":0},"expected":{"status":"voided_by_disqualifier","blocks_selection":true,"human_closure_required":true}}
{"gate":"RUBRIC-DECISION-1","case":"invalid-findings","env":{"det_passed":1,"det_total":1,"disqualifiers_triggered":0,"disqualifiers_unknown":0,"mandatory_qualities_not_passed":0,"ai_judge_pass_count":0,"ai_judge_total":0,"quality_score":0.875,"threshold":0.75,"unknown_count":0,"findings_valid":false,"det_unknown":0,"mandatory_qualities_unknown":0},"expected":{"status":"invalid_findings","blocks_selection":true,"human_closure_required":true}}
{"gate":"RUBRIC-DECISION-1","case":"high-score-cannot-mask-mandatory-failure","env":{"det_passed":1,"det_total":1,"disqualifiers_triggered":0,"disqualifiers_unknown":0,"mandatory_qualities_not_passed":1,"ai_judge_pass_count":0,"ai_judge_total":0,"quality_score":0.9,"threshold":0.8,"unknown_count":0,"findings_valid":true,"det_unknown":0,"mandatory_qualities_unknown":0},"expected":{"status":"mandatory_quality_not_passed","blocks_selection":true,"human_closure_required":true}}
{"gate":"RUBRIC-DECISION-1","case":"unresolved-disqualifier-blocks-without-voiding","env":{"det_passed":1,"det_total":1,"disqualifiers_triggered":0,"disqualifiers_unknown":1,"mandatory_qualities_not_passed":0,"ai_judge_pass_count":0,"ai_judge_total":0,"quality_score":1.0,"threshold":0.8,"unknown_count":1,"findings_valid":true,"det_unknown":0,"mandatory_qualities_unknown":0},"expected":{"status":"blocked_by_unknown_disqualifier","blocks_selection":true,"human_closure_required":true}}
{"gate":"RUBRIC-DECISION-1","case":"advisory-ai-cannot-block-human-review","env":{"det_passed":1,"det_total":1,"disqualifiers_triggered":0,"disqualifiers_unknown":0,"mandatory_qualities_not_passed":0,"ai_judge_pass_count":0,"ai_judge_total":1,"quality_score":0.875,"threshold":0.75,"unknown_count":0,"findings_valid":true,"det_unknown":0,"mandatory_qualities_unknown":0},"expected":{"status":"ready_for_human_review_with_advisory_flags","blocks_selection":false,"human_closure_required":true,"quality_score":0.875,"threshold":0.75}}
```

### Gate `RUBRIC-ACTIVATE-1`

Necessary activation check, not a substitute for human judgment. Failure
leaves the judge advisory. `profile_domain` comes from the `DomainProfile`;
`validation` comes from the `ValidationRecord`, including its
`validity_claims` and `human_decision`. Validator domain must match the
profile domain; validation must be independent, known-answer-based,
adjudicated, version-matched, and approved by the named human. A
`pinned_ai_judge` calibration must also carry its protocol and
meta-evaluation report; a human or deterministic judge records `judge_kind`
but does not require the AI protocol block.

- form:

```lisp
(begin
  (define nonblank (lambda (v) (and (stringp v) (> (length v) 0))))
  (define field (lambda (o k) (if (and (listp o) (not (is_null o))) (assoc k o) nil)))
  (define text (lambda (o k) (let ((v (field o k))) (if (nonblank v) v ""))))
  (define one-of (lambda (v xs) (and (stringp v) (member v xs))))
  (define err (lambda (bad code) (if bad (list code) (list))))
  (define flatten (lambda (xss) (if (is_null xss) (list) (append (car xss) (flatten (cdr xss))))))
  (define num01 (lambda (x) (and (numberp x) (>= x 0) (<= x 1))))
  (define claims-ok
    (lambda (xs)
      (if (is_null xs) true
          (and (nonblank (text (car xs) "claim_type"))
               (nonblank (text (car xs) "status"))
               (listp (field (car xs) "evidence_refs"))
               (not (is_null (field (car xs) "evidence_refs")))
               (nonblank (text (car xs) "result"))
               (nonblank (text (car xs) "limitations"))
               (claims-ok (cdr xs))))))
  (define report-ok
    (lambda (r)
      (and (listp r)
           (nonblank (text r "artifact_set_size_justification"))
           (nonblank (text r "class_balance"))
           (nonblank (text r "error_taxonomy"))
           (num01 (field r "position_consistency"))
           (num01 (field r "prompt_sensitivity"))
           (num01 (field r "repeated_run_stability")))))
  (define revision-test-ok
    (lambda (r)
      (and (listp r)
           (string= (text r "status") "passed")
           (listp (field r "failed_artifact_refs"))
           (not (is_null (field r "failed_artifact_refs")))
           (listp (field r "revised_artifact_refs"))
           (not (is_null (field r "revised_artifact_refs")))
           (nonblank (text r "evaluator"))
           (listp (field r "evidence_refs"))
           (not (is_null (field r "evidence_refs")))
           (nonblank (text r "limitations")))))
  (let ((c (if (listp calibration) calibration (list)))
        (v (if (listp validation) validation (list))))
    (let ((value (field c "value")) (threshold (field c "threshold"))
          (samples (field c "sample_count")) (residual (field v "residual_unknowns"))
          (jk (text c "judge_kind")) (jp (field c "judge_protocol"))
          (claims (field v "validity_claims")))
      (let ((errs (flatten (list
                    (err (not (eq draft_valid t)) "draft_invalid")
                    (err (not (eq domain_valid t)) "domain_invalid")
                    (err (not (nonblank pack_version)) "pack_version_required")
                    (err (not (nonblank profile_domain)) "profile_domain_required")
                    (err (not (string= (text c "status") "passed")) "calibration_not_passed")
                    (err (not (one-of (text c "metric") (list "macro_f1" "agreement"))) "bad_calibration_metric")
                    (err (not (and (numberp value) (>= value 0) (<= value 1))) "bad_calibration_value")
                    (err (not (and (numberp threshold) (>= threshold 0) (<= threshold 1))) "bad_calibration_threshold")
                    (err (not (and (numberp value) (numberp threshold) (>= value threshold))) "below_calibration_threshold")
                    (err (not (and (numberp samples) (>= samples 5))) "insufficient_calibration_samples")
                    (err (not (nonblank (text c "judge_id"))) "judge_id_required")
                    (err (not (one-of jk (list "deterministic" "pinned_ai_judge" "named_human"))) "bad_judge_kind")
                    (err (and (string= jk "pinned_ai_judge")
                              (not (and (listp jp)
                                        (nonblank (text jp "model_id"))
                                        (nonblank (text jp "prompt_digest"))
                                        (nonblank (text jp "evaluated_at")))))
                         "judge_protocol_required")
                    (err (and (string= jk "pinned_ai_judge")
                              (not (report-ok (field c "evaluation_report"))))
                         "evaluation_report_required")
                    (err (not (string= (text c "rubric_version") pack_version)) "calibration_version_mismatch")
                    (err (not (eq (field c "validity_audit") t)) "validity_audit_required")
                    (err (not (nonblank (text v "artifact_set_digest"))) "validation_artifact_set_required")
                    (err (not (nonblank (text v "validator_id"))) "validator_id_required")
                    (err (not (nonblank (text v "validator_domain"))) "validator_domain_required")
                    (err (not (string= (text v "validator_domain") profile_domain)) "validator_domain_mismatch")
                    (err (not (string= (text v "rubric_version") pack_version)) "validation_version_mismatch")
                    (err (not (eq (field v "independent") t)) "independent_validation_required")
                    (err (not (eq (field v "known_answer_pass") t)) "known_answer_validation_required")
                    (err (not (eq (field v "adjudication_complete") t)) "adjudication_incomplete")
                    (err (not (and (listp residual) (is_null residual))) "validation_residual_unknowns")
                    (err (not (and (listp claims) (not (is_null claims)))) "validity_claims_required")
                    (err (and (listp claims) (not (is_null claims)) (not (claims-ok claims))) "validity_claims_invalid")
                    (err (not (revision-test-ok (field v "rationale_revision_test"))) "rationale_revision_test_required")
                    (err (not (string= (text (field v "human_decision") "decision") "approved")) "human_decision_not_approved")
                    (err (not (nonblank (text (field v "human_decision") "approver"))) "human_approver_required")
                    (err (not (nonblank (text (field v "human_decision") "residual_risk"))) "human_residual_risk_required")
                    (err (not (and (numberp open_unknowns) (= open_unknowns 0))) "open_unknowns")))))
        (list (list "status" (if (is_null errs) "activatable" "not_activatable"))
              (list "errors" errs))))))
```

- env: `{ "draft_valid": <bool>, "domain_valid": <bool>, "pack_version": <string>, "profile_domain": <string>, "calibration": <CalibrationRecord object>, "validation": <ValidationRecord object including human_decision>, "open_unknowns": <int ≥ 0> }`
- receipts:

```lisp-receipts
{"gate":"RUBRIC-ACTIVATE-1","case":"activatable","env":{"draft_valid":true,"domain_valid":true,"pack_version":"1.0.0","profile_domain":"consumer_med_interaction","calibration":{"status":"passed","metric":"macro_f1","value":0.9,"threshold":0.8,"sample_count":5,"judge_id":"judge-1","judge_kind":"pinned_ai_judge","judge_protocol":{"model_id":"judge-1","prompt_digest":"p1","evaluated_at":"2026-12-04"},"evaluation_report":{"artifact_set_size_justification":"covers all hard conditions and borderline cases","class_balance":"reported","error_taxonomy":"partial satisfaction; requirement expansion","position_consistency":0.95,"prompt_sensitivity":0.9,"repeated_run_stability":0.98},"rubric_version":"1.0.0","validity_audit":true},"validation":{"artifact_set_digest":"abc","validator_id":"v1","validator_domain":"consumer_med_interaction","rubric_version":"1.0.0","independent":true,"known_answer_pass":true,"adjudication_complete":true,"residual_unknowns":[],"validity_claims":[{"claim_type":"content","status":"supported","evidence_refs":["e1"],"result":"covers hard conditions","limitations":"single domain"}],"rationale_revision_test":{"status":"passed","failed_artifact_refs":["f1"],"revised_artifact_refs":["r1"],"evaluator":"validator-2","evidence_refs":["e2"],"limitations":"single domain"},"human_decision":{"decision":"approved","approver":"Dr X","residual_risk":"low"}},"open_unknowns":0},"expected":{"status":"activatable","errors":[]}}
{"gate":"RUBRIC-ACTIVATE-1","case":"not-activatable","env":{"draft_valid":true,"domain_valid":false,"pack_version":"1.0.0","profile_domain":"consumer_med_interaction","calibration":{"status":"failed","metric":"macro_f1","value":0.5,"threshold":0.8,"sample_count":3,"judge_id":"","judge_kind":"pinned_ai_judge","rubric_version":"0.9.0","validity_audit":false},"validation":{"artifact_set_digest":"abc","validator_id":"v1","validator_domain":"firmware_patch_cra","rubric_version":"0.9.0","independent":false,"known_answer_pass":false,"adjudication_complete":false,"residual_unknowns":["u1"],"human_decision":{"decision":"rejected","approver":"","residual_risk":""}},"open_unknowns":2},"expected":{"status":"not_activatable","errors":["domain_invalid","calibration_not_passed","below_calibration_threshold","insufficient_calibration_samples","judge_id_required","judge_protocol_required","evaluation_report_required","calibration_version_mismatch","validity_audit_required","validator_domain_mismatch","validation_version_mismatch","independent_validation_required","known_answer_validation_required","adjudication_incomplete","validation_residual_unknowns","validity_claims_required","rationale_revision_test_required","human_decision_not_approved","human_approver_required","human_residual_risk_required","open_unknowns"]}}
```

### Gate `RUBRIC-RATIONALE-1`

Checks that a decision is a complete, evidence-linked verdict: one rationale
per criterion, verdict/authority/assessor agreement with the findings, a
nonblank explanation, evidence for pass/fail, revision guidance for
fail/unknown, reinforcement guidance for pass, and decision-level guidance
bound to the same subject, pack version, decision status, and blocking state.
A blocking decision requires ordered blocking reasons and revision guidance; a
non-blocking decision requires future-work guidance and a confidence basis.
The gate checks structure and consistency, not whether the explanation is
true or useful; the revision test and independent review assess usefulness.

- form:

```lisp
(begin
  (define nonblank (lambda (v) (and (stringp v) (> (length v) 0))))
  (define field (lambda (o k) (if (and (listp o) (not (is_null o))) (assoc k o) nil)))
  (define text (lambda (o k) (let ((v (field o k))) (if (nonblank v) v ""))))
  (define one-of (lambda (v xs) (and (stringp v) (member v xs))))
  (define err (lambda (bad code) (if bad (list code) (list))))
  (define flatten (lambda (xss) (if (is_null xss) (list) (append (car xss) (flatten (cdr xss))))))
  (define ids-of (lambda (xs) (if (is_null xs) (list) (cons (text (car xs) "id") (ids-of (cdr xs))))))
  (define rationale-ids (lambda (rs) (if (is_null rs) (list) (cons (text (car rs) "criterion_id") (rationale-ids (cdr rs))))))
  (define count-id (lambda (id xs) (if (is_null xs) 0 (+ (if (and (stringp (car xs)) (string= id (car xs))) 1 0) (count-id id (cdr xs))))))
  (define find-by-criterion (lambda (id xs) (if (is_null xs) nil (if (string= (text (car xs) "criterion_id") id) (car xs) (find-by-criterion id (cdr xs))))))
  (define strings-ok (lambda (xs) (if (is_null xs) true (and (nonblank (car xs)) (strings-ok (cdr xs))))))
  (define refs-ok (lambda (xs) (and (listp xs) (not (is_null xs)) (strings-ok xs))))
  (define criterion-errors
    (lambda (c f r)
      (let ((cid (text c "id")) (rid (text r "criterion_id"))
            (verdict (text r "verdict")) (au (text r "authority"))
            (assessor (text r "assessor")) (expl (text r "explanation"))
            (refs (field r "evidence_refs"))
            (rev (text r "revision_guidance"))
            (rein (text r "reinforcement_guidance")))
        (if (is_null r)
            (list (concat cid ":missing_rationale"))
            (flatten (list
              (err (not (string= rid cid)) (concat cid ":rationale_id_mismatch"))
              (err (not (string= verdict (text f "verdict"))) (concat cid ":verdict_mismatch"))
              (err (not (string= au (text c "authority"))) (concat cid ":authority_mismatch"))
              (err (not (nonblank assessor)) (concat cid ":assessor_required"))
              (err (not (string= assessor (text f "assessor"))) (concat cid ":assessor_mismatch"))
              (err (not (nonblank expl)) (concat cid ":explanation_required"))
              (err (and (one-of verdict (list "pass" "fail")) (not (refs-ok refs))) (concat cid ":evidence_refs_required"))
              (err (and (one-of verdict (list "fail" "unknown")) (not (nonblank rev))) (concat cid ":revision_guidance_required"))
              (err (and (string= verdict "pass") (not (nonblank rein))) (concat cid ":reinforcement_guidance_required"))))))))
  (define map-criteria
    (lambda (cs fs rs)
      (if (is_null cs)
          (list)
          (let ((cid (text (car cs) "id")))
            (append
              (if (is_null (find-by-criterion cid fs))
                  (list (concat cid ":missing_finding"))
                  (criterion-errors (car cs) (find-by-criterion cid fs) (find-by-criterion cid rs)))
              (map-criteria (cdr cs) fs rs))))))
  (define extra-rationale-errors
    (lambda (rs cids)
      (if (is_null rs)
          (list)
          (let ((rid (text (car rs) "criterion_id")))
            (append
              (flatten (list
                (err (not (nonblank rid)) "rationale_blank_criterion_id")
                (err (and (nonblank rid) (not (member rid cids))) (concat "extra_rationale:" rid))
                (err (> (count-id rid (rationale-ids rs)) 1) (concat "duplicate_rationale:" rid))))
              (extra-rationale-errors (cdr rs) cids))))))
  (let ((cs (if (listp criteria) criteria (list)))
        (fs (if (listp findings) findings (list)))
        (r (if (listp rationale) rationale (list)))
        (dr (if (listp decision_receipt) decision_receipt (list))))
    (let ((rs (let ((v (field r "criterion_rationales"))) (if (listp v) v (list))))
          (cids (ids-of cs)))
      (let ((rids (rationale-ids rs))
            (errs (flatten (list
                    (err (not (and (listp criteria) (not (is_null criteria)))) "criteria_required")
                    (err (not (and (listp findings) (not (is_null findings)))) "findings_required")
                    (err (not (and (listp rationale) (not (is_null rationale)))) "rationale_required")
                    (err (not (and (listp decision_receipt) (not (is_null decision_receipt)))) "decision_receipt_required")
                    (err (not (nonblank subject_digest)) "subject_digest_required")
                    (err (not (nonblank pack_version)) "pack_version_required")
                    (err (not (nonblank (text r "assessment_id"))) "assessment_id_required")
                    (err (not (nonblank (text r "rationale_author"))) "rationale_author_required")
                    (err (not (nonblank (text r "dispute_path"))) "dispute_path_required")
                    (err (not (string= (text r "subject_digest") subject_digest)) "subject_mismatch")
                    (err (not (string= (text r "pack_version") pack_version)) "pack_version_mismatch")
                    (err (not (string= (text r "decision_status") (text dr "status"))) "decision_status_mismatch")
                    (err (not (or (eq (field r "blocks_selection") t) (eq (field r "blocks_selection") false))) "blocks_selection_invalid")
                    (err (not (or (eq (field dr "blocks_selection") t) (eq (field dr "blocks_selection") false))) "decision_blocks_selection_invalid")
                    (err (not (eq (field r "blocks_selection") (field dr "blocks_selection"))) "blocks_selection_mismatch")
                    (err (one-of (text dr "status") (list "invalid_inputs" "invalid_findings")) "decision_not_rationale_eligible")
                    (err (not (listp (field r "residual_unknowns"))) "residual_unknowns_not_array")
                    (err (not (listp (field r "declared_assumptions"))) "declared_assumptions_not_array")
                    (err (not (listp (field r "advisory_flags"))) "advisory_flags_not_array")
                    (map-criteria cs fs rs)
                    (extra-rationale-errors rs cids)
                    (err (not (= (length cids) (length rids))) "rationale_count_mismatch")
                    (if (eq (field dr "blocks_selection") t)
                        (flatten (list
                          (err (not (refs-ok (field r "blocking_reasons"))) "blocking_reasons_required")
                          (err (not (refs-ok (field r "revision_guidance"))) "revision_guidance_required")))
                        (flatten (list
                          (err (not (refs-ok (field r "future_work_guidance"))) "future_work_guidance_required")
                          (err (not (nonblank (text r "confidence_basis"))) "confidence_basis_required"))))))))
        (list (list "status" (if (is_null errs) "valid" "invalid"))
              (list "errors" errs)
              (list "criteria_count" (length cs))
              (list "rationale_count" (length rs)))))))
```

- env: `{ "criteria": <Criterion array>, "findings": <Finding array>, "decision_receipt": <RUBRIC-DECISION-1 receipt>, "rationale": <DecisionRationale object>, "subject_digest": <string>, "pack_version": <string> }`
- receipts:

```lisp-receipts
{"gate":"RUBRIC-RATIONALE-1","case":"valid-pass","env":{"criteria":[{"id":"g1","class":"gate","authority":"deterministic"},{"id":"q1","class":"quality","authority":"named_human"}],"findings":[{"criterion_id":"g1","verdict":"pass","assessor":"ci"},{"criterion_id":"q1","verdict":"pass","assessor":"alice"}],"decision_receipt":{"status":"ready_for_human_review","blocks_selection":false,"human_closure_required":true},"rationale":{"assessment_id":"a1","subject_digest":"s1","pack_version":"1.0.0","decision_status":"ready_for_human_review","blocks_selection":false,"rationale_author":"assembler","dispute_path":"review","criterion_rationales":[{"criterion_id":"g1","verdict":"pass","authority":"deterministic","assessor":"ci","evidence_refs":["e1"],"explanation":"gate passed","revision_guidance":"","reinforcement_guidance":"keep the check"},{"criterion_id":"q1","verdict":"pass","authority":"named_human","assessor":"alice","evidence_refs":["e2"],"explanation":"criterion met","revision_guidance":"","reinforcement_guidance":"repeat the evidence"}],"blocking_reasons":[],"revision_guidance":[],"future_work_guidance":["repeat the evidence"],"confidence_basis":"all required conditions established","residual_unknowns":[],"declared_assumptions":[],"advisory_flags":[]},"subject_digest":"s1","pack_version":"1.0.0"},"expected":{"status":"valid","errors":[],"criteria_count":2,"rationale_count":2}}
{"gate":"RUBRIC-RATIONALE-1","case":"valid-fail","env":{"criteria":[{"id":"g1","class":"gate","authority":"deterministic"},{"id":"q1","class":"quality","authority":"named_human"}],"findings":[{"criterion_id":"g1","verdict":"fail","assessor":"ci"},{"criterion_id":"q1","verdict":"fail","assessor":"alice"}],"decision_receipt":{"status":"failed_deterministic_gate","blocks_selection":true,"human_closure_required":true},"rationale":{"assessment_id":"a1","subject_digest":"s1","pack_version":"1.0.0","decision_status":"failed_deterministic_gate","blocks_selection":true,"rationale_author":"assembler","dispute_path":"review","criterion_rationales":[{"criterion_id":"g1","verdict":"fail","authority":"deterministic","assessor":"ci","evidence_refs":["e1"],"explanation":"gate failed","revision_guidance":"fix g1","reinforcement_guidance":""},{"criterion_id":"q1","verdict":"fail","authority":"named_human","assessor":"alice","evidence_refs":["e2"],"explanation":"quality failed","revision_guidance":"rework q1","reinforcement_guidance":""}],"blocking_reasons":["g1 failed"],"revision_guidance":["fix g1"],"future_work_guidance":[],"confidence_basis":"","residual_unknowns":[],"declared_assumptions":[],"advisory_flags":[]},"subject_digest":"s1","pack_version":"1.0.0"},"expected":{"status":"valid","errors":[],"criteria_count":2,"rationale_count":2}}
{"gate":"RUBRIC-RATIONALE-1","case":"missing-criterion-rationale","env":{"criteria":[{"id":"g1","class":"gate","authority":"deterministic"},{"id":"q1","class":"quality","authority":"named_human"}],"findings":[{"criterion_id":"g1","verdict":"pass","assessor":"ci"},{"criterion_id":"q1","verdict":"pass","assessor":"alice"}],"decision_receipt":{"status":"ready_for_human_review","blocks_selection":false,"human_closure_required":true},"rationale":{"assessment_id":"a1","subject_digest":"s1","pack_version":"1.0.0","decision_status":"ready_for_human_review","blocks_selection":false,"rationale_author":"assembler","dispute_path":"review","criterion_rationales":[{"criterion_id":"g1","verdict":"pass","authority":"deterministic","assessor":"ci","evidence_refs":["e1"],"explanation":"gate passed","revision_guidance":"","reinforcement_guidance":"keep the check"}],"blocking_reasons":[],"revision_guidance":[],"future_work_guidance":["repeat the evidence"],"confidence_basis":"all required conditions established","residual_unknowns":[],"declared_assumptions":[],"advisory_flags":[]},"subject_digest":"s1","pack_version":"1.0.0"},"expected":{"status":"invalid","errors":["q1:missing_rationale","rationale_count_mismatch"],"criteria_count":2,"rationale_count":1}}
{"gate":"RUBRIC-RATIONALE-1","case":"verdict-mismatch","env":{"criteria":[{"id":"q1","class":"quality","authority":"named_human"}],"findings":[{"criterion_id":"q1","verdict":"fail","assessor":"alice"}],"decision_receipt":{"status":"mandatory_quality_not_passed","blocks_selection":true,"human_closure_required":true},"rationale":{"assessment_id":"a1","subject_digest":"s1","pack_version":"1.0.0","decision_status":"mandatory_quality_not_passed","blocks_selection":true,"rationale_author":"assembler","dispute_path":"review","criterion_rationales":[{"criterion_id":"q1","verdict":"pass","authority":"named_human","assessor":"alice","evidence_refs":["e2"],"explanation":"criterion met","revision_guidance":"","reinforcement_guidance":"repeat the evidence"}],"blocking_reasons":["q1 failed"],"revision_guidance":["rework q1"],"future_work_guidance":[],"confidence_basis":"","residual_unknowns":[],"declared_assumptions":[],"advisory_flags":[]},"subject_digest":"s1","pack_version":"1.0.0"},"expected":{"status":"invalid","errors":["q1:verdict_mismatch"],"criteria_count":1,"rationale_count":1}}
{"gate":"RUBRIC-RATIONALE-1","case":"pass-missing-reinforcement","env":{"criteria":[{"id":"q1","class":"quality","authority":"named_human"}],"findings":[{"criterion_id":"q1","verdict":"pass","assessor":"alice"}],"decision_receipt":{"status":"ready_for_human_review","blocks_selection":false,"human_closure_required":true},"rationale":{"assessment_id":"a1","subject_digest":"s1","pack_version":"1.0.0","decision_status":"ready_for_human_review","blocks_selection":false,"rationale_author":"assembler","dispute_path":"review","criterion_rationales":[{"criterion_id":"q1","verdict":"pass","authority":"named_human","assessor":"alice","evidence_refs":["e2"],"explanation":"criterion met","revision_guidance":"","reinforcement_guidance":""}],"blocking_reasons":[],"revision_guidance":[],"future_work_guidance":["repeat the evidence"],"confidence_basis":"all required conditions established","residual_unknowns":[],"declared_assumptions":[],"advisory_flags":[]},"subject_digest":"s1","pack_version":"1.0.0"},"expected":{"status":"invalid","errors":["q1:reinforcement_guidance_required"],"criteria_count":1,"rationale_count":1}}
{"gate":"RUBRIC-RATIONALE-1","case":"fail-missing-revision","env":{"criteria":[{"id":"q1","class":"quality","authority":"named_human"}],"findings":[{"criterion_id":"q1","verdict":"fail","assessor":"alice"}],"decision_receipt":{"status":"mandatory_quality_not_passed","blocks_selection":true,"human_closure_required":true},"rationale":{"assessment_id":"a1","subject_digest":"s1","pack_version":"1.0.0","decision_status":"mandatory_quality_not_passed","blocks_selection":true,"rationale_author":"assembler","dispute_path":"review","criterion_rationales":[{"criterion_id":"q1","verdict":"fail","authority":"named_human","assessor":"alice","evidence_refs":["e2"],"explanation":"quality failed","revision_guidance":"","reinforcement_guidance":""}],"blocking_reasons":["q1 failed"],"revision_guidance":["rework q1"],"future_work_guidance":[],"confidence_basis":"","residual_unknowns":[],"declared_assumptions":[],"advisory_flags":[]},"subject_digest":"s1","pack_version":"1.0.0"},"expected":{"status":"invalid","errors":["q1:revision_guidance_required"],"criteria_count":1,"rationale_count":1}}
{"gate":"RUBRIC-RATIONALE-1","case":"pass-missing-future-guidance-and-confidence","env":{"criteria":[{"id":"q1","class":"quality","authority":"named_human"}],"findings":[{"criterion_id":"q1","verdict":"pass","assessor":"alice"}],"decision_receipt":{"status":"ready_for_human_review","blocks_selection":false,"human_closure_required":true},"rationale":{"assessment_id":"a1","subject_digest":"s1","pack_version":"1.0.0","decision_status":"ready_for_human_review","blocks_selection":false,"rationale_author":"assembler","dispute_path":"review","criterion_rationales":[{"criterion_id":"q1","verdict":"pass","authority":"named_human","assessor":"alice","evidence_refs":["e2"],"explanation":"criterion met","revision_guidance":"","reinforcement_guidance":"repeat the evidence"}],"blocking_reasons":[],"revision_guidance":[],"future_work_guidance":[],"confidence_basis":"","residual_unknowns":[],"declared_assumptions":[],"advisory_flags":[]},"subject_digest":"s1","pack_version":"1.0.0"},"expected":{"status":"invalid","errors":["future_work_guidance_required","confidence_basis_required"],"criteria_count":1,"rationale_count":1}}
{"gate":"RUBRIC-RATIONALE-1","case":"subject-mismatch","env":{"criteria":[{"id":"q1","class":"quality","authority":"named_human"}],"findings":[{"criterion_id":"q1","verdict":"pass","assessor":"alice"}],"decision_receipt":{"status":"ready_for_human_review","blocks_selection":false,"human_closure_required":true},"rationale":{"assessment_id":"a1","subject_digest":"s2","pack_version":"1.0.0","decision_status":"ready_for_human_review","blocks_selection":false,"rationale_author":"assembler","dispute_path":"review","criterion_rationales":[{"criterion_id":"q1","verdict":"pass","authority":"named_human","assessor":"alice","evidence_refs":["e2"],"explanation":"criterion met","revision_guidance":"","reinforcement_guidance":"repeat the evidence"}],"blocking_reasons":[],"revision_guidance":[],"future_work_guidance":["repeat the evidence"],"confidence_basis":"all required conditions established","residual_unknowns":[],"declared_assumptions":[],"advisory_flags":[]},"subject_digest":"s1","pack_version":"1.0.0"},"expected":{"status":"invalid","errors":["subject_mismatch"],"criteria_count":1,"rationale_count":1}}
{"gate":"RUBRIC-RATIONALE-1","case":"decision-status-mismatch","env":{"criteria":[{"id":"q1","class":"quality","authority":"named_human"}],"findings":[{"criterion_id":"q1","verdict":"pass","assessor":"alice"}],"decision_receipt":{"status":"ready_for_human_review","blocks_selection":false,"human_closure_required":true},"rationale":{"assessment_id":"a1","subject_digest":"s1","pack_version":"1.0.0","decision_status":"below_rubric_threshold","blocks_selection":false,"rationale_author":"assembler","dispute_path":"review","criterion_rationales":[{"criterion_id":"q1","verdict":"pass","authority":"named_human","assessor":"alice","evidence_refs":["e2"],"explanation":"criterion met","revision_guidance":"","reinforcement_guidance":"repeat the evidence"}],"blocking_reasons":[],"revision_guidance":[],"future_work_guidance":["repeat the evidence"],"confidence_basis":"all required conditions established","residual_unknowns":[],"declared_assumptions":[],"advisory_flags":[]},"subject_digest":"s1","pack_version":"1.0.0"},"expected":{"status":"invalid","errors":["decision_status_mismatch"],"criteria_count":1,"rationale_count":1}}
{"gate":"RUBRIC-RATIONALE-1","case":"invalid-decision-not-eligible","env":{"criteria":[{"id":"q1","class":"quality","authority":"named_human"}],"findings":[{"criterion_id":"q1","verdict":"pass","assessor":"alice"}],"decision_receipt":{"status":"invalid_findings","blocks_selection":true,"human_closure_required":true},"rationale":{"assessment_id":"a1","subject_digest":"s1","pack_version":"1.0.0","decision_status":"invalid_findings","blocks_selection":true,"rationale_author":"assembler","dispute_path":"review","criterion_rationales":[{"criterion_id":"q1","verdict":"pass","authority":"named_human","assessor":"alice","evidence_refs":["e2"],"explanation":"criterion met","revision_guidance":"","reinforcement_guidance":"repeat the evidence"}],"blocking_reasons":["invalid findings"],"revision_guidance":["repair findings"],"future_work_guidance":[],"confidence_basis":"","residual_unknowns":[],"declared_assumptions":[],"advisory_flags":[]},"subject_digest":"s1","pack_version":"1.0.0"},"expected":{"status":"invalid","errors":["decision_not_rationale_eligible"],"criteria_count":1,"rationale_count":1}}
```

### Gate `RUBRIC-ANALYTIC-1`

Structural gate for the optional analytic-descriptor method. The method is
authoring-only: it links two binary quality criteria and never computes a
score or an acceptance verdict. The gate enforces nonblank descriptor fields,
globally unique descriptor ids, distinct links to existing binary quality
criteria, expert independence/priority confirmation, and the local seven-
descriptor batch bound.

- form:

```lisp
(begin
  (define nonblank (lambda (v) (and (stringp v) (> (length v) 0))))
  (define field (lambda (o k) (if (and (listp o) (not (is_null o))) (assoc k o) nil)))
  (define text (lambda (o k) (let ((v (field o k))) (if (nonblank v) v ""))))
  (define err (lambda (bad code) (if bad (list code) (list))))
  (define flatten (lambda (xss) (if (is_null xss) (list) (append (car xss) (flatten (cdr xss))))))
  (define count-id (lambda (id xs) (if (is_null xs) 0 (+ (if (string= id (text (car xs) "id")) 1 0) (count-id id (cdr xs))))))
  (define find-criterion (lambda (id cs)
    (if (is_null cs) nil
      (if (string= id (text (car cs) "id")) (car cs) (find-criterion id (cdr cs))))))
  (define binary-quality (lambda (c)
    (and (not (is_null c)) (string= (text c "class") "quality") (string= (text c "scale") "binary"))))
  (define role-of (lambda (cid ds)
    (if (is_null ds) ""
      (if (string= cid (text (car ds) "a_plus_criterion_id")) "A"
        (if (string= cid (text (car ds) "b_criterion_id")) "B"
          (role-of cid (cdr ds)))))))
  (define descriptor-signature
    (lambda (ds)
      (if (is_null ds) ""
        (concat "id=" (text (car ds) "id")
                "|context=" (text (car ds) "context")
                "|a_plus=" (text (car ds) "criterion_a_plus")
                "|b=" (text (car ds) "criterion_b")
                "|a_id=" (text (car ds) "a_plus_criterion_id")
                "|b_id=" (text (car ds) "b_criterion_id")
                "|independence_note=" (text (car ds) "independence_note")
                "|independence_by=" (text (car ds) "independence_confirmed_by")
                "|priority_note=" (text (car ds) "priority_note")
                "|priority_by=" (text (car ds) "priority_confirmed_by")
                "|wording_note=" (text (car ds) "wording_review_note")
                "|wording_by=" (text (car ds) "wording_reviewed_by")
                "||" (descriptor-signature (cdr ds))))))
  (define descriptor-errs
    (lambda (ds all-ds cs expert)
      (if (is_null ds) (list)
        (let ((d (car ds)))
          (let ((id (text d "id"))
                (a (text d "criterion_a_plus"))
                (b (text d "criterion_b"))
                (aid (text d "a_plus_criterion_id"))
                (bid (text d "b_criterion_id"))
                (ind (text d "independence_confirmed_by"))
                (pri (text d "priority_confirmed_by")))
            (let ((ca (find-criterion aid cs))
                  (cb (find-criterion bid cs)))
              (append
                (flatten (list
                  (err (not (nonblank id)) "blank_descriptor_id")
                  (err (and (nonblank id) (> (count-id id all-ds) 1)) (concat "duplicate_descriptor_id:" id))
                  (err (not (nonblank (text d "context"))) (concat id ":context_required"))
                  (err (not (nonblank a)) (concat id ":criterion_a_plus_required"))
                  (err (not (nonblank b)) (concat id ":criterion_b_required"))
                  (err (and (nonblank a) (nonblank b) (string= a b)) (concat id ":identical_a_plus_and_b"))
                  (err (not (nonblank aid)) (concat id ":a_plus_criterion_id_required"))
                  (err (not (nonblank bid)) (concat id ":b_criterion_id_required"))
                  (err (and (nonblank aid) (nonblank bid) (string= aid bid)) (concat id ":linked_criteria_must_differ"))
                  (err (and (nonblank aid) (is_null ca)) (concat id ":unknown_a_plus_criterion:" aid))
                  (err (and (nonblank bid) (is_null cb)) (concat id ":unknown_b_criterion:" bid))
                  (err (and (nonblank aid) (not (is_null ca)) (not (binary-quality ca))) (concat id ":a_plus_not_binary_quality:" aid))
                  (err (and (nonblank bid) (not (is_null cb)) (not (binary-quality cb))) (concat id ":b_not_binary_quality:" bid))
                  (err (and (nonblank aid) (string= (role-of aid all-ds) "B")) (concat id ":a_plus_role_conflict:" aid))
                  (err (and (nonblank bid) (string= (role-of bid all-ds) "A")) (concat id ":b_role_conflict:" bid))
                  (err (not (nonblank (text d "independence_note"))) (concat id ":independence_note_required"))
                  (err (not (nonblank (text d "priority_note"))) (concat id ":priority_note_required"))
                  (err (not (nonblank ind)) (concat id ":independence_confirmed_by_required"))
                  (err (not (nonblank pri)) (concat id ":priority_confirmed_by_required"))
                  (err (and (nonblank ind) (not (string= ind expert))) (concat id ":independence_confirmation_mismatch"))
                  (err (and (nonblank pri) (not (string= pri expert))) (concat id ":priority_confirmation_mismatch"))))
                (descriptor-errs (cdr ds) all-ds cs expert)))))))))
  (let ((ds (if (listp descriptors) descriptors (list)))
        (cs (if (listp criteria) criteria (list)))
        (expert (text (field profile "recomposition") "confirmed_by")))
    (let ((errs (flatten (list
                  (err (not (listp descriptors)) "descriptors_must_be_array")
                  (err (not (listp criteria)) "criteria_must_be_array")
                  (err (not (nonblank expert)) "expert_confirmation_required")
                  (err (is_null ds) "descriptors_required")
                  (err (> (length ds) 7) "batch_limit_exceeded")
                  (if (and (listp descriptors) (listp criteria)) (descriptor-errs ds ds cs expert) (list))))))
      (list (list "status" (if (is_null errs) "valid" "invalid"))
            (list "errors" errs)
            (list "descriptor_count" (length ds))
            (list "batch_limit" 7)
            (list "descriptor_signature" (descriptor-signature ds)))))
```

- env: `{ "descriptors": <AnalyticDescriptor array>, "criteria": <Criterion array>, "profile": <DomainProfile object> }`
- `descriptor_signature` is a deterministic structural equality key over the
  descriptor fields that affect the analytic render. It is not a security
  boundary or a cryptographic digest; it binds an emit receipt to the exact
  descriptor array passed to `RUBRIC-ANALYTIC-EMIT-1`.
- receipts:

```lisp-receipts
{"gate":"RUBRIC-ANALYTIC-1","case":"valid-linked-descriptor","env":{"descriptors":[{"id":"ad1","context":"In all endpoints of the API specification","criterion_a_plus":"The HTTP status is documented","criterion_b":"A recovery hint is included","a_plus_criterion_id":"q1","b_criterion_id":"q2","independence_note":"An endpoint can document status without a recovery hint, and vice versa","independence_confirmed_by":"alice","priority_note":"Missing status is more consequential than a missing recovery hint","priority_confirmed_by":"alice"}],"criteria":[{"id":"q1","class":"quality","scale":"binary"},{"id":"q2","class":"quality","scale":"binary"}],"profile":{"recomposition":{"confirmed_by":"alice"}}},"expected":{"status":"valid","errors":[],"descriptor_count":1,"batch_limit":7,"descriptor_signature":"id=ad1|context=In all endpoints of the API specification|a_plus=The HTTP status is documented|b=A recovery hint is included|a_id=q1|b_id=q2|independence_note=An endpoint can document status without a recovery hint, and vice versa|independence_by=alice|priority_note=Missing status is more consequential than a missing recovery hint|priority_by=alice|wording_note=|wording_by=||"}}
{"gate":"RUBRIC-ANALYTIC-1","case":"mandatory-failure-fixture","env":{"descriptors":[{"id":"ad1","context":"In all endpoints","criterion_a_plus":"The HTTP status is documented","criterion_b":"A recovery hint is included","a_plus_criterion_id":"q1","b_criterion_id":"q2","independence_note":"Status and recovery hints are independently checkable","independence_confirmed_by":"fixture_expert","priority_note":"Status is more consequential","priority_confirmed_by":"fixture_expert"}],"criteria":[{"id":"q1","class":"quality","scale":"binary"},{"id":"q2","class":"quality","scale":"binary"}],"profile":{"recomposition":{"confirmed_by":"fixture_expert"}}},"expected":{"status":"valid","errors":[],"descriptor_count":1,"batch_limit":7,"descriptor_signature":"id=ad1|context=In all endpoints|a_plus=The HTTP status is documented|b=A recovery hint is included|a_id=q1|b_id=q2|independence_note=Status and recovery hints are independently checkable|independence_by=fixture_expert|priority_note=Status is more consequential|priority_by=fixture_expert|wording_note=|wording_by=||"}}
{"gate":"RUBRIC-ANALYTIC-1","case":"duplicate-descriptor-id","env":{"descriptors":[{"id":"ad1","context":"In all endpoints","criterion_a_plus":"A","criterion_b":"B","a_plus_criterion_id":"q1","b_criterion_id":"q2","independence_note":"independent","independence_confirmed_by":"alice","priority_note":"priority","priority_confirmed_by":"alice"},{"id":"ad1","context":"In every schema","criterion_a_plus":"C","criterion_b":"D","a_plus_criterion_id":"q1","b_criterion_id":"q2","independence_note":"independent","independence_confirmed_by":"alice","priority_note":"priority","priority_confirmed_by":"alice"}],"criteria":[{"id":"q1","class":"quality","scale":"binary"},{"id":"q2","class":"quality","scale":"binary"}],"profile":{"recomposition":{"confirmed_by":"alice"}}},"expected":{"status":"invalid","errors":["duplicate_descriptor_id:ad1","duplicate_descriptor_id:ad1"],"descriptor_count":2,"batch_limit":7,"descriptor_signature":"id=ad1|context=In all endpoints|a_plus=A|b=B|a_id=q1|b_id=q2|independence_note=independent|independence_by=alice|priority_note=priority|priority_by=alice|wording_note=|wording_by=||id=ad1|context=In every schema|a_plus=C|b=D|a_id=q1|b_id=q2|independence_note=independent|independence_by=alice|priority_note=priority|priority_by=alice|wording_note=|wording_by=||"}}
{"gate":"RUBRIC-ANALYTIC-1","case":"unknown-nonbinary-and-mismatched-confirmation","env":{"descriptors":[{"id":"ad1","context":"In all endpoints","criterion_a_plus":"A","criterion_b":"B","a_plus_criterion_id":"q3","b_criterion_id":"q2","independence_note":"independent","independence_confirmed_by":"bob","priority_note":"priority","priority_confirmed_by":"alice"}],"criteria":[{"id":"q1","class":"quality","scale":"binary"},{"id":"q2","class":"quality","scale":"anchored_0_2"}],"profile":{"recomposition":{"confirmed_by":"alice"}}},"expected":{"status":"invalid","errors":["ad1:unknown_a_plus_criterion:q3","ad1:b_not_binary_quality:q2","ad1:independence_confirmation_mismatch"],"descriptor_count":1,"batch_limit":7,"descriptor_signature":"id=ad1|context=In all endpoints|a_plus=A|b=B|a_id=q3|b_id=q2|independence_note=independent|independence_by=bob|priority_note=priority|priority_by=alice|wording_note=|wording_by=||"}}
{"gate":"RUBRIC-ANALYTIC-1","case":"batch-limit-exceeded","env":{"descriptors":[{"id":"ad1","context":"c1","criterion_a_plus":"a1","criterion_b":"b1","a_plus_criterion_id":"q1","b_criterion_id":"q2","independence_note":"i1","independence_confirmed_by":"alice","priority_note":"p1","priority_confirmed_by":"alice"},{"id":"ad2","context":"c2","criterion_a_plus":"a2","criterion_b":"b2","a_plus_criterion_id":"q1","b_criterion_id":"q2","independence_note":"i2","independence_confirmed_by":"alice","priority_note":"p2","priority_confirmed_by":"alice"},{"id":"ad3","context":"c3","criterion_a_plus":"a3","criterion_b":"b3","a_plus_criterion_id":"q1","b_criterion_id":"q2","independence_note":"i3","independence_confirmed_by":"alice","priority_note":"p3","priority_confirmed_by":"alice"},{"id":"ad4","context":"c4","criterion_a_plus":"a4","criterion_b":"b4","a_plus_criterion_id":"q1","b_criterion_id":"q2","independence_note":"i4","independence_confirmed_by":"alice","priority_note":"p4","priority_confirmed_by":"alice"},{"id":"ad5","context":"c5","criterion_a_plus":"a5","criterion_b":"b5","a_plus_criterion_id":"q1","b_criterion_id":"q2","independence_note":"i5","independence_confirmed_by":"alice","priority_note":"p5","priority_confirmed_by":"alice"},{"id":"ad6","context":"c6","criterion_a_plus":"a6","criterion_b":"b6","a_plus_criterion_id":"q1","b_criterion_id":"q2","independence_note":"i6","independence_confirmed_by":"alice","priority_note":"p6","priority_confirmed_by":"alice"},{"id":"ad7","context":"c7","criterion_a_plus":"a7","criterion_b":"b7","a_plus_criterion_id":"q1","b_criterion_id":"q2","independence_note":"i7","independence_confirmed_by":"alice","priority_note":"p7","priority_confirmed_by":"alice"},{"id":"ad8","context":"c8","criterion_a_plus":"a8","criterion_b":"b8","a_plus_criterion_id":"q1","b_criterion_id":"q2","independence_note":"i8","independence_confirmed_by":"alice","priority_note":"p8","priority_confirmed_by":"alice"}],"criteria":[{"id":"q1","class":"quality","scale":"binary"},{"id":"q2","class":"quality","scale":"binary"}],"profile":{"recomposition":{"confirmed_by":"alice"}}},"expected":{"status":"invalid","errors":["batch_limit_exceeded"],"descriptor_count":8,"batch_limit":7,"descriptor_signature":"id=ad1|context=c1|a_plus=a1|b=b1|a_id=q1|b_id=q2|independence_note=i1|independence_by=alice|priority_note=p1|priority_by=alice|wording_note=|wording_by=||id=ad2|context=c2|a_plus=a2|b=b2|a_id=q1|b_id=q2|independence_note=i2|independence_by=alice|priority_note=p2|priority_by=alice|wording_note=|wording_by=||id=ad3|context=c3|a_plus=a3|b=b3|a_id=q1|b_id=q2|independence_note=i3|independence_by=alice|priority_note=p3|priority_by=alice|wording_note=|wording_by=||id=ad4|context=c4|a_plus=a4|b=b4|a_id=q1|b_id=q2|independence_note=i4|independence_by=alice|priority_note=p4|priority_by=alice|wording_note=|wording_by=||id=ad5|context=c5|a_plus=a5|b=b5|a_id=q1|b_id=q2|independence_note=i5|independence_by=alice|priority_note=p5|priority_by=alice|wording_note=|wording_by=||id=ad6|context=c6|a_plus=a6|b=b6|a_id=q1|b_id=q2|independence_note=i6|independence_by=alice|priority_note=p6|priority_by=alice|wording_note=|wording_by=||id=ad7|context=c7|a_plus=a7|b=b7|a_id=q1|b_id=q2|independence_note=i7|independence_by=alice|priority_note=p7|priority_by=alice|wording_note=|wording_by=||id=ad8|context=c8|a_plus=a8|b=b8|a_id=q1|b_id=q2|independence_note=i8|independence_by=alice|priority_note=p8|priority_by=alice|wording_note=|wording_by=||"}}
{"gate":"RUBRIC-ANALYTIC-1","case":"no-descriptors","env":{"descriptors":[],"criteria":[],"profile":{"recomposition":{"confirmed_by":"alice"}}},"expected":{"status":"invalid","errors":["descriptors_required"],"descriptor_count":0,"batch_limit":7,"descriptor_signature":""}}
{"gate":"RUBRIC-ANALYTIC-1","case":"missing-expert-checks","env":{"descriptors":[{"id":"ad1","context":"In all endpoints","criterion_a_plus":"A","criterion_b":"B","a_plus_criterion_id":"q1","b_criterion_id":"q2","independence_note":"","independence_confirmed_by":"","priority_note":"","priority_confirmed_by":""}],"criteria":[{"id":"q1","class":"quality","scale":"binary"},{"id":"q2","class":"quality","scale":"binary"}],"profile":{"recomposition":{"confirmed_by":"alice"}}},"expected":{"status":"invalid","errors":["ad1:independence_note_required","ad1:priority_note_required","ad1:independence_confirmed_by_required","ad1:priority_confirmed_by_required"],"descriptor_count":1,"batch_limit":7,"descriptor_signature":"id=ad1|context=In all endpoints|a_plus=A|b=B|a_id=q1|b_id=q2|independence_note=|independence_by=|priority_note=|priority_by=|wording_note=|wording_by=||"}}
{"gate":"RUBRIC-ANALYTIC-1","case":"same-link-and-identical-text","env":{"descriptors":[{"id":"ad1","context":"In all endpoints","criterion_a_plus":"A","criterion_b":"A","a_plus_criterion_id":"q1","b_criterion_id":"q1","independence_note":"independent","independence_confirmed_by":"alice","priority_note":"priority","priority_confirmed_by":"alice"}],"criteria":[{"id":"q1","class":"quality","scale":"binary"}],"profile":{"recomposition":{"confirmed_by":"alice"}}},"expected":{"status":"invalid","errors":["ad1:identical_a_plus_and_b","ad1:linked_criteria_must_differ","ad1:b_role_conflict:q1"],"descriptor_count":1,"batch_limit":7,"descriptor_signature":"id=ad1|context=In all endpoints|a_plus=A|b=A|a_id=q1|b_id=q1|independence_note=independent|independence_by=alice|priority_note=priority|priority_by=alice|wording_note=|wording_by=||"}}
{"gate":"RUBRIC-ANALYTIC-1","case":"case-only-a-plus-b-remains-structural-valid","env":{"descriptors":[{"id":"ad1","context":"In all endpoints","criterion_a_plus":"The HTTP status is documented","criterion_b":"the http status is documented","a_plus_criterion_id":"q1","b_criterion_id":"q2","independence_note":"Case variants are the same check","independence_confirmed_by":"alice","priority_note":"priority","priority_confirmed_by":"alice"}],"criteria":[{"id":"q1","class":"quality","scale":"binary"},{"id":"q2","class":"quality","scale":"binary"}],"profile":{"recomposition":{"confirmed_by":"alice"}}},"expected":{"status":"valid","errors":[],"descriptor_count":1,"batch_limit":7,"descriptor_signature":"id=ad1|context=In all endpoints|a_plus=The HTTP status is documented|b=the http status is documented|a_id=q1|b_id=q2|independence_note=Case variants are the same check|independence_by=alice|priority_note=priority|priority_by=alice|wording_note=|wording_by=||"}}
{"gate":"RUBRIC-ANALYTIC-1","case":"cross-descriptor-role-conflict","env":{"descriptors":[{"id":"ad1","context":"In all endpoints","criterion_a_plus":"The status is documented","criterion_b":"A recovery hint is included","a_plus_criterion_id":"q1","b_criterion_id":"q2","independence_note":"independent","independence_confirmed_by":"alice","priority_note":"status matters more","priority_confirmed_by":"alice"},{"id":"ad2","context":"In all schemas","criterion_a_plus":"A recovery hint is included","criterion_b":"The status is documented","a_plus_criterion_id":"q2","b_criterion_id":"q1","independence_note":"independent","independence_confirmed_by":"alice","priority_note":"contradictory priority","priority_confirmed_by":"alice"}],"criteria":[{"id":"q1","class":"quality","scale":"binary"},{"id":"q2","class":"quality","scale":"binary"}],"profile":{"recomposition":{"confirmed_by":"alice"}}},"expected":{"status":"invalid","errors":["ad2:a_plus_role_conflict:q2","ad2:b_role_conflict:q1"],"descriptor_count":2,"batch_limit":7,"descriptor_signature":"id=ad1|context=In all endpoints|a_plus=The status is documented|b=A recovery hint is included|a_id=q1|b_id=q2|independence_note=independent|independence_by=alice|priority_note=status matters more|priority_by=alice|wording_note=|wording_by=||id=ad2|context=In all schemas|a_plus=A recovery hint is included|b=The status is documented|a_id=q2|b_id=q1|independence_note=independent|independence_by=alice|priority_note=contradictory priority|priority_by=alice|wording_note=|wording_by=||"}}
```

### Gate `RUBRIC-ANALYTIC-EMIT-1`

Analytic-run render eligibility. This is the analytic counterpart of
`RUBRIC-EMIT-1`, not a second convergence loop. Non-analytic runs continue to
use `RUBRIC-EMIT-1`; analytic runs must additionally carry a valid,
non-empty `RUBRIC-ANALYTIC-1` receipt.

- form:

```lisp
(begin
  (define nonblank (lambda (v) (and (stringp v) (> (length v) 0))))
  (define field (lambda (o k) (if (and (listp o) (not (is_null o))) (assoc k o) nil)))
  (define text (lambda (o k) (let ((v (field o k))) (if (nonblank v) v ""))))
  (define err (lambda (bad code) (if bad (list code) (list))))
  (define flatten (lambda (xss) (if (is_null xss) (list) (append (car xss) (flatten (cdr xss))))))
  (define receipt-valid (lambda (r) (and (listp r) (not (is_null r)) (string= (text r "status") "valid"))))
  (define receipt-count (lambda (r) (let ((n (field r "descriptor_count"))) (if (numberp n) n 0))))
  (define descriptor-signature
    (lambda (ds)
      (if (is_null ds) ""
        (concat "id=" (text (car ds) "id")
                "|context=" (text (car ds) "context")
                "|a_plus=" (text (car ds) "criterion_a_plus")
                "|b=" (text (car ds) "criterion_b")
                "|a_id=" (text (car ds) "a_plus_criterion_id")
                "|b_id=" (text (car ds) "b_criterion_id")
                "|independence_note=" (text (car ds) "independence_note")
                "|independence_by=" (text (car ds) "independence_confirmed_by")
                "|priority_note=" (text (car ds) "priority_note")
                "|priority_by=" (text (car ds) "priority_confirmed_by")
                "|wording_note=" (text (car ds) "wording_review_note")
                "|wording_by=" (text (car ds) "wording_reviewed_by")
                "||" (descriptor-signature (cdr ds))))))
  (if (not (and (listp domain_receipt) (listp draft_receipt) (listp compose_receipt) (listp analytic_receipt) (listp descriptors)))
      (list (list "status" "invalid_inputs") (list "emit" false) (list "errors" (list "receipts_required")))
      (let ((errs (flatten (list
                    (err (not (receipt-valid domain_receipt)) "domain_not_valid")
                    (err (not (receipt-valid draft_receipt)) "draft_not_valid")
                    (err (not (receipt-valid compose_receipt)) "compose_not_valid")
                    (err (not (receipt-valid analytic_receipt)) "analytic_not_valid")
                    (err (<= (receipt-count analytic_receipt) 0) "analytic_descriptors_required")
                    (err (not (string= (descriptor-signature descriptors) (text analytic_receipt "descriptor_signature"))) "analytic_receipt_descriptor_mismatch")))))
        (list (list "status" (if (is_null errs) "emit" "blocked"))
              (list "emit" (if (is_null errs) t false))
              (list "errors" errs)))))
```

- env: `{ "domain_receipt": <object>, "draft_receipt": <object>, "compose_receipt": <object>, "analytic_receipt": <RUBRIC-ANALYTIC-1 receipt>, "descriptors": <the same AnalyticDescriptor array passed to the draft render> }`
- The emit gate recomputes `descriptor_signature` from `descriptors` and
  requires it to equal the analytic receipt's value. A receipt from an earlier
  or different descriptor array cannot authorize the analytic render.
- receipts:

```lisp-receipts
{"gate":"RUBRIC-ANALYTIC-EMIT-1","case":"all-valid-emits","env":{"domain_receipt":{"status":"valid"},"draft_receipt":{"status":"valid"},"compose_receipt":{"status":"valid"},"analytic_receipt":{"status":"valid","descriptor_count":1,"descriptor_signature":"id=ad1|context=In all endpoints of the API specification|a_plus=The HTTP status is documented|b=A recovery hint is included|a_id=q1|b_id=q2|independence_note=An endpoint can document status without a recovery hint, and vice versa|independence_by=alice|priority_note=Missing status is more consequential than a missing recovery hint|priority_by=alice|wording_note=|wording_by=||"},"descriptors":[{"id":"ad1","context":"In all endpoints of the API specification","criterion_a_plus":"The HTTP status is documented","criterion_b":"A recovery hint is included","a_plus_criterion_id":"q1","b_criterion_id":"q2","independence_note":"An endpoint can document status without a recovery hint, and vice versa","independence_confirmed_by":"alice","priority_note":"Missing status is more consequential than a missing recovery hint","priority_confirmed_by":"alice"}]},"expected":{"status":"emit","emit":true,"errors":[]}}
{"gate":"RUBRIC-ANALYTIC-EMIT-1","case":"mandatory-failure-fixture-emit","env":{"domain_receipt":{"status":"valid"},"draft_receipt":{"status":"valid"},"compose_receipt":{"status":"valid"},"analytic_receipt":{"status":"valid","descriptor_count":1,"descriptor_signature":"id=ad1|context=In all endpoints|a_plus=The HTTP status is documented|b=A recovery hint is included|a_id=q1|b_id=q2|independence_note=Status and recovery hints are independently checkable|independence_by=fixture_expert|priority_note=Status is more consequential|priority_by=fixture_expert|wording_note=|wording_by=||"},"descriptors":[{"id":"ad1","context":"In all endpoints","criterion_a_plus":"The HTTP status is documented","criterion_b":"A recovery hint is included","a_plus_criterion_id":"q1","b_criterion_id":"q2","independence_note":"Status and recovery hints are independently checkable","independence_confirmed_by":"fixture_expert","priority_note":"Status is more consequential","priority_confirmed_by":"fixture_expert"}]},"expected":{"status":"emit","emit":true,"errors":[]}}
{"gate":"RUBRIC-ANALYTIC-EMIT-1","case":"valid-analytic-needs-descriptors","env":{"domain_receipt":{"status":"valid"},"draft_receipt":{"status":"valid"},"compose_receipt":{"status":"valid"},"analytic_receipt":{"status":"valid","descriptor_count":0,"descriptor_signature":""},"descriptors":[]},"expected":{"status":"blocked","emit":false,"errors":["analytic_descriptors_required"]}}
{"gate":"RUBRIC-ANALYTIC-EMIT-1","case":"analytic-invalid-blocks","env":{"domain_receipt":{"status":"valid"},"draft_receipt":{"status":"valid"},"compose_receipt":{"status":"valid"},"analytic_receipt":{"status":"invalid","descriptor_count":1,"descriptor_signature":"id=ad1|context=In all endpoints of the API specification|a_plus=The HTTP status is documented|b=A recovery hint is included|a_id=q1|b_id=q2|independence_note=An endpoint can document status without a recovery hint, and vice versa|independence_by=alice|priority_note=Missing status is more consequential than a missing recovery hint|priority_by=alice|wording_note=|wording_by=||"},"descriptors":[{"id":"ad1","context":"In all endpoints of the API specification","criterion_a_plus":"The HTTP status is documented","criterion_b":"A recovery hint is included","a_plus_criterion_id":"q1","b_criterion_id":"q2","independence_note":"An endpoint can document status without a recovery hint, and vice versa","independence_confirmed_by":"alice","priority_note":"Missing status is more consequential than a missing recovery hint","priority_confirmed_by":"alice"}]},"expected":{"status":"blocked","emit":false,"errors":["analytic_not_valid"]}}
{"gate":"RUBRIC-ANALYTIC-EMIT-1","case":"base-invalid-blocks","env":{"domain_receipt":{"status":"invalid"},"draft_receipt":{"status":"valid"},"compose_receipt":{"status":"valid"},"analytic_receipt":{"status":"valid","descriptor_count":1,"descriptor_signature":"id=ad1|context=In all endpoints of the API specification|a_plus=The HTTP status is documented|b=A recovery hint is included|a_id=q1|b_id=q2|independence_note=An endpoint can document status without a recovery hint, and vice versa|independence_by=alice|priority_note=Missing status is more consequential than a missing recovery hint|priority_by=alice|wording_note=|wording_by=||"},"descriptors":[{"id":"ad1","context":"In all endpoints of the API specification","criterion_a_plus":"The HTTP status is documented","criterion_b":"A recovery hint is included","a_plus_criterion_id":"q1","b_criterion_id":"q2","independence_note":"An endpoint can document status without a recovery hint, and vice versa","independence_confirmed_by":"alice","priority_note":"Missing status is more consequential than a missing recovery hint","priority_confirmed_by":"alice"}]},"expected":{"status":"blocked","emit":false,"errors":["domain_not_valid"]}}
{"gate":"RUBRIC-ANALYTIC-EMIT-1","case":"empty-analytic-receipt-blocks","env":{"domain_receipt":{"status":"valid"},"draft_receipt":{"status":"valid"},"compose_receipt":{"status":"valid"},"analytic_receipt":{},"descriptors":[{"id":"ad1","context":"In all endpoints of the API specification","criterion_a_plus":"The HTTP status is documented","criterion_b":"A recovery hint is included","a_plus_criterion_id":"q1","b_criterion_id":"q2","independence_note":"An endpoint can document status without a recovery hint, and vice versa","independence_confirmed_by":"alice","priority_note":"Missing status is more consequential than a missing recovery hint","priority_confirmed_by":"alice"}]},"expected":{"status":"blocked","emit":false,"errors":["analytic_not_valid","analytic_descriptors_required","analytic_receipt_descriptor_mismatch"]}}
{"gate":"RUBRIC-ANALYTIC-EMIT-1","case":"stale-receipt-blocks","env":{"domain_receipt":{"status":"valid"},"draft_receipt":{"status":"valid"},"compose_receipt":{"status":"valid"},"analytic_receipt":{"status":"valid","descriptor_count":1,"descriptor_signature":"stale-signature"},"descriptors":[{"id":"ad1","context":"In all endpoints of the API specification","criterion_a_plus":"The HTTP status is documented","criterion_b":"A recovery hint is included","a_plus_criterion_id":"q1","b_criterion_id":"q2","independence_note":"An endpoint can document status without a recovery hint, and vice versa","independence_confirmed_by":"alice","priority_note":"Missing status is more consequential than a missing recovery hint","priority_confirmed_by":"alice"}]},"expected":{"status":"blocked","emit":false,"errors":["analytic_receipt_descriptor_mismatch"]}}
```
