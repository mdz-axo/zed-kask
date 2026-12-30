(begin
  ;; Adaptive HuggingFace follows filter (D-region, PDCA-evolvable without recompiling Rust).
  ;; Separates original post-training models & datasets from derivative quant mirrors.
  ;; Env: { "records": [...], "window_start": <int>, "window_end": <int>, "quota_per_author": <int> }
  (define field (lambda (o k) (if (and (listp o) (not (is_null o))) (assoc k o) nil)))
  (define text (lambda (o k) (let ((v (field o k))) (if (stringp v) v ""))))
  (define num (lambda (o k) (let ((v (field o k))) (if (numberp v) v 0))))
  (define in-win (lambda (r) (let ((t0 (num r "created_at"))) (or (= t0 0) (and (>= t0 window_start) (<= t0 window_end))))))
  (define count-key (lambda (k ks) (if (is_null ks) 0 (+ (if (string= k (car ks)) 1 0) (count-key k (cdr ks))))))

  (define quant-tags (list "gguf" "mlx" "jang" "quantized" "awq" "gptq" "exl2"))
  (define has-quant-tag
    (lambda (ts)
      (if (is_null ts) false
          (if (and (stringp (car ts)) (member (car ts) quant-tags))
              true
              (has-quant-tag (cdr ts))))))

  (define is-quant-id
    (lambda (id)
      (or (string-contains "GGUF" id) (string-contains "gguf" id)
          (string-contains "JANG" id) (string-contains "MLX" id)
          (string-contains "AWQ" id) (string-contains "GPTQ" id)
          (string-contains "EXL2" id))))

  (define is-derivative
    (lambda (r)
      (and (string= (text r "kind") "model")
           (or (is-quant-id (text r "id"))
               (let ((ts (field r "tags"))) (and (listp ts) (has-quant-tag ts)))))))

  (define walk
    (lambda (rs seen-authors kept derivs)
      (if (is_null rs)
          (list (list "raw_records" (length records))
                (list "items" (reverse kept))
                (list "derivative_quants_filtered" derivs))
          (let ((r (car rs))
                (author (text (car rs) "author"))
                (id (text (car rs) "id"))
                (kind (text (car rs) "kind")))
            (cond
              ((not (in-win r)) (walk (cdr rs) seen-authors kept derivs))
              ((is-derivative r) (walk (cdr rs) seen-authors kept (+ derivs 1)))
              ((>= (count-key author seen-authors) quota_per_author)
               (walk (cdr rs) seen-authors kept derivs))
              (t (walk (cdr rs)
                       (cons author seen-authors)
                       (cons (list (list "kind" (concat "hf_" kind))
                                   (list "author" author)
                                   (list "id" id)
                                   (list "pipeline" (text r "pipeline"))
                                   (list "likes" (num r "likes"))
                                   (list "downloads" (num r "downloads"))
                                   (list "evidence_ref" (concat "hf:" kind ":" id)))
                             kept)
                       derivs)))))))

  (walk records (list) (list) 0))
