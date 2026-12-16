---
title: "Nostr Kanban Multi-Author Sync — Proposed Phase 2"
audience: [architects, developers, operators, agents]
last_updated: 2026-12-16
version: "1.0.0"
status: "Proposed"
domain: "Nostr / Kata-Kanban integration"
mds_categories: [domain, composition, trust, lifecycle]
---

# Nostr Kanban Multi-Author Sync — Proposed Phase 2

**This is a plan only for Phase 2. Implementation is not yet authorized.**
Phase 1 is implemented and its current behavior is documented in the
kata-kanban and Nostr-client references. The diagram below is conceptual
future state, not an implementation record.

## Implemented Phase 1 boundary

The implemented surface is deliberately narrower than the original design:

- `hkask-mcp-kata-kanban` remains offline. It exports and imports NIP-100
  through `kanban_board_export_nip100` and `kanban_board_import_nip100`.
- `hkask-mcp-nostr-client` publishes one signed Board or Card event through
  `nostr_publish_kanban`. There is no `nostr_fetch_kanban_board` tool.
- The panel transports exported event JSON through the operator clipboard for
  signing/publication and imports the returned event bundle through
  `kanban_board_import_nip100`.
- Imported boards are `ReadOnlyMirror` records. The service seam refuses task
  and board mutations, and `kanban_task_claim_next` skips them.
- Local-default boards, `Algedonic review`, verification-gated boards,
  canonical goal citations, reserved tasks, and local-path deliverables are
  excluded by the codec/leak gate.

The resulting architecture keeps relay I/O and signing outside the local
kanban server:

The implemented topology is diagrammed in the current
[`kata-kanban` reference](../reference/mcp-servers/kata-kanban.md).

## Phase 2 scope

```mermaid
flowchart TD
    A[Phase 1 signed Board/Card events] --> B[Maintainer authorization]
    B --> C[Local governance firewall]
    C --> D[Multiplexed single-REQ watcher]
    C --> E[NIP-34 tracker cards]
```

Phase 2 is admissible only after Phase 1 has settled in live use and the
operator explicitly authorizes a new implementation slice.

### 2A — Maintainer authorization and local governance firewall

- Pull `30302` updates only from `{board_creator} ∪ maintainers`.
- Verify BIP-340 signatures and the board `#a` coordinate before mapping any
  remote field.
- Resolve concurrent edits deterministically by `(created_at, id)` while
  preserving local ownership and operation history.
- Demote a remote `s: Done` move on a verification-gated board to `Review`
  with `awaiting_local_verification`; a relay event must never satisfy
  `done_requires_verification`.
- Never overwrite `reserved: true` operator tasks or canonical goal citations.

### 2B — Multiplexed single-`REQ` live watcher

Use one shared `REQ` per relay and multiplex board/card interests through it.
This respects strfry's 20-subscription cap and surfaces an un-keyed `NOTICE`
as an explicit refusal instead of silently dropping updates.[^strfry]

### 2C — NIP-34 ↔ NIP-100 tracker cards

Render `30302` tracker cards (`k: 1621` or `k: 1617`) linked to the
`hkask-git-nostr` issue/patch lifecycle. Tracker status remains untrusted
remote input and cannot bypass the local governance firewall.

## Required values and security tests

- **Co-research test:** synchronization must deepen the PI's seat; it must not
  automate acceptance of remote work.
- **Values test:** explicit public sharing is permitted; streaming ephemeral
  internal agent chatter to permanent public relays is prohibited.
- **Custody:** neither MCP server may link `hkask-nostr-signer` or hold secret
  keys.
- **Untrusted content:** all fetched Board, Card, and comment fields carry the
  `content_trust` untrusted-data boundary.
- **Privacy:** local-default boards, `Algedonic review`, canonical goals,
  local-path deliverables, and privacy-marked thread content are never
  published.
- **Permanent disclosure:** deleting a local public board copy does not delete
  already-published relay events; any NIP-09 request is best-effort and
  separately disclosed.

## Verification required before implementation can be accepted

1. Custody pins prove both MCP servers remain free of the signer dependency,
   while `kask_bridge` links it as the positive control.
2. Codec, relay, signing, and panel tests cover maintainer filtering, replayed
   events, concurrent edits, verification demotion, reserved-task refusal,
   local-path stripping, and read-only mirror behavior.
3. A fake relay exercises multiplexed subscription limits and `NOTICE`
   surfacing; no live relay is required for the regression suite.
4. `bash kask/scripts/check-mcp-servers.sh`,
   `check-mcp-registration.sh`, and `check-mcp-tool-tests.sh` pass.
5. A separate live-interop check uses a throwaway key and explicitly
   authorized relay before any production claim is made.

## References

- Kanbanstr. (2026). *NIP-100: Kanban Boards*. Community draft for
  `kind: 30301` Board and `kind: 30302` Card.
  https://github.com/vivganes/kanbanstr/blob/main/NIP-100.md
- Nostr Protocol. *NIP-22: Comments* (`kind: 1111`) and *NIP-34: Git Stuff*.
  https://github.com/nostr-protocol/nips

[^strfry]: strfry's 20-subscription limit and silent `REQ` refusal were
    observed during the 2026-11-28 protocol review; the implementation
    requirement is one multiplexed subscription per relay and visible
    `NOTICE` handling.