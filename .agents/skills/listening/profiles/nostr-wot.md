# Profile: Nostr Web of Trust

**Kind:** `nostr_wot`

**Input config:** `observer` (required — explicit operator-selected npub or
64-char hex pubkey; a `nostr_wot` post with no `observer` MUST remain disabled
and is refused before any relay call), `max_hops` (default `2`, maximum `2`),
`min_bridge_follows` (default `2` — minimum distinct 1-hop follows that must
follow a 2-hop candidate to admit it), `max_1hop_lists` (default `50`),
`max_candidates` (default `40`), `relays` (optional), `window_hours` (default
`24`), `max_pages_per_author` (default `5`), `max_concurrency` (default `5`),
`synthesis_quota_per_author` (default `3`), `brainstorm_wot` (optional
provenance-only metadata pointer; never treated as an opaque truth oracle).

**Reference model:** Easley & Kleinberg (2010), *Networks, Crowds, and Markets*
(`kask/docs/research/distributed-causal-network-reference-models.md`) — local link
analysis, triadic closure / mutual-follow bridges, and information-cascade
separation.

## Procedure

1. **Validate `observer` before any network call.** Read `config.observer` and
   verify it is a valid npub or 64-char lowercase hex pubkey (using
   `nostr_decode` if needed). If `observer` is absent or invalid, stop and
   report `observer_missing` — never substitute a default pubkey or dispatch an
   unanchored WoT run (`.agents/skills/listening/SKILL.md` regression corpus).
   Also probe relay state with `nostr_account`.
2. **Fix the UTC window** `[end - window_hours, end]`, where `end` is the
   session's current UTC time. Record both bounds, `observer`, and snapshot
   time in `coverage.json`.
3. **Resolve the 1-hop follow graph locally (`kind: 3`).**
   - Fetch the observer's newest `kind: 3` event via `nostr_fetch_events`
     (`authors: [observer]`, `kinds: [3]`, `limit: 1`). Record its event id,
     `created_at`, and `p` tags (excluding `observer`). If unresolved, stop.
   - Cap the 1-hop set to `max_1hop_lists` (deterministic pubkey-ascending
     truncation if larger, recording `truncated_1hop: true` and the exact
     omitted count in `coverage.json`).
4. **Resolve the 2-hop WoT candidates locally (`max_hops == 2`).**
   - For each 1-hop pubkey (batched at most `max_concurrency` concurrent
     `nostr_fetch_events` calls, `kinds: [3]`, `limit: 1`), fetch its newest
     `kind: 3` contact list. Record `hop1_fetched`, `hop1_missing`, and
     `hop1_relay_timeouts` in `coverage.json`.
   - For every 2-hop pubkey not already in `{observer} ∪ hop1`, compute:
     - `hop_distance`: `2`
     - `bridge_pubkeys`: the distinct 1-hop pubkeys whose `kind: 3` lists
       include this candidate (`bridge_count = bridge_pubkeys.length`)
     - `mutual_bridge_count`: how many of those bridges are reciprocated if
       their `kind: 3` lists are present.
   - Filter to `bridge_count >= min_bridge_follows`, sort deterministically by
     `bridge_count` descending then pubkey ascending, and take at most
     `max_candidates`.
   - If `brainstorm_wot` provenance is configured, record it beside the local
     `bridge_count` and `bridge_pubkeys` as an external annotation only; never
     drop local path provenance in favor of a single opaque score.
   - Label the WoT graph `partial` in `coverage.json` whenever
     `hop1_missing > 0`, `hop1_relay_timeouts > 0`, or `truncated_1hop == true`.
5. **Collect windowed events for admitted candidates.**
   - Follow the exact per-author pagination, deduplication, `served_by`
     provenance, optional `nostr_relay_cache_ingest`, and truncated-item
     hydration rules in `profiles/nostr-follow-set.md` Step 4 (never a single
     pooled `limit` call across authors; cap concurrency at `max_concurrency`).
   - Run the same `nostr_profile` key-compromise / migration-notice check on
     admitted candidates.
6. **Classify into the four canonical lanes and separate cascades.**
   - Apply the exact four-lane kind table from `profiles/nostr-follow-set.md`
     Step 5 (`Code / Artifact`, `Long-form`, `Short-note`, `Other / Pointer`),
     treating `kind: 6` and `kind: 16` reposts as pointers rather than
     standalone textual evidence.
   - **Shared-root / cascade provenance rule (Easley & Kleinberg):** When two
     or more admitted items share a canonical URL or reference the same `e` or
     `q` root event id, cluster them under that root in `report.md` and record
     both `raw_author_mentions` and `effective_independent_sources` (counting
     one shared-root cascade as one correlated signal unless independent
     artifact evidence is added). Surface each item's `bridge_pubkeys` so the
     operator can see *why* a 2-hop author entered the window.
7. **Synthesize `report.md` and run the deterministic D-gate.**
   - Apply `profiles/nostr-follow-set.md` Step 6: equal per-author budget
     (`synthesis_quota_per_author`, default `3`), inverse-frequency quiet-voice
     boost, and **zero social-proof ranking** (never rank by likes, reposts, or
     zaps).
   - Write `evidence-*.jsonl`, `coverage.json` (including `observer`,
     `hop1_fetched`, `hop1_missing`, `candidate_count`, and
     `cascade_clusters`), `report.md`, and `session-archive.json`.
   - Run the exact `jq` D-gate from `profiles/nostr-follow-set.md` Step 7,
     validate against `session-archive.schema.json`, and copy `sha256sum`
     receipts from terminal output.

## Bounds

- Read-only. No DMs, publishing, reactions, zaps, follow changes, or config
  changes.
- Refuse dispatch when `config.observer` is missing or invalid.
- Cap concurrent relay queries at `max_concurrency` (default `5`) and never
  expand past `max_hops = 2`.
- Do not contact relays named inside events unless the operator explicitly
  enables outbox expansion.
