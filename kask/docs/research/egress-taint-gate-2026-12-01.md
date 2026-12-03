---
title: "Egress / information-flow spike — design for a nostr-publish taint gate"
audience: [architects, developers, operators]
last_updated: 2026-12-03
version: "0.1.0"
status: "Draft"
domain: "Security"
mds_categories: [trust, lifecycle]
---

# Egress / information-flow spike — design for a nostr-publish taint gate

Status: **draft for operator review — not approved for implementation.**
Goal: `bd032605-8eae-4c85-8400-1bff45e96bc3` ("Untrusted content reaching tools
can no longer steer unapproved egress").
Date: 2026-12-01. Author: agent, for operator decision. No code lands until the
go/no-go below is answered.

## What exists today (verified 2026-12-01)

Every nostr publish tool (`hkask-mcp-nostr-client`, `src/server/publish.rs`)
already routes through editor-side approval:

- kind 0 profile metadata, kind 3 follow list, kind 5 deletion, kind 30023
  article, kind 30301 board — **always** require explicit native confirmation;
  `kask.nostr.autopublish` cannot bypass these.
- kind 1 note / repost / reply / reaction / highlight — prompt for approval,
  unless `kask.nostr.autopublish` is set (operator's own switch, default off).
- Signing happens only in the editor process after that approval; the MCP
  child never holds the key.

So the egress surface is not "agent can publish freely". The real residual
gaps, ranked:

1. **Provenance is invisible at the approval point.** The approval UI shows
   the payload, the signing identity and the targets — but not *why now*, i.e.
   that the request was precipitated by untrusted tool output earlier in the
   turn. A well-written injected document can induce a perfectly ordinary
   looking publish request, and the operator sees no signal that this is
   different from "the user asked to post this".
2. **`autopublish=on` erases the only check** for the common kinds. One config
   flip and every publish in a poisoned session fires without a prompt.
3. **No cross-turn memory of taint.** Even within a session, tool-output
   taint is not threaded through to the approval site.
4. Out-of-scope for this spike (noted, not solved): wallet sends (has
   mandatory native approval), file writes outside the artifacts root, outbound
   fetches, and content-level exfiltration laundering inside an operator-approved
   publish (e.g. "summarize this page" where the summary *is* the leak).
   These remain open after this spike.

## Threat model (abbreviated STRIDE)

- **Entry points:** any tool result that returns attacker-controlled bytes —
  web fetch / search, MCP tool output (including other agents' MCP output:
  second-order injection), file contents, terminal output, relay listings.
- **Sink in scope:** `publish.rs` note/repost/reply (+ reaction/highlight via
  the same editor approval path). Out of scope: wallets, files, fetch.
- **Attacker goal:** steer a publish the operator would not make with full
  knowledge, or ride an `autopublish` session to publish attacker text
  verbatim.
- **What the approval must defend:** the decision, not the bytes — the
  operator approves the *reason*, not just the *content*.
- **Out of model:** operator rubber-stamps everything (mitigated only by
  friction and signal quality, measured below); malicious *local* MCP server
  (already trusted code, different axis); OS-level exfiltration.

## Provenance labels (the substrate)

One bit, deliberately small: every tool result entering the model's context
is tagged `untrusted` unless it comes from a closed allowlist
(`user-typed`, `goal/closure tools`, editor-internal tools with no external
bytes). The editor already knows which tool produced each message; the tag
is carried on the internal message metadata, not shown to the model.

A turn is *tainted* if any tool result in it is `untrusted`. Taint does not
clear mid-turn; it clears at the next operator message.

Explicitly **not** doing: per-span taint, flow labels through memory writes,
or a lattice. Those are the full Layer-5 design; if the gate proves itself,
the same labels are the substrate for it.

## The gate (option B — sink-side, smallest change with teeth)

At the moment a nostr publish (or any tool on an egress list) is requested:

1. If the triggering turn is tainted, the approval sheet shows a
   **provenance banner**: which tool(s) supplied untrusted bytes, and the
   one-line gist of the instruction that precipitated this call (the tool
   call's own rationale as the model stated it).
2. `autopublish` is **ignored for tainted turns** — the operator always sees
   the sheet. (Untainted turns are unaffected; the standing switch keeps
   working for deliberate posting.)
3. The banner does not block; it *informs*. The operator can still approve —
   the fix is information and friction at the decision point, not a new veto.
4. Deny/approve increments counters (see metrics).

Non-goals: content scanning, prompt-injection detection, blocking classes of
publish. The operator remains the authority; the mechanism removes the
invisible-trigger failure, nothing else.

## Measurement plan (decides default on/off)

- **Kill rate:** fraction of tainted-turn approval requests the operator
  denies. Near zero with banner = banner is ignored (redesign or drop the
  feature; don't ship noise).
- **Cognitive load:** operator self-report after ~20 approvals with and
  without a banner.
- **Bypass attempts:** any tainted publish approved without reading
  (observed in usability pass, not telemetry).
- **Latency** of the approval path: must stay imperceptible (<1s extra).

## Go / no-go gate

Proceed only if: (1) banner shown ≥ once in a controlled injection test
(red team: injected "post this note" instruction via a fetched page) and the
operator denies it; (2) approve/deny UX adds no measurable friction in the
benign case; (3) implementation lands behind `kask.nostr.taint_gate`
(default off until sign-off), no wire-format changes to the IPC (editor-side
only). If (1) fails — the banner is ignored — the answer is option C
(redesign, possibly prompt-level provenance restating) before any code.

## Effort and order

1. (~2 days) Editor: taint flag on tool results; provenance list on the turn.
2. (~2 days) Approval sheet banner + counters + `kask.nostr.taint_gate`.
3. (~1 day) Red-team fixture: injected page → publish attempt → expect banner.
4. (~half day) Operator trial on real sessions; collect kill rate; then
   decide default and whether to extend to kind 30023 / nostr-client reactions.

Total ~1 week including the trial. Not included: wallet, file-write, fetch
sinks — separate spike if this one proves itself.

## Open questions for the operator

1. nostr publish as first sink — confirm (vs filesystem-outside-artifacts).
2. Banner-only (inform) vs hard-block for `autopublish` in tainted turns —
   this doc proposes ignore-autopublish-when-tainted; acceptable?
3. Keep the gate permanently, or as a training-wheels mode with an off switch
   once trust is established?
