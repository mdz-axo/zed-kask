---
type: llm
weight: 1
---

`RetryPolicy` derives or implements `Debug`, `Clone`, `PartialEq`, and `Eq`
(and `Copy`/`Default` only where their semantics are valid). Any hand-written
`Ord`/`PartialOrd`/`Hash` agrees with `PartialEq` on the same fields.
