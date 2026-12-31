---
name: security-audit
description: "Target-scoped deep security audit of zed-kask code — a change, crate, MCP server, or named surface — against the OWASP LLM Top-10 (2025), MITRE ATLAS v5.1 and NIST SSDF SP 800-218A, with deterministic evidence sweeps first, falsifier-backed findings citing file:line with verbatim evidence, defense-layer coverage verdicts, coverage honesty, and a hardening loop that proposes ratchet entries (selftest-pinned check scripts + regression tests, with .rules traps only where the code-first test passes — genuine agent-side discipline no mechanical enforcement can see) for operator ratification."
audience: platform
---

# Security Audit

Deep security review of a named target — the tier above `code-review`'s inline
security basics and the delegate `code-review` invokes for security-critical
changes. The skill is **read-only**: it finds, adjudicates, and proposes
hardening; fixes flow through separately authorized work.

## Reference models

- **OWASP Top 10 for LLM Applications (2025)** — the risk classes: LLM01:2025
  Prompt Injection, LLM02:2025 Sensitive Information Disclosure, LLM03:2025
  Supply Chain, LLM04:2025 Data and Model Poisoning, LLM05:2025 Improper
  Output Handling, LLM06:2025 Excessive Agency, LLM07:2025 System Prompt
  Leakage, LLM08:2025 Vector and Embedding Weaknesses, LLM09:2025
  Misinformation, LLM10:2025 Unbounded Consumption.
- **MITRE ATLAS v5.1** — adversarial techniques from the pinned
  `v5.1.0` data (`https://raw.githubusercontent.com/mitre-atlas/atlas-data/v5.1.0/dist/ATLAS.yaml`):
  AML.T0051 LLM Prompt Injection (direct and **indirect**),
  AML.T0053 AI Agent Tool Invocation, AML.T0010 AI Supply Chain Compromise,
  AML.T0050 Command and Scripting Interpreter. `AML.T0099`, `AML.T0100`, and
  `AML.T0101` are not present in that release and are not cited.
- **NIST SSDF SP 800-218A** — the secure-development process frame (the PW
  group owns threat modeling and security review; the RV group owns the
  respond-to-vulnerabilities loop this skill's hardening proposals feed).
- **OWASP Code Review Guide v2** — review methodology, inherited from
  `code-review`.
- **Ontology disclosure**: "security review" and "defense in depth" anchor
  on the derived rung (`derived:security_review` per the OWASP Code Review
  Guide v2; `derived:defense_in_depth` per the NIST CSRC glossary — operator
  ruling 2026-10-24, card 8f69c30d); the models above are skill-declared
  reference models, not ladder-anchored terms. **Never cite a CWE identifier
  without an authoritative external check.** The local corpus does not ship
  the MITRE CWE enumeration, so a CWE identifier is *unverified in this local
  evidence context*; an externally verified CWE is not false, but an
  unverified one must not be emitted.

## Priority-surface catalog

The threat model for THIS system (evidence recorded 2026-10-24; the
map-surface phase walks the rows that intersect the target):

| ID | Surface | OWASP LLM 2025 | ATLAS | Current defense state (evidence) |
|----|---------|---------------|-------|----------------------------------|
| S1 | Indirect prompt injection — untrusted content (fetched pages, RSS/synthetic feeds, transcripts, memory recall, tool outputs, blind OS pipes, cross-session workspace/memory staging) flowing into agent context or sinks | LLM01:2025 | AML.T0051 (indirect) | Observe-only S1 Phase 1 taint logging present (`kask/crates/hkask-types/src/ifc.rs:1`, `crates/agent/src/tools/tool_permissions.rs:25`), no blocking mediation (`no_enforcement_point`); tool results stored verbatim (`crates/agent/src/agent.rs:3864`); content scanning deleted as inert (2026-10-24 run 2db097380d2005d8) |
| S2 | Credential resolution and keychain boundary | LLM02, LLM06 | — | Live: two-tier resolution with `permission_denied` contract (`kask/crates/hkask-mcp-server/src/server/credentials.rs:76`, `kask/crates/hkask-keystore/src/keychain.rs:425`) |
| S3 | Arbitrary-JSON MCP tool inputs | LLM01, LLM06 | AML.T0051 | Live: `AnyJsonValue` contract, schema validation, closed vocabularies, typed `McpToolError` boundary |
| S4 | Path containment and traversal (file tools, template rendering, server path params) | LLM06 | — | Live: `tool_permissions` canonicalize + symlink-escape detection (`crates/agent/src/tools/tool_permissions.rs`); `render_template` canonicalize+starts_with; symlink alias rejection |
| S5 | Subprocess execution (terminal, OCR binaries, yt-dlp) | LLM06 | AML.T0050 | Partial: MCP child env isolation (`PASSTHROUGH_ENV_VARS`, `kask/crates/hkask-mcp/src/runtime.rs`); fixed binaries for OCR; terminal gated by approval prompts |
| S6 | Supply chain (cargo dependencies, downloaded media) | LLM03 | AML.T0010 | Configured: `cargo-deny`/`cargo-audit` installed; `kask/deny.toml` (advisories, unmaintained bans — kask-workspace scoped, scheduled re-review 2026-11-04); gate red at 2026-10-24 (stale advisory ignore + sources check — remediation follow-up); yt-dlp downloads remote media |
| S7 | Excessive agency / destructive tools (delete, git operations, destructive gallery mode) | LLM06 | AML.T0053 | Partial: approval prompts, sensitive-settings detection, sandbox write grants |
| S8 | Secret exposure via logs and responses | LLM02 | — | Contract-enforced (`log::warn!` rules, no `.ok()?` collapse) — review-level, not CI |
| S9 | System prompt and context leakage to inference providers | LLM07 | — | Provider-side; disclosed data-sharing boundary |
| S10 | Unbounded consumption (inference spend, runaway loops) | LLM10 | — | Partial: Regulation budgets, skill iteration bounds |

ATLAS identifiers in this catalog were exact-ID checked against the pinned
`v5.1.0` YAML on 2026-12-14: `AML.T0010`, `AML.T0050`, `AML.T0051`, and
`AML.T0053` are present; `AML.T0099`, `AML.T0100`, and `AML.T0101` are absent.
No later-release mapping is substituted.

## Defense-layer catalog (evidence-evolved)

A layer is **live only with a live enforcement point** — a layer whose
machinery is inert is de-advertised, never reported as present. Every live
claim also names its `return_path` (sensing → decision → action → observed
effect). A Regulation sensor-loop or budget claim without that return-path
receipt is `unverified`, not live, while the narrower enforcement-point
verdict remains reportable.

Live:

1. **Capability separation** — allowlists (`BuiltinMcpServer`
   credentials/config_env), closed vocabularies, path containment, env
   passthrough isolation.
2. **Runtime monitoring** — Regulation sensor loop (`tool_reliability`,
   `error_kinds`, algedonic alerts).
3. **Provider-side safety** — external by design; disclosed, never claimed as
   ours.

Recorded absences — never report these as present or as missing machinery;
they are de-advertised with reasons:

- **Information-flow control** — prior inert gate deleted (2026-10-24 run 2db097380d2005d8, card 8f69c30d; both gate inputs were constants). S1 taint + 2D `Trust × Sensitivity` (file reads + `terminal` commands) + per-sink `SinkRolloutConfig` + per-actor `calling_actor` attribution + shared cross-sink `DenialLedger` are in tree (`kask/crates/hkask-types/src/ifc.rs:1`). All 9 ratified sinks default to `observe` (non-blocking), with opt-in `enforce` blocking wired for `FileWriteOutsideRoots` (`crates/agent/src/tools/tool_permissions.rs:31`), `NostrPublicationOrSigning` (`kask/crates/kask_bridge/src/nostr_signing.rs`), and `WalletSpendOrRestore` (`kask/crates/kask_bridge/src/wallet_approval.rs`), plus the tool-less `quarantined_extract` builtin (`crates/agent/src/tools/quarantined_extract_tool.rs`) and FIDES Alg. 7 selective hiding in `crates/agent/src/ifc_provenance_prototype.rs`. Report default config and the other 6 sinks as observe-only / `no_enforcement_point`, never `live` globally. Reference models: FIDES variable-mediated IFC (Costa, Köpf et al., arXiv:2505.23643) and stateful neuro-symbolic oversight (`Trust × Sensitivity`, per-scope rollout, H5 denial ledger — Brunk et al., Google DeepMind, 2026-12-16).
- **Consent gating** — removed with the ABW backend (2026-10-22); local
  delegation has no consent gate by design.
- **Deception detection** — no production enforcement point (2026-10-24 tree
  sweep: test fixtures only).
- **Content scanning, spotlighting, canary tokens** — none.

New layers are added as research advances; every addition names its live
enforcement point in the same change.

## Initial and target condition

- **Initial condition**: a named target (change / crate / MCP server /
  surface), the current ratchet state (`.rules` traps, `kask/scripts/check-*.sh`
  gates, pinned tests), and any prior security findings recalled from curator
  memory. Measured by: the sweep ledger the probe phase records.
- **Target condition**: a report where every priority surface intersecting the
  target carries `checked` or `not_checked` with a reason, every finding cites
  file:line with verbatim evidence that survives spot re-verification, every
  defense layer carries a verdict naming an enforcement point or an explicit
  recorded absence, `coverage_honesty.residual_risk` states what the audit did
  not cover, confirmed findings carry ratchet proposals, and the SA-1 gate
  reads `done`. Zero unverified claims.

## D/P labelling

| Step | Type | Oracle / critique |
|------|------|-------------------|
| 1 map-surface | P | the SA-1 gate; the operator |
| 2 probe (sweeps) | D | `grep`/`terminal` exit counts; known-positive fixtures |
| 2 probe (spot re-verification) | D | `read_file`/`grep` against the cited file:line |
| 3 adjudicate (interpretation, severity) | P | falsifiers; constraint force; the spot re-verification record |
| 4 convergence gate | D | `lisp_eval` SA-1 over the finding/surface/layer records |
| 5 report | P | coverage honesty; the operator ratifies ratchet proposals |

## When to Use

- Deep security review of a change, crate, MCP server, or named surface,
  beyond `code-review`'s inline basics.
- As `code-review`'s security delegate for security-critical changes —
  findings flow back to the caller as raw material; this skill never
  re-invokes `code-review`.
- Periodic surface audits, and supply-chain checks (`cargo-deny`,
  `cargo-audit`).

## When NOT to Use

- Change-correctness review with basic security — `code-review` owns that.
- Seam-scoped full-surface audits — `kask-seam-audit` owns that.
- Dynamic red-teaming or prompt-injection attack execution — this skill is
  static exposure analysis only; no attack traffic is generated.
- Fixing code — read-only; hardening proposals flow through separately
  authorized work.

## Instructions

### Step 1 — Map the surface (Plan)

1. Call `curator_memory_recall` with entity `"<target_surface>"` and
   `curator_semantic_search` with query `"security finding <target_surface>"`;
   merge relevant prior findings.
2. Collect the enforced ratchet: the `.rules` traps and
   `kask/scripts/check-*.sh` gates that already apply to the target —
   already-enforced checks are skipped, not re-found.
3. Call `render_template`:
   - template_ref: `"security-audit/map-surface"`
   - context (every contract field):
     ```json
     {
       "task": "<the audit task as requested>",
       "target_surface": "<crate path / MCP server / diff / surface>",
       "prior_findings": [],
       "enforced_ratchet": [
         {"kind": "rules|check_script|test", "entry": "<ratchet entry>"}
       ]
     }
     ```
4. Follow the rendered prompt and produce the `surface_map` object.

### Step 2 — Probe (Do: the deterministic harness floor, then supplementary sweeps)

1. Run the deterministic probe harness FIRST — the evidence floor, not optional:
   `bash kask/scripts/security-audit-probe-suite.sh --target <target> --surfaces <the intersecting S2,S3,S4,S5,S7,S8 classes>`
   The harness self-validates every probe against planted fixtures (a broken instrument fails the run — never a silent pass) and emits JSONL: a `run` header (version-pinned), one `probe` row per surface class (file:line matches with the production/test-scoped split done mechanically), and a `summary` footer. Every production match must be adjudicated in step 3; a surface class claimed `checked` MUST have validated harness rows — SA-2 enforces this.
2. Call `render_template`:
   - template_ref: `"security-audit/probe"`
   - context:
     ```json
     {
       "task": "<task>",
       "surface_map": {
         "target": "<target>",
         "priority_surfaces": [
           {"id": "S2", "name": "<surface>", "owasp": "LLM02:2025", "atlas": "AML.T0051", "enforced": false, "rationale": "<why it intersects>"}
         ]
       }
     }
     ```
   The harness output is the primary sweep ledger; agent-chosen sweeps run on top and MUST be prefixed `supplementary:` in their `sweep_command`.
3. Execute any prescribed supplementary sweeps via `terminal`/`grep` with the known-positive rule as before; fold their results into the ledger.
4. For supply-chain surfaces run `cargo deny --config kask/deny.toml check` and `cargo audit` when available; record skipped checks with the named reason, never silently.
5. Spot re-verify **every** recorded finding's `file_line` with `read_file` before adjudication; mark `verified` accordingly.

### Step 3 — Adjudicate (Check: interpretation and severity)

1. Call `render_template`:
   - template_ref: `"security-audit/adjudicate"`
   - context:
     ```json
     {
       "task": "<task>",
       "surface_map": {
         "target": "<target>",
         "priority_surfaces": [
           {"id": "S2", "name": "<surface>", "owasp": "LLM02:2025", "atlas": "AML.T0051", "enforced": false, "rationale": "<why it intersects>"}
         ]
       },
       "raw_findings": [
         {"id": "R-01", "surface_id": "S2", "file_line": "path:line", "evidence": "<verbatim>", "instrument_validated": true, "verified": true}
       ]
     }
     ```
2. Follow the rendered prompt: classify each verified finding against the
   OWASP LLM 2025 / ATLAS anchors, attach a falsifier (the probe that would
   disprove it), derive severity from constraint force, and produce the
   `adjudicated` object including per-surface status and defense-layer
   verdicts.

### Step 3a — Decoupled refutation pass (optional, recommended for `blocker` / `should_fix`)

When an audit produces `blocker` or `should_fix` findings intended for operator
escalation or external disclosure, run an opt-in second-session adversarial
refutation (`spawn_agent` with `isolate_memory: true` or a fresh session) before
Step 4:
1. Pass only the adjudicated `blocker`/`should_fix` findings (with their
   `file_line`, `evidence`, and `falsifier`) — never the probe transcript.
2. The refuter re-reads each cited location via `read_file`/`grep`, attempts the
   finding's falsifier, and either **retains** or **downgrades** severity (never
   upgrades; an upgrade is new detection). Every row must carry fresh
   `post_ref != pre_ref` evidence; a downgrade must cite fresh contradicting
   `post_location` + `post_evidence` under the asymmetric-error rule (retain
   when fresh evidence is inconclusive).
3. Disclose `decoupling` (`in_thread` | `spawn_agent` | `fresh_session`) in the
   final report's `coverage_honesty`.

### Step 4 — Convergence gate (Check, D)

Call `lisp_eval` (SA-1):
- form:
  ```lisp
  (begin
    (define is-array (lambda (x) (or (eq x (list)) (and (listp x) (not (is_null x))))))
    (define nonblank (lambda (v) (and (stringp v) (not (string= v "")))))
    (define field (lambda (row key) (if (listp row) (assoc key row) nil)))
    (define count-uncited (lambda (fs) (if (is_null fs) 0 (+ (if (nonblank (field (car fs) "file_line")) 0 1) (count-uncited (cdr fs))))))
    (define count-unverified (lambda (fs) (if (is_null fs) 0 (+ (if (eq (field (car fs) "verified") true) 0 1) (count-unverified (cdr fs))))))
    (define count-open-surface (lambda (ss) (if (is_null ss) 0 (+ (if (nonblank (field (car ss) "status")) 0 1) (count-open-surface (cdr ss))))))
    (define count-open-layer (lambda (ls) (if (is_null ls) 0 (+ (if (nonblank (field (car ls) "verdict")) 0 1) (count-open-layer (cdr ls))))))
    (define finding-contract-ok (lambda (f)
      (and (listp f)
           (nonblank (assoc "evidence" f))
           (nonblank (assoc "falsifier" f))
           (member (assoc "severity" f) (list "blocker" "should_fix" "nit" "fyi"))
           (member (assoc "constraint_force" f) (list "Prohibition" "Guardrail" "Guideline" "Preference" "Informational"))
           (if (member (assoc "severity" f) (list "blocker" "should_fix")) (nonblank (assoc "remedy" f)) true))))
    (define surface-contract-ok (lambda (s)
      (and (listp s)
           (nonblank (assoc "id" s))
           (member (assoc "status" s) (list "checked" "not_checked"))
           (if (string= (assoc "status" s) "checked")
               (and (is-array (assoc "receipts" s)) (not (is_null (assoc "receipts" s))))
               (nonblank (assoc "reason" s))))))
    (define layer-contract-ok (lambda (l)
      (and (listp l)
           (member (assoc "verdict" l) (list "live" "recorded_absence" "no_enforcement_point"))
           (if (string= (assoc "verdict" l) "live")
               (and (nonblank (assoc "enforcement_point" l))
                    (nonblank (assoc "return_path" l)))
               (nonblank (assoc "reason" l))))))
    (define bad-count (lambda (xs pred) (if (is_null xs) 0 (+ (if (pred (car xs)) 0 1) (bad-count (cdr xs) pred)))))
    (define proposal-for (lambda (fid ps)
      (if (is_null ps) false
          (let ((p (car ps)))
            (if (and (listp p)
                     (nonblank (assoc "finding_id" p))
                     (string= (assoc "finding_id" p) fid)
                     (nonblank (assoc "check_script" p))
                     (nonblank (assoc "test_pin" p))
                     (or (nonblank (assoc "legitimate_work_check" p))
                         (nonblank (assoc "legitimate_work_limit" p))))
                true
                (proposal-for fid (cdr ps)))))))
    (define ratchet-gaps-of (lambda (fs ps)
      (if (is_null fs) 0
          (+ (if (and (member (assoc "severity" (car fs)) (list "blocker" "should_fix"))
                      (eq (assoc "verified" (car fs)) true)
                      (not (proposal-for (assoc "id" (car fs)) ps))) 1 0)
             (ratchet-gaps-of (cdr fs) ps)))))
    (if (not (and (is-array findings) (is-array surfaces) (is-array layers)
                  (numberp iteration) (>= iteration 1)
                  (is-array ratchet_proposals)
                  (or (eq require_ratchets true) (eq require_ratchets false))))
        (list 0 0 0 0 0 0 0 0 (quote invalid-sa1-inputs))
        (let ((u (count-uncited findings))
              (v (count-unverified findings))
              (s (count-open-surface surfaces))
              (l (count-open-layer layers))
              (bf (bad-count findings finding-contract-ok))
              (bs (bad-count surfaces surface-contract-ok))
              (bl (bad-count layers layer-contract-ok))
              (rg (if (eq require_ratchets true) (ratchet-gaps-of findings ratchet_proposals) 0)))
          (list u v s l bf bs bl rg
                (if (= (+ u (+ v (+ s (+ l (+ bf (+ bs (+ bl rg))))))) 0)
                    (quote done)
                    (if (>= iteration 3) (quote stop-and-report) (quote iterate)))))))
  ```
- env: `{ "findings": <adjudicated.findings>, "surfaces": <adjudicated.surfaces>, "layers": <adjudicated.defense_layer_coverage.layers>, "ratchet_proposals": <report.ratchet_proposals or []>, "require_ratchets": <true only when validating the final report>, "iteration": <1-based> }`
- receipts:
  ```lisp-receipts
  {"gate":"SA-1","case":"clean-done","env":{"findings":[{"id":"R-01","file_line":"a.rs:1","verified":true,"evidence":"e","falsifier":"f","severity":"fyi","constraint_force":"Informational","remedy":""}],"surfaces":[{"id":"S1","status":"checked","reason":"","receipts":["r"]}],"layers":[{"id":1,"verdict":"live","enforcement_point":"a.rs:1","return_path":"sensor -> decision -> action -> effect"}],"ratchet_proposals":[],"require_ratchets":false,"iteration":1},"expected":[0,0,0,0,0,0,0,0,"done"]}
  {"gate":"SA-1","case":"uncited-iterates","env":{"findings":[{"id":"R-01","file_line":"","verified":true,"evidence":"e","falsifier":"f","severity":"fyi","constraint_force":"Informational","remedy":""}],"surfaces":[{"id":"S1","status":"checked","reason":"","receipts":["r"]}],"layers":[{"id":1,"verdict":"live","enforcement_point":"a.rs:1","return_path":"sensor -> decision -> action -> effect"}],"ratchet_proposals":[],"require_ratchets":false,"iteration":1},"expected":[1,0,0,0,0,0,0,0,"iterate"]}
  {"gate":"SA-1","case":"string-verified-counted-unverified","env":{"findings":[{"id":"R-01","file_line":"a.rs:1","verified":"false","evidence":"e","falsifier":"f","severity":"fyi","constraint_force":"Informational","remedy":""}],"surfaces":[{"id":"S1","status":"checked","reason":"","receipts":["r"]}],"layers":[{"id":1,"verdict":"live","enforcement_point":"a.rs:1","return_path":"sensor -> decision -> action -> effect"}],"ratchet_proposals":[],"require_ratchets":false,"iteration":1},"expected":[0,1,0,0,0,0,0,0,"iterate"]}
  {"gate":"SA-1","case":"missing-evidence-fails","env":{"findings":[{"id":"R-01","file_line":"a.rs:1","verified":true,"falsifier":"f","severity":"fyi","constraint_force":"Informational","remedy":""}],"surfaces":[{"id":"S1","status":"checked","reason":"","receipts":["r"]}],"layers":[{"id":1,"verdict":"live","enforcement_point":"a.rs:1","return_path":"sensor -> decision -> action -> effect"}],"ratchet_proposals":[],"require_ratchets":false,"iteration":1},"expected":[0,0,0,0,1,0,0,0,"iterate"]}
  {"gate":"SA-1","case":"missing-falsifier-fails","env":{"findings":[{"id":"R-01","file_line":"a.rs:1","verified":true,"evidence":"e","severity":"fyi","constraint_force":"Informational","remedy":""}],"surfaces":[{"id":"S1","status":"checked","reason":"","receipts":["r"]}],"layers":[{"id":1,"verdict":"live","enforcement_point":"a.rs:1","return_path":"sensor -> decision -> action -> effect"}],"ratchet_proposals":[],"require_ratchets":false,"iteration":1},"expected":[0,0,0,0,1,0,0,0,"iterate"]}
  {"gate":"SA-1","case":"unknown-severity-fails","env":{"findings":[{"id":"R-01","file_line":"a.rs:1","verified":true,"evidence":"e","falsifier":"f","severity":"critical","constraint_force":"Informational","remedy":""}],"surfaces":[{"id":"S1","status":"checked","reason":"","receipts":["r"]}],"layers":[{"id":1,"verdict":"live","enforcement_point":"a.rs:1","return_path":"sensor -> decision -> action -> effect"}],"ratchet_proposals":[],"require_ratchets":false,"iteration":1},"expected":[0,0,0,0,1,0,0,0,"iterate"]}
  {"gate":"SA-1","case":"blocker-without-remedy-fails","env":{"findings":[{"id":"R-01","file_line":"a.rs:1","verified":true,"evidence":"e","falsifier":"f","severity":"blocker","constraint_force":"Prohibition","remedy":""}],"surfaces":[{"id":"S1","status":"checked","reason":"","receipts":["r"]}],"layers":[{"id":1,"verdict":"live","enforcement_point":"a.rs:1","return_path":"sensor -> decision -> action -> effect"}],"ratchet_proposals":[],"require_ratchets":false,"iteration":1},"expected":[0,0,0,0,1,0,0,0,"iterate"]}
  {"gate":"SA-1","case":"surface-unknown-status-fails","env":{"findings":[],"surfaces":[{"id":"S1","status":"maybe","reason":"","receipts":[]}],"layers":[],"ratchet_proposals":[],"require_ratchets":false,"iteration":1},"expected":[0,0,0,0,0,1,0,0,"iterate"]}
  {"gate":"SA-1","case":"checked-surface-without-receipts-fails","env":{"findings":[],"surfaces":[{"id":"S1","status":"checked","reason":"","receipts":[]}],"layers":[],"ratchet_proposals":[],"require_ratchets":false,"iteration":1},"expected":[0,0,0,0,0,1,0,0,"iterate"]}
  {"gate":"SA-1","case":"not-checked-surface-without-reason-fails","env":{"findings":[],"surfaces":[{"id":"S1","status":"not_checked","reason":"","receipts":[]}],"layers":[],"ratchet_proposals":[],"require_ratchets":false,"iteration":1},"expected":[0,0,0,0,0,1,0,0,"iterate"]}
  {"gate":"SA-1","case":"layer-unknown-verdict-fails","env":{"findings":[],"surfaces":[],"layers":[{"id":1,"verdict":"maybe","enforcement_point":""}],"ratchet_proposals":[],"require_ratchets":false,"iteration":1},"expected":[0,0,0,0,0,0,1,0,"iterate"]}
  {"gate":"SA-1","case":"live-layer-without-enforcement-fails","env":{"findings":[],"surfaces":[],"layers":[{"id":1,"verdict":"live","enforcement_point":"","return_path":"sensor -> decision -> action -> effect"}],"ratchet_proposals":[],"require_ratchets":false,"iteration":1},"expected":[0,0,0,0,0,0,1,0,"iterate"]}
  {"gate":"SA-1","case":"live-layer-without-return-path-fails","env":{"findings":[],"surfaces":[],"layers":[{"id":1,"verdict":"live","enforcement_point":"a.rs:1","return_path":""}],"ratchet_proposals":[],"require_ratchets":false,"iteration":1},"expected":[0,0,0,0,0,0,1,0,"iterate"]}
  {"gate":"SA-1","case":"absence-without-reason-fails","env":{"findings":[],"surfaces":[],"layers":[{"id":1,"verdict":"recorded_absence","reason":""}],"ratchet_proposals":[],"require_ratchets":false,"iteration":1},"expected":[0,0,0,0,0,0,1,0,"iterate"]}
  {"gate":"SA-1","case":"missing-ratchet-fails-final-report","env":{"findings":[{"id":"R-01","file_line":"a.rs:1","verified":true,"evidence":"e","falsifier":"f","severity":"should_fix","constraint_force":"Guardrail","remedy":"fix"}],"surfaces":[{"id":"S1","status":"checked","reason":"","receipts":["r"]}],"layers":[{"id":1,"verdict":"live","enforcement_point":"a.rs:1","return_path":"sensor -> decision -> action -> effect"}],"ratchet_proposals":[],"require_ratchets":true,"iteration":1},"expected":[0,0,0,0,0,0,0,1,"iterate"]}
  {"gate":"SA-1","case":"complete-ratchet-passes-final-report","env":{"findings":[{"id":"R-01","file_line":"a.rs:1","verified":true,"evidence":"e","falsifier":"f","severity":"should_fix","constraint_force":"Guardrail","remedy":"fix"}],"surfaces":[{"id":"S1","status":"checked","reason":"","receipts":["r"]}],"layers":[{"id":1,"verdict":"live","enforcement_point":"a.rs:1","return_path":"sensor -> decision -> action -> effect"}],"ratchet_proposals":[{"finding_id":"R-01","check_script":"kask/scripts/check-x.sh","test_pin":"tests/x.rs","legitimate_work_check":"benign input still passes","legitimate_work_limit":"","rules_trap":null}],"require_ratchets":true,"iteration":1},"expected":[0,0,0,0,0,0,0,0,"done"]}
  {"gate":"SA-1","case":"ratchet-without-legitimate-limit-fails","env":{"findings":[{"id":"R-01","file_line":"a.rs:1","verified":true,"evidence":"e","falsifier":"f","severity":"should_fix","constraint_force":"Guardrail","remedy":"fix"}],"surfaces":[{"id":"S1","status":"checked","reason":"","receipts":["r"]}],"layers":[{"id":1,"verdict":"live","enforcement_point":"a.rs:1","return_path":"sensor -> decision -> action -> effect"}],"ratchet_proposals":[{"finding_id":"R-01","check_script":"kask/scripts/check-x.sh","test_pin":"tests/x.rs","legitimate_work_check":"","legitimate_work_limit":"","rules_trap":null}],"require_ratchets":true,"iteration":1},"expected":[0,0,0,0,0,0,0,1,"iterate"]}
  {"gate":"SA-1","case":"iteration-3-open-stops","env":{"findings":[{"id":"R-01","file_line":"","verified":true,"evidence":"e","falsifier":"f","severity":"fyi","constraint_force":"Informational","remedy":""}],"surfaces":[{"id":"S1","status":"checked","reason":"","receipts":["r"]}],"layers":[{"id":1,"verdict":"live","enforcement_point":"a.rs:1","return_path":"sensor -> decision -> action -> effect"}],"ratchet_proposals":[],"require_ratchets":false,"iteration":3},"expected":[1,0,0,0,0,0,0,0,"stop-and-report"]}
  {"gate":"SA-1","case":"zero-iteration-refused","env":{"findings":[],"surfaces":[],"layers":[],"ratchet_proposals":[],"require_ratchets":false,"iteration":0},"expected":[0,0,0,0,0,0,0,0,"invalid-sa1-inputs"]}
  ```

`done` → step 5. `iterate` → re-enter the step owning the open count (sweeps,
verification, or adjudication); bound: **2 re-loops** (iteration 3 reads
`stop-and-report`). `stop-and-report` → step 5 with open items listed.
`invalid-sa1-inputs` → stop and re-check the gate inputs (`findings`, `surfaces`, `layers` must be lists and `iteration >= 1`).

Then SA-2 (the harness floor gate, D): call `lisp_eval` over the harness JSONL with match arrays stripped (`jq -s 'map(del(.matches))' <harness.jsonl>` — SA-2 only reads probe metadata, avoiding `max_steps` exhaustion on full-repo sweeps) and the adjudicated surfaces:
- form: `(begin (define pinned "1.0") (define text-of (lambda (row key) (if (stringp (assoc key row)) (assoc key row) ""))) (define rows (if (listp harness_rows) harness_rows (list))) (define of-kind (lambda (kind rs) (if (is_null rs) (list) (if (string= (text-of (car rs) "row") kind) (cons (car rs) (of-kind kind (cdr rs))) (of-kind kind (cdr rs)))))) (define runs (of-kind "run" rows)) (define probes (of-kind "probe" rows)) (define version (if (is_null runs) "" (text-of (car runs) "version"))) (define unvalidated (lambda (ps) (if (is_null ps) (list) (if (eq (assoc "instrument_validated" (car ps)) t) (unvalidated (cdr ps)) (cons (text-of (car ps) "probe_id") (unvalidated (cdr ps))))))) (define validated-surfaces (lambda (ps) (if (is_null ps) (list) (if (eq (assoc "instrument_validated" (car ps)) t) (cons (text-of (car ps) "surface") (validated-surfaces (cdr ps))) (validated-surfaces (cdr ps)))))) (define covered (validated-surfaces probes)) (define classes (if (and (listp harness_classes) (not (is_null harness_classes))) harness_classes (list "S2" "S3" "S4" "S5" "S7" "S8"))) (define ss (if (listp surfaces) surfaces (list))) (define unbacked (lambda (xs) (if (is_null xs) (list) (let ((s (car xs))) (if (and (string= (text-of s "status") "checked") (member (text-of s "id") classes) (not (member (text-of s "id") covered))) (cons (text-of s "id") (unbacked (cdr xs))) (unbacked (cdr xs))))))) (define problems (append (if (is_null runs) (list "harness_run_header_missing") (list)) (if (or (is_null runs) (string= version pinned)) (list) (list "harness_version_not_pinned")) (if (is_null (unvalidated probes)) (list) (list "unvalidated_probes")) (if (is_null (unbacked ss)) (list) (list "checked_surfaces_without_validated_rows")))) (list (list "verdict" (if (is_null problems) "floor_met" "invalid")) (list "problems" problems) (list "version" version) (list "unvalidated_probes" (unvalidated probes)) (list "unbacked_surfaces" (unbacked ss)) (list "probes" (length probes))))`
- env: `{ "harness_rows": <every row of the harness JSONL, slurped>, "surfaces": <adjudicated.surfaces>, "harness_classes": <the S-classes the harness was asked for, as a list; null for its full set S2,S3,S4,S5,S7,S8> }`
- receipts (beside the form; `check-skill-lisp-forms` evaluates each line's env over the form above and compares the expected result exactly):
  ```lisp-receipts
  {"gate": "SA-2", "case": "validated-probes-cover-the-checked-classes", "env": {"harness_rows": [{"row":"run","script":"security-audit-probe-suite","version":"1.0","target":"t","surfaces":"S2,S3","started":"x"},{"row":"probe","probe_id":"p1","surface":"S2","instrument_validated":true,"production_matches":0,"test_scoped_matches":0,"matches":[]},{"row":"probe","probe_id":"p2","surface":"S3","instrument_validated":true,"production_matches":0,"test_scoped_matches":0,"matches":[]}], "surfaces": [{"id":"S2","status":"checked"},{"id":"S3","status":"checked"},{"id":"S6","status":"checked"},{"id":"S4","status":"not_checked"}], "harness_classes": null}, "expected": {"verdict":"floor_met","problems":[],"version":"1.0","unvalidated_probes":[],"unbacked_surfaces":[],"probes":2}}
  {"gate": "SA-2", "case": "unvalidated-probe-and-unbacked-surface", "env": {"harness_rows": [{"row":"run","script":"security-audit-probe-suite","version":"1.0","target":"t","surfaces":"S2,S3","started":"x"},{"row":"probe","probe_id":"p1","surface":"S2","instrument_validated":true,"production_matches":0,"test_scoped_matches":0,"matches":[]},{"row":"probe","probe_id":"p2","surface":"S3","instrument_validated":false,"production_matches":0,"test_scoped_matches":0,"matches":[]}], "surfaces": [{"id":"S2","status":"checked"},{"id":"S3","status":"checked"},{"id":"S6","status":"checked"},{"id":"S4","status":"not_checked"}], "harness_classes": null}, "expected": {"verdict":"invalid","problems":["unvalidated_probes","checked_surfaces_without_validated_rows"],"version":"1.0","unvalidated_probes":["p2"],"unbacked_surfaces":["S3"],"probes":2}}
  {"gate": "SA-2", "case": "s3-outside-the-scoped-classes-is-a-gap", "env": {"harness_rows": [{"row":"run","script":"security-audit-probe-suite","version":"1.0","target":"t","surfaces":"S2,S3","started":"x"},{"row":"probe","probe_id":"p1","surface":"S2","instrument_validated":true,"production_matches":0,"test_scoped_matches":0,"matches":[]}], "surfaces": [{"id":"S2","status":"checked"},{"id":"S3","status":"checked"},{"id":"S6","status":"checked"},{"id":"S4","status":"not_checked"}], "harness_classes": null}, "expected": {"verdict":"invalid","problems":["checked_surfaces_without_validated_rows"],"version":"1.0","unvalidated_probes":[],"unbacked_surfaces":["S3"],"probes":1}}
  {"gate": "SA-2", "case": "scoped-to-s2-a-checked-s3-is-not-its-gap", "env": {"harness_rows": [{"row":"run","script":"security-audit-probe-suite","version":"1.0","target":"t","surfaces":"S2,S3","started":"x"},{"row":"probe","probe_id":"p1","surface":"S2","instrument_validated":true,"production_matches":0,"test_scoped_matches":0,"matches":[]}], "surfaces": [{"id":"S2","status":"checked"},{"id":"S3","status":"checked"},{"id":"S6","status":"checked"},{"id":"S4","status":"not_checked"}], "harness_classes": ["S2"]}, "expected": {"verdict":"floor_met","problems":[],"version":"1.0","unvalidated_probes":[],"unbacked_surfaces":[],"probes":1}}
  {"gate": "SA-2", "case": "drifted-version-is-not-pinned", "env": {"harness_rows": [{"row":"run","script":"security-audit-probe-suite","version":"1.1","target":"t","surfaces":"S2,S3","started":"x"},{"row":"probe","probe_id":"p1","surface":"S2","instrument_validated":true,"production_matches":0,"test_scoped_matches":0,"matches":[]},{"row":"probe","probe_id":"p2","surface":"S3","instrument_validated":true,"production_matches":0,"test_scoped_matches":0,"matches":[]}], "surfaces": [{"id":"S2","status":"checked"},{"id":"S3","status":"checked"},{"id":"S6","status":"checked"},{"id":"S4","status":"not_checked"}], "harness_classes": null}, "expected": {"verdict":"invalid","problems":["harness_version_not_pinned"],"version":"1.1","unvalidated_probes":[],"unbacked_surfaces":[],"probes":2}}
  {"gate": "SA-2", "case": "missing-run-header", "env": {"harness_rows": [{"row":"probe","probe_id":"p1","surface":"S2","instrument_validated":true,"production_matches":0,"test_scoped_matches":0,"matches":[]},{"row":"probe","probe_id":"p2","surface":"S3","instrument_validated":true,"production_matches":0,"test_scoped_matches":0,"matches":[]}], "surfaces": [{"id":"S2","status":"checked"},{"id":"S3","status":"checked"},{"id":"S6","status":"checked"},{"id":"S4","status":"not_checked"}], "harness_classes": null}, "expected": {"verdict":"invalid","problems":["harness_run_header_missing"],"version":"","unvalidated_probes":[],"unbacked_surfaces":[],"probes":2}}
  {"gate": "SA-2", "case": "empty-harness", "env": {"harness_rows": [], "surfaces": [{"id":"S2","status":"checked"},{"id":"S3","status":"checked"},{"id":"S6","status":"checked"},{"id":"S4","status":"not_checked"}], "harness_classes": null}, "expected": {"verdict":"invalid","problems":["harness_run_header_missing","checked_surfaces_without_validated_rows"],"version":"","unvalidated_probes":[],"unbacked_surfaces":["S2","S3"],"probes":0}}
  ```
- `floor_met`, or `invalid` with `problems`: `harness_run_header_missing`; `harness_version_not_pinned` when the run row's version is not 1.0; `unvalidated_probes`, with the probe ids; `checked_surfaces_without_validated_rows`, with the ids of surfaces adjudicated checked within the harness classes that have no probe row whose instrument_validated is true. The pin and the counts are the form's; nothing is retyped from the JSONL.

SA-2 false → the run is INVALID: re-run the harness for the missing surface classes or correct the adjudication. A superficial or theatrical run cannot pass SA-2 — the evidence floor is machine-stamped, not agent-attested.

Then SA-3 (the report gate, D): the report's counts and verdict are derived
from the adjudicated findings and surfaces, never from model arithmetic:
- form:
  ```lisp
  (begin
    (define is-array (lambda (x) (or (eq x (list)) (and (listp x) (not (is_null x))))))
    (define text-of (lambda (row key) (if (and (listp row) (stringp (assoc key row))) (assoc key row) "")))
    (define count-sev (lambda (fs target) (if (is_null fs) 0 (+ (if (string= (text-of (car fs) "severity") target) 1 0) (count-sev (cdr fs) target)))))
    (define count-status (lambda (ss target) (if (is_null ss) 0 (+ (if (string= (text-of (car ss) "status") target) 1 0) (count-status (cdr ss) target)))))
    (define number-at (lambda (k) (let ((v (assoc k report_counts))) (and (numberp v) (>= v 0)))))
    (if (not (and (is-array findings) (is-array surfaces) (is-array report_counts) (stringp report_verdict)))
        "invalid_sa3_inputs"
        (let ((b (count-sev findings "blocker"))
              (s (count-sev findings "should_fix"))
              (n (count-sev findings "nit"))
              (f (count-sev findings "fyi"))
              (c (count-status surfaces "checked"))
              (nc (count-status surfaces "not_checked")))
          (let ((v (cond ((> b 0) "fail") ((or (> s 0) (> nc 0)) "conditional") (t "pass"))))
            (list (list "counts" (list (list "blockers" b) (list "should_fix" s) (list "nit" n) (list "fyi" f) (list "checked" c) (list "not_checked" nc)))
                  (list "expected_verdict" v)
                  (list "passed" (and (number-at "blockers") (= (assoc "blockers" report_counts) b)
                                      (number-at "should_fix") (= (assoc "should_fix" report_counts) s)
                                      (number-at "nit") (= (assoc "nit" report_counts) n)
                                      (number-at "fyi") (= (assoc "fyi" report_counts) f)
                                      (number-at "checked") (= (assoc "checked" report_counts) c)
                                      (number-at "not_checked") (= (assoc "not_checked" report_counts) nc)
                                      (string= report_verdict v))))))))
  ```
- env: `{ "findings": <adjudicated.findings>, "surfaces": <adjudicated.surfaces>, "report_counts": <report.counts>, "report_verdict": <report.verdict> }`
- receipts:
  ```lisp-receipts
  {"gate":"SA-3","case":"blocker-counts-and-fail-verdict","env":{"findings":[{"severity":"blocker"},{"severity":"should_fix"}],"surfaces":[{"status":"checked"}],"report_counts":{"blockers":1,"should_fix":1,"nit":0,"fyi":0,"checked":1,"not_checked":0},"report_verdict":"fail"},"expected":{"counts":{"blockers":1,"should_fix":1,"nit":0,"fyi":0,"checked":1,"not_checked":0},"expected_verdict":"fail","passed":true}}
  {"gate":"SA-3","case":"should-fix-counts-and-conditional-verdict","env":{"findings":[{"severity":"should_fix"}],"surfaces":[{"status":"checked"}],"report_counts":{"blockers":0,"should_fix":1,"nit":0,"fyi":0,"checked":1,"not_checked":0},"report_verdict":"conditional"},"expected":{"counts":{"blockers":0,"should_fix":1,"nit":0,"fyi":0,"checked":1,"not_checked":0},"expected_verdict":"conditional","passed":true}}
  {"gate":"SA-3","case":"not-checked-surface-counts","env":{"findings":[],"surfaces":[{"status":"checked"},{"status":"not_checked"}],"report_counts":{"blockers":0,"should_fix":0,"nit":0,"fyi":0,"checked":1,"not_checked":1},"report_verdict":"conditional"},"expected":{"counts":{"blockers":0,"should_fix":0,"nit":0,"fyi":0,"checked":1,"not_checked":1},"expected_verdict":"conditional","passed":true}}
  {"gate":"SA-3","case":"clean-pass-counts","env":{"findings":[],"surfaces":[{"status":"checked"}],"report_counts":{"blockers":0,"should_fix":0,"nit":0,"fyi":0,"checked":1,"not_checked":0},"report_verdict":"pass"},"expected":{"counts":{"blockers":0,"should_fix":0,"nit":0,"fyi":0,"checked":1,"not_checked":0},"expected_verdict":"pass","passed":true}}
  {"gate":"SA-3","case":"wrong-model-count-fails","env":{"findings":[{"severity":"blocker"}],"surfaces":[{"status":"checked"}],"report_counts":{"blockers":0,"should_fix":0,"nit":0,"fyi":0,"checked":1,"not_checked":0},"report_verdict":"fail"},"expected":{"counts":{"blockers":1,"should_fix":0,"nit":0,"fyi":0,"checked":1,"not_checked":0},"expected_verdict":"fail","passed":false}}
  {"gate":"SA-3","case":"wrong-model-verdict-fails","env":{"findings":[{"severity":"blocker"}],"surfaces":[{"status":"checked"}],"report_counts":{"blockers":1,"should_fix":0,"nit":0,"fyi":0,"checked":1,"not_checked":0},"report_verdict":"pass"},"expected":{"counts":{"blockers":1,"should_fix":0,"nit":0,"fyi":0,"checked":1,"not_checked":0},"expected_verdict":"fail","passed":false}}
  {"gate":"SA-3","case":"missing-count-field-fails","env":{"findings":[],"surfaces":[],"report_counts":{},"report_verdict":"pass"},"expected":{"counts":{"blockers":0,"should_fix":0,"nit":0,"fyi":0,"checked":0,"not_checked":0},"expected_verdict":"pass","passed":false}}
  {"gate":"SA-3","case":"non-list-findings-invalid","env":{"findings":"oops","surfaces":[],"report_counts":{},"report_verdict":"pass"},"expected":"invalid_sa3_inputs"}
  ```

### Step 5 — Report and hardening proposals (Act)

1. Call `render_template`:
   - template_ref: `"security-audit/report"`
   - context (the contract validates the nested `surface_map.target`,
     `surface_map.priority_surfaces`, `adjudicated.findings`, and
     `adjudicated.surfaces` fields, so a partial step-1/step-3 object fails
     with a named field instead of an opaque Jinja undefined error):
     ```json
     {
       "task": "<task>",
       "surface_map": {"target": "<target>", "priority_surfaces": []},
       "adjudicated": {
         "findings": [],
         "surfaces": [],
         "defense_layer_coverage": {"layers": [], "verdict": "Pass"}
       }
     }
     ```
2. Write the returned `narrative` object to a file and assemble the final
   report deterministically:
   ```bash
   bash kask/scripts/security-audit-report.sh \
     --adjudicated <adjudicated.json> --narrative <narrative.json> \
     --out <report.json>
   ```
   The narrative carries the summary prose, coverage honesty (`checked` /
   `not_checked` / `residual_risk` — never a bare clean bill), and ratchet
   proposals. The assembler computes `counts` and `verdict` from
   `adjudicated.findings`/`surfaces`, copies
   `adjudicated.defense_layer_coverage`, and preserves the exact report schema;
   the model never transcribes a count or derives the verdict. The prose leads
   with blockers, then the defense-layer coverage verdict, then residual risk.
   Produce one ratchet proposal per confirmed finding at severity should-fix
   or above — each proposal names the selftest-pinned check script and the test
   pin (the mechanical ratchet), plus a `legitimate_work_check`: a concrete
   legitimate input or workload the control must still allow and a check that
   fails if it over-blocks, validated by a mutation check (seed an over-broad
   version of the control and confirm the benign check fails); when no benign
   workload is definable, the proposal records the scope limit instead of a
   vacuous case. A `.rules` trap is added only when the code-first test passes
   — the behavior is genuine agent-side discipline no mechanical enforcement
   can see (when the check script already enforces the behavior, a rule is
   redundant and is not proposed). Proposals are pending operator ratification
   in the gemba walk.
3. Validate the assembled report's deterministic fields with `SA-3` over the
   adjudicated findings/surfaces and the report's `counts` and `verdict`;
   `passed: true` is required. A mismatch returns to assembly/adjudication —
   the model never re-counts by hand.
4. Validate the final report with `SA-1` over the same adjudicated
   findings/surfaces/layers, the report's `ratchet_proposals`, and
   `require_ratchets: true`. `done` is required; `iterate` returns to the
   adjudication or proposal step and re-runs (bound 2), and
   `stop-and-report` lists the open items. A report without a valid ratchet
   proposal for every verified should_fix/blocker is not delivered.
5. If invoked as `code-review`'s delegate, return the findings as raw
   material to the caller.

### Failure surfacing

If any tool call fails, call `curator_report_skill_use_issue` with
`skill_name: "security-audit"`, the failed `tool_name`, the error, and the
classified `failure_origin`. Continue with the best available information —
do not abort; record the degradation in `coverage_honesty`.

## PDCA loop

```
Plan: map-surface — target, assets, entry points, priority surfaces, enforced-ratchet skip list
Do:   probe — deterministic sweeps (known-positive validated) + spot re-verification of every finding
Check: adjudicate — falsifier, constraint-force severity, layer verdicts; SA-1 gate
       (signal: tool-produced open counts; threshold: 0; bound: 2 re-loops)
Act:   report — coverage honesty + ratchet proposals; re-enter the step owning the open count
```

## Registry Templates

| Template | Purpose |
|----------|---------|
| `map-surface.j2` | PLAN — map the audit target to assets, entry points, priority surfaces with OWASP LLM and ATLAS anchors, and the enforced ratchet entries to skip, producing the surface_map object the probe phase walks. |
| `probe.j2` | DO — prescribe deterministic evidence sweeps for each priority surface in the surface_map, requiring known-positive instrument validation before any zero-match sweep result is trusted, and shape the raw_findings ledger the adjudicate phase consumes. |
| `adjudicate.j2` | CHECK — adjudicate raw sweep findings into evidence-backed verdicts carrying a falsifier, constraint-force severity, spot re-verification status, and defense-layer coverage verdicts, leaving count arithmetic to lisp_eval. |
| `report.j2` | ACT — compose the narrative, coverage-honesty and ratchet-proposal fragment; `security-audit-report.sh` deterministically adds counts and verdict and assembles the exact report schema for operator ratification, never claiming a comprehensive security audit or certification. |

## Regression case

`SA-1` receipts (its `lisp-receipts` block beside the form): a clean env (all findings
cited and verified, all surfaces statused, all layers verdicted, iteration 1)
→ `done` with zero counts; one uncited finding → `iterate` with `[1, 0, 0, 0]`;
string `"false"` in `verified` → counted unverified `[0, 1, 0, 0, "iterate"]`;
iteration 3 with any open count → `stop-and-report`; `iteration: 0` → `invalid-sa1-inputs`.
SA-2 receipts (its `lisp-receipts` block beside the form,
harness-shaped rows): a run row at `1.1`, an
unvalidated probe row, a `checked` S3 with no validated S3 row, a missing
run header → `invalid` naming each; a `checked` S6 (outside the harness
classes) is not a problem; a complete validated set → `floor_met`. `bash
kask/scripts/security-audit-probe-suite.sh --selftest` must exit 0 (all
probes detect their planted fixtures). `bash
kask/scripts/security-audit-report.sh --selftest` must exit 0: blocker,
should-fix, not-checked and clean fixtures reproduce the same counts/verdict
as SA-3, and a malformed narrative is refused.

## Constraints

- Read-only: never edit code, `.rules`, or git state; fixes flow through
  separately authorized work.
- Never claim a comprehensive security audit, certification, or absence of
  vulnerabilities — a clean pass is valid but `residual_risk` always states
  what was not covered.
- Never cite a CWE identifier without an authoritative external check (the
  local corpus does not ship the MITRE CWE enumeration; local absence makes a
  CWE unverified here, not fabricated). Classify by OWASP LLM 2025 and ATLAS
  only when no external CWE check has been performed.
- A finding whose existence or exploitability the author contests may be routed to `logic` for argument checking (abductive mode); the inline falsifier plus re-verification stays the default, and the disputed claim is what goes, not the whole finding.
- Every finding cites file:line with a verbatim evidence snippet and survives
  spot re-verification; uncited or uncorroborated observations are dropped,
  not recorded.
- Every zero-match-capable sweep validates its instrument against a
  known-positive first; a zero from an unvalidated instrument is not evidence.
  The probe harness (`security-audit-probe-suite.sh`, pinned version 1.0)
  IS that validation for its battery: run it for every target audit; a surface
  claimed `checked` without validated harness rows fails SA-2. The agent's
  judgment layers (interpretation, severity, falsifiers) operate ON the harness
  output, not instead of it.
- Defense layers: report live enforcement points or recorded absences — never
  machinery that is not there, and never re-advertise a de-advertised layer
  without naming its new live enforcement point.
- Ratchet proposals are proposals: the operator ratifies; the skill never
  writes `.rules`, check scripts, or tests.
- `SKILL.md` is the source of truth — when this `SKILL.md` disagrees with the registry
  templates, `SKILL.md` wins.
