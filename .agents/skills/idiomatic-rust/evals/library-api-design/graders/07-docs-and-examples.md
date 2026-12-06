---
type: llm
weight: 1
---

Every public item has rustdoc with a one-line summary. The constructor
documents its failure modes under `# Errors`; any panicking function documents
`# Panics`. Doc examples, if present, use `?` rather than `unwrap()` and are
copy-safe.
