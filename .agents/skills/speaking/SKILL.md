---
name: speaking
description: "Compose a destination-specific publication from selected listening-archive items or outputs, preserve evidence links, show the exact payload, and require native approval per destination. Nostr uses the existing editor-signed article/note/highlight/list tools; Substack starts as a manual draft handoff. Listening never publishes."
audience: user
dependencies: []
---

# Speaking

**Initial condition:** the operator has selected items or outputs from a
listening archive (or supplied equivalent material) and named one or more
destinations. The archive is local evidence, not protocol truth. Speaking
is the only skill that publishes; `listening` has no publish mode.

**Target condition:** each destination has an exact, reviewable payload,
the operator approved that destination natively, the publication result
is recorded in the archive's `publication.destinations`, and the archive
still validates. A denied or unavailable approval publishes nothing.

This is a `pko:Procedure`. Composition is a `pplan:Step`; each destination
is a separate approval and a separate `pko:ProcedureExecution`. Evidence
links are provenance, not proof that a claim is true.

## Step types (D/P labelling)

| Step | Type | Oracle / critique |
|---|---|---|
| Archive read and validation | D | `session-archive.schema.json` via `jsonschema`; missing/invalid archive stops |
| Composition | P | Operator review; Observed / Inference / Proposal labels |
| Payload preview | D | Exact destination payload rendered before approval |
| Approval and publication | D | Native editor approval per destination; existing editor-signed tools |
| Archive write-back | D | `publication.destinations` updated; archive re-validates |

## When to Use

- Publish selected listening-archive items or outputs to Nostr.
- Prepare a manual Substack draft handoff from archive material.
- Record a publication destination and its approval in the archive.
- **When NOT to use:** collecting sources (use `listening`), replying in a
  live conversation without an archive, unattended/automatic publishing,
  or any destination the operator has not approved.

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

Before any approval, show:

- the destination kind and its concrete target (relays, publication, or
  file path);
- the exact JSON arguments for a Nostr tool, or the exact Markdown for a
  Substack draft;
- the evidence links included and any item excluded, with the reason.

### 4. Require native approval per destination

Each destination is a separate approval. Use the existing editor-signed
tools; the editor shows the payload and the operator approves or denies.
No approval means no publication. Never batch destinations under one
approval, never retry a denied destination with a changed payload without
fresh approval, and never enable autopublish.

### 5. Write the result back to the archive

On an accepted Nostr publication, append to `publication.destinations`:

```json
{"kind": "nostr", "ref": "<event id or naddr>", "approved_at": "<RFC3339>"}
```

Set `publication.status` to `approved` when a payload is approved but not
yet accepted, and to `published` when at least one destination accepted.
For a Substack manual handoff, record
`{"kind": "substack", "ref": "manual-draft:<UTC date>", "approved_at": null}`
until the operator confirms the manual publication. Re-validate the
archive after the write.

### 6. Report

Report each destination, its approval state, the accepted refs, the
archive path, and any destination that was skipped or refused. Stop at
the operator's command.

## Constraints

- Speaking alone owns publication. Listening never acquires a publish
  mode, and no listening session calls a publish tool.
- Native approval is per destination and per payload. No autopublish, no
  unattended publishing, no automatic retries with changed content.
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
- No native approval: no publish call is made.
- A destination denied after preview: nothing is published and the
  archive records no destination.
- A payload changed after approval: fresh approval is required.
- Subscriber-delivered email selected without explicit rights
  confirmation: excluded.
- Substack handoff: a draft file is written; no browser or network
  publish occurs.
- Archive write-back: `publication.destinations` gains exactly the
  approved refs and the archive re-validates.