---
name: whatsapp-listen
description: "Listen to a local WhatsApp Desktop (web wrapper) chat offline: discover the Chromium profile, extract a thread from its IndexedDB with the wa-read crate (kask/crates/wa-read, LevelDB+snappy), map key ideas via thematic analysis with evidence pointers, and route candidates to therapy, eureka-cycle, product-manager and create-skill. Encrypted bodies (wawc_db_enc) stay [encrypted] without a runtime-derived key; metadata and attachments always extract."
audience: user
dependencies: [therapy, eureka-cycle, product-manager, create-skill]
---

# WhatsApp Listen

Read the operator's own local WhatsApp chats from the desktop wrapper's
Chromium profile — offline, read-only — and turn a thread into a
learning artifact: a thematic map with evidence pointers, and routing
proposals for reflective memory work, research intake, product feature
candidates, and new-skill candidates. The operator holds every veto.

## Reference model and labels

The extraction is a PKO-style procedure with specification/execution
separation: this SKILL.md prescribes; the `wa-read` crate
(`kask/crates/wa-read`, std-only Rust, built with cargo into the
session's /tmp run dir) executes deterministically. The substrate
is the Chromium IndexedDB persistence stack — LevelDB SSTables and WAL,
snappy-compressed blocks, Blink/V8 serialized values — and WhatsApp
Web's `wawc_db_enc` at-rest encryption (HKDF-SHA256 per RFC 5869 →
AES-CBC, per the wrapper's own `WAWebDbEncryptionKey` module), verified
live against this machine's store 2026-12-10 (6541-message thread,
reconciliation failures 0). The map phase follows Braun & Clarke's
(2006) thematic analysis (familiarize → code → theme → report); every
claim carries SEPIO-style provenance pointers back to transcript lines.
The route phase proposes, never invokes: each handoff names its consumer
skill and exact call, and the operator decides. `onto_anchor` resolution
of these anchors is pending (not available in the authoring session);
do not treat the anchor citations as ruled definitions.

- **Initial condition:** a WhatsApp desktop wrapper profile exists on
  this machine with a logged-in account; the target chat is the
  operator's own. Measured by Phase 1's profile probe and selftest.
- **Target condition:** the Phase 4 convergence gate passes
  (`failures 0`, at most 2 map iterations), the map and routing brief
  are produced, and Phase 6 has either kept them (artifact tree,
  listed in the report) or deleted the run state. Observable from the
  gate output and the Phase 6 report lines.
- **D/P labelling:** extraction, counting, chunking, coverage and
  cleanup are D (oracle: `wa-read` stderr stats, awk tallies,
  `lisp_eval` gates WL-0/WL-1/WL-C/WL-2); mapping and routing are P
  (model passes) critiqued by the D reconciliation gate and the
  operator's veto respectively.

## When to Use

- The operator wants a local WhatsApp thread summarized, mapped, or
  re-listened after a gap ("what did we decide in the partners group?").
- Feeding chat-sourced evidence into a reflective/metacognitive pass
  (therapy), research intake (eureka-cycle), feature candidates
  (product-manager), or new-skill candidates (create-skill).
- Recurring listen: rerun and narrow to a date window for the delta.

## When NOT to Use

- Reading an account or profile that is not the operator's own —
  never. No third-party acquisition of any kind.
- The chat source is a recording or document, not the local store —
  use transcript-reel or the corpus pipeline instead.
- Live capture/interception of traffic — out of scope; this reads the
  on-disk store only.
- The profile is a different wrapper with an unencrypted store — check
  with `wa-read chats` first; a zero-chat result means stop and report,
  not proceed.

## Instructions

### Phase 1 — Verify the store (D)

1. Discover the store with `terminal`. Chromium/Electron derives the
   store directory's name from the origin (`https://web.whatsapp.com` →
   `https_web.whatsapp.com_0.indexeddb.leveldb`) — that derivation is
   stable across installs, not a machine-specific path. The *location*
   varies by wrapper (snap puts the profile under
   `~/snap/<name>/<revision>/.config/<app>/`, flatpak under
   `~/.var/app/<id>/config/<app>/`, native Electron under
   `~/.config/<app>/`), so probe the common roots instead of assuming
   any layout:
   ```bash
   for ROOT in "$HOME/snap" "${XDG_CONFIG_HOME:-$HOME/.config}" "$HOME/.var/app"; do
     [ -d "$ROOT" ] && find "$ROOT" -maxdepth 6 -type d \
       -name 'https_web.whatsapp.com_0.indexeddb.leveldb' 2>/dev/null
   done
   ```
   Zero matches: broaden once with
   `-name '*web.whatsapp.com*.indexeddb.leveldb'`; if a different
   origin shows up, report it and stop for the operator. Still zero:
   stop and report — no store, no listen. Several matches (e.g. a snap
   and a flatpak both installed): list them with their mtimes and pick
   the most recently modified
   (`find ... -printf '%T@ %p\n' | sort -rn | head -1`), stating which
   was chosen and why. The profile dir is the store dir's parent —
   later steps take the store dir path as `<IDB_DIR>`.
2. Create the run directory and build the reader (session instrument;
   nothing writes to the repo or the profile):
   ```bash
   RUN=/tmp/whatsapp-listen/$(date +%Y%m%d-%H%M%S)
   mkdir -p "$RUN"
   cargo build --release -p wa-read
   cp target/release/wa-read "$RUN/wa-read"
   "$RUN/wa-read" selftest > "$RUN/selftest.txt" 2>&1; echo "rc=$?"
   grep -q "ALL CRYPTO TESTS PASSED" "$RUN/selftest.txt"
   ```
   The grep is the gate: it must pass before any extraction is trusted.
   A build failure is a scaffold defect — fix the crate, never
   bypass the gate.

### Phase 2 — Discover chats (D)

3. List chats:
   ```bash
   "$RUN/wa-read" chats <IDB_DIR> > "$RUN/chats.tsv" 2> "$RUN/chats.stats.txt"
   ```
   Output columns: `jid \t name \t message_count \t last_ts`. Present the
   top rows to the operator and ask which chat to listen to — or proceed
   directly if the task already names one. For a delta re-listen, note
   the window start (the previous run's last_ts) for step 6.

### Phase 3 — Extract the thread (D)

4. Run the extraction:
   ```bash
   "$RUN/wa-read" thread <IDB_DIR> <CHAT_ID> > "$RUN/transcript.txt" 2> "$RUN/stats.txt"
   ```
   If a raw derived AES key is in hand (runtime-key appendix), append
   `--key <hex>`; the tool self-validates keys (PKCS#7 padding +
   protobuf parse; wrong keys leave bodies `[encrypted]` and are
   counted in `key_mismatches`).
5. Read `stats.txt`. Lines: `records= unique= plaintext_bodies=
   decrypted= encrypted_bodies= key_mismatches=` and
   `reconciliation: emitted= failures=`. `decrypted` counts bodies a
   supplied `--key` actually decrypted — with no key it is 0.
6. Gate the extraction with `lisp_eval` **WL-1**:
   - form: `(if (= failures 0) (quote pass) (quote stop-and-report))`
   - env: `{ "failures": <stats.txt failures number> }`
   - receipts:
     ```lisp-receipts
     {"gate":"WL-1","case":"zero-failures-passes","env":{"failures":0},"expected":"pass"}
     {"gate":"WL-1","case":"any-failure-stops","env":{"failures":1},"expected":"stop-and-report"}
     ```
   `pass` proceeds; `stop-and-report` delivers what exists with the
   stats — never hand-wave a broken extraction into the map.
7. Determine `coverage_mode` with `lisp_eval` **WL-C** (all numbers
   from stats.txt — the tool is the only source; integer
   cross-multiplication keeps the comparison exact):
   - form: `(if (>= (* 100 (+ plaintext_bodies decrypted)) (* 80 unique)) (quote bodies) (quote metadata))`
   - env: `{ "plaintext_bodies": <n>, "decrypted": <n>, "unique": <n> }`
   - receipts:
     ```lisp-receipts
     {"gate":"WL-C","case":"all-encrypted-metadata","env":{"plaintext_bodies":0,"decrypted":0,"unique":22},"expected":"metadata"}
     {"gate":"WL-C","case":"mostly-readable-bodies","env":{"plaintext_bodies":20,"decrypted":0,"unique":22},"expected":"bodies"}
     {"gate":"WL-C","case":"key-decrypted-majority-bodies","env":{"plaintext_bodies":2,"decrypted":16,"unique":22},"expected":"bodies"}
     ```
   For a delta window, filter with awk on the date column and adjust the
   counts the same way.

### Phase 4 — Map the content (P, D gate)

8. Size the thread and chunk if needed (D). Count the lines and gate
   with `lisp_eval` **WL-0** (one map pass familiarizes over at most
   800 lines — the bound that keeps the P step honest at flagship
   scale; a 6,500-line thread cannot be honestly scanned in one pass):
   ```bash
   wc -l < "$RUN/transcript.txt"
   ```
   - form: `(if (> lines 800) (quote chunk) (quote single))`
   - env: `{ "lines": <wc -l count> }`
   - receipts:
     ```lisp-receipts
     {"gate":"WL-0","case":"over-bound-chunks","env":{"lines":801},"expected":"chunk"}
     {"gate":"WL-0","case":"at-bound-single","env":{"lines":800},"expected":"single"}
     {"gate":"WL-0","case":"small-thread-single","env":{"lines":35},"expected":"single"}
     ```
   `chunk`: split into windows of 800 lines (a window may cut mid-day;
   the merge pass stitches — the bound is the guarantee, not date
   purity):
   ```bash
   mkdir -p "$RUN/windows"
   awk '{ if (n>=800) {w++; n=0}
     fn=sprintf("%s/w%03d.txt",dir,w); print >> fn; n++ }' dir="$RUN/windows" \
     "$RUN/transcript.txt"
   ls "$RUN/windows" | wc -l
   cat "$RUN/windows"/w*.txt | wc -l
   ```
   The last command must equal the WL-0 line count; a gap is a
   stop-and-report.
9. Compute participant counts (D — counting never happens in the map
   pass):
   ```bash
   awk -F'|' '{n[$2]++} END {t=0; for (s in n) t+=n[s];
     for (s in n) printf "%s\t%d\t%.1f%%\n", s, n[s], 100*n[s]/t}' \
     "$RUN/transcript.txt" | sort -k2,2 -rn > "$RUN/senders.tsv"
   ```
   Columns: `sender \t message_count \t share` (senders contain no
   blanks, so sort's default separators work under /bin/sh). Tally the
   full transcript even for chunked runs — participant counts describe
   the whole chat.
10. Render `whatsapp-listen/whatsapp-listen-map` with `render_template`
    (or `read_file` it at
    `kask/registry/templates/whatsapp-listen/whatsapp-listen-map.j2` as
    the spec) — once for `single`, once per window file for `chunk`.
    Copyable context:
    ```json
    {
      "chat_meta": {"id": "<chat jid>", "name": "<chat name>", "message_count": <n>, "last_ts": "<ts>"},
      "transcript_path": "<absolute path to transcript.txt or the window file>",
      "transcript_stats": {"unique": <line count of that file>, "plaintext_bodies": <n>, "decrypted": <n>, "encrypted_bodies": <n>},
      "coverage_mode": "<bodies|metadata>",
      "participant_counts": [{"sender": "...", "message_count": 0, "share": "0.0%"}]
    }
    ```
    `participant_counts` is step 9's `senders.tsv` verbatim (the
    full-chat counts for every pass, windows included).
11. Following the template, produce the map JSON. Every participant
    entry copies `message_count` and `share` verbatim from
    `participant_counts` (adding only `role_notes`); every theme and
    routing candidate carries at least one evidence pointer
    `{ts, sender, pointer}` copied from the transcript; with
    `coverage_mode` metadata, themes on filename/temporal signal alone
    are marked `provisional`. No pointer, no claim.
12. Chunked runs only: merge the window maps into one chat_map (P):
    themes with the same focus merge (union their evidence;
    `provisional` if any constituent is provisional); open threads and
    learning notes concatenate; routing candidates merge with obvious
    duplicates dropped. The merged map's reconciliation:
    `lines_extracted` = the tool's full `unique`, `messages_claimed` =
    the sum of the window maps' `messages_claimed`, `failures` = the
    sum of their `failures`. Every pointer still resolves against the
    full transcript.
13. Gate the map with `lisp_eval` **WL-2** (tool numbers vs map numbers):
    - form: `(+ (- lines_extracted messages_claimed) reconciliation_failures)`
    - env: `{ "lines_extracted": <stats.txt unique>, "messages_claimed": <map reconciliation.messages_claimed>, "reconciliation_failures": <map reconciliation.failures> }`
    - receipts:
      ```lisp-receipts
      {"gate":"WL-2","case":"reconciled","env":{"lines_extracted":6541,"messages_claimed":6541,"reconciliation_failures":0},"expected":0}
      {"gate":"WL-2","case":"underclaimed-gap","env":{"lines_extracted":6541,"messages_claimed":6500,"reconciliation_failures":0},"expected":41}
      {"gate":"WL-2","case":"map-reported-failure","env":{"lines_extracted":6541,"messages_claimed":6541,"reconciliation_failures":1},"expected":1}
      ```
    Expected `0`. Then converge:
    - form: `(if (= gate 0) (quote done) (if (>= iteration 2) (quote stop-and-report) (quote reenter-map)))`
    - env: `{ "gate": <WL-2 result>, "iteration": <1-based map pass count> }`
    - receipts:
      ```lisp-receipts
      {"gate":"WL-conv","case":"gate-zero-done","env":{"gate":0,"iteration":1},"expected":"done"}
      {"gate":"WL-conv","case":"first-gap-reenters","env":{"gate":1,"iteration":1},"expected":"reenter-map"}
      {"gate":"WL-conv","case":"bound-reached-stops","env":{"gate":1,"iteration":2},"expected":"stop-and-report"}
      ```
    `reenter-map` repeats steps 10-13 with the mismatch named; two
    failed passes deliver what exists with the open mismatch listed.

### Phase 5 — Route the candidates (P, operator veto)

14. Render `whatsapp-listen/whatsapp-listen-route` (or `read_file` it at
    `kask/registry/templates/whatsapp-listen/whatsapp-listen-route.j2`).
    Copyable context:
    ```json
    {
      "chat_map": <the Phase 4 map object>,
      "routing_candidates": <the map's routing_candidates object, copied verbatim from the map — never re-summarized>,
      "routing_preferences": null
    }
    ```
    (`routing_candidates` is `chat_map.routing_candidates`; copy it
    verbatim rather than reconstructing it. Set `routing_preferences`
    to an object only if the operator stated constraints, e.g.
    `{"max_proposals_per_consumer": 3}`.)
15. Produce the routing brief. Present `operator_decision_points` to
    the operator. Only on per-item approval, run the consumer's exact
    `skill` tool call as written in the brief (names: `therapy`,
    `eureka-cycle`, `product-manager`, `create-skill`). No approval, no
    call — a proposal is not an invocation.
16. Save the map as `$RUN/map.json` and the brief as
    `$RUN/route-brief.json`; feeding transcript content into curator
    memory goes only through an approved therapy handoff.

### Phase 6 — Cleanup/keep (D)

17. Before reporting done (the Cleanup rule: a run cleans up after
    itself; anything deliberately kept is listed in the report), ask
    the operator what to keep. Kept artifacts — typically `map.json`
    and `route-brief.json`; the transcript only on request — go to the
    artifact storage tree under a functional name, with a manifest
    (`<chat-slug>` = the chat name lowercased and hyphenated, e.g.
    `axolotl-partners`):
    ```bash
    KEEP="$HOME/Documents/zk-data/skills/whatsapp-listen/$(date +%Y-%m-%d)-<chat-slug>"
    mkdir -p "$KEEP"
    cp <kept files> "$KEEP/"
    printf '{"skill":"whatsapp-listen","chat":"<chat jid>","time":"%s","inputs":["transcript"],"outputs":[<kept file names>]}' "$(date -Iseconds)" > "$KEEP/manifest.json"
    ```
    Then delete the session run dir: `rm -rf "$RUN"`. The report lists
    every kept file with its path and reason, and the deletion. Nothing
    else survives the run.

### Convergence

The loop is Phase 4's WL-2 gate: the signal is tool-produced counts,
the threshold is 0, and the maximum is 2 map iterations. `stop-and-report`
delivers the transcript plus whatever map exists, with every open
mismatch listed for the operator.

### Runtime-key appendix (body coverage — open work item)

Encrypted bodies (`[encrypted]` lines) are AES-CBC under HKDF-derived
keys. Static derivation from the persisted key rows was **verified not
to work** (2026-12-10: three CryptoKey rows plus the localStorage
`WAWebEncKeySalt` salt, ~10k parameter combinations against the
PKCS#7+protobuf oracle, zero decryptions) — do not re-attempt the
static path; treat it as a dead end until contradicted by new evidence.
The live path — obtaining a derived key from the running wrapper
(devtools or memory) — is **unverified**: when the operator supplies
any candidate key, run step 4 with `--key <hex>` and let the tool's
self-checking oracle judge it (`decrypted` climbing and `key_mismatches`
near 0 = correct key; unchanged `[encrypted]` and `decrypted 0` = wrong
key). Never claim body coverage without this pass; `coverage_mode`
stays `metadata`.

## Constraints

- Read-only against the profile and the repo: session state lives
  under `/tmp/whatsapp-listen/` and is deleted by Phase 6 before the
  run reports done; kept artifacts live only in
  `~/Documents/zk-data/skills/whatsapp-listen/{date}-{chat-slug}/`,
  listed in the report (Cleanup rule).
- No Python. The reader is the `wa-read` crate (`kask/crates/wa-read`),
  built with cargo into the session's /tmp run dir.
- Only the operator's own profile and account. Names, numbers and
  message content are personal data: they stay in /tmp artifacts unless
  an approved therapy handoff carries specific items into curator
  memory.
- The store may be live (app running); reads of the .ldb/.log files are
  safe and verified. Never write inside the profile.
- Honesty about coverage: `[encrypted]` bodies are not readable content;
  the map marks provisional themes and the gate names the coverage mode.
  Never state OUGHT (bodies should be readable) as IS.

## D/P labelling

- **D** — extraction, counting, chunking, reconciliation, coverage
  determination, cleanup: oracles are the `wa-read` stderr stats, its
  selftest grep gate, the step-9 awk tally, and `lisp_eval` gates
  WL-0/WL-1/WL-C/WL-2. Cheap to verify, never model-scored.
- **P** — thematic mapping and routing proposals: model passes, each
  with a collapse path — the map is critiqued by the D reconciliation
  gate (pointer-less claims and count mismatches fail it), the route by
  the operator's veto.
- Hybrid: `render_template` is a deterministic render (D) feeding a
  model step (P). The runtime-key appendix is an open work item, not a
  capability claim.

| Step | Type | Oracle / critique |
|------|------|-------------------|
| 1-2 Verify store, build, selftest | D | grep on selftest output |
| 3 List chats | D | `wa-read chats` output |
| 4-7 Extract, gate WL-1, coverage mode | D | `wa-read` stats + `lisp_eval` |
| 8-9 Chunk gate WL-0, participant tally | D | wc/awk + `lisp_eval` |
| 10-13 Map, merge, gate WL-2 | P (gate D) | template spec; WL-2 `lisp_eval`; operator |
| 14-15 Route + handoffs | P | operator veto per proposal |
| 17 Cleanup/keep | D | report lists kept + deleted |
| Runtime-key appendix | open item | `--key` self-checking oracle |

## Registry Templates

| Template | Purpose |
|----------|---------|
| `whatsapp-listen-map.j2` | Produce a thematic chat map from an extracted WhatsApp thread using Braun & Clarke thematic analysis with SEPIO-style provenance pointers back to messages, reconciled against the tool's extraction counts. |
| `whatsapp-listen-route.j2` | Turn a chat map's routing candidates into per-consumer handoff proposals for therapy, eureka-cycle, product-manager and create-skill, each carrying evidence pointers and the exact skill-tool call, with the operator holding the veto. |
