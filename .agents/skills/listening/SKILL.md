---
name: listening
description: "Rotate through operator-authorized listening posts (Nostr follow sets and authors, Brainstorm web-of-trust, Substack RSS, newsletter email, generic RSS/web, and authorized offline chats) and produce an evidence-linked session archive. Read-only: no publishing, reactions, zaps, follow changes, payments, or configuration changes."
audience: user
dependencies: [therapy, eureka-cycle, product-manager, create-skill]
---

# Listening

**Initial condition:** the operator has a `kask.listening_posts` registry in
settings and starts a bounded listening session. The registry is operator
policy: each post names a source kind, domain, trust scope, rotation policy,
and auth reference. Secrets are never in settings; `auth.credential_ref` is a
`kask://credentials/...` pointer into the OS keychain.

**Target condition:** one bounded session selects one enabled post (or the
operator's explicit choice), runs its source profile, writes evidence and a
coverage manifest, and produces a session archive that records sources,
window, items, processing steps, outputs, and gaps. The operator can inspect
what was heard and route selected items to the `speaking` skill. No network
write, payment, follow change, or configuration change occurs.

This is a `pko:Procedure`. The registry is operator policy; the session is a
`pko:ProcedureExecution`; each source profile is a `pplan:Step` with its own
verification. Evidence pointers are provenance, not proof that a claim is
true.

## Reference models

Anchored to `pko:Procedure`, `pko:ProcedureExecution`, and `pplan:Step` (PKO 2.0.0) plus `listening-posts.schema.json` and `session-archive.schema.json` (project-local operator schemas), and `kask/docs/research/distributed-causal-network-reference-models.md` (Easley & Kleinberg 2010 — link analysis, triadic closure, and information-cascade separation for `nostr_wot`).

## Step types (D/P labelling)

| Step | Type | Oracle / critique |
|---|---|---|
| Registry read and validation | D | `kask.listening_posts` parses against `listening-posts.schema.json`; missing/empty registry stops |
| Post selection | D | Enabled + cadence due + weight/last-heard ordering; operator override |
| Source collection | D | Per-source receipts, coverage manifest, dedup by source id |
| Archive write | D | `session-archive.schema.json`, SHA-256 hashes, evidence pointers |
| Interpretation and routing | P | Operator review; Observed / Inference / Proposal labels |

## When to Use

- Run a bounded listening session over one or more operator-authorized posts.
- Rotate through enabled posts by weight and least-recently-heard order.
- Produce an evidence-linked archive for later reading, graph construction, or
  speaking.
- Run an authorized offline conversation copy through the `offline_chat`
  source profile (the former standalone listen skill's contract, preserved
  here).
- **When NOT to use:** publishing or replying (use `speaking`), or unattended
  background collection.

## Instructions

### 1. Load and validate the registry

Read the effective `kask.listening_posts` settings. If the section is absent
or `posts` is empty, stop and ask the operator to add a post in Settings >
Kask > Listening Posts. Extract the object and validate it against
`listening-posts.schema.json` with the named JSON Schema validator
(`jsonschema` 4.19.2, draft 2020-12):

```bash
jq '."kask.listening_posts" // empty' <effective-settings.json> > "$RUN/listening-posts.json"
jsonschema -i "$RUN/listening-posts.json" .agents/skills/listening/listening-posts.schema.json
```

`jq empty` proves JSON syntax only; the `jsonschema` exit is the schema
oracle. Reject duplicate ids and unknown kinds. Never read a secret from
settings; `auth.credential_ref` is a pointer only.

### 2. Select one post

- If the operator named a post, use it. A post whose kind has no implemented
  profile is not selectable; report it as gated.
- Otherwise filter to `enabled` posts whose cadence is due: `hourly` after one
  hour, `daily` after 24 hours, `weekly` after seven days, and `manual` only
  when explicitly selected. Sort by `rotation.weight` descending, then runtime
  `last_listened_at` ascending (never-heard first), then `id` ascending as the
  deterministic tie-break, and select the first.
- Runtime state lives at `{data_dir}/mcp/listening/state.json`, where
  `data_dir` is the effective `kask.data_dir`. Its shape is
  `{"version": 1, "posts": {"<id>": {"last_listened_at": "<RFC3339>",
  "cursor": <profile-owned>, "last_error": "<string or null>"}}}`.
  It holds `last_listened_at`, cursors, and per-post errors. It is not
  settings, and it is never written into `kask.listening_posts`.

### 3. Dispatch to the source profile

Run the profile for the post's `kind`:

| Kind | Profile |
|---|---|
| `nostr_follow_set` | `profiles/nostr-follow-set.md` |
| `nostr_author` | `profiles/nostr-author.md` |
| `nostr_wot` | `profiles/nostr-wot.md` (requires explicit operator-selected `observer`; disabled otherwise) |
| `substack_rss` | `profiles/substack-rss.md` (D-region via `hkask-listen rss`) |
| `rss` | `profiles/rss.md` (D-region via `hkask-listen rss`) |
| `github_follows` | `profiles/github-follows.md` (D-region via `hkask-listen github-follows`) |
| `huggingface_follows` | `profiles/huggingface-follows.md` (D-region via `hkask-listen huggingface-follows`) |
| `newsletter_email` | Gated — no profile; requires the mailbox provider/scope decision (t12) |
| `web` | Gated — no profile yet; do not dispatch |
| `offline_chat` | `profiles/offline-chat.md` (authorized offline copy; explicit operator selection only) |

Each profile returns items with source ids, timestamps, evidence pointers,
and a coverage/gap record. A profile failure is recorded against the post;
it is not silently skipped. The `offline_chat` profile keeps its own approval
gate, immutable copy, evidence map, manual reply drafts, and prohibition on
live-client access, decryption, and sending; it never runs as an unattended
rotation and is selected only on explicit operator action.

### 4. Write the session archive

Write under the effective artifacts directory's `nostr-listening/<UTC run>/`
tree. This is the registered user-research exception to the producer-named
layout (`kask/docs/architecture/standardized-artifact-storage.md` §2); the
Nostr panel writes `reader-handoff.jsonl` under the same root
(`crates/nostr_panel/src/reader.rs:358-379`):

- `evidence-*.jsonl` — one JSON object per item with source id, kind, author,
  timestamp, evidence pointer, and text/excerpt.
- `coverage.json` — window, posts, per-source counts, relay/feed states,
  duplicates, and gaps.
- `report.md` — Observed / Inference / Proposal sections.
- `session-archive.json` — the record defined by
  `session-archive.schema.json`, including processing steps and output hashes.

If the session directory contains `reader-handoff.jsonl` (reader items and
highlights saved from the Nostr panel), merge its items into `items`,
deduplicating by id, and record the file as an output of type
`reader-handoff` with its SHA-256. A handoff is a pointer to protocol
events, never a new source of protocol truth.

Hash every artifact with SHA-256 (`sha256sum`). Validate the archive with the
named JSON Schema validator before reporting it:

```bash
jsonschema -i session-archive.json .agents/skills/listening/session-archive.schema.json
```

Never claim complete coverage from a sample.

### 5. Update runtime state, check, and report

**Check → Act (bounded):** verify `jsonschema` exits 0 on `session-archive.json`
and every artifact carries a SHA-256 hash. On a failed source profile or schema
error, repair or skip that profile at most once (**bound:** max 1 retry per
post, max 5 posts per session unless the operator specifies a different cap),
record any gaps, and stop rather than inventing items.

Update `last_listened_at` and any cursor in
`{data_dir}/mcp/listening/state.json`. Report the selected post, item counts,
coverage, gaps, and archive path. Stop at the session bound or on operator
command.

## Constraints

- Read-only: no publishing, reactions, zaps, follow changes, payments,
  configuration changes, DMs, or key access.
- No unattended background rotation. A session starts and stops on operator
  action.
- Nostr and wallet servers remain disabled on private threads.
- No automated Substack crawling/scraping. Use RSS or mailbox delivery;
  browser use is manual handoff only.
- Subscriber-delivered email is for the operator's use; do not republish it by
  default.
- The `offline_chat` profile never accesses a live client, decrypts, retrieves
  attachments, or sends. It reads only the sealed offline copy it creates
  under its approval gate; Compose reply produces a copyable draft only.
- Every item carries a source id and evidence pointer. Inferred relationships
  are labeled separately from observed ones.
- No automatic memory ingestion from a listening session.

## Regression corpus

- Missing/empty registry: stop and ask; do not invent a source.
- Duplicate post ids: reject the registry.
- A post with `auth.mode: none` and a `credential_ref`: reject the post.
- A `nostr_wot` post with no observer/perspective: keep it disabled until the
  operator selects one.
- A Substack post with `kind: substack_rss` and no `feed_url`: reject the post.
- A Substack feed that fails discovery/test: keep the post disabled for
  rotation, record the failure in runtime state, and report it; never
  substitute a scraped HTML page for the feed.
- A newsletter post with no `credential_ref`: reject the post.
- A post whose kind has no implemented profile: report it as gated and do not
  dispatch; never follow a dangling profile reference.
- A registry that fails `jsonschema` validation: stop and report the
  validator's errors; do not run a session from an invalid registry.
- A session that cannot reach its source: record the failure and stop; never
  report an empty result as complete coverage.
- A `reader-handoff.jsonl` item whose event id is not in the session's
  evidence: keep it as a handoff pointer, label it unverified, and do not
  present it as collected evidence.
