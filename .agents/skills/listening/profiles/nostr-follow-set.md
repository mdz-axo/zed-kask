# Profile: Nostr follow set

**Kind:** `nostr_follow_set`

**Input config:** `population` (`operator_follows` when absent, or an explicit
NIP-51 follow-set list id), `relays` (optional), `window_hours` (default 24),
`max_pages_per_author` (default 10).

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
4. For each followed pubkey, call `nostr_fetch_events` with
   `authors: [pubkey]`, `limit: 100`, the exact `since`/`until`, and the
   configured relay perimeter. Use explicit `relays` only when the operator
   configured them; otherwise use the local + seed relays. Paginate:
   - request the next page with `until = oldest_created_at_returned`
     (inclusive) and the same `since`;
   - deduplicate by event id across pages and authors, retaining the merged
     `served_by` relay provenance for each event;
   - stop when a page returns fewer than `limit` events, when a page adds no
     new event ids, or at `max_pages_per_author`; record which stop fired.
5. Mark each followed pubkey active, inactive, or unresolved. Report counts by
   kind, including metadata, reactions, reposts, deletions, and app-data.
   Reactions and reposts are pointers, not standalone textual evidence.
6. Write `evidence-*.jsonl`, `coverage.json`, and the session archive. Label
   the corpus `partial` whenever a relay is unreadable, a page cap fired, or
   completeness cannot be shown.

## Bounds

- Read-only. No DMs, publishing, reactions, zaps, follow changes, or config
  changes.
- Do not contact relays named inside events unless the operator explicitly
  enables outbox expansion.
- Stop a retrieval line after three consecutive identical tool failures and
  report the blocker.