# WoN v1 Protocol and JSON Schemas

Status: implementation-facing specification for the operator-ratified
`won-v1-draft-2026-12-05` micro-NIP. The protocol authority is the ratified
`won-micro-nip.md`; this document maps that protocol onto the `hkask-won`
implementation and its adapters. WoN is a draft micro-NIP, not a registered
Nostr NIP: the kind constants explicitly say "Not a registered NIP"
(`kask/crates/hkask-nostr-core/src/kinds.rs:40-53`).

Source documents (operator-owned, 2026-12-05):

- `~/Documents/zk-data/skills/won-escrow-design/2026-12-05/won-micro-nip.md`
  — event kinds, four-category conditions of satisfaction, lifecycle,
  conformance, test vectors, and security/privacy considerations.
- `~/Documents/zk-data/skills/won-escrow-design/2026-12-05/settlement-profile-2-of-3-presigned-v1.md`
  — the exact Bitcoin settlement profile.
- `~/Documents/zk-data/skills/won-escrow-design/2026-12-05/zed-kask-implementation-appendix.md`
  — the zed-kask `ApprovalPort` boundary and execution evidence.
- `~/Documents/zk-data/skills/won-escrow-design/2026-12-05/CHANGELOG.md`
  — ratification scope and explicit non-claims.

The schemas in this directory are protocol artifacts, not client
implementation code. Both `won-interop-a` and `won-interop-b` validate
generated content against them. The Rust validators additionally enforce the
cross-field rules that JSON Schema cannot express.

## Design and analytical anchors

These are design authorities, not evidence that the implementation is correct
or that the protocol has been adopted.

| Pattern | Source / reference model | How WoN uses it |
|---|---|---|
| Conditions of satisfaction and conversation for action | Winograd & Flores, *Understanding Computers and Cognition* (1986), as carried by the local fish papers and `.agents/skills/elicit-rubric/references.md:51-53` | Condition/Offer state the commitment before work; Submission presents the work; Rubric Result records the assessment. WoN v1 is the standalone commitment profile and the implementation vehicle for a future ACN-compatible profile; v1 itself has no bilateral counter-offer loop and no automated verdict-to-settlement path. |
| Ports and adapters | Cockburn, *Hexagonal Architecture* (2005), <https://alistair.cockburn.us/hexagonal-architecture/> | `hkask-won` is the pure core. `ArtifactStore` retrieves referenced bytes and `ChainState` supplies chain facts (`kask/crates/hkask-won/src/ports.rs:20-32`); signing, transport, storage, and approval stay in adapters. |
| Rubric anatomy and validity | Brookhart (2013, 2018); Stevens & Levi, *Introduction to Rubrics* (2nd ed., 2013); AERA/APA/NCME, *Standards for Educational and Psychological Testing* (2014) | Criteria carry a statement, authority, evidence rule, and scale; an assessment is evidence for a bounded interpretation, not proof of universal correctness. |
| Non-compensatory decision | OECD & European Union, *Handbook on Constructing Composite Indicators* (2008), <https://doi.org/10.1787/9789264043466-en>; the `RUBRIC-VERDICT-1` lineage in `.agents/skills/elicit-rubric/references.md:15` | Gates and disqualifiers cannot be traded away by a weighted quality score. `compute_decision` applies the precedence (`kask/crates/hkask-rubric/src/validate.rs:392-432`). |
| Standard setting | Ricker (2006); Peterson et al. (2011), as summarized in `.agents/skills/elicit-rubric/references.md:21` | A quality threshold is a policy choice, not a mechanically discovered truth. The `elicit-rubric` authoring contract requires a standard-setting record; the runtime carries only the resulting threshold. |
| Expert disagreement and meta-evaluation | Arora et al., *HealthBench* (2025), discussed in `~/Documents/zk-data/fish-papers/07-notes-on-architectural-grounding.md:174-194,288-294` | The assessment records named authorship, residual unknowns, and a dispute path; calibration and independent validation belong to the authoring/governance envelope. Agreement alone does not establish validity. |
| Dignity of work and accountability | Leo XIV, *Magnifica Humanitas* (2026), §102–107 and §148–156; `kask/docs/architecture/core/magnifica-humanitas.md:44-50,68-74` | Named-human criteria cannot be replaced by an agent, human closure is mandatory, and automation must augment rather than de-skill the worker. |
| Nostr event and delivery model | NIP-01 event/addressable references; NIP-34 Git events; NIP-44 encryption; NIP-09 deletion requests; NIP-40 expiration hints | WoN uses `d`/`e`/`a`/`p`/`t` tags and one `git-nostr-v1` delivery profile. Deletion and expiration do not reverse a funded settlement. |
| Bitcoin settlement | BIP-141/143/144 (SegWit and sighash), BIP-173 (bech32), BIP-174 (PSBT), BIP-113 (median-time-past), BIP-67 (sorted keys), as specified in the settlement profile §1 | `2-of-3-presigned-v1` uses a P2WSH 2-of-3 multisig and exact pre-signed outcome rows; it does not claim a new consensus primitive or covenant. |

## The three-part work protocol

WoN separates the specification of work, the submission of work, and the
assessment of work. The first two parts establish what was promised and what
was delivered; the third tests whether the delivered work meets the frozen
conditions of satisfaction.

### 1. Specification: Condition and Offer

The offeror publishes a Condition of Work (`39101`) and an Offer of Work
(`39102`). The Offer pins the exact Condition event id and coordinate
(`kask/crates/hkask-won/src/codec.rs:77-109`). The Condition is the complete
terms object; v1 has no miscellaneous fifth category
(`kask/crates/hkask-won/src/types.rs:173-181`).

| Category | Required content | Enforcement |
|---|---|---|
| Delivery | `git-nostr-v1` repository coordinate, optional base commit, repository-relative path, visibility | `kask/crates/hkask-won/src/types.rs:11-64`; `kask/crates/hkask-won/src/validate.rs:48-83` |
| Methodologies | Nonblank `id`, `description`, `checkability` (`machine` or `attestable`), and `evidence` | `kask/crates/hkask-won/src/types.rs:66-79`; `kask/crates/hkask-won/src/validate.rs:124-141` |
| Rubrics | Nonblank `id`, `criterion`, `test_method`, `threshold`, `authority`, and `evidence` | `kask/crates/hkask-won/src/types.rs:81-107`; `kask/crates/hkask-won/src/validate.rs:142-158` |
| Commission | Amount, verdict-independent evaluation fee, payout/change addresses, `single` schedule, expiry, evaluation deadline, refund timelock, and settlement descriptor | `kask/crates/hkask-won/src/types.rs:127-171`; `kask/crates/hkask-won/src/validate.rs:162-234` |

Rubric authority is non-substitutable: WoN `deterministic`, `pinned_ai`, and
`named_human` map to the shared runtime's `Deterministic`, `PinnedAiJudge`,
and `NamedHuman` (`kask/crates/hkask-won/src/types.rs:81-97`). A pinned AI
judge is advisory; it cannot be the sole authority for a disqualifier
(`kask/crates/hkask-rubric/src/validate.rs:64-75,106-114`).

### 2. Commitment and submission: Commit and Submission of Work

The submitter and evaluator countersign the 32-byte Condition event id
(`kask/crates/hkask-won/src/commitment.rs:190-214`). The offeror then
publishes a Commit (`4601`) carrying the funding proof, role bindings, pinned
Condition/Offer bytes or an archival bundle, and the pre-signed transaction
set (`kask/crates/hkask-won/src/codec.rs:111-130`;
`kask/crates/hkask-won/src/validate.rs:249-320`).

The submitter publishes a Submission of Work (`39103`) naming the exact
repository commit and optional state event or `git bundle` fallback
(`kask/crates/hkask-won/src/codec.rs:132-154`;
`kask/crates/hkask-won/src/types.rs:45-64`). The work chain verifier binds
the Submission signer to `Commit.roles.submitter`, the repository to the
Condition, and the Rubric Result assessor to the Commit evaluator
(`kask/crates/hkask-won/src/commitment.rs:224-367`).

### 3. Assessment: Rubric Result, rationale, and optional Escalation

The evaluator publishes a Rubric Result (`4602`). Its content carries the
verdict, per-criterion outcomes and evidence, and the shared
`hkask_rubric::RubricAssessment` (`kask/crates/hkask-won/src/types.rs:298-320`).
The assessment is the hypothesis test that the conditions of satisfaction
were met: frozen criteria, execution assignments, findings, a recomputed
non-compensatory decision, and an evidence-linked rationale
(`kask/crates/hkask-rubric/src/types.rs:223-235`).

WoN does not accept a bare verdict. `validate_rubric_result` requires the
shared assessment to validate, `human_closure_required` to be true, the
verdict to match `blocks_acceptance`, every outcome to match its finding, and
no outcome to remain `unknown` (`kask/crates/hkask-won/src/validate.rs:329-410`).
The work-chain verifier also requires the result's criteria and outcomes to
match the Condition's rubric ids, statements, and authorities
(`kask/crates/hkask-won/src/commitment.rs:332-365`).

An Escalation (`4603`) is an evidence-only alarm to the named human arbiter
for `evaluator_silence`, `verdict_contest`, or `rail_mismatch`. It creates no
second verdict, no payout row, and no timelock pause
(`kask/crates/hkask-won/src/types.rs:322-336`;
`kask/crates/hkask-won/src/codec.rs:180-202`).

## Graduated rubric execution

The shared `hkask-rubric` runtime owns the assessment semantics; WoN, goals,
and experiments adapt their envelopes to it rather than reimplementing it
(`kask/crates/hkask-rubric/src/hkask_rubric.rs:1-24`).

| Stage | Who produces and confirms findings | Worksheet behavior |
|---|---|---|
| `automated_agentic_verification` | Agent-produced, unconfirmed findings for deterministic and advisory-AI criteria; named-human criteria are `deferred` and cannot be established by the agent | Shows automated/advisory findings; named-human rows have no finding and a deferral prompt (`kask/crates/hkask-rubric/src/worksheet.rs:30-43`; `kask/crates/hkask-rubric/src/validate.rs:241-257`) |
| `human_mediated` | Agent proposes; a named reviewer confirms, edits, or rejects. Named-human criteria must be human-produced | Shows proposed findings for confirmation (`kask/crates/hkask-rubric/src/worksheet.rs:44-48`; `kask/crates/hkask-rubric/src/validate.rs:258-278`) |
| `human_managed` | A named human produces and confirms every finding; agent findings are rejected | Hides every finding so the human records the assessment afresh (`kask/crates/hkask-rubric/src/worksheet.rs:49-53`; `kask/crates/hkask-rubric/src/validate.rs:279-292`) |

Stages may escalate but never de-escalate within a run
(`kask/crates/hkask-rubric/src/validate.rs:212-235`). Human-mediated and
human-managed runs require a reviewer
(`kask/crates/hkask-rubric/src/validate.rs:135-147`).

The decision is non-compensatory: a triggered disqualifier voids; an unknown
disqualifier blocks; failed deterministic gates and mandatory qualities block;
unknown required conditions block; only then do thresholds and advisory flags
apply (`kask/crates/hkask-rubric/src/validate.rs:392-432`). Every decision
sets `human_closure_required: true`
(`kask/crates/hkask-rubric/src/validate.rs:425-430`). Findings must cover
every criterion exactly once and carry evidence for known verdicts
(`kask/crates/hkask-rubric/src/validate.rs:434-510`). The rationale must
cover every criterion, match its finding, cite evidence, and supply revision
or reinforcement guidance plus a dispute path
(`kask/crates/hkask-rubric/src/validate.rs:512-603`).

`RubricResult::worksheet()` projects the embedded assessment into the
stage-aware worksheet without changing the underlying findings or decision
(`kask/crates/hkask-won/src/types.rs:314-320`;
`kask/crates/hkask-rubric/src/worksheet.rs:1-16`).

## Signed Nostr delivery and the editor boundary

There are two distinct delivery surfaces:

1. **Relay publication.** `nostr_publish_won` accepts the six kinds, validates
   the domain record and context with `hkask-won`, and sends the canonical
   unsigned event to the editor for signing
   (`kask/mcp-servers/hkask-mcp-nostr-client/src/server/publish.rs:1381-1522`).
   The editor re-encodes the record and refuses any non-canonical tags or
   content (`kask/crates/kask_bridge/src/nostr_signing.rs:698-889`), signs
   (`kask/crates/hkask-nostr-signer/src/sign.rs:670-710`), and the shared
   publish pipeline verifies, broadcasts, and reads the event back by id
   (`kask/mcp-servers/hkask-mcp-nostr-client/src/server.rs:797-879`).
2. **Signed assessment DM.** The editor's Nostr signing path signs a
   validated WoN event (`kask/crates/kask_bridge/src/nostr_signing.rs`), and
   the editor-only DM path delivers the Rubric Result to the submitter as a
   NIP-17 DM (`kask/crates/kask_bridge/src/nostr_dm.rs`). Before the mandatory
   native approval prompt, the DM path verifies that the event is a Rubric
   Result, its signer is the named assessor, and the recipient is the named
   submitter. The DM surface is not exposed to MCP or Steer
   (`kask/crates/kask_bridge/src/nostr_dm.rs`).

The Rubric Result is therefore a signed assessment/evaluation record returned
to the worker, not an automatic settlement trigger. Where custody requires
it, a human approves the exact spend separately.

## Commitment and settlement verification

`verify_commitment` resolves the pinned Condition and Offer from inline
`pinned_events` or a hash-checked `archival_bundle`, verifies the condition
hash and event references, and checks the offeror/evaluator/arbiter bindings
(`kask/crates/hkask-won/src/commitment.rs:66-188`). Retrieval failure or a
SHA-256 mismatch fails closed; there is no relay-history fallback
(`kask/crates/hkask-won/src/commitment.rs:38-53,75-105`).

`verify_settlement` checks the funding UTXO, exact output row, fee cap,
sequence/locktime, witness signer pair, and timeout maturity against a
caller-supplied `ChainState` (`kask/crates/hkask-won/src/settlement.rs:151-373`).
`verify_presigned_set` checks all three PSBTs and their required partial
signatures (`kask/crates/hkask-won/src/settlement.rs:375-412`). The three
rows are:

| Row | Outputs | Authorized final signer pair |
|---|---|---|
| `satisfied` | Submitter amount, evaluator fee, offeror change | Submitter + evaluator, or offeror + submitter (cooperative) |
| `rejected` | Evaluator fee, offeror refund | Offeror + evaluator |
| `timeout` | Offeror refund after `refund_timelock`; no evaluator fee | Offeror + submitter, after maturity |

The `satisfied` row accepts both authorized completion paths from the ratified
profile: the evaluator's partial plus the submitter (submitter+evaluator), or
the offeror's partial plus the submitter (offeror+submitter cooperative). Any
other pair, including offeror+evaluator, is rejected
(`kask/crates/hkask-won/src/settlement.rs:303-320`). `verify_presigned_set`
requires the offeror's and evaluator's satisfied-PSBT partial signatures, so
either completion path is backed by the pre-signed set
(`kask/crates/hkask-won/src/settlement.rs:375-412`).

The lifecycle is an explicit state machine:
`Offered → Countersigned → Funded → Submitted → Evaluated → Settled`, with
`Expired → Settled(timeout)` for the refund path; invalid transitions are
refused (`kask/crates/hkask-won/src/commitment.rs:384-424`).

The wallet adapter verifies the same settlement and builds an approval request
for the exact transaction; it does not sign or broadcast
(`kask/mcp-servers/hkask-mcp-wallet/src/won_settlement.rs:1-6,57-86,97-147`).
Every settlement row requires `ApprovalPort::request_spend_approval`
(`kask/mcp-servers/hkask-mcp-wallet/src/won_settlement.rs:124-147`;
`kask/mcp-servers/hkask-mcp-wallet/tests/won_settlement.rs:94-120`).

The relay remains generic by default. Its optional WoN policy adds only
structural Commit funding-proof admission and per-author Escalation rate
limiting; it is not chain verification
(`kask/mcp-servers/hkask-mcp-nostr-relay/src/won_policy.rs:1-8,43-63,72-94`).

## Event kinds and schemas

All WoN content is bounded to 64 KiB
(`kask/crates/hkask-nostr-core/src/kinds.rs:52-53`;
`kask/crates/hkask-won/src/codec.rs:40-48`).

| Kind | Name | Addressing | Required references | Signer / purpose |
|---|---|---|---|---|
| `39101` | Condition of Work | addressable | `d`, `t=won-condition` | Offeror; complete four-category terms (`kask/crates/hkask-won/src/codec.rs:77-88`) |
| `39102` | Offer of Work | addressable | `d`, `e`=condition, `a`=condition coordinate, `p`=publisher, `t=won-offer` | Offeror; work wanted under the pinned condition (`kask/crates/hkask-won/src/codec.rs:90-109`) |
| `4601` | Commit | regular | `e`=offer, `e`=condition, `p`=submitter/evaluator/arbiter, `t=won-commit` | Offeror funds; submitter and evaluator countersign (`kask/crates/hkask-won/src/codec.rs:111-130`) |
| `39103` | Submission of Work | addressable | `d`, `e`=offer, `e`=commit, `p`=offeror/evaluator, `t=won-submission` | Submitter; exact delivery evidence (`kask/crates/hkask-won/src/codec.rs:132-154`) |
| `4602` | Rubric Result | regular | `e`=submission, `e`=condition, `p`=submitter/offeror/arbiter, `t=won-rubric-result` | Evaluator/assessor; verdict, outcomes, assessment, rationale (`kask/crates/hkask-won/src/codec.rs:156-178`) |
| `4603` | Escalation | regular | `e`=condition, `e`=commit, optional extra `e`, `p`=arbiter and parties, `t=won-escalation` | Any party; evidence-only alarm (`kask/crates/hkask-won/src/codec.rs:180-202`) |

| Schema | Object |
|---|---|
| `condition.schema.json` | kind `39101` `content`, including the mandatory `git-nostr-v1` delivery profile |
| `offer.schema.json` | kind `39102` `content` |
| `commit.schema.json` | kind `4601` `content`, including the `pinned_events`/`archival_bundle` and inline/external `presigned_tx_set` alternatives |
| `submission.schema.json` | kind `39103` `content`, including the pinned repository commit and optional git bundle |
| `rubric-result.schema.json` | kind `4602` `content`, including the shared `RubricAssessment` |
| `escalation.schema.json` | kind `4603` `content` |
| `presigned-tx-set.schema.json` | plaintext document carried inline or referenced by `presigned_tx_set.uri`+sha256 |
| `archival-bundle.schema.json` | JSON array of the exact serialized Condition and Offer events |

The schemas enforce structure and closed v1 vocabularies. Cross-field rules
(deadline ordering, exact payout rows, signature validity, hash binding,
criteria/outcome agreement) are checked by the Rust validators, not by JSON
Schema (`kask/crates/hkask-won/src/validate.rs:1-430`;
`kask/crates/hkask-won/src/commitment.rs:107-367`;
`kask/crates/hkask-won/src/settlement.rs:362-412`).

## Verification surface

- `kask/crates/hkask-won/tests/protocol.rs:306-741` — six-kind round trip,
  worksheet projection, pinned/archival commitment verification, work-chain
  binding, lifecycle transitions, embedded-schema conformance, path traversal,
  legacy-deliverable rejection, and parse panic-freedom.
- `kask/crates/hkask-rubric/tests/runtime.rs:182-418` — authority
  non-substitution, automated deferral, human-managed rejection of agent
  findings, decision recomputation, stage monotonicity, worksheet visibility,
  and decision precedence.
- `kask/scripts/check-won-interop.sh:15-46` — two independent clients,
  relay interop, wallet approval tests, micro-NIP appendix verification, JSON
  parsing, prose bound, and stale-terminology checks.
- `kask/crates/hkask-won/interop/regtest/tests/regtest.rs:1-16` — opt-in
  private Bitcoin Core regtest suite (`WON_REGTEST=1`).
- `kask/mcp-servers/hkask-mcp-wallet/tests/won_settlement.rs:94-120` and
  `kask/mcp-servers/hkask-mcp-wallet/tests/won_settlement_tool.rs:128-162` —
  approval-gated settlement and the `wallet_won_settle` tool.
- `kask/mcp-servers/hkask-mcp-nostr-relay/tests/won_interop.rs:42` — relay
  interoperability against the generated scenario.

## Explicit non-claims

WoN v1 does not claim NIPs acceptance, NIP-99 maintainer consensus,
public-relay or third-party-client interoperability, public-network
broadcast, real-sat settlement, or production readiness. It does not prove
verdict truth, rubric quality, evaluator independence, legal acceptance, or
global absence. The settlement invariant proves that a transaction matches
the attested outcome and agreed terms; it does not prove that the outcome was
correct. These limits are stated in the ratified micro-NIP's
Security/Privacy Considerations and the settlement profile §9.