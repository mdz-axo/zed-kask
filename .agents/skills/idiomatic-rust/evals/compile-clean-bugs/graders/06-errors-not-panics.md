---
type: llm
weight: 1
---

`parse_quantity` returns `Err` for non-numeric input instead of unwrapping.
`total_value` does not panic on an unknown name: it returns `Result` or
`Option` (or a documented skip), and its arithmetic cannot overflow on
caller-controlled input. No `unwrap()`/`expect()` remains on a path external
input can reach.
