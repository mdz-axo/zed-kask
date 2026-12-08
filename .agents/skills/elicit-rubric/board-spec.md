# elicit-rubric draft-board specification

Companion to `SKILL.md`. Board creation requires separate explicit approval.

## Draft-board construction rules (only after separate approval)

- One board is a **draft pack**, not an assessment. Columns represent
  criterion authoring/review state only.
- A reserved manifest card carries the pack, `domain_profile_ref`, decision
  rule, and validation status as structured JSON in its description.
- One card per criterion carries the typed criterion payload, including
  `source_refs`, `confirmed_by`, `rationale_guidance`, and the elicitation
  provenance fields. Labels such as `class:gate`, `class:disqualifier`,
  `class:quality`, and `authority:*` are display conventions, not
  enforcement.
- `done_requires_verification` may be set, but Done then means "criterion
  reviewed," never "deliverable satisfies criterion."
- Unknowns are explicit cards/fields. The skill must not fill them with
  plausible model-generated content.
- Optional probes are recorded as probes, with their acceptance/rejection and
  negative-transfer result; they are not presented as framework-mandated
  criteria.
- Mermaid export is structural only and must not be used as the pack's
  lossless serialization (`mermaid.rs:24-31`).

