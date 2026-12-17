;; dme-2-adapter gate — the DME-2 0.1% surface cap over an adapter
;; receipt's projection. `in` = output of dme-measure.jq's
;; gate_dme2_adapter: {gate: "dme-2-adapter", manifest: {...}}.
;; The manifest is the adapter receipt's projected_weights_touched,
;; param_count (as total_weights) and projected_edited_share. A receipt
;; without a projection yields an empty manifest and the same
;; `manifest-missing-projection` refusal as the direct-edit DME-2 form.
(begin
 (define fld (lambda (k o) (if (listp o) (assoc k o) (list))))
 (cond ((not (listp in)) (quote inputs-not-an-object))
       ((not (eq (fld "gate" in) "dme-2-adapter")) (quote env-built-for-another-gate))
       (t (let ((manifest (fld "manifest" in)))
            (let ((touched (fld "projected_weights_touched" manifest))
                  (total (fld "total_weights" manifest))
                  (share (fld "projected_edited_share" manifest)))
              (cond ((not (and (numberp touched) (numberp total) (> total 0)))
                     (list "manifest-missing-projection"
                           (list (list "projected_weights_touched" touched)
                                 (list "total_weights" total))))
                    ((and (numberp share) (> (abs (- share (/ touched total))) 0.000001))
                     (list "manifest-share-disagrees-with-counts"
                           (list (list "stated" share)
                                 (list "computed" (/ touched total)))))
                    (t (list (if (<= touched (* total 0.001)) "within-budget" "over-budget")
                             (list (list "edited_weights" touched)
                                   (list "budget" (* total 0.001))
                                   (list "share" (/ touched total)))))))))))