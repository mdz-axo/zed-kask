(begin
  ;; Adaptive GitHub follows filter (D-region, PDCA-evolvable without recompiling Rust).
  ;; Single-pass scan over `events` collecting artifacts, star/fork pairs, and oldest ts.
  ;; Env: { "events": [...], "window_start": <int>, "window_end": <int>,
  ;;        "quota_per_author": <int>, "min_convergence": <int> }
  (define field (lambda (o k) (if (and (listp o) (not (is_null o))) (assoc k o) nil)))
  (define text (lambda (o k) (let ((v (field o k))) (if (stringp v) v ""))))
  (define num (lambda (o k) (let ((v (field o k))) (if (numberp v) v 0))))
  (define count-key (lambda (k ks) (if (is_null ks) 0 (+ (if (string= k (car ks)) 1 0) (count-key k (cdr ks))))))
  (define uniq-add (lambda (x xs) (if (member x xs) xs (cons x xs))))

  (define pair-repo (lambda (p) (car p)))
  (define pair-actor (lambda (p) (car (cdr p))))

  (define repo-actors
    (lambda (repo ps acc)
      (if (is_null ps) acc
          (if (string= (pair-repo (car ps)) repo)
              (repo-actors repo (cdr ps) (uniq-add (pair-actor (car ps)) acc))
              (repo-actors repo (cdr ps) acc)))))

  (define star-repos
    (lambda (ps acc)
      (if (is_null ps) acc
          (star-repos (cdr ps) (uniq-add (pair-repo (car ps)) acc)))))

  (define convergent
    (lambda (repos ps)
      (if (is_null repos) (list)
          (let ((r (car repos))
                (actors (repo-actors (car repos) ps (list))))
            (if (>= (length actors) min_convergence)
                (cons (list (list "kind" "github_convergence")
                            (list "repo" r)
                            (list "actors" actors)
                            (list "actor_count" (length actors))
                            (list "evidence_ref" (concat "github:repo:" r)))
                      (convergent (cdr repos) ps))
                (convergent (cdr repos) ps))))))

  ;; Single-pass accumulator: (arts star-pairs seen-authors oldest)
  (define scan
    (lambda (es arts sps seen oldest)
      (if (is_null es)
          (let ((convs (convergent (star-repos sps (list)) sps)))
            (list (list "raw_events" (length events))
                  (list "artifacts" (reverse arts))
                  (list "convergent" convs)
                  (list "capped_300" (and (>= (length events) 250) (> oldest window_start)))))
          (let ((e (car es))
                (t0 (num (car es) "created_at")))
            (let ((next-oldest (if (and (> t0 0) (or (= oldest 0) (< t0 oldest))) t0 oldest)))
              (if (or (< t0 window_start) (> t0 window_end))
                  (scan (cdr es) arts sps seen next-oldest)
                  (let ((tp (text e "type")))
                    (cond
                      ((or (string= tp "WatchEvent") (string= tp "ForkEvent"))
                       (scan (cdr es) arts (cons (list (text e "repo") (text e "actor")) sps) seen next-oldest))
                      ((and (string= tp "ReleaseEvent")
                            (< (count-key (text e "repo") seen) quota_per_author))
                       (let ((repo (text e "repo"))
                             (tag (text e "tag")))
                         (scan (cdr es)
                               (cons (list (list "kind" "github_release")
                                           (list "actor" (text e "actor"))
                                           (list "repo" repo)
                                           (list "tag" tag)
                                           (list "name" (text e "name"))
                                           (list "url" (text e "url"))
                                           (list "evidence_ref" (concat "github:release:" repo "@" tag)))
                                     arts)
                               sps (cons repo seen) next-oldest)))
                      ((and (string= tp "CreateEvent")
                            (string= (text e "ref_type") "repository")
                            (< (count-key (text e "actor") seen) quota_per_author))
                       (let ((actor (text e "actor"))
                             (repo (text e "repo")))
                         (scan (cdr es)
                               (cons (list (list "kind" "github_new_repo")
                                           (list "actor" actor)
                                           (list "repo" repo)
                                           (list "evidence_ref" (concat "github:repo:" repo)))
                                     arts)
                               sps (cons actor seen) next-oldest)))
                      (t (scan (cdr es) arts sps seen next-oldest))))))))))

  (scan events (list) (list) (list) 0))
