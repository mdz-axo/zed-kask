# Direct-model-edit paper/model watch (operator-triggered)

Cadence: **operator-triggered, monthly and at each new commissioning**.
This is a research-server workflow, not `listen`: `listen` rotates
operator-authorized listening posts for offline conversation copies and is
not the arXiv/model-release channel.

## Scope and exact queries

Run one bounded research run per watch. The queries below are the exact
set; a query may be refined only when the refinement is recorded in the
run note.

1. `direct model editing OR knowledge editing OR model editing`
2. `weight-space programming`
3. `locate-then-edit OR ROME OR MEMIT`
4. `task vector OR task arithmetic`
5. `knowledge neuron OR neuron-level editing`
6. `LoRA editing OR quantized model editing`
7. `ternary weight network OR 1.58-bit LLM OR BitNet`
8. `evolutionary OR LLM-driven weight search`
9. `GGUF adapter OR llama.cpp LoRA`
10. Model/release watch: the official model pages for the current panel
    (Nanbeige, Gemma, Qwen, Mistral, Inkling, Bonsai) and their commit
    histories for the nine-month recency gate.

## Providers and bounds

- `begin_research_run(question)` first; every search/extraction carries the
  `run_id`.
- Academic discovery first: `openalex`, `arxiv`, `semantic_scholar`;
  general discovery second (`web_search` with RRF, or `news` for release
  announcements). At most **12 searches**.
- Secondary curated radar: `Boom5426/Awesome-Weight-Space-Programming`
  (`docs/wsp-evidence.md`, 5-field audit schema: *Reported outcome /
  Comparisons / Old capability / Transfer / Evidence boundary*) may be
  checked for discovery, but every shortlisted entry must still be
  resolved directly via `resolve_paper` before any KB ingestion.
- Extract only load-bearing hits, at most **20 `web_extract`** calls;
  resolve at most **12** shortlisted papers with `resolve_paper`.
- Annotate source verification states, then `finish_research_run`. A
  source is `verified` only when the server recorded it under this run.

## Deduplication and storage

- Deduplicate by canonical URL/DOI/arXiv id against
  `references/perturbation-kb-sources.json`, the existing assessment
  references (`native-lora-capture`, `rle-burn`, `rustingstrata`,
  `uniadapt`, `ibke`, `ternary-editing`) and the current model panel.
- Store run ids, query log, candidate notes and typed citations under
  `~/Documents/zk-data/skills/direct-model-edit/watch/YYYY-MM-DD/`.
  Keep the raw run manifest, the dedupe decision per candidate, and the
  source-verification annotation.
- A candidate that changes a method, gate, geometry, or model-eligibility
  decision enters as a **skill-maintenance proposal**. It does not edit a
  reference or the skill silently. The proposal names the falsifier that
  would reopen or reject the change and the affected D/P step.

## Model-recency gate

Before any model is used, re-check the official release or substantive
update against the nine-month cutoff. Use official `createdAt` and commit
history; `lastModified` is refresh evidence only when the commit/vendor
note shows a model update. A third-party quantizer timestamp is not a
refresh. A base→post-trained pair needs both revisions and vendor-stated
lineage. Record the decision in the dated model-panel reference.

## Handoff

`skill-maintenance` receives the candidate, run id, typed citations,
dedupe result, proposed provenance line, and the exact text/gate/model
row to change. Operator rulings are requested for any coarse ontology
anchor that becomes load-bearing (`weight space programming`,
`knowledge neuron`, `information bottleneck`, `mixture of experts`,
`lifelong model editing`, `ternary weight network`).
