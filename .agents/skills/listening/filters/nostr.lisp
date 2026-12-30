(begin
  ;; Adaptive 4-lane Nostr event filter (D-region, PDCA-evolvable without recompiling Rust).
  ;; Drops MLS KeyPackages (30443), reactions (7), deletions (5), app-data (30078), and low-entropy chatter.
  ;; Applies rational inverse-frequency quiet-voice boost: 1.0 / (2 + kind1_count).
  ;; Env: { "events": [{id, author, kind, created_at, content, title}], "quota_per_author": <int> }
  (define field (lambda (o k) (if (and (listp o) (not (is_null o))) (assoc k o) nil)))
  (define text (lambda (o k) (let ((v (field o k))) (if (stringp v) v ""))))
  (define num (lambda (o k) (let ((v (field o k))) (if (numberp v) v 0))))
  (define count-key (lambda (k ks) (if (is_null ks) 0 (+ (if (string= k (car ks)) 1 0) (count-key k (cdr ks))))))

  (define artifact-kinds (list 30617 30618 1617 1618 1619 1621 1630 1631 1632 1633 30063 3063 32267 31990 35128 35129 30002))
  (define longform-kinds (list 30023 30817 30818 21))
  (define short-kinds (list 1 1111))
  (define chatter-words (list "gm" "GM" "gn" "GN" "yes" "no" "ok" "lol" "who?" "test" "test reply"))

  (define lane-of
    (lambda (k)
      (cond
        ((member k artifact-kinds) "artifact")
        ((member k longform-kinds) "long_form")
        ((member k short-kinds) "short_note")
        (t "noise"))))

  (define is-chatter
    (lambda (c)
      (and (not (string-contains "https://" c))
           (or (member c chatter-words) (< (length c) 20)))))

  (define kind1-count
    (lambda (author es)
      (if (is_null es) 0
          (+ (if (and (= (num (car es) "kind") 1) (string= (text (car es) "author") author)) 1 0)
             (kind1-count author (cdr es))))))

  (define walk
    (lambda (es seen-authors kept dropped)
      (if (is_null es)
          (list (list "raw_events" (length events))
                (list "items" (reverse kept))
                (list "dropped_noise" dropped))
          (let ((e (car es))
                (k (num (car es) "kind"))
                (author (text (car es) "author"))
                (content (text (car es) "content"))
                (lane (lane-of (num (car es) "kind"))))
            (cond
              ((string= lane "noise") (walk (cdr es) seen-authors kept (+ dropped 1)))
              ((and (string= lane "short_note") (is-chatter content))
               (walk (cdr es) seen-authors kept (+ dropped 1)))
              ((>= (count-key author seen-authors) quota_per_author)
               (walk (cdr es) seen-authors kept (+ dropped 1)))
              (t (let ((boost (/ 1.0 (+ 2 (kind1-count author events)))))
                   (walk (cdr es)
                         (cons author seen-authors)
                         (cons (list (list "id" (text e "id"))
                                     (list "author" author)
                                     (list "kind" k)
                                     (list "lane" lane)
                                     (list "quiet_boost" boost)
                                     (list "title" (text e "title"))
                                     (list "evidence_ref" (concat "nostr:event:" (text e "id"))))
                               kept)
                         dropped))))))))

  (walk events (list) (list) 0))
