# Profile: Nostr follow set

**Kind:** `nostr_follow_set`

**Input config:** `population` (`operator_follows` when absent, or an explicit
NIP-51 follow-set list id), `relays` (optional), `window_hours` (default 24),
`max_pages_per_author` (default 10), `max_concurrency` (default 5),
`synthesis_quota_per_author` (default 5).

## Procedure

1. Resolve the operator identity with `nostr_account`. Require a configured,
   valid npub; record the npub, pubkey hex, and the local/seed relay probe
   state. If no operator identity is configured, stop and ask the operator to
   configure `kask.nostr.npub`.
2. Fix the UTC window `[end - window_hours, end]`, where `end` is the
   session's current UTC time. Record both bounds and the snapshot time.
3. Resolve the population:
   - `operator_follows` (the default when `population` is absent): read the
     operator's newest kind-3 event with `nostr_fetch_events`
     (`authors: [operator]`, `kinds: [3]`, `limit: 1`). Record event id,
     `created_at`, snapshot time, and `p` tags. Exclude the operator's own key.
     If the contact event cannot be resolved, stop.
   - An explicit list id: read the addressable kind-30000 follow set with
     `nostr_fetch_events` (`address_references:
     ["30000:<operator-pubkey>:<list-id>"]`). Record event id, `created_at`,
     and `p` tags. If the list cannot be resolved, stop.
   - Check followed profiles (`nostr_profile` in batches of up to 20) for
     key-compromise or migration notices in `name`/`about` (e.g. "compromised",
     "stolen", "burned", "moved to nostr:npub"). Surface any matches in
     `coverage.json` and `report.md` as `unverified` operator alerts; never
     edit the follow list automatically, and recommend NIP-05 verification
     (`verify_nip05: true`) before rotating a key. When recording NIP-05 check
     outcomes in `coverage.json`, distinguish `profile_fetch_incomplete` (relays
     timed out before returning `kind: 0`), `nip05_unreachable` (`status:
     "unreachable"`), and `nip05_mismatch` (`status: "mismatch"`).
4. For each followed pubkey—never in a single pooled `limit` call across
   authors, and batched at most `max_concurrency` (default 5) concurrent calls
   to avoid relay `429` throttling—call `nostr_fetch_events` with
   `authors: [pubkey]`, `limit: 100`, the exact `since`/`until`, and the
   configured relay perimeter. Use explicit `relays` only when the operator
   configured them; otherwise use the local + seed relays. Paginate:
   - request the next page with `until = oldest_created_at_returned`
     (inclusive) and the same `since`;
   - deduplicate by event id across pages and authors, retaining the merged
     `served_by` relay provenance for each event;
   - stop when a page returns fewer than `limit` events, when a page adds no
     new event ids, or at `max_pages_per_author`; record which stop fired;
   - optionally, when `include_raw_events: true` was requested, ingest the
     verified `raw_events` into the local relay's volatile Following cache via
     `nostr_relay_cache_ingest` (keeping it separate from the allowlisted
     archive) and record cache freshness metadata (`cached_at`, relay
     completeness) in `coverage.json`;
   - when explicit `relays` are configured and the operator enables outbox
     expansion, pass `use_outbox: true` alongside `relays` so author NIP-65
     write relays are queried without dropping the base perimeter;
   - before writing item-level claims in `report.md`, hydrate any curated item
     flagged `content_truncated: true` or `tags_truncated: true` via
     `nostr_fetch_events(ids: [...], include_raw_events: true)` so caveats and
     specifications past the 4,000-character display cut are inspected
     (opaque binary/base64 payloads such as `kind:30443` MLS KeyPackages are
     exempt from full-body hydration).
5. Classify each followed pubkey's activity deterministically using the
   canonical kind-to-lane table so social chatter never crowds out shipped work
   or rare essays:
   - **Code / Artifact lane:** NIP-34 (`30617`, `30618`, `1617`–`1619`, `1621`,
     `1630`–`1633`), software releases & app catalogs (`30063`, `3063`, `32267`,
     `31990`), nsite/napplet manifests (`35128`, `35129`), MLS KeyPackages
     (`30443`), and curated relay sets (`30002`). Mark pubkeys with activity
     only here as `active (code-only)`, not `inactive`.
   - **Long-form lane:** NIP-23 (`30023`), Open Specs / wikis (`30817`,
     `30818`), and long-form video (`21`).
   - **Short-note lane:** `kind:1` notes and NIP-22 comments (`1111`) (keep raw
     counts in `coverage.json`, but exclude bare low-entropy chatter such as
     `"GM"` replies from synthesis slots).
   - **Other / Pointer lane:** metadata (`0`), contact/relay/mute lists (`3`,
     `10000`–`10051`), reactions (`7`), reposts (`6`, `16`), deletions (`5`),
     and app-data (`30078`). Reactions and reposts are pointers, not standalone
     textual evidence.
   Mark each followed pubkey `active`, `active (code-only)`, `inactive`, or
   `unresolved`. Report counts by kind.
   - *Optional deterministic D-region pre-filter:* project collected events to
     `{events: [{id, author, kind, created_at, content, title}], quota_per_author}`
     and run `lisp_eval` with `form_path: ~/.agents/skills/listening/filters/nostr.lisp`
     (or a `/tmp/*.lisp` scratch copy) to strip `30443`/reactions/deletions/chatter
     before P-region synthesis.
6. Synthesize `report.md` using **author-normalized analytical weighting**
   rather than social frequency or social proof:
   - **Equal author budget:** cap each followed pubkey at
     `synthesis_quota_per_author` (default 5) represented items in `report.md`
     regardless of raw posting volume.
   - **Inverse-frequency quiet-voice boost:** prioritize substantive items
     inversely to the author's `kind:1` posting volume in the window
     (`1 / log2(2 + kind1_count)`), so rare releases, essays, or critiques from
     quiet accounts surface above high-frequency streams.
   - **Zero social-proof ranking:** never rank items by likes (`kind:7`),
     reposts, zap totals, or reply volume. Rank by: (a) **artifact grounding**
     (signed `30618` commits/tags, repo/PR/advisory URLs, NIP drafts,
     measurements), (b) **non-redundancy** against reference digests (e.g.
     Nostr Compass), (c) **cross-lane tension or convergence** (e.g. direct
     engineering failure reports contradicting hype, or independent builders
     converging on the same spec), and (d) **fit to `trust_scope.topics`**.
   - **Client-tag calibration (optional):** if reporting `client` tags, count
     unique authors (never raw notes), separate builder self-dogfooding from
     third-party use, and state the opt-out/code-only/private-app blind spots.
7. Write `evidence-*.jsonl`, `coverage.json`, and the session archive, then run
   a deterministic `jq` D-gate before accepting the archive:
   - compute `coverage.json` `totals.curated_evidence_items` and
     `totals.max_items_per_author` directly from `evidence-*.jsonl` (never
     hand-type counts);
   - assert `evidence_rows == coverage.totals.curated_evidence_items ==
     (archive.items | length)` and `max_per_author <=
     synthesis_quota_per_author`;
   - validate `session-archive.json` against `session-archive.schema.json` and
     copy `sha256sum` receipts directly from terminal output.
   Label the corpus `partial` whenever a relay is unreadable, a page cap fired,
   or completeness cannot be shown.

## Bounds

- Read-only. No DMs, publishing, reactions, zaps, follow changes, or config
  changes.
- Cap concurrent relay queries at `max_concurrency` (default 5).
- Do not contact relays named inside events unless the operator explicitly
  enables outbox expansion.
- Stop a retrieval line after three consecutive identical tool failures and
  report the blocker.