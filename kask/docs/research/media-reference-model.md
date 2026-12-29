---
title: "Media Reference Model — a quilted transcript-linked media, provenance, and gallery curation graph"
audience: [developers, architects, operators, agents]
last_updated: 2026-12-29
version: "1.0.0"
status: "Active"
domain: "Composition / Research Media & Gallery Curation"
mds_categories: [domain, composition, trust, lifecycle]
---

# Media reference model (quilted transcript-linked media & provenance graph)

This document synthesizes the external reference models, interchange standards, and consent boundaries that `hkask-mcp-media` (81 pinned tools) and `transcript-reel` stitch together into a non-destructive research-media environment. Creative image/video/TTS generation is retired; every tool in this server serves **research evidence, non-destructive annotation, and provenance-preserving export**.

**Provenance.** Authored 2026-12-27 under operator ruling R2 (Code Simplification Ratchet Cycle 12, Open Questions card `2368897b-9b85-4799-8338-8c1a864a8728`). Every authority, DOI, and tool family below is verified against `.agents/skills/transcript-reel/SKILL.md` and `kask/docs/reference/mcp-servers/media.md`; no citation is fabricated. The accepted 2026-12-27 revision is indexed in sealed `zk-ref-open` run `c7372037…`; this edited working-tree revision is a post-seal delta and must be re-synced before release.

---

## 1. The Quilted Media Graph

```mermaid
flowchart TD
    subgraph SegA [Segment A — Transcript-Linked Media: Reduct.video + Berthouzoz et al. 2012]
        A1[Capture / Ingest\nrecord_and_transcribe, transcribe_and_store,\nvideo_fetch, audio_capture] --> A2[Immutable Source TranscriptBundle\nWord-level timings never mutated]
        A2 --> A3[Model & Researcher Layers educt_*\nparagraph, speaker, correction, realignment,\nhighlight, annotation highlight/strike]
        A3 --> A4[Deterministic Composition\neduct_locate → educt_edl_from_highlights → educt_render_edl\nSingle source-timeline ffmpeg graph]
    end

    subgraph SegB [Segment B — Provenance & Open Interchange: MovieLabs OMC + OTIO + W3C]
        B1[educt_export\nSRT, WebVTT, highlights/review CSV, corpus_text,\nW3C Web Annotation JSON, OpenTimelineIO otio]
        B2[MovieLabs OMC omc:Provenance\nCreation graph & transcript-render origin on gallery assets]
    end

    subgraph SegC [Segment C — Time-Keyed Visual/Audio Layers & Tier-1 Redaction]
        C1[layers_store & layers_transcript\nshot, semantic, object, ocr, audio_event, researcher, edl\nffprobe-anchored source-PTS seconds]
        C2[layers_render_redactions\nApproved researcher boxes: blur/pixelate/black/delogo\nPublishes new durable gallery asset]
    end

    subgraph SegD [Segment D — Gallery Curation & Explicit Biometric Consent]
        D1[Gallery Store gallery_*\nread-only / copy-on-write / destructive policy modes\nalbums, timeline, researcher annotations, semantic/tag search]
        D2[Biometric Boundaries face_* & voice_*\nFaces opt-in; voice_enroll explicit 1-60s range\nCAM++ voice_identify suggest-only; explicit voice_prune]
    end

    A4 --> B1 & B2
    A4 --> D1
    C1 --> C2 --> D1
    D1 <--> D2
```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-REF-MEDIA-001
verified_date: 2026-12-27
verified_against: kask/mcp-servers/hkask-mcp-media/src/hkask_mcp_media.rs; kask/crates/hkask-media/src/hkask_media.rs
status: VERIFIED
-->

---

## 2. Segment Authority Table

| Segment | Published Authorities / Standards | `onto_anchor` Identity | Server Tool Families (`hkask-mcp-media`) |
|---|---|---|---|
| **A. Transcript-Linked Media & EDL** | Reduct.video transcript-linked-media discipline (operator ruling 2026-09-25); Berthouzoz, Li & Agrawala (2012), `doi:10.1145/2185520.2185563` (text-based video editing) | `derived:transcript_linked_media`, `derived:edit_decision_list` | `transcribe_{bundle,and_store}`, `record_and_transcribe`, `educt_{store,get,list,delete,search}_transcript*`, `educt_{paragraph,speaker,correction,highlight}_pass`, `educt_{apply_corrections,realign_transcript,retranscribe_section,locate,edl_from_highlights,render_edl}`, `educt_annotation_*` |
| **B. Provenance & Interchange Exports** | MovieLabs Ontology for Media Creation (OMC, `omc:Provenance`); OpenTimelineIO (OTIO); W3C Web Annotation Data Model; SRT & WebVTT | `omc:Provenance` | `educt_export` (`srt`, `webvtt`, `highlights_csv`, `review_csv`, `corpus_text`, `web_annotation`, `otio`), `gallery_asset_detail`, `gallery_lineage` |
| **C. Time-Keyed Media Layers & Redaction** | ffprobe source-PTS timeline anchoring; non-destructive Tier-1 cover redaction (`blur`, `pixelate`, `black`, `delogo`) | — | `layers_store`, `layers_transcript`, `layers_render_redactions`, `video_{info,clip,concat,extract_frames,caption,add_caption,to_gif,fetch}`, `audio_{capture,trim,concat}` |
| **D. Gallery & Consent-Gated Biometrics** | Policy-mode immutability (`read-only` default, `copy-on-write`, `destructive`); explicit biometric enrollment & suggest-only speaker matching (CAM++ embeddings) | — | `gallery_*`, `face_{validate,register,list,remove,scan_folder}`, `voice_{enroll,identify,list,remove,prune}`, `describe_image`, `image_create_collage`, `media_fetch_image`, `job_*`, `model_*`, `youtube_search` |

---

## 3. Non-Destructive & D/P Invariants

1. **Immutable Source Words & Media:** Source recordings and `TranscriptBundle` word timings are never mutated in place. Corrections, speakers, highlights, strikes, realignments, and redactions are stored as database layers; renders publish new durable gallery assets.
2. **D/P Separation:** Model passes (`educt_{paragraph,speaker,correction,highlight}_pass`, `gallery_analyze`, `video_caption`, `voice_identify`) are **P** (suggest-only, carrying model + prompt-template provenance). Layer validation, `educt_locate`, `educt_edl_from_highlights`, `educt_render_edl`, `layers_render_redactions`, and `educt_export` are **D**.
3. **Explicit Biometric Consent:** Face detection is excluded from default `gallery_analyze`/`gallery_refresh` unless explicitly requested; `voice_enroll` requires an explicitly authorized speaker name over a bounded 1–60s source-word range; `voice_identify` is suggest-only; `voice_remove`/`voice_prune` cascade-clean derived identification layers.
4. **Single `InferencePort` Split:** Vision/chat/embed calls route over IPC to Zed's `LanguageModelRegistry`, while STT runs child-local via `MediaRouter`.

---

## 4. Verification Oracles

| Layer | Oracle / Artifact | What It Pins |
|---|---|---|
| **Surface & Schema Pins** | `tool_surface_is_exactly_81_registered_tools` (`src/tool_surface_tests.rs:16-21`), `tool_names_match_live_router`, `src/ontology.rs` (`dual_axis_annotate!`) | Exact 81-tool surface, closed schemas, and P5.4 dual-axis ontology coverage. |
| **Skill & Export Checks** | `.agents/skills/transcript-reel/SKILL.md` convergence gate + `educt_locate` quote resolution | Every quoted passage resolves deterministically to immutable source timings. |

---

## 5. Open Gaps & Maintenance Rules

- **`zk-ref-open` Sync:** The accepted revision is in sealed run `c7372037…`. Re-run `zk-ref-open-sync` after this edit, verify the new seal, and do not infer remote publication from local materialization.
- **Surface Alignment:** The built server surface is documented in [`reference/mcp-servers/media.md`](../reference/mcp-servers/media.md).
