use super::*;
use std::rc::Weak;

type CheckpointObserver = Box<dyn FnMut(&'static str, usize)>;
thread_local! {
    static CHECKPOINT_OBSERVER: RefCell<Option<CheckpointObserver>> = RefCell::new(None);
}

pub(super) fn observe_checkpoint(phase: &'static str, units: usize) {
    CHECKPOINT_OBSERVER.with_borrow_mut(|observer| {
        if let Some(observer) = observer {
            observer(phase, units);
        }
    });
}

struct CheckpointProbe;

impl CheckpointProbe {
    fn start(observer: impl FnMut(&'static str, usize) + 'static) -> Self {
        CHECKPOINT_OBSERVER.with_borrow_mut(|slot| {
            assert!(slot.is_none(), "observer must not nest");
            *slot = Some(Box::new(observer));
        });
        Self
    }
}

impl Drop for CheckpointProbe {
    fn drop(&mut self) {
        CHECKPOINT_OBSERVER.with_borrow_mut(|slot| *slot = None);
    }
}

/// expect: "A pre-cancelled public invocation allocates no scopes" [H6A]
#[test]
fn h6a_pre_cancelled_public_entry() {
    let flag = Arc::new(AtomicBool::new(false));
    flag.store(true, Ordering::Release);
    let _probe = ScopeProbe::start(None);
    let result = eval_sandboxed_with_cancellation("42", &Value::Null, 100_000, 1024, flag.clone());
    assert!(matches!(result, Err(LispError::Cancelled)));
    assert_eq!(
        result.expect_err("cancelled").to_string(),
        "Lisp evaluation cancelled"
    );
    assert!(
        flag.load(Ordering::Acquire),
        "the evaluator must never reset the flag"
    );
    OBSERVED_SCOPES.with_borrow(|observation| {
        assert!(observation.as_ref().expect("scope probe").scopes.is_empty());
    });
}

/// expect: "External cancellation stops real workers at bounded checkpoints, after complete teardown" [H6A]
#[test]
fn h6a_worker_cancellation_checkpoints_and_teardown() {
    use std::sync::mpsc::sync_channel;
    use std::time::Duration;

    let cycle =
        "(define root (lambda () root)) (let () (begin (define orphan (lambda () orphan)) 0))";
    let cases = [
        (
            "source",
            format!(";{}\n42", "é".repeat(2048)),
            Value::Null,
            1200,
            false,
        ),
        (
            "source",
            format!("\"{}\"", "🦎".repeat(2048)),
            Value::Null,
            1200,
            false,
        ),
        (
            "unescape",
            format!("\"{}\"", "\\né".repeat(2048)),
            Value::Null,
            1200,
            false,
        ),
        ("infix", "1 + ".repeat(512) + "1", Value::Null, 100, false),
        (
            "json-traversal",
            "xs".into(),
            serde_json::json!({"xs": vec![1; 512]}),
            100,
            false,
        ),
        (
            "list",
            format!("{cycle} (reverse xs)"),
            serde_json::json!({"xs": vec![1; 512]}),
            100,
            true,
        ),
        (
            "list-build",
            format!("{cycle} (reverse xs)"),
            serde_json::json!({"xs": vec![1; 512]}),
            100,
            true,
        ),
        (
            "equality",
            format!("{cycle} (eq xs xs)"),
            serde_json::json!({"xs": vec![1; 512]}),
            100,
            true,
        ),
        (
            "value-traversal",
            format!("{cycle} xs"),
            serde_json::json!({"xs": vec![1; 512]}),
            100,
            true,
        ),
        (
            "output-depth",
            format!("{cycle} xs"),
            serde_json::json!({"xs": vec![1; 512]}),
            100,
            true,
        ),
        (
            "output-write",
            format!("{cycle} seed"),
            serde_json::json!({"seed": "\0".repeat(4096)}),
            100,
            true,
        ),
        (
            "cond",
            format!("{cycle} (cond {})", "() ".repeat(1000)),
            Value::Null,
            100,
            true,
        ),
        (
            "work",
            format!("{cycle} (define f (lambda () (f))) (f)"),
            Value::Null,
            0,
            true,
        ),
    ];
    for (phase, form, env, threshold, expect_scopes) in cases {
        if phase == "cond" {
            assert_eq!(
                eval_sandboxed_with_budget(&form, &env, MAX_STEPS, 1024)
                    .expect("empty cond clauses preserve nil"),
                Value::Null,
            );
            let steps = minimal_steps(&form, &env, 1024);
            assert_eq!(steps, 4128, "clause cancellation must not add work charges");
            eprintln!("H6A cond default: minimal_steps={steps}");
        }
        let flag = Arc::new(AtomicBool::new(false));
        let worker_flag = flag.clone();
        let (reached_tx, reached_rx) = sync_channel(1);
        let (resume_tx, resume_rx) = sync_channel(1);
        let (done_tx, done_rx) = sync_channel(1);
        let worker = std::thread::spawn(move || {
            let scope_probe = ScopeProbe::start(None);
            let mut visits = 0;
            let mut units_seen = 0;
            let mut max_units = 0;
            let mut previous_offset = 0;
            let mut parked = false;
            let _checkpoint_probe = CheckpointProbe::start(move |observed, units| {
                if observed != phase || parked {
                    return;
                }
                visits += 1;
                if phase == "cond" {
                    // Only the actual cond loop emits this label/index;
                    // empty collect_list calls emit no list checkpoints.
                    assert_eq!(units, visits - 1, "every skipped clause must check");
                    max_units = max_units.max(units - previous_offset);
                    previous_offset = units;
                    units_seen = units;
                } else if matches!(phase, "source" | "unescape" | "list" | "list-build") {
                    // Actual iterator byte/node positions, not claimed
                    // chunk sizes. Each new list starts at index zero.
                    if matches!(phase, "list" | "list-build") && units == 0 {
                        previous_offset = 0;
                    }
                    assert!(units >= previous_offset);
                    max_units = max_units.max(units - previous_offset);
                    previous_offset = units;
                    units_seen = units;
                } else {
                    units_seen += units;
                    max_units = max_units.max(units);
                }
                let scope_count = OBSERVED_SCOPES.with_borrow(|observation| {
                    observation.as_ref().expect("scope probe").scopes.len()
                });
                let reached = if phase == "work" {
                    scope_count >= 12
                } else {
                    visits >= threshold
                };
                if reached {
                    parked = true;
                    reached_tx
                        .send((visits, units_seen, max_units, scope_count))
                        .expect("checkpoint receipt");
                    resume_rx
                        .recv_timeout(Duration::from_secs(5))
                        .expect("caller resumes worker");
                }
            });
            let result =
                eval_sandboxed_with_cancellation(&form, &env, MAX_STEPS, 1024, worker_flag.clone());
            assert!(
                matches!(result, Err(LispError::Cancelled)),
                "{phase}: {result:?}"
            );
            assert!(worker_flag.load(Ordering::Acquire));
            if expect_scopes {
                scope_probe.assert_reclaimed();
            } else {
                OBSERVED_SCOPES.with_borrow(|observation| {
                    assert!(observation.as_ref().expect("scope probe").scopes.is_empty());
                });
            }
            // Acknowledgment follows weak-probe proof, never just the flag store.
            done_tx.send(()).expect("teardown receipt");
        });
        let (visits, units, max_units, scope_count) = reached_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("real evaluator reaches checkpoint");
        eprintln!(
            "H6A {phase}: visits={visits} position_or_units={units} max_gap={max_units} scopes={scope_count}"
        );
        assert!(visits > 0);
        if phase == "cond" {
            assert_eq!((visits, units, max_units), (100, 99, 1));
            assert!(max_units <= 64, "empty-clause checkpoint spacing");
        } else if matches!(phase, "source" | "unescape") {
            assert!(units > 1024, "the actual scan must cross a chunk boundary");
            assert!(max_units <= 4, "at most one UTF-8 scalar per check");
        } else if phase != "work" {
            assert!(max_units <= 2, "at most two visited nodes per check");
        }
        if expect_scopes {
            assert!(
                scope_count >= 2,
                "root and orphan scopes must already exist"
            );
        }
        // The cancelled worker is still parked: no global/runtime control leaks.
        assert_eq!(
            eval_sandboxed("(+ 20 22)", &Value::Null).expect("independent default invocation"),
            Value::from(42)
        );
        flag.store(true, Ordering::Release);
        resume_tx.send(()).expect("resume cancelled worker");
        done_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("worker teardown acknowledged");
        worker.join().expect("worker exited without panic");
    }
}

/// expect: "Cancellation brackets native phases and final publication without skipping cleanup" [H6A]
#[test]
fn h6a_phase_fences_and_raw_environment_ownership() {
    let source =
        "(define f (lambda () f)) (let () (begin (define g (lambda () g)) 0)) (reverse xs)";
    for phase in [
        "json-input-before",
        "json-input-after",
        "json-output-before",
        "json-output-after",
        "native-before",
        "native-after",
        "output-count-before",
        "output-count-after",
        "publish",
    ] {
        let flag = Arc::new(AtomicBool::new(false));
        let signal = flag.clone();
        let _observer = CheckpointProbe::start(move |observed, _| {
            if observed == phase {
                signal.store(true, Ordering::Release);
            }
        });
        let probe = ScopeProbe::start(None);
        let result = eval_sandboxed_with_cancellation(
            source,
            &serde_json::json!({"xs": [1, 2, 3]}),
            MAX_STEPS,
            1024,
            flag,
        );
        assert!(
            matches!(result, Err(LispError::Cancelled)),
            "{phase}: {result:?}"
        );
        probe.assert_reclaimed();
    }
    // A separate JSON invocation's cancellation cannot clear a caller's raw root.
    let env = Rc::new(RefCell::new(Env::new_root()));
    for form in parse("(define f (lambda (x) (+ x 1)))").expect("raw definition") {
        eval(env.clone(), &form).expect("caller-owned definition");
    }
    assert!(matches!(
        eval_sandboxed_with_cancellation(
            "42",
            &Value::Null,
            MAX_STEPS,
            1024,
            Arc::new(AtomicBool::new(true))
        ),
        Err(LispError::Cancelled)
    ));
    let call = parse("(f 41)").expect("raw call");
    assert_eq!(
        eval(env.clone(), &call[0]).expect("raw root survives"),
        LispValue::Int(42)
    );
    env.borrow_mut().vars.clear();
}

/// expect: "Missing-key diagnostics never follow cyclic closure environments" [H6A]
#[test]
fn h6a_callable_keys_have_bounded_diagnostics() {
    for key in ["f", "(list f)", "car", "(list car)"] {
        let source = format!("(define f (lambda () f)) (assoc! {key} nil)");
        let probe = ScopeProbe::start(None);
        let error = eval_sandboxed_with_cancellation(
            &source,
            &Value::Null,
            MAX_STEPS,
            1024,
            Arc::new(AtomicBool::new(false)),
        )
        .expect_err("missing key");
        assert!(matches!(error, LispError::Runtime(_)), "{key}: {error}");
        let message = error.to_string();
        assert!(message.contains("not found") && message.contains("available keys: []"));
        assert!(message.contains(if key.contains('f') {
            "<lambda>"
        } else {
            "<native-function>"
        }));
        probe.assert_reclaimed();
    }
}

/// expect: "Output cancellation is distinct from quota and write_all cannot retry it" [H6A]
#[test]
fn h6a_output_cancellation_and_observer_unwind() {
    use std::io::Write;
    let flag = AtomicBool::new(true);
    let mut counter = OutputByteCounter {
        cancellation: Some(&flag),
        ..OutputByteCounter::default()
    };
    let error = counter.write_all(b"null").expect_err("cancelled writer");
    assert_eq!(error.kind(), std::io::ErrorKind::Other);
    assert!(counter.cancelled);
    assert!(!counter.exceeded);
    assert_eq!(counter.bytes, 0);
    let unwind = std::panic::catch_unwind(|| {
        let _observer = CheckpointProbe::start(|_, _| panic!("observer unwind"));
        eval_sandboxed("42", &Value::Null)
    });
    assert!(unwind.is_err());
    assert_eq!(
        eval_sandboxed("42", &Value::Null).expect("observer reset after unwind"),
        Value::from(42)
    );
}

/// expect: "Escaping amplification hits the pretty-document cap, not input/work admission" [H4B]
#[test]
fn h4b_sandbox_pretty_document_limit() {
    let env = serde_json::json!({"seed": "\0".repeat(174_759)});
    assert!(serde_json::to_vec(&env).expect("env JSON").len() < MAX_ENV_JSON_BYTES);
    for padding in [20, 21] {
        let form = format!(
            "(define f (lambda () f)) (concat seed \"{}\")",
            "x".repeat(padding)
        );
        let expected = Value::String(format!("{}{}", "\0".repeat(174_759), "x".repeat(padding)));
        assert_eq!(
            serde_json::to_vec_pretty(&expected).expect("oracle").len(),
            1_048_556 + padding
        );
        let probe = ScopeProbe::start(None);
        let result = eval_sandboxed_with_budget(&form, &env, 2_000_000, 1024);
        if padding == 20 {
            assert_eq!(result.expect("exact boundary must fit"), expected);
        } else {
            assert!(
                matches!(result, Err(LispError::Runtime(ref error))
                if error.contains("max_output_bytes") && error.contains("1048576")),
                "cap+1 must fail at the output-byte limit"
            );
        }
        probe.assert_reclaimed();
    }
}

/// expect: "Pretty-byte admission includes UTF-8, escapes, keys and layout exactly as serde emits" [H4B]
#[test]
fn h4b_formatter_boundaries_and_compatibility() {
    for value in [
        Value::Null,
        serde_json::json!([true, false, -7, 2.5, [], {}]),
        serde_json::json!({"é\n\"": ["\0\u{001f}\n\r\t\u{0008}\u{000c}\\\"", "🦎"]}),
    ] {
        let oracle = serde_json::to_string_pretty(&value).expect("serde oracle");
        assert_eq!(
            pretty_json_output_size(&value).expect("count"),
            oracle.len()
        );
        assert_eq!(format_json_output(&value).expect("format"), oracle);
    }
    for (unit, repeats, padding) in [
        ("x", MAX_OUTPUT_BYTES - 2, 0),
        ("é", (MAX_OUTPUT_BYTES - 2) / 2, 0),
        ("\0", 174_759, 20),
    ] {
        for extra in [0, 1] {
            let value = Value::String(format!(
                "{}{}",
                unit.repeat(repeats),
                "x".repeat(padding + extra)
            ));
            let oracle = serde_json::to_string_pretty(&value).expect("serde oracle");
            assert_eq!(oracle.len(), MAX_OUTPUT_BYTES + extra);
            OUTPUT_BUFFER_REQUESTS.with_borrow_mut(|requests| *requests = Some(Vec::new()));
            let result = format_json_output(&value);
            let requests = OUTPUT_BUFFER_REQUESTS
                .with_borrow_mut(|requests| requests.take().expect("allocation observation"));
            if extra == 0 {
                assert_eq!(requests, [MAX_OUTPUT_BYTES]);
                assert_eq!(result.expect("exact boundary"), oracle);
            } else {
                assert!(requests.is_empty(), "refusal must precede the final buffer");
                assert!(matches!(result, Err(LispError::Runtime(ref error))
                    if error.contains("max_output_bytes") && error.contains("1048576")));
            }
        }
    }
    for mut value in [serde_json::json!([[""]]), serde_json::json!({"é\n": ""})] {
        let overhead = serde_json::to_vec_pretty(&value)
            .expect("empty layout")
            .len();
        for extra in [0, 1] {
            let text = "x".repeat(MAX_OUTPUT_BYTES - overhead + extra);
            match &mut value {
                Value::Array(values) => values[0][0] = Value::String(text),
                Value::Object(values) => {
                    *values.values_mut().next().expect("one key") = Value::String(text)
                }
                _ => unreachable!("fixture container"),
            }
            assert_eq!(
                serde_json::to_vec_pretty(&value)
                    .expect("layout oracle")
                    .len(),
                MAX_OUTPUT_BYTES + extra
            );
            assert_eq!(format_json_output(&value).is_ok(), extra == 0);
        }
    }
    for form in ["", "; no program", "nil"] {
        let result = eval_sandboxed(form, &serde_json::json!({})).expect("null result");
        assert_eq!(format_json_output(&result).expect("null text"), "null");
    }
}

/// expect: "Only the final alist key projection counts, while existing work guards still apply" [H4B]
#[test]
fn h4b_output_duplicate_key_projection() {
    let seed = "\0".repeat(90_000);
    let env = serde_json::json!({"seed": seed});
    assert!(serde_json::to_vec(&env).expect("raw env").len() < MAX_ENV_JSON_BYTES);
    let form = "(list (list \"same\" seed) (list \"same\" seed) (list \"same\" 1))";
    let raw = serde_json::json!([["same", seed], ["same", seed], ["same", 1]]);
    assert!(
        serde_json::to_vec_pretty(&raw)
            .expect("preprojection oracle")
            .len()
            > MAX_OUTPUT_BYTES
    );
    let result =
        eval_sandboxed_with_budget(form, &env, MAX_STEPS, 1024).expect("small projected result");
    assert_eq!(result, serde_json::json!({"same": 1}));
    assert_eq!(
        format_json_output(&result).expect("object text"),
        "{\n  \"same\": 1\n}"
    );
    assert!(matches!(
        eval_sandboxed_with_budget(form, &env, 100, 1024),
        Err(LispError::StepLimitExceeded(100))
    ));
}

/// expect: "Projection to a JSON object requires every pair to be a 2-element list with a string key; empty, non-string-key, mixed-key and malformed shapes stay arrays" [H4B]
#[test]
fn h4b_projection_shape_precondition() {
    let form = "(list (list (list 1 \"one\") (list 2 \"two\")) (list (list \"k\" 1) (list 2 \"two\")) (list (list \"k\" 1) (list \"j\" 2)) (list) (list (list \"k\" 1 2)))";
    let result = eval_sandboxed(form, &serde_json::json!({})).expect("projection shapes");
    assert_eq!(
        result,
        serde_json::json!([
            [[1, "one"], [2, "two"]],
            [["k", 1], [2, "two"]],
            {"k": 1, "j": 2},
            [],
            [["k", 1, 2]]
        ])
    );
}

/// expect: "Counting is per-call, stops before accepting cap+1, and formatting guards raw Value depth" [H4B]
#[test]
fn h4b_counter_isolation_and_depth() {
    use std::io::Write;
    let mut counter = OutputByteCounter {
        bytes: MAX_OUTPUT_BYTES - 1,
        ..OutputByteCounter::default()
    };
    counter.write_all(b"x").expect("last byte fits");
    assert!(counter.write_all(b"x").is_err());
    assert_eq!(counter.bytes, MAX_OUTPUT_BYTES);
    assert!(counter.exceeded);
    let mut fresh = OutputByteCounter::default();
    fresh.write_all(b"null").expect("new counter");
    assert_eq!(fresh.bytes, 4);
    assert!(!fresh.exceeded);
    std::thread::scope(|scope| {
        for extra in [0, 1, 0, 1] {
            scope.spawn(move || {
                let value = Value::String("x".repeat(MAX_OUTPUT_BYTES - 2 + extra));
                assert_eq!(format_json_output(&value).is_ok(), extra == 0);
                assert_eq!(
                    format_json_output(&Value::Null).expect("fresh call"),
                    "null"
                );
            });
        }
    });
    for containers in [127, 128, 1024] {
        let mut value = Value::Null;
        for _ in 0..containers {
            value = Value::Array(vec![value]);
        }
        OUTPUT_BUFFER_REQUESTS.with_borrow_mut(|requests| *requests = Some(Vec::new()));
        let result = format_json_output(&value);
        let requests = OUTPUT_BUFFER_REQUESTS
            .with_borrow_mut(|requests| requests.take().expect("allocation observation"));
        if containers == 127 {
            let text = result.expect("legal depth");
            assert_eq!(requests, [text.len()]);
            assert_eq!(
                text,
                serde_json::to_string_pretty(&value).expect("serde oracle")
            );
        } else {
            assert!(
                requests.is_empty(),
                "depth refusal must precede the final buffer"
            );
            assert!(matches!(
                result,
                Err(LispError::OutputDepthLimitExceeded(128))
            ));
        }
        // The helper borrows raw Values; their owner still controls dropping
        // arbitrarily deep Rust-created data. Peel this fixture iteratively.
        while let Value::Array(mut values) = value {
            value = values.pop().expect("one child");
        }
    }
}

/// expect: "Source admission counts UTF-8 bytes and precedes tokenization" [H4A]
#[test]
fn h4a_source_admission_precedes_parsing() {
    for padding in ["x", "é"] {
        let source = format!("1;{}", padding.repeat((65_536 - 2) / padding.len()));
        assert_eq!(source.len(), 65_536);
        assert_eq!(
            eval_sandboxed_with_budget(&source, &serde_json::json!({}), 2_000_000, 8192)
                .expect("exact source ceiling is admitted"),
            serde_json::json!(1)
        );
        assert!(
            parse(&source).is_ok(),
            "standalone parser admits the ceiling"
        );
        let malformed = format!("({source}");
        for result in [
            parse(&malformed).map(|_| ()),
            eval_sandboxed_with_budget(&malformed, &Value::Null, 2_000_000, 8192).map(|_| ()),
        ] {
            assert!(
                matches!(result, Err(LispError::Parse(ref error))
                if error.contains("source") && error.contains("65537") && error.contains("65536")),
                "source cap must precede malformed syntax: {result:?}"
            );
        }
    }
}

/// expect: "Requested budgets are rejected, not clamped, before source or env work" [H4A]
#[test]
fn h4a_requested_budget_admission() {
    let empty = serde_json::json!({});
    assert_eq!(
        eval_sandboxed_with_budget("1", &empty, 2_000_000, 8192)
            .expect("explicit ceilings are admitted"),
        serde_json::json!(1)
    );
    for (steps, depth, field, requested, allowed) in [
        (2_000_001, 1024, "max_steps", 2_000_001, 2_000_000),
        (u64::MAX, 1024, "max_steps", u64::MAX, 2_000_000),
        (100_000, 8193, "max_depth", 8193, 8192),
        (100_000, u64::MAX, "max_depth", u64::MAX, 8192),
    ] {
        let result = eval_sandboxed_with_budget("(", &Value::from(u64::MAX), steps, depth);
        assert!(
            matches!(result, Err(LispError::Runtime(ref error))
            if error.contains(field) && error.contains(&requested.to_string())
                && error.contains(&allowed.to_string())),
            "{result:?}"
        );
    }
    assert!(matches!(
        eval_sandboxed_with_budget("1", &empty, 0, 1024),
        Err(LispError::StepLimitExceeded(0))
    ));
    assert_eq!(
        eval_sandboxed_with_budget("1", &empty, 100_000, 0)
            .expect("atoms do not consume recursion depth"),
        serde_json::json!(1)
    );
    assert!(matches!(
        eval_sandboxed_with_budget("(+ 1 2)", &empty, 100_000, 0),
        Err(LispError::DepthLimitExceeded(0))
    ));
}

/// expect: "Tracked registrations prepay cleanup work even when the result is tiny" [H4A]
#[test]
fn h4a_registry_work_is_budgeted() {
    let mut tracked = EvalBudget::new(2, 1024);
    tracked.invocation_scopes = Some(Rc::new(InvocationScopes::default()));
    let scope = tracked
        .new_scope(Env::new_root())
        .expect("two ticks admit one entry");
    assert_eq!(tracked.steps_used, 2);
    assert!(matches!(
        tracked.new_scope(Env::new_root()),
        Err(LispError::StepLimitExceeded(2))
    ));
    assert_eq!(
        tracked
            .invocation_scopes
            .as_ref()
            .expect("registry")
            .scopes
            .borrow()
            .len(),
        1
    );
    drop(scope);
    drop(tracked);

    let source = "(define f (lambda (n) (if (= n 0) 1 (let () (f (- n 1)))))) (f 100)";
    let empty = serde_json::json!({});
    let mut untracked = EvalBudget::new(0, 1024);
    untracked
        .new_scope(Env::new_root())
        .expect("raw scopes have no registry charge");
    assert_eq!(untracked.steps_used, 0);
    // Measured through the public entry: 1,406 ticks without registry
    // charging, 1,810 with it. This budget separates those behaviors.
    let probe = ScopeProbe::start(None);
    assert!(matches!(
        eval_sandboxed_with_budget(source, &empty, 1600, 1024),
        Err(LispError::StepLimitExceeded(_))
    ));
    probe.assert_reclaimed();
    assert_eq!(
        eval_sandboxed(source, &empty).expect("default budget still fits"),
        serde_json::json!(1)
    );
}

#[derive(Default)]
struct ScopeObservation {
    scopes: Vec<Weak<RefCell<Env>>>,
    panic_at: Option<usize>,
}

thread_local! {
    static OBSERVED_SCOPES: RefCell<Option<ScopeObservation>> = const { RefCell::new(None) };
    static OUTPUT_BUFFER_REQUESTS: RefCell<Option<Vec<usize>>> = const { RefCell::new(None) };
}

pub(super) fn observe_output_allocation(capacity: usize) {
    OUTPUT_BUFFER_REQUESTS.with_borrow_mut(|requests| {
        if let Some(requests) = requests {
            requests.push(capacity);
        }
    });
}

pub(super) fn observe_scope(scope: &Rc<RefCell<Env>>) {
    let inject_panic = OBSERVED_SCOPES.with_borrow_mut(|observation| {
        let Some(observation) = observation else {
            return false;
        };
        observation.scopes.push(Rc::downgrade(scope));
        observation.panic_at == Some(observation.scopes.len())
    });
    assert!(!inject_panic, "injected scope-allocation unwind");
}

struct ScopeProbe;

impl ScopeProbe {
    fn start(panic_at: Option<usize>) -> Self {
        OBSERVED_SCOPES.with_borrow_mut(|observation| {
            assert!(observation.is_none(), "scope probes cannot overlap");
            *observation = Some(ScopeObservation {
                scopes: Vec::new(),
                panic_at,
            });
        });
        Self
    }

    fn assert_reclaimed(&self) {
        OBSERVED_SCOPES.with_borrow(|observation| {
            let scopes = &observation.as_ref().expect("active scope probe").scopes;
            assert!(!scopes.is_empty(), "probe must observe real evaluation");
            assert!(
                scopes.iter().all(|scope| scope.upgrade().is_none()),
                "sandbox invocation retained an environment after completion"
            );
        });
    }
}

impl Drop for ScopeProbe {
    fn drop(&mut self) {
        OBSERVED_SCOPES.with_borrow_mut(|observation| drop(observation.take()));
    }
}

/// expect: "Completed sandbox calls release all invocation environments, including cycles" [P4]
#[test]
fn sandbox_reclaims_scopes_on_every_exit() {
    let output_failure = format!(
        "(define f (lambda (x) x)) '{}1{}",
        "(".repeat(128),
        ")".repeat(128)
    );
    let cases = [
        (
            "(define f (lambda (x) x)) (let () (begin (define g (lambda () 1)) 0))",
            100_000,
            1024,
            "success",
        ),
        (
            "(define f (lambda (x) x)) (let () (begin (define g (lambda () 1)) missing))",
            100_000,
            1024,
            "runtime",
        ),
        ("(define f (lambda (x) (f x))) (f 1)", 200, 1024, "steps"),
        ("(define f (lambda (x) (f x))) (f 1)", 100_000, 8, "depth"),
        (output_failure.as_str(), 100_000, 256, "output"),
    ];
    for (source, steps, depth, exit) in cases {
        let probe = ScopeProbe::start(None);
        let result = eval_sandboxed_with_budget(source, &serde_json::json!({}), steps, depth);
        match exit {
            "success" => {
                assert_eq!(result.expect("legitimate invocation"), serde_json::json!(0))
            }
            "runtime" => assert!(matches!(result, Err(LispError::UnboundSymbol(_)))),
            "steps" => assert!(matches!(result, Err(LispError::StepLimitExceeded(_)))),
            "depth" => assert!(matches!(result, Err(LispError::DepthLimitExceeded(_)))),
            "output" => assert!(matches!(
                result,
                Err(LispError::OutputDepthLimitExceeded(_))
            )),
            _ => panic!("unknown exit fixture"),
        }
        probe.assert_reclaimed();
    }
}

/// expect: "Numeric errors reclaim invocation scopes even after creating closure cycles" [P4]
#[test]
fn h3_numeric_errors_reclaim_scopes() {
    for expression in ["(* 1e308 2.0)", "(/ 9223372036854775807 1)", "(sqrt -1)"] {
        let probe = ScopeProbe::start(None);
        let source = format!(
            "(define f (lambda (x) (f x))) (let () (begin (define g (lambda () 1)) {expression}))"
        );
        assert!(
            matches!(
                eval_sandboxed(&source, &serde_json::json!({})),
                Err(LispError::Runtime(_))
            ),
            "{expression}"
        );
        probe.assert_reclaimed();
    }
}

/// expect: "Repeated stateless invocations leave no cumulative scope retention" [P4]
#[test]
fn repeated_invocations_release_all_scopes() {
    for _ in 0..100 {
        let probe = ScopeProbe::start(None);
        let output = eval_sandboxed(
            "(define make (lambda (x) (lambda (y) (+ x y)))) (define add (make 40)) (add 2)",
            &serde_json::json!({}),
        )
        .expect("repeated escaping-closure invocation");
        assert_eq!(output, serde_json::json!(42));
        probe.assert_reclaimed();
    }
}

/// expect: "Unwinding a sandbox invocation releases scopes after temporary borrows end" [P4]
#[test]
fn sandbox_reclaims_scopes_during_unwind() {
    let probe = ScopeProbe::start(Some(2));
    let result = std::panic::catch_unwind(|| {
        eval_sandboxed(
            "(define f (lambda (x) x)) (let () 0)",
            &serde_json::json!({}),
        )
    });
    assert!(
        result.is_err(),
        "the fixture must unwind after forming a cycle"
    );
    probe.assert_reclaimed();
}

/// expect: "Invocation cleanup preserves recursive and escaping lexical closures" [P3]
#[test]
fn sandbox_preserves_lexical_closure_behavior() {
    for (source, expected) in [
        (
            "(define f (lambda (n) (if (= n 0) 0 (+ 1 (f (- n 1)))))) (f 5)",
            serde_json::json!(5),
        ),
        (
            "(define even (lambda (n) (if (= n 0) true (odd (- n 1))))) (define odd (lambda (n) (if (= n 0) false (even (- n 1))))) (even 6)",
            serde_json::json!(true),
        ),
        (
            "(define make (lambda (x) (lambda (y) (+ x y)))) (define add (make 40)) (add 2)",
            serde_json::json!(42),
        ),
        (
            "(let ((x 1) (f (lambda () x))) (begin (define x 2) (f)))",
            serde_json::json!(2),
        ),
        ("(list (lambda (x) x))", serde_json::json!(["<lambda>"])),
    ] {
        let probe = ScopeProbe::start(None);
        assert_eq!(
            eval_sandboxed(source, &serde_json::json!({})).expect("lexical closure fixture"),
            expected
        );
        probe.assert_reclaimed();
    }
}

/// expect: "Integer source tokens outside i64 fail instead of silently rounding to floats" [P8]
#[test]
fn integer_source_tokens_do_not_fall_back_to_float() {
    for token in [
        "9223372036854775808",
        "-9223372036854775809",
        "+9223372036854775808",
        "184467440737095516160",
    ] {
        let error = eval_sandboxed(token, &serde_json::json!({}))
            .expect_err("out-of-range integer spelling must be rejected");
        assert!(matches!(error, LispError::Parse(_)), "{token}: {error}");
        assert!(error.to_string().contains(token), "error must name {token}");
    }
}

/// expect: "Numeric admission preserves exact i64 endpoints and explicit float or text values" [P3]
#[test]
fn numeric_admission_preserves_legitimate_spellings() {
    for (source, expected) in [
        ("-9223372036854775808", serde_json::json!(i64::MIN)),
        ("9223372036854775807", serde_json::json!(i64::MAX)),
        (
            "9007199254740993",
            serde_json::json!(9_007_199_254_740_993_i64),
        ),
        ("(eq 1.0 1)", serde_json::json!(false)),
        ("(eq 1e0 1.0)", serde_json::json!(true)),
        ("1e100", serde_json::json!(1e100)),
        (
            "\"184467440737095516160\"",
            serde_json::json!("184467440737095516160"),
        ),
    ] {
        assert_eq!(
            eval_sandboxed(source, &serde_json::json!({})).expect("legitimate numeric spelling"),
            expected
        );
    }
}

/// expect: "Parsed JSON integers outside i64 are refused at the sandbox boundary" [P8]
#[test]
fn parsed_json_integers_require_i64_at_sandbox_boundary() {
    for input in [
        serde_json::json!({"value": u64::MAX}),
        serde_json::json!({"nested": [{"value": u64::MAX}]}),
    ] {
        let error = eval_sandboxed("1", &input).expect_err("unrepresentable JSON integer");
        assert!(error.to_string().contains("integer"));
        assert!(error.to_string().contains("i64"));
    }
    for value in [
        serde_json::json!(i64::MIN),
        serde_json::json!(i64::MAX),
        serde_json::json!(1.0),
        serde_json::json!(1e100),
    ] {
        assert_eq!(
            eval_sandboxed("value", &serde_json::json!({"value": value}))
                .expect("representable parsed number"),
            value
        );
    }
}

/// expect: "Raw eval callers keep their own environments usable across calls" [P3]
#[test]
fn raw_evaluation_keeps_caller_owned_environments() {
    let env = Rc::new(RefCell::new(Env::new_root()));
    for form in parse("(define f (lambda (x) (+ x 1)))").expect("definition parses") {
        eval(env.clone(), &form).expect("definition evaluates");
    }
    let form = parse("(f 2)").expect("call parses").remove(0);
    assert_eq!(
        to_json(&eval(env.clone(), &form).expect("retained raw closure works")),
        serde_json::json!(3)
    );
    env.borrow_mut().vars.clear();
}

/// expect: "Malformed or oversized Lisp work returns an error instead of killing the host" [P4]
#[test]
#[allow(
    clippy::disallowed_methods,
    reason = "hostile input runs in a bounded subprocess on the test thread, never GPUI"
)]
fn hostile_inputs_are_process_safe() -> Result<(), Box<dyn std::error::Error>> {
    const CHILD_CASE: &str = "HKASK_LISP_SAFETY_TEST_CASE";
    if let Ok(case) = std::env::var(CHILD_CASE) {
        let empty = serde_json::json!({});
        let result = match case.as_str() {
            "nested" => eval_sandboxed_with_budget(
                &format!("'{}1{}", "(".repeat(20_000), ")".repeat(20_000)),
                &empty,
                100_000,
                32,
            ),
            "quotes" => {
                eval_sandboxed_with_budget(&format!("{}1", "'".repeat(20_000)), &empty, 100_000, 32)
            }
            "unclosed" => eval_sandboxed_with_budget(&"(".repeat(20_000), &empty, 100_000, 32),
            "source" => eval_sandboxed_with_budget(
                &format!("\"{}\"", "x".repeat(10_000)),
                &empty,
                1_000,
                32,
            ),
            "environment" => {
                let nested = (0..200).fold(Value::Null, |value, _| Value::Array(vec![value]));
                eval_sandboxed_with_budget(
                    "input",
                    &serde_json::json!({"input": nested}),
                    100_000,
                    32,
                )
            }
            "strings" => eval_sandboxed_with_budget(
                "(define grow (lambda (n x) (if (= n 0) x (grow (- n 1) (concat x x))))) (grow 16 \"a\")",
                &empty,
                5_000,
                1024,
            ),
            "shared_lists" => eval_sandboxed_with_budget(
                "(define grow (lambda (n x) (if (= n 0) x (grow (- n 1) (list x x))))) (grow 16 '(1))",
                &empty,
                5_000,
                1024,
            ),
            "output_depth" => eval_sandboxed_with_budget(
                &format!("'{}1{}", "(".repeat(2_000), ")".repeat(2_000)),
                &empty,
                100_000,
                2_001,
            ),
            "malformed_pairs" => {
                let program = "(define double (lambda (n xs) (if (= n 0) xs (double (- n 1) (append xs xs))))) (define p (double 13 '(1))) (assoc \"absent\" (double 13 (list p)))";
                assert!(eval_sandboxed(program, &empty)?.is_null());
                return Ok(());
            }
            "json_lifecycle" => {
                let form = format!("'{}1{}", "(".repeat(100), ")".repeat(100));
                let output = eval_sandboxed(&form, &empty)?;
                let serialized = serde_json::to_string_pretty(&output)?;
                let reparsed: Value = serde_json::from_str(&serialized)?;
                drop(reparsed);
                drop(output);
                return Ok(());
            }
            "flat_list" => {
                let form = format!("'({})", "1 ".repeat(10_000));
                let output = eval_sandboxed(&form, &empty)?;
                assert_eq!(output.as_array().map(Vec::len), Some(10_000));
                let serialized = serde_json::to_string_pretty(&output)?;
                drop(output);
                assert_eq!(
                    serde_json::from_str::<Value>(&serialized)?
                        .as_array()
                        .map(Vec::len),
                    Some(10_000)
                );
                return Ok(());
            }
            _ => return Err("unknown subprocess case".into()),
        };
        assert!(result.is_err(), "{case} escaped the resource budget");
        return Ok(());
    }
    for case in [
        "nested",
        "quotes",
        "unclosed",
        "source",
        "environment",
        "strings",
        "shared_lists",
        "output_depth",
        "malformed_pairs",
        "json_lifecycle",
        "flat_list",
    ] {
        let mut child = std::process::Command::new(std::env::current_exe()?)
            .args([
                "--exact",
                "tests::hostile_inputs_are_process_safe",
                "--nocapture",
            ])
            .env(CHILD_CASE, case)
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()?;
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while child.try_wait()?.is_none() {
            if std::time::Instant::now() >= deadline {
                child.kill()?;
                child.wait()?;
                return Err(format!("{case} exceeded subprocess deadline").into());
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let output = child.wait_with_output()?;
        assert!(
            output.status.success(),
            "{case} failed: {}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }
    Ok(())
}

#[test]
fn discarded_symbol_expansion_still_consumes_work_budget() {
    let program = format!(
        "(define double (lambda (n xs) (if (= n 0) xs (double (- n 1) (append xs xs))))) (begin (double 8 (list '{})) 0)",
        "s".repeat(1_000)
    );
    assert!(matches!(
        eval_sandboxed_with_budget(&program, &serde_json::json!({}), 5_000, 1024),
        Err(LispError::StepLimitExceeded(_))
    ));
}

#[test]
fn output_nesting_is_bounded_independently_of_evaluation_depth() {
    let program = format!("'{}1{}", "(".repeat(256), ")".repeat(256));
    assert!(eval_sandboxed_with_budget(&program, &serde_json::json!({}), 100_000, 1024).is_err());
}

#[test]
fn arithmetic_evaluates() {
    let result = eval_sandboxed("(+ 1 2)", &serde_json::json!({})).unwrap();
    assert_eq!(result, serde_json::json!(3));
}

#[test]
fn environment_bindings_resolve() {
    let env = serde_json::json!({"x": 10});
    let result = eval_sandboxed("(* x x)", &env).unwrap();
    assert_eq!(result, serde_json::json!(100));
}

#[test]
fn unbound_symbol_is_an_error_not_a_crash() {
    let err = eval_sandboxed("nosuchsymbol", &serde_json::json!({})).unwrap_err();
    assert!(matches!(err, LispError::UnboundSymbol(_)));
}

#[test]
fn parse_error_surfaces_as_parse_variant() {
    let err = eval_sandboxed("(+ 1", &serde_json::json!({})).unwrap_err();
    assert!(matches!(err, LispError::Parse(_)));
}

#[test]
fn parse_errors_name_the_byte_offset() {
    let err = eval_sandboxed("(+ 1", &serde_json::json!({})).unwrap_err();
    let message = err.to_string();
    assert!(
        message.contains("unbalanced parenthesis") && message.contains("byte 0"),
        "unbalanced open paren names its offset: {message}"
    );

    let err = eval_sandboxed("(+ 1))", &serde_json::json!({})).unwrap_err();
    let message = err.to_string();
    assert!(
        message.contains("unexpected ')'") && message.contains("byte 5"),
        "unexpected close paren names its offset: {message}"
    );

    let err = eval_sandboxed("\"abc", &serde_json::json!({})).unwrap_err();
    let message = err.to_string();
    assert!(
        message.contains("unterminated string literal") && message.contains("byte 0"),
        "unterminated string names its opening quote: {message}"
    );
}

/// F107: a string that reaches EOF without an unescaped closing quote
/// must be a parse error, not a token whose final escaped quote is
/// mistaken for the terminator.
#[test]
fn unterminated_string_is_a_parse_error() {
    for source in [r#""abc"#, r#""abc\""#, r#""abc\"#] {
        let err = eval_sandboxed(source, &serde_json::json!({}))
            .expect_err("unterminated string must fail");
        assert!(
            matches!(err, LispError::Parse(_)),
            "{source:?} produced {err:?}"
        );
    }
    // A properly escaped quote inside a closed string still parses.
    let value = eval_sandboxed(r#""a\"b""#, &serde_json::json!({})).expect("closed string");
    assert_eq!(value, serde_json::json!("a\"b"));
}

#[test]
fn empty_program_yields_null() {
    let result = eval_sandboxed("", &serde_json::json!({})).unwrap();
    assert_eq!(result, serde_json::json!(null));
}

#[test]
fn infinite_loop_hits_step_budget() {
    // (define (loop) (loop)) then call it — unbounded recursion consumes
    // steps and must be rejected by the step/depth limit, never hang.
    // `define` has no function sugar — bind a lambda instead.
    let program = "(define loop (lambda (n) (loop (+ n 1)))) (loop 0)";
    let err = eval_sandboxed_with_budget(program, &serde_json::json!({}), 1000, 1024).unwrap_err();
    assert!(
        matches!(
            err,
            LispError::StepLimitExceeded(_) | LispError::DepthLimitExceeded(_)
        ),
        "unbounded recursion must hit a budget, got: {err}"
    );
}

/// The observed live failure behind the 64→1024 default raise: a
/// recursive helper over a real-scale validation list (134 claim
/// assignments) needed depth ~300 — the former default of 64 overflowed
/// at ~16 elements and the first attempt failed, wasting turns on
/// retries. The DEFAULT budget (no explicit max_depth) must cover it.
#[test]
fn recursive_helper_over_real_scale_list_succeeds_at_default_depth() {
    let assignments: Vec<Value> = (0..134)
        .map(|index| {
            serde_json::json!({"claim_id": format!("c{index}"), "provenance": "tool_verified"})
        })
        .collect();
    let program = r#"
        (define count-verified
          (lambda (lst)
            (if (< (length lst) 1)
                0
                (+ (if (string-contains "tool_verified" (assoc "provenance" (car lst))) 1 0)
                   (count-verified (cdr lst))))))
        (count-verified assignments)
    "#;
    let result = eval_sandboxed(program, &serde_json::json!({ "assignments": assignments }))
        .expect("a 134-element recursive helper must succeed at the default depth");
    assert_eq!(result, serde_json::json!(134));
}

#[test]
fn deep_recursion_hits_depth_budget_before_stack_overflow() {
    // Depth budget far below the real stack limit: the interpreter must
    // reject, not segfault.
    let program = "(define f (lambda (n) (+ 1 (f (+ n 1))))) (f 0)";
    let err =
        eval_sandboxed_with_budget(program, &serde_json::json!({}), 1_000_000, 32).unwrap_err();
    assert!(
        matches!(err, LispError::DepthLimitExceeded(32)),
        "expected depth limit, got: {err}"
    );
}

#[test]
fn generous_budget_completes_legitimate_recursion() {
    // A bounded recursive sum must complete within the default budget —
    // the limits stop runaway programs, not legitimate compute.
    // Default depth budget is 64 — recursion deeper than that needs an
    // explicit larger budget (the lisp_eval tool's documented knobs).
    let program = "(define sum (lambda (n) (if (= n 0) 0 (+ n (sum (- n 1)))))) (sum 40)";
    let result = eval_sandboxed_with_budget(program, &serde_json::json!({}), 100_000, 128).unwrap();
    assert_eq!(result, serde_json::json!(820));
}

/// The minimal `max_steps` at which `form` completes against `env` —
/// the exact step cost, measured deterministically (doubling then binary
/// search; every probe re-runs the same form, so the answer is stable).
/// L3's quantification instrument: no clocks, only the budget boundary.
fn minimal_steps(form: &str, env: &Value, max_depth: u64) -> u64 {
    let mut hi = 1u64;
    while eval_sandboxed_with_budget(form, env, hi, max_depth).is_err() {
        hi = hi.saturating_mul(2);
        assert!(hi <= 1 << 24, "{form} did not complete even at 16M steps");
    }
    let mut lo = 1u64;
    while lo + 1 < hi {
        let mid = lo + (hi - lo) / 2;
        if eval_sandboxed_with_budget(form, env, mid, max_depth).is_err() {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    hi
}

/// lisp-repair L3: the walker's step cost is linear in element count and
/// real-scale walks fit the default budget. BEFORE the fix this was
/// quadratic — `charge_native_arguments` re-charged every list node on
/// each argument pass, so the O(1) `is_null`/`cdr` pair cost O(len) per
/// level: 600 elements needed ~365,000 steps against the 100,000
/// default (the matrix specimen). The eprintln line is the before/after
/// receipt; run with `--nocapture` when re-quantifying.
#[test]
fn walker_step_cost_is_linear_and_fits_default_budget() {
    let form =
        "(define count (lambda (lst) (if (is_null lst) 0 (+ 1 (count (cdr lst)))))) (count items)";
    let steps_100 = minimal_steps(
        form,
        &serde_json::json!({"items": (0..100).collect::<Vec<i64>>()}),
        8192,
    );
    let steps_600 = minimal_steps(
        form,
        &serde_json::json!({"items": (0..600).collect::<Vec<i64>>()}),
        8192,
    );
    eprintln!("walker step cost: 100 elements = {steps_100}, 600 elements = {steps_600}");
    // Linear bound: 6x elements must not cost more than 6x + constant
    // headroom (the quadratic model costs 36x).
    assert!(
        steps_600 <= steps_100 * 6 + 2_000,
        "walker cost is not linear: 100 -> {steps_100}, 600 -> {steps_600}"
    );
    // Real scale fits the default budget with an order of magnitude of
    // headroom.
    assert!(
        steps_600 < 10_000,
        "600-element walker should fit the 100,000 default easily, costs {steps_600}"
    );
}

/// Traversal builtins pay one step per node (the L3 cost model): a
/// 10,000-element env list (~10,020 steps to load) plus one traversal
/// (~10,000) exceeds a 15,000 budget, while the O(1) controls below
/// still pass — nodes are charged at creation and at real traversal,
/// never for merely passing a list as an argument.
#[test]
fn traversal_builtins_charge_per_node() {
    let env = serde_json::json!({"items": (0..10_000i64).collect::<Vec<i64>>()});
    for form in [
        "(length items)",
        "(nth 0 items)",
        "(reverse items)",
        "(append items items)",
    ] {
        assert!(
            matches!(
                eval_sandboxed_with_budget(form, &env, 15_000, 1024),
                Err(LispError::StepLimitExceeded(_))
            ),
            "{form} should charge one step per traversed node"
        );
    }
    // Success control at the same scale: 1,000 elements, traversal
    // included, fits a 25,000 budget.
    let small = serde_json::json!({"items": (0..1_000i64).collect::<Vec<i64>>()});
    assert_eq!(
        eval_sandboxed_with_budget("(length items)", &small, 25_000, 1024)
            .expect("1,000-element length fits"),
        serde_json::json!(1_000)
    );
}

/// The fix receipt (lisp-repair L3): O(1) list operations no longer
/// charge per node. Before the fix, `(is_null (cdr items))` on a
/// 10,000-element list paid ~10,000 steps for the `cdr` argument pass
/// and exceeded a 15,000 budget; now the whole form costs a handful of
/// steps after the ~10,020 env load.
#[test]
fn constant_time_list_ops_do_not_charge_per_node() {
    let env = serde_json::json!({"items": (0..10_000i64).collect::<Vec<i64>>()});
    assert_eq!(
        eval_sandboxed_with_budget("(is_null (cdr items))", &env, 15_000, 1024)
            .expect("O(1) list ops must not charge per node"),
        serde_json::json!(false)
    );
}

#[test]
fn step_budget_counts_across_multiple_top_level_forms() {
    // Two forms share one budget: a cheap first form + runaway second
    // must still trip the limit.
    let err = eval_sandboxed_with_budget(
        "(+ 1 1) (define loop (lambda (n) (loop (+ n 1)))) (loop 0)",
        &serde_json::json!({}),
        500,
        64,
    )
    .unwrap_err();
    assert!(matches!(
        err,
        LispError::StepLimitExceeded(_) | LispError::DepthLimitExceeded(_)
    ));
}

#[test]
fn string_contains_finds_substring() {
    let result = eval_sandboxed(
        r#"(string-contains "growth" "revenue growth of 12%")"#,
        &serde_json::json!({}),
    )
    .unwrap();
    assert_eq!(result, serde_json::json!(true));
}

#[test]
fn string_contains_rejects_absent_substring() {
    let result = eval_sandboxed(
        r#"(string-contains "decline" "revenue growth of 12%")"#,
        &serde_json::json!({}),
    )
    .unwrap();
    assert_eq!(result, serde_json::json!(false));
}

#[test]
fn string_contains_empty_needle_errors_not_verifies() {
    // An empty needle would "verify" any source text — in citation
    // verification that is a check that fires on correct output. It
    // must error, not return true.
    let err = eval_sandboxed(
        r#"(string-contains "" "revenue growth of 12%")"#,
        &serde_json::json!({}),
    )
    .unwrap_err();
    assert!(matches!(err, LispError::Runtime(_)), "got: {err}");
}

#[test]
fn string_contains_non_string_args_error() {
    let err = eval_sandboxed(
        r#"(string-contains 5 "revenue growth of 12%")"#,
        &serde_json::json!({}),
    )
    .unwrap_err();
    assert!(matches!(err, LispError::TypeError { .. }), "got: {err}");
}

#[test]
fn string_contains_longer_needle_errors_naming_reversal() {
    // The 2026-09-28 incident shape: (string-contains haystack needle)
    // reversed. A needle longer than the haystack can never be a
    // substring, so the builtin errors loudly instead of silently
    // returning false — the silent false hid a 20-quote verification
    // failure and was first mis-filed as a tool bug.
    let err = eval_sandboxed(
        r#"(string-contains "hello world" "world")"#,
        &serde_json::json!({}),
    )
    .unwrap_err();
    let LispError::Runtime(message) = &err else {
        panic!("longer needle must be a runtime error, got: {err}");
    };
    assert!(
        message.contains("probably reversed"),
        "error must name the probable reversal: {message}"
    );
    assert!(
        message.contains("needle first"),
        "error must state the signature order: {message}"
    );
}

#[test]
fn string_contains_equal_length_different_content_stays_false() {
    // Equal length is not a reversal signature: different content is a
    // legitimate false and identical content a legitimate true — the
    // guard fires only on a strictly longer needle.
    let result =
        eval_sandboxed(r#"(string-contains "abc" "xyz")"#, &serde_json::json!({})).unwrap();
    assert_eq!(result, serde_json::json!(false));
}

#[test]
fn boundary_ok_accepts_admissible_content() {
    for form in [
        r#"(boundary-ok "record:" "record:x")"#,
        r#"(boundary-ok "record:" "record:hidden-not-leading")"#,
        r#"(boundary-ok "artifact:" "artifact:skill/foo")"#,
        // Legitimate multi-word values must pass: the check is
        // boundary-scoped, not value-wide.
        r#"(boundary-ok "boundary:" "boundary:a b c")"#,
        r#"(boundary-ok "expectation:" "expectation:Two Words")"#,
        // Empty prefix checks the value's own first character.
        r#"(boundary-ok "" "ok")"#,
    ] {
        assert_eq!(
            eval_sandboxed(form, &serde_json::json!({})).unwrap(),
            serde_json::json!(true),
            "form: {form}"
        );
    }
}

#[test]
fn boundary_ok_rejects_every_blocklist_bypass() {
    // The forms that defeated the space/tab/newline blocklist in the VC-0
    // typed predicate (live 2026-10-18). The Lisp reader unescapes only
    // \n, \t, \r, \" and \\, so those are written literally; characters
    // it does not unescape (VT, FF, NBSP, ZWSP, ideographic space, soft
    // hyphen, BOM) enter as DATA via env — which is also how they reach a
    // real form, carried in from a JSON step output.
    for form in [
        r#"(boundary-ok "record:" "record: hidden")"#,
        r#"(boundary-ok "record:" "record:\thidden")"#,
        r#"(boundary-ok "record:" "record:\nhidden")"#,
        r#"(boundary-ok "record:" "record:\rhidden")"#,
    ] {
        assert_eq!(
            eval_sandboxed(form, &serde_json::json!({})).unwrap(),
            serde_json::json!(false),
            "form: {form}"
        );
    }
    // Known-positive control first, so a broken env binding cannot make
    // the loop below pass vacuously.
    assert_eq!(
        eval_sandboxed(
            r#"(boundary-ok "record:" v)"#,
            &serde_json::json!({ "v": "record:x" })
        )
        .unwrap(),
        serde_json::json!(true),
        "control: env-delivered admissible value must pass"
    );
    for ch in [
        '\u{000b}', // VT
        '\u{000c}', // FF
        '\u{00a0}', // NBSP
        '\u{200b}', // ZWSP
        '\u{3000}', // ideographic space
        '\u{00ad}', // soft hyphen (Cf)
        '\u{feff}', // BOM (Cf)
    ] {
        let value = format!("record:{ch}hidden");
        assert_eq!(
            eval_sandboxed(
                r#"(boundary-ok "record:" v)"#,
                &serde_json::json!({ "v": value })
            )
            .unwrap(),
            serde_json::json!(false),
            "value: {value:?}"
        );
    }
}

#[test]
fn boundary_ok_value_equal_to_prefix_is_false_not_error() {
    // Nothing follows the label: there is no character to inspect, and
    // "no usable content" is the real answer — not an error.
    assert_eq!(
        eval_sandboxed(
            r#"(boundary-ok "record:" "record:")"#,
            &serde_json::json!({})
        )
        .unwrap(),
        serde_json::json!(false)
    );
}

#[test]
fn boundary_ok_prefix_mismatch_is_false() {
    assert_eq!(
        eval_sandboxed(
            r#"(boundary-ok "record:" "artifact:x")"#,
            &serde_json::json!({})
        )
        .unwrap(),
        serde_json::json!(false)
    );
}

#[test]
fn boundary_ok_non_string_and_arity_error() {
    assert!(matches!(
        eval_sandboxed(r#"(boundary-ok "record:" 5)"#, &serde_json::json!({})).unwrap_err(),
        LispError::TypeError { .. }
    ));
    assert!(matches!(
        eval_sandboxed(r#"(boundary-ok "record:" nil)"#, &serde_json::json!({})).unwrap_err(),
        LispError::TypeError { .. }
    ));
    assert!(matches!(
        eval_sandboxed(r#"(boundary-ok "record:")"#, &serde_json::json!({})).unwrap_err(),
        LispError::Arity(_)
    ));
}

#[test]
fn boundary_ok_reads_the_character_after_the_prefix_not_the_value_start() {
    // The reason the primitive takes the prefix: a form must ask about
    // the character FOLLOWING the label. A leading space on the whole
    // value is the caller's own concatenation and must not decide the
    // boundary verdict.
    assert_eq!(
        eval_sandboxed(
            r#"(boundary-ok "record:" "  record:x")"#,
            &serde_json::json!({})
        )
        .unwrap(),
        serde_json::json!(false),
        "the prefix is not at position 0, so there is no post-prefix char"
    );
}

#[test]
fn ascii_name_ok_accepts_lowercase_digits_and_hyphens() {
    for name in ["my-skill", "skill2", "a", "a-b-c"] {
        assert_eq!(
            eval_sandboxed(
                r#"(ascii-name-ok name)"#,
                &serde_json::json!({ "name": name })
            )
            .unwrap(),
            serde_json::json!(true),
            "name: {name:?}"
        );
    }
}

#[test]
fn ascii_name_ok_rejects_uppercase_punctuation_and_non_ascii() {
    for name in [
        "My-skill",
        "my_skill",
        "my@skill",
        "my/skill",
        "café",
        "skill name",
        "skill\ttab",
    ] {
        assert_eq!(
            eval_sandboxed(
                r#"(ascii-name-ok name)"#,
                &serde_json::json!({ "name": name })
            )
            .unwrap(),
            serde_json::json!(false),
            "name: {name:?}"
        );
    }
}

#[test]
fn ascii_name_ok_checks_charset_not_shape() {
    // Leading, trailing and repeated hyphens are charset-valid; CS-1's
    // existing shape checks own that part of the naming contract.
    for name in ["-my-skill", "my-skill-", "my--skill"] {
        assert_eq!(
            eval_sandboxed(
                r#"(ascii-name-ok name)"#,
                &serde_json::json!({ "name": name })
            )
            .unwrap(),
            serde_json::json!(true),
            "name: {name:?}"
        );
    }
}

#[test]
fn ascii_name_ok_rejects_empty_and_non_string() {
    assert_eq!(
        eval_sandboxed(r#"(ascii-name-ok "")"#, &serde_json::json!({})).unwrap(),
        serde_json::json!(false)
    );
    assert!(matches!(
        eval_sandboxed(r#"(ascii-name-ok 5)"#, &serde_json::json!({})).unwrap_err(),
        LispError::TypeError { .. }
    ));
    assert!(matches!(
        eval_sandboxed(r#"(ascii-name-ok nil)"#, &serde_json::json!({})).unwrap_err(),
        LispError::TypeError { .. }
    ));
    assert!(matches!(
        eval_sandboxed(r#"(ascii-name-ok)"#, &serde_json::json!({})).unwrap_err(),
        LispError::Arity(_)
    ));
}

#[test]
fn starts_with_and_ends_with_match_directionally() {
    // The adhd-mode lexical-gate shapes: prefix openers, suffix closers.
    let env = &serde_json::json!({});
    assert_eq!(
        eval_sandboxed(r#"(starts-with "Let me" "Let me think")"#, env).unwrap(),
        serde_json::json!(true),
        "a prefix-shaped opener extract matches its forbidden prefix"
    );
    assert_eq!(
        eval_sandboxed(r#"(starts-with "Run" "Run the tests")"#, env).unwrap(),
        serde_json::json!(true)
    );
    assert_eq!(
        eval_sandboxed(r#"(ends-with "that helps" "Hope that helps")"#, env).unwrap(),
        serde_json::json!(true),
        "a suffix-shaped closer extract matches its forbidden suffix"
    );
    assert_eq!(
        eval_sandboxed(r#"(ends-with "tests" "Run the tests")"#, env).unwrap(),
        serde_json::json!(true)
    );
}

#[test]
fn starts_with_ends_with_longer_needle_is_legitimate_false() {
    // The contrast with string-contains's reversal guard: these checks are
    // directional, so a prefix/suffix longer than the subject is a normal
    // false, never an error. This is exactly the case where a
    // string-contains rewrite of the adhd-mode lexical gate broke (the
    // guard errored the whole gate on short extracts — verified live
    // 2026-09-30, which motivated these builtins).
    let env = &serde_json::json!({});
    assert_eq!(
        eval_sandboxed(r#"(starts-with "Great question" "Run the tests")"#, env).unwrap(),
        serde_json::json!(false),
        "a longer prefix is a legitimate false, not a reversal error"
    );
    assert_eq!(
        eval_sandboxed(r#"(ends-with "anything else" "end of draft")"#, env).unwrap(),
        serde_json::json!(false)
    );
    assert_eq!(
        eval_sandboxed(r#"(starts-with "Let me" "Sure!")"#, env).unwrap(),
        serde_json::json!(false)
    );
}

#[test]
fn starts_with_ends_with_empty_needle_errors() {
    // The string-contains precedent: every string starts/ends with the
    // empty needle, and a check that fires on correct output is worse
    // than no check.
    let err = eval_sandboxed(
        r#"(starts-with "" "Run the tests")"#,
        &serde_json::json!({}),
    )
    .unwrap_err();
    assert!(matches!(err, LispError::Runtime(_)), "got: {err}");
    let err =
        eval_sandboxed(r#"(ends-with "" "Run the tests")"#, &serde_json::json!({})).unwrap_err();
    assert!(matches!(err, LispError::Runtime(_)), "got: {err}");
}

#[test]
fn starts_with_ends_with_non_string_args_error() {
    let err = eval_sandboxed(
        r#"(starts-with 5 "revenue growth of 12%")"#,
        &serde_json::json!({}),
    )
    .unwrap_err();
    assert!(matches!(err, LispError::TypeError { .. }), "got: {err}");
    let err = eval_sandboxed(r#"(ends-with "growth" 42)"#, &serde_json::json!({})).unwrap_err();
    assert!(matches!(err, LispError::TypeError { .. }), "got: {err}");
}

/// expect: "Skill forms clamp and take extrema with `max`/`min` instead of
/// hand-written `(if (< a b) a b)` lambdas; an empty call is an arity
/// error, never a silent nil" [F9]
#[test]
fn max_and_min_take_numeric_extrema() {
    let env = serde_json::json!({"score": -0.25});
    assert_eq!(
        eval_sandboxed("(max 1 2.5 -3)", &env).unwrap(),
        serde_json::json!(2.5)
    );
    assert_eq!(
        eval_sandboxed("(min 1 2.5 -3)", &env).unwrap(),
        serde_json::json!(-3)
    );
    assert_eq!(
        eval_sandboxed("(max 0 score)", &env).unwrap(),
        serde_json::json!(0)
    );
    assert!(matches!(
        eval_sandboxed("(max)", &env).unwrap_err(),
        LispError::Arity(_)
    ));
    assert!(matches!(
        eval_sandboxed("(min 1 \"a\")", &env).unwrap_err(),
        LispError::TypeError { .. }
    ));
}

/// Pins S199-F01: exponential 25-step `concat` doubling, `append` list
/// amplification, and closure-tree retention bombs must fail deterministically
/// without allocating hundreds of MiB, and string lookups/car must share
/// immutable buffers in O(1) rather than deep-cloning heap bytes.
#[test]
fn exponential_concat_and_closure_amplification_rejected_without_heap_blowup() {
    let mut bindings = vec![r#"(s0 "ab")"#.to_string()];
    for i in 1..=25 {
        bindings.push(format!("(s{i} (concat s{} s{}))", i - 1, i - 1));
    }
    let concat_25 = format!("(let ({}) (length s25))", bindings.join(" "));

    let start = std::time::Instant::now();
    let default_err = eval_sandboxed(&concat_25, &serde_json::json!({}))
        .expect_err("25 concat doublings must fail under default max_steps");
    assert!(
        matches!(
            default_err,
            LispError::StepLimitExceeded(_) | LispError::Runtime(_)
        ),
        "unexpected error for default max_steps: {default_err}"
    );
    assert!(
        start.elapsed() < std::time::Duration::from_secs(1),
        "exponential concat rejection must stay fast"
    );

    // Even when a caller supplies a huge step budget via `eval_with_budget`,
    // the deterministic single-String byte ceiling (4 MiB) must reject 25
    // doublings (64 MiB) before allocating.
    let parsed = parse(&concat_25).expect("parse 25-doubling let");
    let root_env = Rc::new(RefCell::new(Env::new_root()));
    let raw_err = eval_with_budget(
        root_env,
        &parsed[0],
        &mut EvalBudget::new(u64::MAX / 2, 1024),
    )
    .expect_err("single-string value ceiling must reject 64 MiB concat amplification");
    assert!(
        matches!(raw_err, LispError::Runtime(_)),
        "expected value-size Runtime error, got: {raw_err}"
    );

    // Exponential list doubling past MAX_LIST_ELEMENTS (65,536) must also fail
    // deterministically before allocating unbounded cons spines.
    let list_bomb = "(define dbl (lambda (n xs) (if (= n 0) xs (dbl (- n 1) (append xs xs))))) (length (dbl 17 '(1)))";
    let parsed_list = parse(list_bomb).expect("parse list bomb");
    let list_env = Rc::new(RefCell::new(Env::new_root()));
    for form in &parsed_list[..parsed_list.len() - 1] {
        eval_with_budget(
            list_env.clone(),
            form,
            &mut EvalBudget::new(u64::MAX / 2, 1024),
        )
        .expect("define dbl");
    }
    let list_err = eval_with_budget(
        list_env,
        parsed_list.last().expect("call form"),
        &mut EvalBudget::new(u64::MAX / 2, 1024),
    )
    .expect_err("single-list element ceiling must reject >65,536-element append bomb");
    assert!(
        matches!(list_err, LispError::Runtime(_)),
        "expected list-size Runtime error, got: {list_err}"
    );

    // Exact S199-F01 closure-retention bomb under MAX_STEPS: retaining 65,535
    // simultaneous closure scopes capturing a 512 KiB string must be rejected
    // rather than allocating ~17 GiB of cloned heap strings.
    let closure_bomb = "(define grow (lambda (n x) (if (= n 0) x (grow (- n 1) (concat x x))))) \
        (define big (grow 19 \"a\")) \
        (define hold (lambda (d) (if (= d 0) (let ((c big)) (lambda () c)) (let ((l (hold (- d 1))) (r (hold (- d 1)))) (lambda () (begin l r)))))) \
        (begin (hold 15) 0)";
    let bomb_err =
        eval_sandboxed_with_budget(closure_bomb, &serde_json::json!({}), MAX_STEPS, 1024)
            .expect_err("closure retention bomb must fail deterministically");
    assert!(
        matches!(
            bomb_err,
            LispError::StepLimitExceeded(_) | LispError::Runtime(_)
        ),
        "unexpected closure bomb error: {bomb_err}"
    );

    // Verify O(1) reference sharing across lookup / car / let binding:
    let shared: Rc<str> = Rc::from("x".repeat(65_536));
    let share_env = Rc::new(RefCell::new(Env::new_root()));
    share_env
        .borrow_mut()
        .define("payload".to_string(), LispValue::String(Rc::clone(&shared)));
    let share_form = parse("(let ((xs (list payload))) (car xs))").expect("parse share form");
    let LispValue::String(out_rc) = eval(share_env, &share_form[0]).expect("eval share form")
    else {
        panic!("expected String");
    };
    assert!(
        Rc::ptr_eq(&shared, &out_rc),
        "lookup + list + car must share Rc<str> in O(1) without duplicating heap bytes"
    );
}
