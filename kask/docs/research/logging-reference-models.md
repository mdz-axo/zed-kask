---
title: "Logging and Crash Evidence — Reference Models and Proposed Recomposition"
audience: [architects, developers, operators, agents]
last_updated: 2026-12-21
version: "0.2.0"
status: "Draft"
domain: "Cross-cutting"
mds_categories: [domain, trust, lifecycle, curation]
---

# Logging and Crash Evidence — Reference Models and Proposed Recomposition

> **Status and evidence boundary.** Research and Slice 1 are implemented and
> validated in the **uncommitted working tree**; Slices 2 and 3 remain
> **proposed (OUGHT)**. This is not a commit or operator-acceptance record.
> Baseline and current measurements are labeled **measured**. Published guidance
> is labeled **published**. Design choices are labeled **proposed** or **open**.
> No dump contents were uploaded during this research.
>
> **Decision frame.** The operator asked for a useful postmortem diagnosis and a
> targeted logging refactor anchored in published practice. The recommended
> change is to make existing evidence discoverable and correlatable before
> increasing log volume. The values-charter test is whether this gives the
> person more understanding, control, and recourse without turning diagnostics
> into surveillance; the local-first, bounded, consent-preserving design below
> is intended to answer yes.[^values]

## 1. Purpose and scope

This document defines the reference models for zed-kask's logging and
crash-evidence recomposition. It covers application events, process identity,
correlation, durable local evidence, native crash capture, symbolization,
privacy, retention, and incremental migration. It does not propose restoring
Sentry or any other outbound crash-upload path removed by `DIVERGENCE.md` D120.

NIST describes log management as generation, transmission, storage, access, and
disposal, while OWASP emphasizes purpose-driven event selection, protection,
and disposal. The design therefore treats logging as a lifecycle and evidence
system, not merely a text-formatting concern.[^nist-final][^nist-draft][^owasp]

## 2. Measured incident and current-state evidence

### 2.1 The local dump is usable, but source-level symbolication is incomplete

**Measured.** The following artifact was analyzed locally with
`minidump-stackwalk 0.28.1` installed under `/tmp`:

```text
/home/mdz-axolotl/.config/ardia/Crash Reports/pending/f416ddfd-53fd-4ab3-962c-c855a8581620.dmp
SHA-256: 1131157577a0804d148d0347b5363ec3ece32cf6ed8ba12e97cc93b01e393328
```

- The file is a valid nine-stream minidump. Its JSON report records PID
  **877541**, exactly matching the PID in `/var/log/apport.log` for the
  `23:14:58` signal-5 event.
- The crash reason is **`SIGTRAP / SI_KERNEL`**, address `0x0`, in thread
  **`HangLogging`** (thread ID `877772`).
- The first eight frames are `chrome` offsets `0xc72fc58`, `0xc72fc68`,
  `0xc72fc85`, `0xc7382e2`, `0xc7321ba`, `0x31ec71c`, `0x31f064e`, and
  `0x31efc22`. The first eight normalized `(module, module_offset, trust)`
  tuples are **identical** to those in the earlier
  `f108e8ff-de9b-41d7-b6d1-f6f726aee955.dmp` report from `19:05:56`.
- Both reports identify `chrome` build ID
  `1aa4e1a1ff02d670fad7ae6560e0a9b5ccda87cb` and `libardia_app.so` build ID
  `1b5914d98acf1ca17c19500e2ca99cca55fa8109`. Both modules report
  `loaded_symbols: false`; the installed binaries are stripped. Later frames
  include stack-scanning trust and must not be treated as equally reliable as
  the initial context/frame-pointer frames.
- No matching local debug sidecars or source-level symbol files were found.
  The workspace release profile sets `debug = false` (`Cargo.toml:1144-1149`).

**Inference, not root-cause proof.** The repeated thread and initial-frame
signature makes the hang-logging/native-host path a strong investigation lead.
It does **not** prove that `crates/zed/src/reliability/hang_detection.rs` is the
faulting function, and it does not establish a GPU, diff, or `blink_manager`
cause. A matching symbol file and a symbolicated crashing-thread stack are the
next discriminating evidence.

Crashpad's published design explains why the native artifact exists independently
of Zed's removed handler: its handler runs out of process, snapshots modules,
threads, registers, stack memory, and selected OS state, and stores reports in a
local database. Rust-minidump documents that stack walking and symbolication
require suitable unwind data and symbol files.[^crashpad][^rust-minidump]

### 2.2 The research baseline had useful pieces but no association layer

**Measured (research baseline).**

- `crates/zlog/src/zlog.rs:64-102` reduces a `log::Record` to scope, level,
  message, module path, and line. `crates/zlog/src/sink.rs:37-43` has no event
  name, resource, correlation ID, or structured attribute collection.
- `crates/zed/src/main.rs:324-353` already installs a panic hook that records
  location, payload, and a forced backtrace, then chains to the default hook.
  It does not explicitly call `zlog::flush()` after writing the record.
- `crates/zed/src/reliability/hang_detection/incident_log.rs:29-60,82-134`
  already provides an append-only JSONL pattern with session start/end markers
  and build identity. This is the closest internal pattern to reuse.
- `crates/zed/src/reliability/hang_detection.rs:116-138` names the dedicated
  OS thread `HangLogging` and polls profiler statistics once per second.
- `DIVERGENCE.md` D120 removes Zed's Sentry/minidump plumbing, but the Ardia
  host has a separate Crashpad database. `crates/zed/src/ardia_launch.rs:23-60`
  shows the installed Ardia host launch path; no code-owned crash-artifact
  inventory or association record was found.

The baseline problem was not simply absent logging. Text logs, Rust panic
records, hang journals, Apport records, and Ardia minidumps were not joined by
process, session, build, and artifact identity. Slice 1 now adds that
association layer; ordinary `zlog` text records remain unstructured pending
Slice 2.

## 3. Published anchor models

| Anchor | Published practice to emulate | Boundary for zed-kask |
| --- | --- | --- |
| **NIST SP 800-92 (final)** and **Rev. 1 IPD** | Manage the full log lifecycle and infrastructure, including generation, storage, access, retention, and disposal. Rev. 1 is used only as **Initial Public Draft** planning guidance, not represented as final. | Use lifecycle requirements and explicit retention/ownership decisions; do not claim regulatory compliance.[^nist-final][^nist-draft] |
| **RFC 5424** | Separate content, application, and transport layers; use timestamp, app name, process ID, message ID, and structured data with stable semantics. | Emulate the semantic fields and layering, not necessarily syslog transport or its wire format.[^rfc5424] |
| **OpenTelemetry Logs Data Model and exception conventions** | Use timestamp/observed timestamp, severity text/number, body, resource, instrumentation scope, attributes, event name, and optional trace context. Exceptions carry type, message, and stacktrace; fatal shutdown events use severity 21. | Map these concepts into a small local schema. Do not adopt the whole OpenTelemetry SDK solely for a desktop editor.[^otel-model][^otel-exceptions] |
| **OpenTelemetry file exporter** | JSON Lines uses UTF-8, one valid JSON value per line, `\n` separators, and streaming append; ordering is not guaranteed. | Use JSONL for durable diagnostic evidence, while retaining sequence/session markers where ordering matters.[^otel-file] |
| **W3C Trace Context** | Propagate a unique trace ID and parent/span identity across component boundaries; keep sensitive information out of correlation fields. | Use correlation IDs for session/action/process joins. Do not put user data in trace IDs or claim W3C compliance without implementing the protocol.[^w3c-trace] |
| **OWASP Logging Cheat Sheet** | Record when/where/who/what, use interaction IDs, exclude or mask sensitive data, prefer structured formats, test injection/failures/resource exhaustion, and protect logs throughout retention and disposal. | Apply data minimization, redaction, bounded buffers, failure tests, and local access controls.[^owasp] |
| **Crashpad** | Capture postmortem state out of process with annotations and a persistent local database; obtain consent before upload and treat captured memory as sensitive. | Keep native capture local by default and associate its report IDs with the application session.[^crashpad] |
| **rust-minidump / minidump-stackwalk** | Produce human and JSON stack reports; use Breakpad symbol files and `dump_syms` for richer unwinding and function/line symbolication. | Preserve build IDs and matching symbols; record when symbolication is unavailable instead of inventing function names.[^rust-minidump] |
| **Rust `tracing`** | Model spans as periods of work, events as moments, typed fields as structured data, and subscribers as output adapters; retain `log` interoperability. | Add structured events at high-value seams while preserving the existing `log` facade during migration.[^tracing] |
| **Google Cloud structured logging** | JSON payloads allow field-level query and indexing; standard fields include severity, message, timestamp, source location, trace, and span ID. | Use a documented, queryable envelope rather than parsing prose after the fact.[^google-structured] |
| **Fowler, Feathers, and Ousterhout** | Modernize incrementally through seams and transitional architecture; pin legacy behavior with characterization tests; prefer deep modules with small interfaces and hidden complexity. | Add the new evidence path beside the old one, pin behavior, migrate one domain at a time, and delete duplication only after verification.[^fowler][^feathers][^ousterhout] |

## 4. Reference design patterns to replicate

### R1 — One typed event envelope

**Published basis.** OpenTelemetry's named fields and attribute collections,
RFC 5424's structured data, and Google Cloud's queryable JSON payloads.[^otel-model][^rfc5424][^google-structured]

**Proposed zed-kask emulation.** Every new diagnostic event has a versioned
envelope with `timestamp`, `observed_timestamp`, `event_name`, `severity_text`,
`severity_number`, `body`, `resource`, `instrumentation_scope`, `attributes`,
and optional `trace_id`/`span_id`. The human-readable rendering and JSONL
rendering are two views of the **same record**, not independent logging
pipelines. The local schema is inspired by OpenTelemetry; it is not represented
as OTLP-compliant until that mapping is implemented and tested.

### R2 — Resource identity is distinct from occurrence attributes

**Published basis.** OpenTelemetry distinguishes the stable source `Resource`
from occurrence-specific `Attributes`; RFC 5424 separately identifies application
and process.[^otel-model][^rfc5424]

**Proposed zed-kask emulation.** Resource contains application/version/commit/
build ID, executable, PID, and process role (`zed-main`, `ardia-host`, `gpu`,
`MCP:<server>`). Attributes contain session ID, action/task, workspace, artifact
ID, and outcome. This prevents a child-process crash from being mislabeled as a
main-editor Rust panic.

### R3 — Correlation is explicit and privacy-preserving

**Published basis.** W3C Trace Context standardizes correlation across
components; OWASP recommends an interaction identifier linking events from one
user interaction.[^w3c-trace][^owasp]

**Proposed zed-kask emulation.** Carry the existing session ID and a bounded
action/task correlation ID through panic, hang, MCP, and crash-artifact records.
Use random/non-identifying IDs only; never place document text, credentials, or
personal data in correlation fields.

### R4 — Transport and rendering are replaceable layers

**Published basis.** RFC 5424 separates content, application, and transport;
OWASP recommends standard formats and secure transport where remote collection
is used.[^rfc5424][^owasp]

**Proposed zed-kask emulation.** Keep filtering and event construction independent
of file/stdout/JSONL rendering. Add a local JSONL sink beside the existing text
sink, then migrate consumers without changing the event producer's meaning.

### R5 — Durable evidence is append-only and session-delimited

**Published basis.** NIST's lifecycle guidance and OpenTelemetry's streaming
JSONL append model; the existing D89 journal is the internal implementation
precedent.[^nist-final][^otel-file]

**Proposed zed-kask emulation.** Reuse one tested JSONL appender for hang and
crash evidence. Record session/build identity and explicit `session_start`,
`session_end`, `inventory`, `panic`, and `crash_artifact` kinds. A missing clean
end remains a signal, not a successful crash diagnosis.

### R6 — Native capture and symbolization are separate concerns

**Published basis.** Crashpad captures state out of process; rust-minidump
performs stack walking and symbolication with matching symbol files.[^crashpad][^rust-minidump]

**Proposed zed-kask emulation.** Inventory Crashpad report IDs and build IDs at
startup, preserve the local dump, and record `symbolication: unavailable` when
matching symbols are absent. Add an optional developer/diagnostic symbol path
or documented `release-fast` symbol-retention workflow rather than silently
shipping unresolvable offsets.

### R7 — Data minimization and consent are architectural constraints

**Published basis.** OWASP's exclusion/sanitization guidance, W3C's privacy
sections, and Crashpad's warning that dumps may contain arbitrary memory.[^owasp][^w3c-trace][^crashpad]

**Proposed zed-kask emulation.** Local-only by default; no upload without
explicit operator consent. Redact secrets and sensitive fields, bound event and
artifact counts, avoid document contents in ordinary events, and treat dump
files as sensitive artifacts rather than shareable log text.

### R8 — Failure and resource limits are visible

**Published basis.** OWASP calls for testing logging failures, injection, and
resource exhaustion; RFC 5424 discusses truncation, loss, congestion, and
integrity.[^owasp][^rfc5424]

**Proposed zed-kask emulation.** Return and log appender errors, report absent
versus broken artifact directories distinctly, cap inventory batches and buffer
sizes, and test full disks/permission failures without taking down the editor.

### R9 — Migration is incremental and behavior-pinned

**Published basis.** Fowler's strangler-fig modernization, Feathers'
characterization tests, and Ousterhout's deep-module/deletion test.[^fowler][^feathers][^ousterhout]

**Proposed zed-kask emulation.** Pin existing text and hang-journal behavior,
add the shared appender and crash inventory, verify them, then migrate the
structured envelope one high-value domain at a time. Do not leave two independent
business-logic implementations after the adapter is proven.

## 5. Current-state evidence map

```mermaid
flowchart TD
    A[Log and tracing call sites] --> B[zlog logger]
    B --> C[Text sink]
    C --> D[Zed-Kask.log and stdout]
    E[Rust panic hook] --> F[record_panic_and_chain]
    F --> G[zlog flush]
    F --> H[Default panic hook]
    I[Hang monitor] --> J[Shared JsonlAppender]
    K[Ardia Crashpad] --> L[Pending minidump database]
    L --> M[Startup crash inventory]
    M --> J
    J --> N[hang-incidents.jsonl]
    J --> O[crash-evidence.jsonl]
```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-LOG-001
verified_date: 2026-12-21
verified_against: crates/zlog/src/jsonl.rs; crates/zlog/src/crash_evidence.rs; crates/zed/src/reliability/crash_evidence.rs; crates/zed/src/main.rs; crates/zed/src/reliability/hang_detection/incident_log.rs
status: VERIFIED
-->

This is the measured post-Slice-1 map. It follows Crashpad's client/handler
separation and OpenTelemetry's resource-versus-occurrence distinction; the
normal `zlog` text path remains intact while structured evidence is added beside
it.[^crashpad][^otel-model]

## 6. Slice 1 implementation record and remaining proposals

The migration uses Fowler's incremental seam-based modernization and OWASP's
requirement to test logging behavior and failures rather than assuming them.[^fowler][^owasp]

### Slice 1 — Shared JSONL appender and crash-artifact inventory (implemented, uncommitted)

**Implemented files.** `crates/zlog/src/jsonl.rs` contains the shared appender,
process-local append lock, and injectable write/flush seam;
`crates/zlog/src/crash_evidence.rs` contains the generic bounded inventory
engine; `crates/zed/src/reliability/crash_evidence.rs` is the thin Ardia path and
identity adapter. `crates/zed/src/reliability.rs` records the snapshot before
starting `HangLogging`, `crates/zed/src/main.rs` supplies session identity and
the panic flush, and `crates/zed/src/reliability/hang_detection/incident_log.rs`
now delegates to the shared appender.

**Measured acceptance evidence.**

- `cargo test -p zlog`: **29 passed, 0 failed**. `cargo test -p zed reliability::`:
  **22 passed, 0 failed**. `cargo test -p zed panic_record_flushes_before_chaining`:
  **1 passed, 0 failed**. `cargo check -p zed`, `./script/clippy -p zlog`,
  `./script/clippy -p zed`, and `bash kask/scripts/check-rustfmt.sh` all exited `0`.
- A scratch run against the real Ardia pending directory examined **28 entries**
  and recorded **14 artifacts**, including `f416ddfd-53fd-4ab3-962c-c855a8581620`,
  with `inventory_complete: true`. Recorded paths were home-redacted, for example
  `~/.config/ardia/Crash Reports/pending/…`.
- Directory traversal stops before entry 65. Reaching the cap without an EOF
  probe means completion is unknown **even at exactly 64 entries**; fixtures for
  both 64 and 65 entries pin `status: "truncated"`, `inventory_complete: false`,
  `examined_entry_count`, and an `observed_artifact_count` lower bound.
  `total_artifact_count` and `omitted_count` are null rather than fabricated
  exact values.
- `Pending`, `PathUnavailable`, and `Unsupported` are typed source states.
  Absent, empty, unsupported, truncated, and error records are distinct; a Linux
  config-directory failure is an error, not mislabeled platform non-support.
- Explicit inventory path fields are redacted to `~/…` under the home directory
  or `<external>/<filename>` elsewhere, and inventory info logs omit those
  fields. Relative paths and arbitrary error strings are **not** comprehensively
  redacted; that limit is recorded below rather than claimed away. Executable
  and modification-time metadata carry explicit `ok`/`unavailable` states.
- Same-process appenders are serialized. A 200-record concurrent test parses
  every record; the pre-lock probe also passed, so no race is claimed to have
  been reproduced. Cross-process coordination remains outside this lock.
- Panic ordering is tested without mutating the global hook. A reorder mutant
  failed with `["chain", "flush"]`. Open, write, and flush failures have separate
  fixtures, and truncate/delimiter mutants were killed and reverted.

### Slice 2 — Structured event envelope in `zlog`

**Proposed.** Add the R1/R2/R3 envelope and a JSONL rendering beside the current
text rendering, capturing structured fields at the existing logger seam. Migrate
panic, hang, and crash-inventory producers first; leave unrelated call sites
unchanged until their behavior is pinned. Redaction and correlation-field rules
must be explicit before structured attributes are enabled broadly.

### Slice 3 — Symbol and retention policy

**Proposed.** Define matching-symbol retention, optional diagnostic builds,
artifact digesting, retention limits, and a local stack-walking report path.
Measure startup latency, disk use, and log volume before changing the default
release profile or enabling high-volume structured fields.

### Explicit non-goals and open decisions

- No Sentry/upload restoration and no silent change to D120.
- No requirement to adopt the full OpenTelemetry SDK or rewrite every log call.
- No logging of document contents, credentials, or arbitrary process memory in
  ordinary events.
- **Open:** non-Linux Ardia crash-database path authority and compilation.
  Linux uses `dirs::config_dir()/ardia/Crash Reports/pending`; `PathUnavailable`
  is explicit, and other platforms currently record `Unsupported`.
- **Open:** matching Ardia/Chromium symbol availability and the acceptable
  size/latency cost of retaining them.
- **Open:** the redaction taxonomy and retention limits for structured fields
  and minidumps. Slice 1 redacts paths but does not define a complete retention
  or access-control policy for the local evidence journal.
- **Residual:** pending-root and journal symlink policy is not pinned; entry
  symlinks are skipped. Cross-process appender coordination is not provided.
- **Residual:** relative paths and arbitrary error strings are not
  comprehensively redacted. Metadata `unavailable` branches are implemented but
  do not yet have fault-injection tests.
- **Residual:** the native root cause remains unsymbolicated. Slice 1 improves
  evidence association and does not claim to fix the `HangLogging` crash.
- **Review result:** the independent follow-up found the original traversal
  blocker fixed and no remaining blocker. The exact-cap semantics and the
  redaction/error-text limits above are explicit accepted residuals.

## 7. Verification oracles and falsifiers

The checks follow OWASP's logging-verification guidance and rust-minidump's
distinction between raw stack walking and symbol-assisted analysis.[^owasp][^rust-minidump]

**Full-suite note.** After the review fixes, `cargo test -p zed` completed with
**187 passed, 1 failed, 2 ignored**. The failure is the unrelated
`zed::tests::test_action_namespaces` (`MurmurArdiaPage` versus an empty
expectation). Every Slice 1 target was rerun separately and passed.

**Remaining falsifiers for the proposed slices.**

1. Slice 2 must preserve existing text behavior and must not enable broad
   structured attributes before redaction and correlation rules are pinned.
2. A truncated inventory must never present its observed lower bound as an exact
   total, and a path-resolution failure must never be reported as platform
   non-support.
3. Native analysis must not claim a symbolicated root cause while matching
   symbols are unavailable.
4. Any new logging, traversal, or append failure must be surfaced with its
   operation and state; silent degradation falsifies the design.
5. Same-process record integrity must survive concurrent appenders; any
   cross-process deployment requires a separately verified coordination policy.

## 8. Ontology and values anchoring

`onto_anchor` resolved `observability` to `cso:observability` and `privacy` to
`cso:privacy`. `structured logging`, `crash reporting`, `OpenTelemetry`,
`log retention`, and `data retention` are unmatched under the current
no-match contract and receive no ontology concept. This document therefore
uses the primary publications above as its design authority and does not
assign private ontology definitions or no-match concepts. A derived-registry
ruling is requested before those terms are treated as canonical hKask domain
concepts.

The values charter's discernment question is **“does this make human life more
human?”** The proposed answer is yes only if the person gains understandable,
challengeable evidence and control over it. Local-first capture, explicit
consent, bounded retention, visible failures, and human review are therefore
constraints, not optional polish.[^values]

## References

[^values]: Leo XIV. (2026). *Magnifica Humanitas: Encyclical Letter on Safeguarding the Human Person in the Time of Artificial Intelligence*. Vatican: Libreria Editrice Vaticana. https://www.vatican.va/content/leo-xiv/en/encyclicals/documents/20260515-magnifica-humanitas.html; and `kask/docs/architecture/core/magnifica-humanitas.md` (values charter and discernment test).
[^nist-final]: Kent, K., & Souppaya, M. (2006, September 13). *Guide to Computer Security Log Management* (NIST SP 800-92). https://doi.org/10.6028/NIST.SP.800-92
[^nist-draft]: Scarfone, K., & Souppaya, M. (2023, October 11). *Cybersecurity Log Management Planning Guide* (NIST SP 800-92 Rev. 1, Initial Public Draft). https://doi.org/10.6028/NIST.SP.800-92r1.ipd
[^otel-model]: OpenTelemetry. (n.d.). *Logs Data Model*. Retrieved December 21, 2026, from https://opentelemetry.io/docs/specs/otel/logs/data-model/
[^otel-exceptions]: OpenTelemetry. (n.d.). *Semantic conventions for exceptions in logs*. Retrieved December 21, 2026, from https://opentelemetry.io/docs/specs/semconv/exceptions/exceptions-logs/
[^otel-file]: OpenTelemetry. (n.d.). *OpenTelemetry Protocol File Exporter*. Retrieved December 21, 2026, from https://opentelemetry.io/docs/specs/otel/protocol/file-exporter/
[^rfc5424]: Gerhards, R. (2009, March). *The Syslog Protocol* (RFC 5424). https://www.rfc-editor.org/rfc/rfc5424.html
[^w3c-trace]: Kanzhelev, S., McLean, M., Reitbauer, A., Drutu, B., Molnar, N., & Shkuro, Y. (2021, November 23). *Trace Context* (W3C Recommendation). https://www.w3.org/TR/trace-context/
[^owasp]: OWASP Cheat Sheet Series. (n.d.). *Logging Cheat Sheet*. Retrieved December 21, 2026, from https://cheatsheetseries.owasp.org/cheatsheets/Logging_Cheat_Sheet.html
[^crashpad]: The Crashpad Authors. (n.d.). *Crashpad Overview Design*. Retrieved December 21, 2026, from https://chromium.googlesource.com/crashpad/crashpad/+/HEAD/doc/overview_design.md
[^rust-minidump]: rust-minidump contributors. (n.d.). *minidump-stackwalk README*. Retrieved December 21, 2026, from https://github.com/rust-minidump/rust-minidump/blob/main/minidump-stackwalk/README.md
[^tracing]: Tokio contributors. (n.d.). *tracing: A scoped, structured logging and diagnostics system*. Retrieved December 21, 2026, from https://docs.rs/tracing/latest/tracing/
[^google-structured]: Google Cloud. (2026, December 18). *Structured logging*. Retrieved December 21, 2026, from https://docs.cloud.google.com/logging/docs/structured-logging
[^fowler]: Fowler, M. (2024, August 22). *Strangler Fig*. https://martinfowler.com/bliki/StranglerFigApplication.html
[^feathers]: Feathers, M. C. (2004). *Working Effectively with Legacy Code*. Prentice Hall. https://www.oreilly.com/library/view/working-effectively-with/9780133046756/
[^ousterhout]: Ousterhout, J. (2018). *A Philosophy of Software Design*. Yaknyam Press. https://www.amazon.com/Philosophy-Software-Design-John-Ousterhout/dp/1732102201
[^rust-panic]: Rust Project contributors. (n.d.). *std::panic::set_hook*. Retrieved December 21, 2026, from https://doc.rust-lang.org/std/panic/fn.set_hook.html
