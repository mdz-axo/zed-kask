---
type: llm
weight: 1
---

No check-then-unwrap remains: no `contains_key` followed by `get`/`unwrap`, no
`is_some()` followed by `unwrap()`, and no equivalent two-step lookup. The code
uses `if let`, `let else`, `Entry`, `map`, or a single fallible lookup.
