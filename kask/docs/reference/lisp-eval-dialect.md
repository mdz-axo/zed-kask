---
title: "The lisp_eval Dialect"
audience: [agents, developers]
last_updated: 2026-12-26
version: "0.43.5"
status: "Active"
domain: "Cross-cutting"
mds_categories: [composition, trust]
---

# The `lisp_eval` Dialect

This document defines the symbolic-neural scaffolding pattern, the `form`/`env` contract, execution limits, and the sandboxed Lisp dialect exposed by the built-in `lisp_eval` tool.

| Need | Section |
| --- | --- |
| Stateless sandbox architecture & scope cleanup | [Pattern](#pattern) |
| Calling `lisp_eval` (`form`, `form_path`, `env`, `env_path`, `max_steps`, `max_depth`) | [`form` / `env` contract](#form--env-contract) |
| Hard byte/step/depth ceilings, cancellation, and numeric rules | [Numeric admission and limits](#numeric-admission-and-limits) |
| Built-in predicates, equality, string, and `assoc` rules | [Interpreter surface](#interpreter-surface) |
| Minimal copyable gate example | [Worked invariant check](#worked-invariant-check) |

Native and delegated host execution share `evaluate_lisp_controlled` and `LispEvalToolInput`, invoking `hkask_lisp::eval_sandboxed_with_cancellation` with a cancellation flag. Pure `evaluate_lisp` remains uncontrolled via `eval_sandboxed_with_budget` (`crates/agent/src/tools/lisp_eval_tool.rs:586-588@evaluate_lisp`, `crates/agent/src/tools/lisp_eval_tool.rs:596-706@evaluate_lisp_controlled`; `kask/crates/hkask-lisp/src/hkask_lisp.rs:2682@eval_sandboxed_with_cancellation`, `kask/crates/hkask-lisp/src/hkask_lisp.rs:2699@eval_sandboxed_with_budget`).

## Pattern

After de la Torre (2025, arXiv:2506.10021), Kask interleaves model reasoning with deterministic, stateless checks:

```text
LLM proposes → lisp_eval checks → LLM repairs or proceeds → lisp_eval scores → converge
```

Unlike the paper's persistent SBCL process, each sandbox call is stateless. Strong lexical captures remain intact while it runs. A private `InvocationScopes` RAII guard, held in a private `EvalBudget` field, tracks root, `let` and lambda-call scopes with `Weak` references. Each tracked entry prepays two ticks for registration and cleanup before `Rc` allocation/registry push; all three callers propagate the private factory's refusal. Infallible drop upgrades all surviving scopes before clearing any bindings and parent links, including cycles no longer reachable from the root (`kask/crates/hkask-lisp/src/hkask_lisp.rs:644@InvocationScopes`, `kask/crates/hkask-lisp/src/hkask_lisp.rs:649-664@InvocationScopes::drop`, `kask/crates/hkask-lisp/src/hkask_lisp.rs:735@EvalBudget::new_scope`, `kask/crates/hkask-lisp/src/hkask_lisp.rs:2733@eval_sandboxed_inner`). Cleanup covers success, returned errors and Rust unwinding, not process abort or OOM. Raw `Env` / `eval` callers retain their owned environments without this cleanup. State crosses sandbox calls through JSON `env`; there is no filesystem, network, dynamic `eval`, or module-loading surface (`kask/crates/hkask-lisp/src/hkask_lisp.rs:1-42`).

## `form` / `env` contract

- `form` is the inline Lisp source string to evaluate (max `65,536` UTF-8 bytes).
- `form_path` (`crates/agent/src/tools/lisp_eval_tool.rs:86-95`) loads a UTF-8 file holding the complete Lisp form instead of inlining it—preferred for long `SKILL.md` gate forms to avoid hand-transcription parenthesis errors. Supply `form` or `form_path`, never both. Admitted locations are the global skills directory, the Kask artifacts directory, and user-owned `.lisp`/`.json` scratch files under the temp directory (same `65,536`-byte cap).
- `env` is JSON text encoding an object, not a bare object (`"env": "{\"a\": 1, \"b\": true}"`); omitted `env` defaults to an empty object. Decoded keys become top-level bindings and retain their JSON types: bind scalars directly, because an object becomes an association list and fails numeric arithmetic with a type error. The core Rust API receives an already-parsed `serde_json::Value`.
- `env_path` (`crates/agent/src/tools/lisp_eval_tool.rs:96-102`) loads a single JSON object document from a file when the environment is too large or nested to inline (same admitted directories as `form_path`, `.json` in temp; max `1,048,576` bytes). When both `env` and `env_path` are supplied, inline `env` values override `env_path`.
- `max_steps` and `max_depth` bound evaluation; above-ceiling requests reject rather than clamp, naming field, requested value, and allowed ceiling. Zero and camelCase `maxSteps`/`maxDepth` aliases work: depth-zero atoms pass, compound forms refuse. Tool defaults are `100,000` steps and `1,024` depth (`crates/agent/src/tools/lisp_eval_tool.rs:319@default_max_steps`, `crates/agent/src/tools/lisp_eval_tool.rs:330@default_max_depth`; engine at `kask/crates/hkask-lisp/src/hkask_lisp.rs:2733@eval_sandboxed_inner`). Step cost scales linearly with list length (~7,900 steps for a 600-element walker), while recursive walkers consume ~2–4 depth frames per element—raise `max_depth` for lists beyond ~250 elements.
- The result converts back to JSON for the next reasoning step.

Pass prior structured output through `env`, then read object members with `assoc` (optional/nullable key) or `assoc!` (required key) inside the form. `assoc` returns the value directly (not a `(key . value)` cons pair — do not wrap `assoc` in `cdr`); an empty string remains a present value and needs its own semantic or `length` check.

## Numeric admission and limits

| Enforced ceiling | Allowed | Admission boundary |
|---|---:|---|
| `MAX_SOURCE_BYTES` | 65536 | Source UTF-8 bytes before tokenization, including standalone `parse` (`kask/crates/hkask-lisp/src/hkask_lisp.rs:316@parse_with_budget`) |
| `MAX_ENV_JSON_BYTES` | 1048576 | Tool raw-env UTF-8 bytes before inner JSON validation (`crates/agent/src/tools/lisp_eval_tool.rs:156@deserialize_env_field`) |
| `MAX_STEPS` | 2000000 | Requested steps before parsing/`Value` traversal |
| `MAX_DEPTH` | 8192 | Requested depth before parsing/`Value` traversal |
| `MAX_OUTPUT_BYTES` | 1048576 (1 MiB) | Exact serde-pretty result document after projection, before publication/final JSON buffer (`kask/crates/hkask-lisp/src/hkask_lisp.rs:2619@pretty_json_output_size_with_cancellation`, `kask/crates/hkask-lisp/src/hkask_lisp.rs:2650@format_json_output`) |

These ceilings are provisional plan bounds, not a measured CPU/heap operating envelope (empirical envelope measurement remains deferred). Already-parsed `Value` inputs cannot recover wire byte length, though work and depth guards still apply. Outer provider/MCP parsing, typed decoding, and `env` sorting sit outside core work caps. Default limits remain `100,000` steps and `1,024` depth (`100,000` / `100` in `corpus_query`).

### Output size and formatting

`OutputByteCounter` counts serialized UTF-8 bytes without buffering the full output. The count includes control escaping, indentation, and projected object keys (last duplicate wins). Core evaluation counts after work/output-depth guards and `to_json`, including empty-program `null`. Public `format_json_output` checks raw Rust `Value` depth (`128`), counts exact bytes, allocates `Vec::with_capacity(exact_count)`, and emits UTF-8. Agent display reuses this path: oversized results return `Err`, never `Success { result: null }` (`kask/crates/hkask-lisp/src/hkask_lisp.rs:2552@OutputByteCounter`, `kask/crates/hkask-lisp/src/hkask_lisp.rs:2619@pretty_json_output_size_with_cancellation`, `kask/crates/hkask-lisp/src/hkask_lisp.rs:2650@format_json_output`, `kask/crates/hkask-lisp/src/hkask_lisp.rs:2733@eval_sandboxed_inner`; `crates/agent/src/tools/lisp_eval_tool.rs:332-346`). Envelopes, error strings, intermediate `Value` heap, wall-clock time, and concurrency are not metered by this cap.

### Execution, titles, and cancellation

Optional `AgentTool::raw_initial_title` defaults to `None` and runs before typed decode. `lisp_eval` reads at most the first 80 Unicode characters of `form` (never `env`) for its title (`crates/agent/src/thread.rs:9440@raw_initial_title`, `crates/agent/src/thread.rs:9590@Erased::initial_title`; `crates/agent/src/tools/lisp_eval_tool.rs:354@title_for_form`). Native `run` spawns typed decoding and evaluation on a background worker so evaluator `Rc` values stay synchronous (`crates/agent/src/tools/lisp_eval_tool.rs:483@LispEvalTool::run`, `crates/agent/src/tools/lisp_eval_tool.rs:527@lisp_worker`). Display formatting remains foreground (`crates/agent/src/thread.rs:9612@Erased::run`).

Cancellation uses one per-invocation monotonic `Arc<AtomicBool>` (caller `Release` store, core `Acquire` load, never reset). `eval_sandboxed_with_cancellation` returns `LispError::Cancelled` at scan, traversal, work, and output-count checkpoints; bounded serde/std calls and drop remain non-preemptible. Scope teardown always completes on cancellation or unwinding (`kask/crates/hkask-lisp/src/hkask_lisp.rs:628@check_cancellation`, `kask/crates/hkask-lisp/src/hkask_lisp.rs:2682@eval_sandboxed_with_cancellation`, `kask/crates/hkask-lisp/src/hkask_lisp.rs:2733@eval_sandboxed_inner`; `crates/agent/src/tools/lisp_eval_tool.rs:586@evaluate_lisp`).

Dropping a native result task requests cancellation, and user cancellation waits for the worker. An acknowledgement guard covers never-polled workers; the turn joins all receipts even after provider early exit and surfaces missing acknowledgements as errors (`crates/agent/src/tools/lisp_eval_tool.rs:483@LispEvalTool::run`, `crates/agent/src/tools/lisp_eval_tool.rs:527@lisp_worker`; `crates/agent/src/thread.rs:4150@Thread::run_turn`, `crates/agent/src/thread.rs:9765@ThreadEventStream::join_lisp_completions`, `crates/agent/src/thread.rs:10429@ToolCallEventStream::register_lisp_completion`). A publication fence and weak pending-owner identity prevent stale cleanup from mutating a successor turn (`crates/agent/src/thread.rs:5512@Thread::process_tool_result`, `crates/agent/src/thread.rs:7089@Thread::owns_pending_message`, `crates/agent/src/thread.rs:3630@Thread::cancel`).

No host/IPC Lisp surface exists. Decode and evaluation run in-process through `evaluate_lisp_controlled` (`crates/agent/src/tools/lisp_eval_tool.rs:596@evaluate_lisp_controlled`). Immediate join, hard wall-clock deadlines, whole-runtime shutdown join, and EOF priority are not claimed.

### `corpus_query` Lisp options

Direct `corpus_query` and the rmcp route share one body (`kask/mcp-servers/hkask-mcp-corpus/src/tools/storage.rs:69-302@corpus_query_inner`, lisp-option region `:73-110`; guard `:624-628@LispQueryCancellation`). Only Lisp-option evaluation runs on `spawn_blocking`; cancellation covers that evaluation and join, not subsequent embedding, retrieval, or generation. Queries starting with `(list` take the Lisp path; ordinary natural-language routing, defaults (`top-k` 5, `include-text` false, `min-score` 0.0, `generate-answer` false), and fixed `100,000` steps / `100` depth are unchanged. Boolean options require `true`/`t` or `false`; `nil` is rejected (`kask/mcp-servers/hkask-mcp-corpus/src/tools/storage.rs:522-621@parse_lisp_query`).

Under rmcp, explicit `notifications/cancelled` reaches the pending Lisp worker, whereas plain EOF cancels only when the service owner tears down after draining detached handlers (`kask/mcp-servers/hkask-mcp-corpus/src/retrieval_tests.rs:3646-3787@h8_rmcp_request_cancel_and_disconnect_capture`). Post-Lisp cancellation does not drop downstream embedding or generation (`kask/mcp-servers/hkask-mcp-corpus/src/retrieval_tests.rs:3808-3932@h8_rmcp_post_lisp_cancellation_preserves_inference`). Async IO transport tests are not live stdio-child proofs, and native UI Stop-button cancellation was not validated live.

### Numeric and float admission

Signed integer source tokens must fit `i64`; overflow returns `LispError::Parse` rather than promoting to float (`kask/crates/hkask-lisp/src/hkask_lisp.rs:542@parse_atom`). The sandbox rejects unsigned JSON integers outside `i64` (`kask/crates/hkask-lisp/src/hkask_lisp.rs:2356@charge_json`), though already-rounded JSON floats cannot be recovered.

The agent `env` decoder validates raw numeric spellings before JSON projection—including nested values, overwritten duplicate keys, and integers beyond `u64`—using serde `RawValue` (`crates/agent/src/tools/lisp_eval_tool.rs:156@deserialize_env_field`, `crates/agent/src/tools/lisp_eval_tool.rs:189@validate_env_json_numbers`, `crates/agent/src/tools/lisp_eval_tool.rs:243@EnvJsonStructure`). Explicit finite floats (`1.0`, `1e0`) and numeric strings remain accepted.

Non-finite floats (`NaN`, `Infinity`) are rejected in literals, operands, results, and sandbox output; integer-to-`f64` promotion must be exact (`kask/crates/hkask-lisp/src/hkask_lisp.rs:542@parse_atom`, `kask/crates/hkask-lisp/src/hkask_lisp.rs:798@eval_with_budget`, `kask/crates/hkask-lisp/src/hkask_lisp.rs:1193@finite_number`, `kask/crates/hkask-lisp/src/hkask_lisp.rs:1203@as_f64`, `kask/crates/hkask-lisp/src/hkask_lisp.rs:2329@charge_value`). Raw `from_json` and `to_json` remain unchecked (`kask/crates/hkask-lisp/src/hkask_lisp.rs:2454@from_json`, `kask/crates/hkask-lisp/src/hkask_lisp.rs:2494@to_json`). These guards provide cooperative checkpoints and cleanup, not complete sandbox isolation or wall-clock/heap quotas.

## Interpreter surface

The built-in registry is installed by `default_builtins` (`kask/crates/hkask-lisp/src/hkask_lisp.rs:1092@default_builtins`). Important dialect rules:

- Boolean literals are `true`, `false`, and `nil`; `t` is also truthy and is suitable as the final `cond` clause.
- `=` is numeric equality and ERRORS on non-numbers (the numeric-only contract; a non-number argument is a type error, never a silent false). All-integer comparisons are exact i64 — never coerced through f64 (`kask/crates/hkask-lisp/src/hkask_lisp.rs:1360@num_eq`). Use `string=` for string-only equality (`nil` evaluates to false so nullable/absent JSON fields are null-safe, while non-string scalars/lists like `(string= 1 "1")` error with `TypeError`, `kask/crates/hkask-lisp/src/hkask_lisp.rs:1869@string_eq_fn`) and `eq` for structural equality (`kask/crates/hkask-lisp/src/hkask_lisp.rs:2262@eq_fn`).
- `string-contains` takes the needle FIRST: `(string-contains "needle" "haystack")`, matching `assoc` and `member` (`kask/crates/hkask-lisp/src/hkask_lisp.rs:1092@default_builtins`, `kask/crates/hkask-lisp/src/hkask_lisp.rs:1965@string_contains_fn`). An empty needle errors instead of matching. A needle longer than the haystack errors and names the likely argument reversal.
- `append` joins lists; `nil` arguments behave as empty lists.
- `concat` joins strings.
- **Prefix vs. infix arithmetic:** Prefer prefix form around `let`, `if`, recursion, and nested logic. Infix is a token-level rewrite with four sharp edges:
  - Bare `a + b` expands to `(+ a b)` and same-operator chains fold.
  - Mixed operators do not associate (`1 + 2 * 3` parses as three top-level forms; the last wins).
  - Parenthesized `(a + b)` double-wraps and errors (not equivalent to `(+ a b)`).
  - The rewriter also fires inside prefix forms (`(- 5 - 3)` rewrites to `(- (- 5 3))` = `-2`).
- `define` inside a `let` mutates that child environment. A `define` inside a called lambda mutates the call environment, not the captured parent; recursive helpers should accumulate through return values.
- There is no `eval`, `load`, or `require` builtin.
- Recursive walkers consume ~2–4 depth frames per element: raise `max_depth` explicitly for lists beyond ~250 elements rather than relying on the default 1,024. Step cost is linear in list length.
- Integer arithmetic is CHECKED: overflow is a typed error, never a silent wrap (`(+ 9223372036854775807 1)` errors; `kask/crates/hkask-lisp/src/hkask_lisp.rs:1287@add`). `/` always returns a Float (`(/ 6 3)` → `2.0`) and division by zero errors; over 3+ arguments `!=` compares adjacent pairs.
- `length` counts CHARACTERS on strings (`"héllo"` → 5; `kask/crates/hkask-lisp/src/hkask_lisp.rs:1509@length`); the `string-contains` reversal guard compares BYTE lengths.
- `stringp` tests for strings (`kask/crates/hkask-lisp/src/hkask_lisp.rs:1637@stringp`); `numberp` tests numbers; `listp` tests lists-or-nil.
- `ascii-name-ok` (`(ascii-name-ok s)`, `kask/crates/hkask-lisp/src/hkask_lisp.rs:1652@ascii_name_ok_fn`) is true iff `s` is non-empty and every character is an ASCII lowercase letter, digit, or hyphen. It owns only the charset allowlist: shape (leading/trailing/repeated hyphens), length, reserved prefixes and uniqueness stay with the caller. Non-string input is a `TypeError`. It replaces shell-interpolated name validation, which could execute a crafted name and whose locale collation could admit non-ASCII letters such as `café`.
- `starts-with` / `ends-with` (`(starts-with prefix subject)`, `(ends-with suffix subject)` — needle-first like `string-contains`): directional prefix/suffix checks with NO length guard — a prefix/suffix longer than the subject is a legitimate false, so these work where `string-contains`'s reversal guard would error (the adhd-mode lexical gate's case). Empty prefix/suffix errors (the `string-contains` precedent: a check that fires on correct output is worse than no check).
- `boundary-ok` (`(boundary-ok prefix value)`, `kask/crates/hkask-lisp/src/hkask_lisp.rs:2066@boundary_ok_fn`) returns true iff `value` begins with `prefix` and the first character after `prefix` is printable non-whitespace. It uses a closed allowlist (`!is_whitespace() && !is_control()` plus explicit Unicode format characters `Cf`) rather than a space/tab/newline blocklist, which misses CR, VT, FF, NBSP, and ZWSP. The check is boundary-scoped so multi-word values (`boundary:a b`) pass. An empty `prefix` checks the first character; `value == prefix` returns false; non-strings error with `TypeError`.
- `nth` is 0-based: a negative index errors with a teaching `Runtime` error (`nth: negative index -1 — indices are 0-based non-negative integers; use (- (length list) 1) for the last element`), while out-of-bounds non-negative indices return `nil` (operator ruling 2026-10-14, `kask/crates/hkask-lisp/src/hkask_lisp.rs:1551@nth`).
- `assoc` vs `assoc!` and the absent-key convention (operator ruling 2026-10-14):
  - `(assoc key alist)` (`kask/crates/hkask-lisp/src/hkask_lisp.rs:1710@assoc_fn`) is the optional/nullable lookup: it returns `nil` when `key` is absent (or when `alist` is `nil` or a raw string from an LLM step), and rejects non-string primitive scalars (`Int`/`Float`/`Bool`) as `alist`. Guard optional keys with `is_null` before comparing, or rely on `(string= (assoc "k" obj) "x")` returning `false` on `nil`.
  - `(assoc! key alist)` (`kask/crates/hkask-lisp/src/hkask_lisp.rs:1732@assoc_strict_fn`) is the strict required-key lookup: when `key` is absent, it errors naming the missing key and the sorted list of available keys on `alist` (`assoc!: key "tier" not found — available keys: ["contract", "location", "verdict"]`), closing the absent-key vacuity trap.
- **Cost model:** Nodes are charged once at creation and once per actual traversal. `length` charges its walk (`kask/crates/hkask-lisp/src/hkask_lisp.rs:1509@length`), `nth`/`reverse`/`append` charge list spine plus string-head bytes (`kask/crates/hkask-lisp/src/hkask_lisp.rs:2311@charge_list_spine`), and `assoc`/`assoc!`/`member`/`eq` charge deep structure. Argument passing costs one tick per argument plus top-level string/symbol bytes, keeping list walkers linear in step cost.

## Worked invariant check

```json
{
  "form": "(let ((items (assoc \"items\" payload))) (if (is_null items) (list \"missing_items\") (if (= (length items) expected) true (list \"wrong_count\"))))",
  "env": "{\"payload\": {\"items\": [1, 2, 3]}, \"expected\": 3}"
}
```

The agent uses the returned boolean or defect list as a gate; it does not treat model self-assessment as the deterministic result.

## Provenance

- de la Torre, J. (2025). *From Tool Calling to Symbolic Thinking: LLMs in a Persistent Lisp Metaprogramming Loop*. arXiv:2506.10021. https://arxiv.org/abs/2506.10021
- This reference was folded from the former `lisp-scaffold-reasoning` demonstration skill on 2026-09-09; the implementation authority is `kask/crates/hkask-lisp/src/hkask_lisp.rs`.
