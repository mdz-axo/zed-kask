---
name: speaking
description: "Compose a destination-specific publication from selected listening-archive items or outputs, preserve evidence links, show the exact payload, and honor each destination tool's approval policy, including autopublish where supported. Nostr uses the existing editor-signed article/note/highlight/list tools; Substack starts as a manual draft handoff. Listening never publishes."
audience: user
dependencies: []
---

# Speaking

## Initial and target condition

- **Initial condition:** the operator has selected items or outputs from a
  listening archive (or supplied equivalent material) and named one or more
  destinations. The archive is local evidence, not protocol truth. Speaking
  is the only skill that publishes; `listening` has no publish mode.
- **Target condition:** each destination has an exact, reviewable payload,
  the destination tool's approval policy is satisfied, the publication result
  is recorded in the archive's `publication.destinations`, and the archive
  still validates. A tool refusal publishes nothing. When `autopublish` is
  enabled for a supported tool, its standing user authorization replaces the
  interactive approval.

This is a `pko:Procedure`. Composition is a `pplan:Step`; each destination
is a separate tool execution and a separate `pko:ProcedureExecution`, with
approval following that destination tool's policy. Evidence links are
provenance, not proof that a claim is true.

## Reference models

Anchored to `pko:Procedure`, `pko:ProcedureExecution`, and `pplan:Step` (PKO 2.0.0), `session-archive.schema.json`, and the Nostr NIP publication tool contracts (NIP-01/NIP-23/NIP-51/NIP-84).

## Step types (D/P labelling)

| Step | Type | Oracle / critique |
|---|---|---|
| Archive read and validation | D | `session-archive.schema.json` via `jsonschema`; missing/invalid archive stops |
| Composition | P | Operator review; Observed / Inference / Proposal labels |
| Payload preview | D | Exact destination payload rendered before publication |
| Approval and publication | D | Existing editor-signed tool result: native approval when required, or autopublish when enabled for the tool |
| Archive write-back | D | `publication.destinations` updated; archive re-validates |

## When to Use

- Publish selected listening-archive items or outputs to Nostr.
- Prepare a manual Substack draft handoff from archive material.
- Record a publication destination and its result in the archive.
- **When NOT to use:** collecting sources (use `listening`), replying in a
  live conversation without an archive, unattended publishing outside a
  user-invoked session, or any destination the operator has not approved.

## Instructions

### 1. Load and validate the source archive

Read the current session's `session-archive.json` (or the archive the
operator names). Validate it with the named JSON Schema validator:

```bash
jsonschema -i session-archive.json .agents/skills/listening/session-archive.schema.json
```

Stop on a missing or invalid archive. If the session directory contains
`reader-handoff.jsonl`, treat its rows as candidate items and merge them
by id before composing; a handoff is a pointer, not protocol truth.
Select items by id; never invent an item, event id, URL, or hash. If an
item's protocol state matters, re-read it with the Nostr tools and treat
the archive as a pointer, not truth.

### 2. Compose per destination

Build the destination payload from the selected items:

- **Nostr note** (`nostr_publish_note`): text with evidence links.
- **Nostr article** (`nostr_publish_article`): title, slug, Markdown body,
  summary/hashtags, and evidence links.
- **Nostr highlight** (`nostr_publish_highlight`): `quoted_text`,
  `source_event_id`, `source_author`, optional `source_address` and
  `comment`.
- **Nostr list** (`nostr_publish_list`): the curation/bookmark set with
  its public entries; private entries stay encrypted and are never
  republished by default.
- **Substack** (manual handoff): a Markdown draft with title, body, and
  evidence links, written under the session's
  `substack-draft.md`. No browser automation, session replay, unofficial
  API, or auto-publish.

Preserve each item's `evidence_ref`, URL, author, timestamp, and content
hash in the draft. Label Observed, Inference, and Proposal distinctly.
Subscriber-delivered email is excluded unless the operator explicitly
selects it and confirms the rights to republish it.

### 3. Show the exact payload and destination

Before publication, show:

- the destination kind and its concrete target (relays, publication, or
  file path);
- the exact JSON arguments for a Nostr tool, or the exact Markdown for a
  Substack draft (note: `kask.nostr.autopublish` is editor-only and never
  delivered to MCP servers; when `autopublish` bypasses interactive
  approval at signing time, the editor appends NIP-32 delegation
  disclosure tags `["L", "kask.delegation"]` and
  `["l", "autopublish", "kask.delegation"]` to the signed event);
- the evidence links included and any item excluded, with the reason.

### 4. Publish through the destination tool's approval policy

Call the destination tool once per destination; do not add a skill-level
approval on top of the tool's policy.

- `nostr_publish_note` (including its media upload) and
  `nostr_publish_highlight` honor `kask.nostr.autopublish`: off shows the
  payload in the editor's native approval window; on publishes under the
  user's standing setting.
- `nostr_publish_article` and `nostr_publish_list` always require native
  approval, regardless of autopublish.
- A missing editor window when approval is required, or a denied approval,
  publishes nothing. Do not retry a denied payload with changed content
  without a new user request.
- Substack remains a manual draft handoff; this skill does not publish it.
- **Check → Act (bounded one-shot):** verify `jsonschema` exits 0 on the
  updated archive and record each destination's tool receipt. **Bound:** at
  most 1 publication attempt per destination; a denied approval, missing
  approval window, or schema failure stops immediately without retrying.

### 5. Write the result back to the archive

On an accepted Nostr publication, append to `publication.destinations`:

```json
{"kind": "nostr", "ref": "<event id or naddr>", "approved_at": "<RFC3339 or null>"}
```

Use the native approval time when a prompt occurred. When autopublish
supplied the standing authorization, use `null` and report that basis. Set
`publication.status` to `approved` when a payload is approved but not yet
accepted, and to `published` when at least one destination accepted.
For a Substack manual handoff, record
`{"kind": "substack", "ref": "manual-draft:<UTC date>", "approved_at": null}`
until the operator confirms the manual publication. Re-validate the
archive after the write.

### 6. Report

Report each destination, its approval or autopublish basis (including
whether editor-side NIP-32 `kask.delegation` / `autopublish` disclosure
applied), the accepted refs, the archive path, and any destination that
was skipped or refused. Stop at the operator's command.

## Constraints

- Speaking alone owns publication. Listening never acquires a publish
  mode, and no listening session calls a publish tool.
- Approval belongs to the destination tool, not a second skill-level gate.
  Autopublish is honored only where that tool supports it. No unattended
  publishing or automatic retries with changed content.
- Secrets stay in the OS keychain behind editor-side brokers. Settings
  and MCP children receive only non-secret configuration and
  `kask://credentials/...` references.
- No Substack browser automation, session replay, or unofficial API.
  Substack is a manual draft handoff.
- Subscriber-delivered email is not republished by default.
- No new MCP tool. Reuse `nostr_publish_article`, `nostr_publish_note`,
  `nostr_publish_highlight`, and `nostr_publish_list`.
- Nostr and wallet servers remain disabled on private threads.

## Regression corpus

- Missing or schema-invalid archive: stop; do not compose from memory.
- Autopublish off and no native approval: no publish call is made.
- Autopublish on for a note or highlight: no skill-level approval is added;
  the tool's result governs.
- Article or list with autopublish on: native approval is still required.
- A destination denied after preview: nothing is published and the
  archive records no destination.
- A payload changed after denial: no retry without a new user request.
- Subscriber-delivered email selected without explicit rights
  confirmation: excluded.
- Substack handoff: a draft file is written; no browser or network
  publish occurs.
- Archive write-back: `publication.destinations` gains exactly the
  approved refs and the archive re-validates.