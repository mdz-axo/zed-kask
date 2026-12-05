# WoN JSON Schemas

Draft 2020-12 schemas for the six WoN content objects and the two transport
documents. They are protocol artifacts, not client implementation code; both
`won-interop-a` and `won-interop-b` validate generated content against them.

| Schema | Object |
|---|---|
| `condition.schema.json` | kind 39101 `content`, including the mandatory `git-nostr-v1` delivery profile |
| `offer.schema.json` | kind 39102 `content` |
| `commit.schema.json` | kind 4601 `content`, including the `pinned_events`/`archival_bundle` and inline/external `presigned_tx_set` alternatives |
| `submission.schema.json` | kind 39103 `content`, including the pinned repository commit and optional git bundle |
| `rubric-result.schema.json` | kind 4602 `content` |
| `escalation.schema.json` | kind 4603 `content` |
| `presigned-tx-set.schema.json` | plaintext document carried inline or referenced by `presigned_tx_set.uri`+sha256 |
| `archival-bundle.schema.json` | JSON array of the exact serialized Condition and Offer events |

The schemas enforce structure and closed v1 vocabularies. Cross-field rules
(deadline ordering, exact payout rows, signature validity, hash binding) are
checked by the clients, not by JSON Schema.
