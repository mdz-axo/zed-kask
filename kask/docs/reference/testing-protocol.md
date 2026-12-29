---
title: "kask Testing Protocol: Expectation Contracts and Evidence"
audience: [developers, architects, agents, operators]
last_updated: 2026-12-29
version: "1.8.0"
status: "Active"
domain: "Cross-cutting"
mds_categories: [composition, trust]
---

# kask Testing Protocol — Expectation Contracts and Evidence

This protocol starts with **what the user expects the product to accomplish in
a particular context**, not what the current implementation happens to do.
Its quality signal is whether it enables useful code evolution while detecting
violations of those expectations. More tests, proofs, or pinned constants are
not themselves improvement. This is the operator's direction of 2026-09-18.
It extends — does not replace — the MCP tool-behavior standard
(`kask/docs/reference/mcp-servers/README.md` §Testing standard), which already
governs the loop-closure layer's construction rules (real tool seam over
in-memory stores, error-envelope specificity).

The earlier Phase 0 inventory is a historical sample, not evidence that all
feedback loops are closed. The automatic coverage/mutation file sensors and
their unused thresholds have been removed: an arbitrary `metrics.json` could
previously become a fresh quality observation without identifying any tested
artifact. The regression `unbound_metrics_cannot_become_quality_observations`
in `kask/crates/hkask-regulation/src/cybernetics_loop/cycle/tests.rs:140-198` exercises this
boundary and checks that genuine tool outcomes remain observable. Historical
metric names remain decodable; no periodic sensor produces them. Test-layer
counts must not substitute for inspection of functional outcomes and evidence.

## Expectation contract and change authority

For each migration, record these fields beside the tests or in the existing
domain plan; no new manifest or framework is required. The concrete comment
block and its freshness gate (`kask/scripts/check-test-contract-freshness.sh`)
are specified in [Test Expectation Contracts](#test-expectation-contracts) below.
`kask/scripts/test --summary-json <path>` records the runner, status, exit
code, toolchain, source identity, and dirty-tree state for agent evidence:

| Field | Required question |
| --- | --- |
| Context and expectation | Who expects what product outcome, under which conditions? |
| Functional role | Why does this behavior matter to that outcome? |
| Relevant variables | Which inputs, states, identities, timing, and failures can change the outcome? |
| Allowed variation | Which names, representations, algorithms, private calls, or ordering are incidental and may change? |
| Falsifier and oracle | What observation contradicts the expectation, and how is it measured independently of the implementation? |
| Live disturbance and retirement trigger | Which reachable producer can create the harmful state, and what event makes this check obsolete? |
| Authority | Which user decision establishes the contract, and is any curator delegation explicitly scoped? |

Only the user, or a curator explicitly delegated that responsibility by the
user, changes an expectation contract/invariant. Candidate generation cannot
grant itself that authority. Record scope and applicability of delegation;
ambiguous, expired, or revoked authority is not permission. This is a review
protocol, **not a claim that runtime delegation/promotion enforcement exists**.
Internal implementation changes preserving the contract do not require freezing
incidental structure. Obsolete tests may be deleted with a reason: either the
obligation survives elsewhere, or its retirement has the required authority.

Challenge both sides: would a harmful outcome fail, and would an equivalent or
better implementation still pass? Vary irrelevant inputs in metamorphic tests
where possible. Do not equate a copied production algorithm with an independent
oracle, or weaken generators/assumptions to hide counterexamples.

### Semantic and cybernetic relevance

An executable check belongs only while it regulates a **current authorized
expectation** through a **live disturbance channel**:

1. **Sense:** the oracle observes a product boundary or state independently of
   the implementation detail it judges.
2. **Compare:** an authorized expectation and falsifier define good versus bad.
3. **Disturbance:** a reachable producer can still create the bad state. Live
   producers include mutable registries/configuration, untrusted or stale
   persisted input, generated code/data, provider or transport behavior,
   upstream/rebase changes, and migration/cleanup paths.
4. **Act and return:** failure identifies corrective work, and the correction is
   observable through the same boundary.

A source-text absence check whose only disturbance is an unaided, deliberate
source edit recreating a retired name is a historical **tombstone**, not a
feedback loop. A rebase, code generator, migration, deserializer, provider,
external input, or mutable registry is a live producer; a developer can always
type arbitrary code, but that alone does not justify an executable check. A
tombstone must not run on every check or contribute to passing-test counts.
Retire it when:

- no current product expectation depends on the removed artifact;
- no live producer can recreate the harmful state through a supported boundary;
- no stale data, external input, generated output, upstream/rebase, or migration
  path still needs rejection or cleanup; and
- the removal authority and rationale live in a durable decision record outside
  the executable suite.

Negative tests remain relevant when they exercise those live channels. Examples:
legacy settings that must deserialize but be filtered from runtime state; retired
skills that installed copies must remove; rejected ontology terms arriving from
untrusted/model output; exact live registry/tool/config sets; and upstream
surfaces that can return during rebases. A source-structure oracle is therefore
not automatically a tombstone: it remains relevant when a generator, upstream
merge/rebase, or repeated production pattern can recreate the defect. The
classification turns on the live channel and current expectation, not whether
the oracle reads source text. Prefer one exact-set or boundary test for a
mutable surface over one dedicated test per historical name. Never report
test-count reduction or a higher pass rate as quality improvement: report
retired test binaries, removed verification nodes/edges, observed wall/resource
change, and preserved expectation/falsifier signals separately.

Re-evaluate relevance when the expectation authority changes, a removal lands,
a migration/backward-compatibility window closes, a producer is deleted, or a
test fails only because implementation vocabulary changed. Review finds
candidates; it does not bulk-delete by name. Each retirement names the durable
decision record and the surviving live oracle, or states that no current signal
remains.

## Canonical nextest runner, `test-fixture` isolation, and MCP test support

- **Canonical kask runner (`kask/scripts/test`):** wraps `cargo nextest run --profile kask` over the workspace's kask crates and MCP servers (falling back to `cargo test` only when `cargo-nextest` is absent) with `-p` package filtering, `--list`, and a zero-test guard. `.config/nextest.toml` defines `[profile.kask]` (`fail-fast = { max-fail = 1, terminate = "wait" }`, `slow-timeout` grace period, and `[test-groups] sequential-db-tests` for SQLite/SQLCipher suites); `.github/workflows/kask-invariants.yml` invokes it in the `kask-tests` job.
- **`hkask-keystore` lane contention (bare parallel `cargo test` is unsupported for this crate):** the keychain lane is process-global and every operation's 5s budget includes queue wait, so the keystore suite in one process under default parallelism is an artificial thundering herd. Measured 2026-12-10: `cargo test -p hkask-keystore` passed 27/27 idle but failed 3–8 tests under 24-way CPU load, all `KeychainError::Timeout { timeout_secs: 5 }`; `--test-threads=1` passed 27/27 under the same load. The source tree now has 41 test functions (39 in `keychain.rs`, 2 in `passphrase.rs`); the 2026-12-10 measurement covered 29 and is dated, not a current count claim. This is test-harness contention, not a production defect — the lane and its timeout are unchanged. Use `kask/scripts/test -p hkask-keystore` (nextest, process per test) or its `--cargo` fallback, which is already serial (`--test-threads=1`).
- **Production rlib hygiene (`test-fixture` gating):** cross-crate test helpers (`hkask-memory::test_support`, `hkask-mcp-server::test_support`, `hkask-kata-kanban` / `hkask-mcp-kata-kanban` test helpers) are gated behind `#[cfg(any(test, feature = "test-fixture"))]` and activated only via `[dev-dependencies]` so zero `test_support` symbols ship in production `.rlib` artifacts; crate-private helpers stay `#[cfg(test)]`.
- **Shared MCP contract-test harness (`kask/crates/hkask-mcp-test-support`):** provides `invoke_tool!` (drives public `Parameters<T>` tool methods and parses the JSON response), `parse_envelope`, `NoopInferencePort`, and the typed contract oracles plus the `contract_tests!` isolated-case macro so server `tests/tool_behavior.rs` suites share one seam harness without duplicating envelope boilerplate. `kask/docs/reference/testing-protocol.md` is the framework reference: per-channel oracles (direct `McpToolError`, `InvokeError`, raw error envelopes), the GPUI `FakeToolInvoker`, composition rules, pattern register, and architecture decision. Historical coverage matrices, MCDA records, PDCA ledgers, and validation evidence remain in git history rather than being presented as current results.

## Assignment procedure

1. State the expectation contract and its falsifier before choosing a technique.
2. Evaluate each layer below independently. Properties and proofs can support
   the same obligation; neither replaces tests of callers establishing its
   preconditions or consumers preserving its guarantees.
3. Use Kani on suitable production logic. Extract a decision core only when it
   improves the production boundary too; do not create a disconnected proof
   implementation or distort the product to accommodate a solver budget.
4. Keep a representative regression witness, then challenge it with generated
   cases, fault injection, or a controlled harmful mutation. Record survivors
   and unsupported cases, not just passing counts.

## The four layers

### 1. Unit / example tests

- **Belongs when:** the check is a specific known input-to-output behavior or
  a module-seam contract — a regression pin. Naming convention stays the
  existing one: sentence names that state the contract
  (`record_resolution_feeds_calibration_read`, `extracts_array_of_objects`).
- **Cannot prove:** behavior on unseen inputs; domain-wide invariants;
  absence of panics anywhere in a domain.

### 2. Property tests (proptest)

- **Belongs when:** the check is an invariant over an input domain — parser
  contracts, arithmetic conservation, normalization, serialization
  round-trips over generated values. Each property is stated as a falsifiable
  hypothesis with its declared input domain; counterexamples must shrink.
  Dependency: the workspace `proptest` (1.10.0, git-pinned) as a dev-dependency.
- **Cannot prove:** exhaustive coverage (proptest samples; a passing property
  is evidence, not proof). Generated tests can exercise cross-crate wiring and
  degradation when their fixtures actually include those capabilities.

### 3. Proof layer (Kani, pinned 0.68.0 / CBMC 6.11.0)

- **Belongs when:** the check is panic-freedom or a structural contract of an
  **allocation-free pure core** — no String formatting, no Vec allocation,
  no I/O. Harnesses live in `#[cfg(kani)] mod proofs` beside the code;
  `cfg(kani)` is already whitelisted in the workspace check-cfg list, and the
  crates.io `kani` crate is never added as a dependency
  (Gödel plan R2 mandate). Pinned budgets per harness — `--default-unwind 12`, 2 GiB
  address-space limit, 120-second wall limit, all default safety and
  unwinding checks on — as recorded by the bounded-proof runner
  `kask/scripts/check-bounded-proofs.sh`, which carries a `hkask-types`
  case (its default). The separate `hkask-forecast`
  harness set and its runner lines were removed 2026-09-19 (commit
  `5b4799bcad`); the `hkask-mcp-training` case and its five decision-core
  harnesses were removed 2026-10-17 with the training server (model training
  is out of scope for the co-researcher mandate). The in-tree harness set has two source surfaces:
  `kask/crates/hkask-types/src/json_extract.rs:231-269` and
  `kask/crates/hkask-types/src/net_guard.rs:703-822`. The runner covers two
  JSON-extraction harnesses and five IP-classification harnesses.
  Evidence: exit code, per-harness logs, source
  identity (sha256), manifest. Classify outcomes explicitly: a counterexample
  is a failure; resource exhaustion,
  unsupported analysis, or an incomplete run is `Unknown`, never a pass.
- **Pilot exclusions, not inherent Kani limitations:** allocation and formatting
  surfaces — the R2 record shows
  four harnesses over formatting code exhaust the 2 GiB budget; the extracted
  pure core verifies within it. Report input restrictions and unwind settings;
  retained unwinding assertions must succeed, rather than silently truncating
  reachable execution. No result establishes behavior outside its assumptions.

### 4. Loop-closure tests

- **Belongs when:** the check is a feedback loop closing (write → observe →
  recall) or a degraded path being surfaced — a degradation is asserted as a
  note/status/mode naming the reason, never as empty-equals-success.
  Construction follows the MCP testing standard: real tool seam with the
  capability under test. Use file-backed stores for reopen/recovery obligations
  and real child processes for transport failure; in-memory substitutes cannot
  establish those boundaries.
- **Cannot prove:** input-domain invariants or formal contracts.

## WoN and rubric verification

These checks establish protocol and assessment invariants. They do not
establish verdict truth, rubric validity in a domain, NIPs acceptance, or
production readiness.

| Surface | Command | What it exercises |
|---|---|---|
| Shared rubric runtime | `cargo test --offline -p hkask-rubric --lib --tests` | Authority non-substitution, findings coverage, graduated execution, decision recomputation/precedence, rationale validation, and worksheet visibility (`kask/crates/hkask-rubric/tests/runtime.rs:182-418`) |
| WoN protocol core | `cargo test --offline -p hkask-won --lib --tests` | Six-kind round trip, countersigned/pinned commitment, work-chain binding, lifecycle, embedded schemas, settlement rows, and parse panic-freedom (`kask/crates/hkask-won/tests/protocol.rs:306-741`) |
| Editor and MCP adapters | `cargo test --offline -p kask_bridge --lib`; `cargo test --offline -p hkask-mcp-nostr-client --lib --test tool_behavior`; `cargo test --offline -p hkask-mcp-wallet --test tool_behavior --test won_settlement --test won_settlement_tool` | Canonical signing admission, publish behavior, and approval-gated settlement |
| Two-client interop | `bash kask/scripts/check-won-interop.sh <micro-nip.md> <output-dir>` | Builds and tests both clients, generates and cross-verifies a scenario, runs relay interop and wallet approval tests, verifies the micro-NIP appendices, parses every JSON block, and rejects stale terminology (`kask/scripts/check-won-interop.sh:15-46`). The script fails if the relay interop test is skipped. |
| Private settlement execution | `WON_REGTEST=1 BITCOIND=/path/to/bitcoind cargo test --offline -p won-regtest --test regtest -- --nocapture` | Opt-in private Bitcoin Core regtest for satisfied/rejected/timeout rows, timelock maturity, reorg, double-spend, and RBF (`kask/crates/hkask-won/interop/regtest/tests/regtest.rs:1-16`). No public-network or real-sat claim. |

The ratified micro-NIP and its companion settlement profile live outside the
repository under `~/Documents/zk-data/skills/won-escrow-design/2026-12-05/`;
pass `won-micro-nip.md` to the interop gate. The crate-local implementation
specification is `kask/crates/hkask-won/schemas/README.md`.

## Worked example: the JSON extraction multi-layer pin

The `.rules` corpus-batching trap (an array-parsing drop that silently
discards all but the first object) is pinned at three layers in
`kask/crates/hkask-types/src/json_extract.rs` (example at :110, property
at :197, bounded harnesses at :240 and :255):

| Layer | Pin |
| --- | --- |
| Unit | `extracts_array_of_objects` — the exact regression case |
| Property | `array_with_preamble_extracts_the_full_array` — the generalized hypothesis over generated arrays and reasoning preambles |
| Proof | `balanced_result_is_container_delimited` + `balanced_scan_never_panics_on_valid_utf8` — the allocation-free scan core `find_balanced_json`, bounded symbolic inputs |

The fence-stripping wrapper (`strip_json_fences`, String allocation) stays
at the property and example layers by rule 3 of the procedure.

## Worked example: uncertain MCP effects

`lost_reply_does_not_replay_effect_across_restart` in
`kask/crates/hkask-mcp/tests/reconnect_integration.rs:152–206` exercises the expectation:
**a lost reply must not silently repeat my change**. The fixture appends request
arguments to a file before exiting without a reply
(`kask/crates/hkask-mcp/src/bin/mcp_test_fixture.rs:104–124`, `FIXTURE_EFFECTS_FILE`).
The oracle is the independently observed effect journal, not the runtime's
private connection maps or per-process counter. Two explicit operations across
child restarts under the same runtime must leave exactly those two effects,
each reported as unknown.
The contract permits changes to executor adapters, registry representation,
and reconnection implementation. It does not promise exactly-once execution
by arbitrary providers or reversal of remote effects after cancellation.

## Evidence-loop acceptance protocol

This is the acceptance standard, **not an automatic promotion system**.
The local boundary below implements one test-evidence path; there is no automatic
coverage/mutation sensing or promotion. Each bounded experiment
must retain:

- The user expectation, authorized contract version, objective, baseline,
  candidate identity, and allowed implementation variation.
- Evaluator/test identities, toolchain/features/dependencies, seeds or replay
  traces, proof assumptions/bounds, raw logs, and actual measurement time.
- Completed/failed/unknown/not-run status, denominators, exclusions, resource
  use, and the disposition with its decision authority.

Hold the acceptance oracle fixed during candidate evaluation; changes to it
are separately reviewed. Preserve a known harmful case and an allowed-change
control so a passing suite demonstrates discrimination, not just compatibility
with the incumbent. Report operational improvement separately from safety
eligibility, test counts, annotation coverage, and proof success.

The local pilot rejects stale, wrong-candidate, incomplete, malformed, or
inconsistent reports; missing evidence cannot mean recovery. Its self-test runs
a real faulty Rust fixture, observes a corrective disposition, corrects the
implementation under an unchanged contract/oracle, and remeasures. It also
accepts an equivalent implementation. This demonstrates the local workflow,
not measured improvement in the production product. See the
[core and MCP repair program](../architecture/repair-program.md)
— P2 (invocation/outcome contract) and P3 (persistence and recovery) —
for the authority, activation, and recovery work that remains distinct from testing.

## Verification compression process

The reusable process is `.agents/skills/verification-compression/SKILL.md`.
It applies verification reduction only after building an expectation-to-oracle
graph whose signal key is `(expectation, falsifier, oracle kind, failure
class, provenance tier)`. Harrold, Gupta, and Soffa's representative-subset
method motivates preserving declared requirements during reduction[^harrold].
Mutation/fault injection supplies the effectiveness check[^mutation]; coverage
and test counts remain diagnostics because they are not reliable effectiveness
targets[^coverage-effectiveness].

The process composes five existing methods in a fixed bounded loop:

1. `kata-improvement` records direction, measured current condition, target,
   and one-change experiment.
2. `falsifiability` tests whether a verification artifact contributes unique
   signal, duplicate signal, weak-oracle signal, or orchestration-only cost.
3. `refactor-architecture` maps graph friction and selects one deepening or
   consolidation candidate.
4. `essentialist` applies Exist → Surface → Contract before any deletion.
5. `lean-prover` checks the finite removed-to-retained signal mapping in Lean.

Signal preservation is non-compensable. A candidate is rejected or reverted
when any required expectation, falsifier, oracle kind, failure class, or
provenance tier is lost; when a harmful case escapes; or when the allowed-change
control fails. Toolchain, environment, contract and oracle identities remain
fixed. In `analyze` mode the source remains fixed; in `execute` mode source
changes are allowed only when before/after snapshots and the exact proposed
diff reconcile under the externally pinned receipt **and** a separately
operator-approved diff SHA-256. The checker derives `source_changed` from
those pinned snapshots; a verified empty diff cannot earn code-graph
compression. The candidate or agent cannot authorize its own proposed diff;
missing approval blocks execute. At least two
positive samples are required per selected timing state. No model-supplied
context-equality flag is authority. The generator at
`kask/scripts/audit/generate-verification-preservation-proof.sh` derives a
complete five-field Lean instance from the candidate graph and rejects missing
or unmapped baseline signals. The receipt checker regenerates that proof from
the pinned graph and compares the bytes before admitting it. Lean proves only
the declared finite graph relation under propositions-as-types[^lean-proofs];
it does not establish
runtime oracle quality, fault realism, I/O behavior, or performance. Those
remain empirical obligations under fixed harmful cases and allowed-change
controls. A Lean source containing `sorry`, an unavailable toolchain, timeout,
unsupported proposition, or compile error is not proof. The input graph remains
an expectation claim requiring independent contract review; mechanical set
reconciliation alone cannot discover an expectation the operator never named.

Graph compression distinguishes (1) verification-workflow artifact nodes and
`invokes` / `depends_on` / `verifies` / `detects` / `duplicates` edges from
(2) production code crate/module/function/type nodes and `calls` / `uses` /
`depends_on` edges, each grounded at file:line. A reduced test-command graph
is **not** a claim that production code was compressed. A no-edit pilot
reports code-graph compression as unmeasured. Execution acceleration is
reported only from comparable observed before/after
timing samples with toolchain, environment fingerprint, cache state, source
and oracle hashes, sample count, and evidence paths recorded. The independently
pinned receipt includes typed before/after timing artifacts; the checker
validates positive sample values and returns their arrays. Acceleration uses
those checked arrays, not model-transcribed numbers or a prose log summary. Declare a cold,
warm, or both-state target before measuring. Measurements stay separate; an
unselected state is `not_run` with empty samples and zero timings and earns no
speedup claim even if stale numeric values are present. Calculate any speedup
from the recorded sample arrays, never from a model-supplied mean. Focused RED/GREEN
commands remain development evidence, but a final closeout may omit their
duplicate invocations when the
retained fixed-oracle suite demonstrably executes the exact same test
identities. The tests and harmful controls themselves are not deleted.

The cycle is bounded to three candidates and terminates as
`compressed_preserved`, `essential_no_safe_reduction`, `blocked`, or
`reverted`. `analyze` mode never changes verification code. `execute` mode
requires explicit operator approval, updates this protocol and the owning
expectation contracts, and deletes superseded wrappers, fixtures, scripts,
dependencies, comments, and transient plans in the same change. No legacy
verification path or compatibility shim is retained.

### Running the local evidence boundary

Build `check_test_evidence` from the trusted checkout, then invoke the runner
with absolute paths. Its interface is:

```text
bash kask/scripts/evaluate-test-evidence.sh CHECKER MANIFEST PACKAGE CONTRACT ORACLE_FILE NEW_OUTPUT WALL_SECONDS INPUT_FILE...
```

- `MANIFEST` is the workspace manifest with its adjacent lockfile; `PACKAGE`
  selects **library tests, default features, offline, serial**, without filters.
- `CONTRACT` is the user expectation document; `ORACLE_FILE` is the reviewed
  test source (or explicit oracle input inventory). Enumerate all relevant
  source/build/config inputs in `INPUT_FILE...`; identity covers that declared
  scope, **not an automatically discovered dependency closure**.
- The runner captures OS user/UID/host, run UUID, source/contract/oracle/checker
  hashes, command, toolchain, an environment fingerprint (not secret values),
  original timestamps, raw log and status. It refuses to overwrite evidence
  and checks input hashes again after execution
  (`kask/scripts/evaluate-test-evidence.sh:35-76`).
- The checker compares the report to the separately captured expected context,
  validates age/order, log digest and a single nonempty libtest summary, then
  writes `evaluation_passed` (exit 0), `corrective_work_required` (exit 1), or
  `evidence_rejected` (exit 2). Compilation failures and timeouts are not
  behavioral failures. Ignored tests remain explicit exclusions; passing does
  not establish complete expectation coverage
  (`kask/crates/hkask-regulation/src/bin/check_test_evidence.rs`, `assess`).
- `evaluate-test-evidence-selftest.sh CHECKER` exercises real failing/passing,
  equivalent-implementation, zero-test, timed-out, input-changing and compile-error
  Cargo runs, plus rejected cross-run, malformed, missing and altered-log evidence.
  The `kask-tests` CI job builds the checker and invokes this self-test
  (`.github/workflows/kask-invariants.yml`, “Test evidence” step); a local run is
  not evidence that remote CI executed.
- For everyday agent validation (not the evidence pipeline above),
  `kask/scripts/cargo-test-nonzero.sh <cargo test args>` passes arguments to
  `cargo test` and exits 4 when passed+failed summed over every `test result:`
  line is 0 — libtest reports an unmatched filter as `running 0 tests` with exit 0
  (same contract as nextest `--no-tests=fail`). `cargo-test-nonzero-selftest.sh`
  pins it with a fake `cargo`.

**Trust and limits:** this is an operator-invoked Linux tool for trusted tests,
not a sandbox for hostile candidates. The invoking OS account is attributed,
not an authenticated curator delegation. Do not let a candidate modify expected
context or the checker. Pre/post hashes cannot detect transient changes restored
before the second hash; use an isolated immutable snapshot when that matters.
The wall limit covers Cargo execution, not the whole script; detached descendants
and external effects require separate containment and fixture teardown. There
is no memory/disk/process quota, automatic corrective edit, periodic-sensor
registration, coverage/mutation measurement, or promotion path.
Changing the oracle requires separate review and a new evaluator identity.

### Reproducible local check

This runs the runner's harmful-change, repair, and equivalent-change controls,
then evaluates the regulation library. It writes into a new private evidence
directory, not the repository. The declared source scope includes regulation,
types, workspace configuration and lockfile; it is not a complete build closure.

```bash
set -euo pipefail
root=/home/mdz-axolotl/Clones/zed-kask
cd "$root"
CARGO_BUILD_JOBS=2 cargo build --locked --offline -p hkask-regulation --bin check_test_evidence
checker="$root/target/debug/check_test_evidence"
bash "$root/kask/scripts/evaluate-test-evidence-selftest.sh" "$checker"
umask 077
out=$(mktemp -d "${TMPDIR:-/tmp}/hkask-evidence.XXXXXX")
mapfile -d '' inputs < <(find "$root/kask/crates/hkask-regulation" \
  "$root/kask/crates/hkask-types" "$root/.cargo" -type f -print0 | sort -z)
sha256sum "${inputs[@]}" > "$out/oracle-inputs.sha256"
bash "$root/kask/scripts/evaluate-test-evidence.sh" "$checker" \
  "$root/Cargo.toml" hkask-regulation \
  "$root/kask/docs/reference/testing-protocol.md" "$out/oracle-inputs.sha256" \
  "$out/run" 120 "$root/rust-toolchain.toml" "${inputs[@]}"
(cd "$out/run" && sha256sum --check SHA256SUMS)
printf 'Evidence: %s\n' "$out"
```

When comparing candidates, keep the actual test/oracle inputs fixed and review
their digests independently. This broad inventory example intentionally changes
evaluator identity when any listed source changes; it is a single-run integrity
check, not a claim of an independent before/after oracle.

## Provenance

[^pyramid]: Ham Vocke, "The Practical Test Pyramid", 2020, https://martinfowler.com/articles/practical-test-pyramid.html — layered testing.
[^quickcheck]: Koen Claessen and John Hughes, "QuickCheck: A Lightweight Tool for Random Testing of Haskell Programs", ICFP 2000, https://doi.org/10.1145/351240.351266 — property-based testing with shrinking.
[^kani]: Kani contributors, "Kani Rust Verifier", https://github.com/model-checking/kani — bounded model checking.
[^goedel]: the 2026-09-18 bounded-proof R2 cycle (plan removed 2026-09-19; git history) — allocation/formatting harnesses exhausted the pinned 2 GiB budget while the extracted pure decision core verified within it.
[^harrold]: Mary Jean Harrold, Rajiv Gupta, and Mary Lou Soffa, "A Methodology for Controlling the Size of a Test Suite," ACM TOSEM 2(3), 1993, https://doi.org/10.1145/152388.152391 — representative subsets preserve declared test requirements.
[^mutation]: Yue Jia and Mark Harman, "An Analysis and Survey of the Development of Mutation Testing," IEEE TSE 37(5), 2011, https://doi.org/10.1109/TSE.2010.62 — fault-based test adequacy.
[^coverage-effectiveness]: Laura Inozemtseva and Reid Holmes, "Coverage Is Not Strongly Correlated with Test Suite Effectiveness," ICSE 2014, https://doi.org/10.1145/2568225.2568271 — coverage is not an effectiveness target.
[^lean-proofs]: Jeremy Avigad, Leonardo de Moura, Soonho Kong, Sebastian Ullrich, and the Lean community, "Theorem Proving in Lean 4 — Propositions and Proofs," https://lean-lang.org/theorem_proving_in_lean4/Propositions-and-Proofs — propositions as types and kernel-checked proof terms.

## almost.green nightly dogfood adapter

`kask/scripts/dogfood-almost-green.sh` runs the existing zed-kask validation
commands through an independent CTest script-mode **Nightly** client. It can
submit standard CTest `Update`, `Build`, `Test`, and `Done` parts to an
explicitly configured almost.green project.

The dashboard is **advisory evidence only**. It is not a merge gate, an
approval, or a substitute for the canonical command exit statuses and human
review. No almost.green project id or credential is shipped in this repository.

## Default: local Nightly, no submission

From the repository root:

```bash
bash kask/scripts/dogfood-almost-green.sh
```

With no `ALMOST_GREEN_SUBMIT_URL`, the adapter makes no dashboard submission.
Its production defaults are exactly:

- CTest `Build`: `bash kask/scripts/check-clippy.sh && cargo check -p zed`
- CTest `Test`: `bash kask/scripts/test`

These commands can be expensive. The adapter wraps them; it does not replace
or reimplement their package selection, lint profile, or test runner.

The CTest `Update` part records the currently checked-out Git revision with
`CTEST_UPDATE_VERSION_ONLY=TRUE`; it does not pull, checkout, or update the
source to another revision. Generated CTest drivers and state, and
`CARGO_TARGET_DIR`, are placed in a scratch binary directory outside the
repository. The adapter does not create a second clone, worktree, or source
copy.

By default, that scratch directory is a fresh
`${TMPDIR:-/tmp}/kask-almost-green.XXXXXX` directory and is removed on exit.
Set `KASK_CTEST_BINARY_DIR` to retain the local XML and logs for inspection.

## Cheap no-submit smoke

Select cheaper commands only for a smoke run; this does not change the
production defaults. Unsetting the submission variables guarantees that this
example makes no dashboard request:

```bash
env -u ALMOST_GREEN_SUBMIT_URL -u ALMOST_GREEN_BEARER_TOKEN \
  KASK_CTEST_BUILD_COMMAND='bash -n kask/scripts/check-clippy.sh' \
  KASK_CTEST_TEST_COMMAND='bash -n kask/scripts/test' \
  bash kask/scripts/dogfood-almost-green.sh
```

A successful smoke is evidence for the adapter path only, not evidence that
the full clippy, Zed check, or canonical test suite passed.

## Explicit live submission

Live submission requires an operator-provisioned almost.green project and
operator authorization to send build metadata and logs to that service. The
operator must supply the full HTTPS submission URL, including a nonempty
`project` query parameter:

```bash
ALMOST_GREEN_SUBMIT_URL='https://almost.green/api/submit?project=OPERATOR_PROJECT' \
  bash kask/scripts/dogfood-almost-green.sh
```

`OPERATOR_PROJECT` is a placeholder, not a bundled project id. Replace it with
the separately provisioned value only when authorizing a live run.

If the provisioned project requires a bearer token, provide it through the
environment. For example, to avoid putting the token in the command history:

```bash
read -rsp 'almost.green bearer token: ' ALMOST_GREEN_BEARER_TOKEN; echo
export ALMOST_GREEN_BEARER_TOKEN
ALMOST_GREEN_SUBMIT_URL='https://almost.green/api/submit?project=OPERATOR_PROJECT' \
  bash kask/scripts/dogfood-almost-green.sh
```

The token is optional when the server policy permits unauthenticated
submission. A token by itself does **not** enable submission. When enabled,
the adapter submits `Update`, `Build`, `Test`, and `Done` in that order using
`CTEST_SUBMIT_URL` and, when present, an `Authorization: Bearer …` header.
The wrapper exports the token only for an enabled submission. The CTest script
captures it for that header and removes it from the environment before local
operations; the generated Build and Test drivers also explicitly unset it.
The token is never placed in the `ctest` process command line or printed by the wrapper.

Provisioning, project selection, token custody, and authorization for the
network request and disclosed source revision/platform/build logs remain
operator responsibilities. The local selftest does not establish that any
project or credential exists or that a live submission would be accepted.

## Environment inputs

| Variable | Default and behavior |
|---|---|
| `ALMOST_GREEN_SUBMIT_URL` | Empty: no dashboard submission. To opt in, require an HTTPS URL with a nonempty host, no whitespace or URL credentials, and a nonempty `project` query value. A port must be numeric; bracketed IPv6 authorities such as `[2001:db8::1]:443` are accepted. |
| `ALMOST_GREEN_BEARER_TOKEN` | Empty/unset: no authorization header. Used only with a submission URL; a token-only run does not submit and does not pass the token to Build/Test drivers. When submission is enabled, an explicitly empty token or characters outside the bearer-token set are rejected. Never logged by the adapter. |
| `KASK_CTEST_BUILD_COMMAND` | `bash kask/scripts/check-clippy.sh && cargo check -p zed`. An operator-supplied shell command override intended for local smoke/selftests. |
| `KASK_CTEST_TEST_COMMAND` | `bash kask/scripts/test`. An operator-supplied shell command override intended for local smoke/selftests. |
| `KASK_CTEST_BINARY_DIR` | A fresh external directory under `TMPDIR`, removed on exit. An override must be absolute and outside the repository; an explicitly supplied directory is retained. Use a dedicated directory. |
| `TMPDIR` | `/tmp`. Selects the parent for the default scratch directory and must be absolute. |
| `CARGO_TARGET_DIR` | Forced by the adapter to `<scratch>/cargo-target` so Cargo build artifacts do not land in the repository; a caller-provided value is overridden. |

The wrapper also exports `KASK_CTEST_SOURCE_DIR` and the command/scratch
settings to `kask/scripts/ctest-nightly.cmake`. These are internal adapter
inputs, not additional operator configuration.

## Results and failures

CTest writes local `Update.xml`, `Build.xml`, and `Test.xml` under the scratch
directory's `Testing/` tree. With no submission URL, the adapter does not call
`ctest_submit`. With submission enabled, it also submits `Done` after the
other parts.

Update, Build, Test, and enabled submission failures are surfaced. Build and
Test are both attempted so a Build failure does not hide Test evidence; the
final client exit is nonzero if any step or enabled submission failed. A
nonzero result is never reported as a successful dashboard dogfood.

## Local selftest

```bash
bash kask/scripts/test-ctest-almost-green.sh
```

The selftest uses a fake `ctest` process for submission configuration and
process-failure propagation, and real CTest only with no submission URL and
cheap command overrides. The fake process is not a controlled submission
transport. A separate local CMake harness includes the actual `submit_part`
helper and overrides only the `ctest_submit` command boundary to check header
construction, no-submit behavior, and result/error failure marking without a
socket. Real CTest also probes that Build and Test do not inherit a token when
one is set without a URL.

The selftest checks canonical command construction, the no-submit default,
URL/token validation (including empty hosts and bracketed IPv6), credential
non-disclosure, failure propagation, external scratch/Cargo paths, local CTest
result parts, and unchanged source status. It makes no live dashboard request,
produces no live dashboard result, and does not run the full canonical
validation suite.

## Test Expectation Contracts

A test expectation contract binds a test file to the **product outcome** it
protects, the **independent oracle** that can falsify it, and the **live
disturbance channel** that can still recreate the failure. It lives beside the
test as a comment block checked by `kask/scripts/check-test-contract-freshness.sh`,
which hashes the named production source so any source change triggers a
deliberate reviewer refresh (the hash is a review trigger, not proof of test
correctness).

### Contract block

One file-level contract is allowed per test file, naming one primary production
source:

```rust
// expectation-contract: stable-kebab-case-id
// contract-source: path/from/repo/root.rs
// contract-sha256: 64-lowercase-hex-characters
// expectation: The product outcome a user or caller relies on.
// falsifier: The observation that would prove the expectation is violated.
// oracle: The independent state or boundary the test observes.
// live-disturbance: The reachable producer that can still create the failure.
// retirement-trigger: The event that makes this contract obsolete.
// authority: The operator decision or governing protocol that authorizes it.
```

| Field | Meaning |
| --- | --- |
| `expectation-contract` | Stable, unique identifier. |
| `contract-source` | Primary production source relative to the repository root (never the test file itself). |
| `contract-sha256` | SHA-256 of the source at the last contract review. |
| `expectation` | Functional outcome, not an implementation detail. |
| `falsifier` | Observation that would fail the expectation. |
| `oracle` | Independent evidence (public response, persisted state, filesystem bytes, CLI status, or external boundary). |
| `live-disturbance` | Mutable registry, generated input, provider, migration, upstream/rebase path, or other reachable producer. |
| `retirement-trigger` | Condition under which the contract and its test may be retired. |
| `authority` | User decision or governing protocol authorizing the contract. |

### Review, refresh, and scope

1. Read the source diff and the contract together; only the operator (or an explicitly delegated curator) changes an expectation contract.
2. If the expectation survives, update `contract-sha256` with `sha256sum <contract-source>`. If it changes, update test and contract together. If obsolete, remove both with a durable rationale and surviving-signal mapping.
3. Never refresh a hash merely to make the gate green, and never substitute test counts or coverage for mutation checks and held-out historical defects.
4. The gate covers files that carry a contract block incrementally; a file without a contract is outside this ratchet until inventoried.


## Shared test-harness framework (consolidated)

The former standalone harness framework's historical coverage census, MCDA record, PDCA ledger, and validation evidence remain in git history. The durable framework, oracles, composition rules, layer boundaries, and pattern register are retained here.

### 1. Implemented framework

#### 1.1 The one shared shape

`kask/crates/hkask-mcp-test-support` is the canonical test-only harness. It
stays a dev-dependency so production builds never link it. Its public
surface composes the parts every MCP contract suite needs:

| Part | Provides | Deliberately does not do |
| --- | --- | --- |
| `invoke_tool!` | Drive one tool through `Parameters<T>` and parse its envelope | Error-path assertions |
| `parse_envelope` | Unwrap the `{"content": ...}` response shape | Interpret tool-specific meaning |
| `contract::Expectation` | Declare `Success { pointer }` or `Failure { kind, message_contains }` | Replace behavior-specific postconditions |
| `contract::check_tool_result` | Oracle for the direct `Result<String, McpToolError>` channel | Guess at other result channels |
| `contract::check_tool_output` | Oracle for raw `{"error", "kind"}` output strings | Treat an unknown future kind as success |
| `contract::assert_json_pointer` | Locate a success-body value with a contract-shaped panic | Assert the value's meaning |
| `contract::run_case` | Give a contract closure its typed server parameter | Execute assertions |
| `contract_tests!` | Generate one `#[tokio::test]` per declared case | Run cases in a loop that hides later failures |
| `schema::{assert_closed_schemas, assert_closed_schemas_at_every_level, enum_values}` | Closed-schema and closed-vocabulary pins, including `$ref`/`anyOf` navigation | Schema generation |
| `fixtures::NoopInferencePort` | A failing boundary double for inference-dependent paths | Silent success |

`crates/hkask-tool-invoker` adds a `test-support` feature (dev-only in this
change) with the GPUI-side complement:

| Part | Provides |
| --- | --- |
| `FakeToolInvoker::with_responses` | Ordered `Result<String, InvokeError>` replies |
| `FakeToolInvoker::with_tasks` | Caller-controlled GPUI tasks, including out-of-order settlement |
| `FakeToolInvoker::with_responder` | A repeated or call-dependent reply, with recorded calls |
| `RecordedCall` / `calls()` | A snapshot of `(server, tool, args)` for assertions |
| `install()` | `ScopedToolInvoker` RAII isolation and restoration |
| `install_task_queue` | Caller-settled task queue plus the RAII invoker guard, shared by panel tests |
| `InvokeExpectation` / `check_invoke_result` | The `InvokeError` channel oracle, distinguishing `Failed { kind: Some(_) }` from transport failures and `kind: None` |

The two harness modules stay in their respective dependency worlds:
`hkask-mcp-test-support` never depends on GPUI, and the panel fake never
depends on the MCP server runtime. This is deliberate: a harness must not
force unlike surfaces into one abstraction.

#### 1.2 Three result channels, three oracles

The independent design review's first finding was that a single
`Expectation::Failure` cannot cover the tree's three error shapes. The
implemented contract keeps them separate:

1. **Direct tool methods** return `Result<String, McpToolError>`.
   `check_tool_result` reads `McpToolError.kind`.
2. **Panel dispatch** returns `Result<String, InvokeError>`.
   `check_invoke_result` reads `InvokeError::Failed { kind, .. }` and rejects
   `kind: None` when a typed tool kind is expected.
3. **Raw output strings** may be the serialized
   `{"error": ..., "kind": ...}` envelope. `check_tool_output` uses
   `hkask_types::tool_response::parse_tool_error`; an unknown kind is
   reported as an *unrecognized error envelope*, never as success. The
   corpus document test exercises this oracle against a real
   `McpToolError::to_json_string()` payload, while panel tests exercise the
   same envelope after `ToolInvoker` returns it as `Ok(String)`.

Conflating these channels is the main false-confidence risk the harness
exists to prevent.

#### 1.3 Composition rules

1. **One case, one test.** `contract_tests!` expands each declared case to
   its own `#[tokio::test]`. A failure cannot suppress the rest of the
   table, and nextest still provides process-per-test isolation.
2. **Assertions stay with the test.** A `Success` expectation checks only
   that a named pointer exists; the test still asserts domain meaning. A
   `Failure` expectation checks kind and an optional message needle; the test
   still asserts any postcondition (for example, "no board was created").
3. **Postconditions use the oracle directly.** `check_tool_result` returns
   the unwrapped success body; `check_invoke_result` returns a clone of the
   located value. Stateful cases call them directly rather than being forced
   through the macro.
4. **Fixtures are real where the contract is real.** MCP tests use the
   server's public `Parameters<T>` methods over in-memory SQLCipher stores;
   reopen/transport obligations use file-backed stores or real child
   processes (`hkask-mcp/tests/reconnect_integration.rs`). GPUI tests use
   `TestAppContext` and real entity state; only the tool-dispatch boundary is
   faked.
5. **Isolation is explicit.** `ScopedToolInvoker` serializes and restores
   process-global invoker state; the invoker crate's test-only serial mutex
   also covers reads made after a guard drops. `FakeToolInvoker` never
   sleeps: tests settle queued tasks or responses at the exact point they
   need. Temporary directories are held for the whole call (the git-nostr
   contract cases bind the `TempDir` inside the async block).
6. **Failure output names the contract.** Every oracle panic includes the
   case, tool, expected channel/kind, and actual outcome. Queue exhaustion
   names the unscripted tool.
7. **No uniform DSL across surfaces.** MCP tools, panel actions, and pure
   state transitions are tested at their own seams. A shared helper is
   adopted only when it removes measured duplication or enforces an
   invariant.
8. **No live network by default.** Web research in this change was evidence
   gathering, not test execution. Tests use local fakes/transports and
   in-memory stores.

#### 1.4 Where unit, integration, contract, and end-to-end checks belong

| Layer | Home in this tree | Why | Cannot establish |
| --- | --- | --- | --- |
| Unit / example | `#[cfg(test)]` modules beside pure code (`model.rs`, `schema.rs`, `request_generation.rs`) | Fast, local, independent expected values | Unseen inputs or wiring |
| Property | `proptest` dev-dependencies where an invariant has a domain (workspace pin) | Generated counterexamples and shrinking | Exhaustiveness |
| Proof | Kani harnesses only for allocation-free pure cores; Lean for finite models | Machine-checked bounded properties | Behavior outside assumptions |
| Contract | `tests/tool_behavior.rs` through `Parameters<T>`; IPC wire round-trips; panel action/state seams | Catches public-surface wiring, error-kind, and serialization defects | Domain invariants |
| Integration | Real in-memory/file stores, real child processes, GPUI `TestAppContext` | Real collaborator behavior at a boundary | Production deployment conditions |
| End-to-end | Only the few paths whose obligation is a real process or UI composition (reconnect integration, zed check) | Highest-fidelity available in CI | Live operator use; external service behavior |

The pyramid is a budget rule, not a naming exercise: lower-level checks carry
edge cases, and a higher-level check exists only for the integration the lower
levels cannot prove.

#### Pattern register

Migrated test families carry a `test-pattern:` comment pointing here.

| Label | Code pattern | Testing pattern | Published reference | `zk-ref-open` entity reference |
| --- | --- | --- | --- | --- |
| `mcp-contract-case` | Contract-case macro over a public tool seam | Typed success/failure oracle plus isolated case table | Ham Vocke, *The Practical Test Pyramid* (2018), Contract Tests; MCP spec 2025-06-18 §Tools | `corpus:zk-ref-open::fine:utf8-666f776c65722d746573742d707972616d69642e6d64:1`; `corpus:zk-ref-open::fine:utf8-6d63702d737065632e68746d6c:34` |
| `postcondition-oracle` | Direct oracle call returning success content for caller assertions | Behavior-specific postconditions after an error-kind assertion; the oracle shape is local design inference over pyramid layering and characterization tests | Ham Vocke, *The Practical Test Pyramid* (2018), layering; Michael Feathers, *Working Effectively with Legacy Code* (2004), characterization tests | `corpus:zk-ref-open::fine:utf8-666f776c65722d746573742d707972616d69642e6d64:1`; `corpus:zk-ref-open::fine:utf8-646572697665642d72656769737472792d7265666572656e63652d6d6f64656c732e6d64:42` |
| `gpui-fake-invoker` | Recorded fake with queued results/tasks/responder | Deterministic panel state/action testing through `TestAppContext` | GPUI `#[gpui::test]` docs (docs.rs gpui 0.3.0); Ardia tree `crates/gpui` is authoritative for this fork | `unanchored_in_zk_ref_open`; the implementation evidence is this fork's `crates/gpui` tree |
| `cross-seam-contract` | Real tool adapter preserving typed error kind | Integration test across the `ToolInvoker` seam | MCP spec 2025-06-18 §Tools (tool execution errors); D8/D3 contract in `DIVERGENCE.md` | `corpus:zk-ref-open::fine:utf8-6d63702d737065632e68746d6c:34` |
| `shared-fixture` | `tests/common.rs` shared module | Share real setup while honoring the repo no-`mod.rs` gate (accepting a zero-test helper binary) | Klabnik & Nichols, *The Rust Programming Language*, ch. 11.3 (integration-test submodules) | `corpus:zk-ref-open::fine:utf8-727573742d626f6f6b2e68746d6c:2834` |

Ontology anchors are a separate evidence axis from corpus references. The
load-bearing anchors resolved through `onto_anchor` are:

| Term | Anchor | Status |
| --- | --- | --- |
| test harness | `derived:test_harness` | resolved |
| test oracle | `derived:test_oracle` | resolved |
| deep module | `derived:deep_module` | resolved |
| unit test | `derived:unit_testing` | resolved |
| falsifiability | `derived:falsifiability` | resolved |
| improvement kata | `derived:improvement_kata` | resolved |
| contract test | `resolution: null` | limitation only; no ontology tag |
| integration test | `resolution: null` | limitation only; no ontology tag |
| test fixture | `resolution: null` | limitation only; no ontology tag |

No private definition or substitute category is assigned to the three unmatched terms. This document
uses their published senses (Vocke's contract-test guidance; the Rust book's
integration-test organization; a fixture as test setup/state) only as
citations, not as a replacement ontology.
