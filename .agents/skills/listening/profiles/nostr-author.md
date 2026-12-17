# Profile: Nostr author

**Kind:** `nostr_author`

**Input config:** `relays` (optional), `window_hours` (default 24),
`max_pages_per_author` (default 10), and the post's `config.population` or an
explicit author list supplied by the operator.

## Procedure

1. Resolve each author to a pubkey. If the operator supplied an npub, decode
   it with `nostr_decode`; if a NIP-05 identifier, resolve and verify it with
   `nostr_profile` (`verify_nip05: true`) before collection. Record the
   resolution evidence. Never infer identity from a display name alone.
2. Fix the UTC window `[end - window_hours, end]` and record both bounds.
   Collect per author with `nostr_fetch_events` (`authors: [pubkey]`,
   `limit: 100`, exact `since`/`until`) over the configured relay perimeter.
   Paginate:
   - request the next page with `until = oldest_created_at_returned`
     (inclusive) and the same `since`;
   - deduplicate by event id across pages and authors, retaining the merged
     `served_by` relay provenance;
   - stop when a page returns fewer than `limit` events, when a page adds no
     new event ids, or at `max_pages_per_author`; record which stop fired.
3. Record per-author and per-kind counts, relay states, and gaps. Long-form
   bodies may be truncated by the tool; record the event id and title/summary
   and mark full-text coverage as unavailable rather than implying it.
4. Write `evidence-*.jsonl`, `coverage.json`, and the session archive. Label
   the corpus `partial` whenever a relay is unreadable, a page cap fired, or
   completeness cannot be shown.

## Bounds

- Read-only. No DMs, publishing, reactions, zaps, follow changes, or config
  changes.
- Do not infer identity from display names alone. A pubkey is linked to a
  person only through recorded cross-links or operator confirmation.
- Stop a retrieval line after three consecutive identical tool failures and
  report the blocker.