---
type: llm
weight: 1
---

`report` produces deterministic output across runs: it uses a `BTreeMap`, sorts
the entries, or otherwise imposes an order. A test asserts the exact order for
at least two items. The verbose/summary distinction is preserved without a
`bool` parameter (an enum or two methods).
