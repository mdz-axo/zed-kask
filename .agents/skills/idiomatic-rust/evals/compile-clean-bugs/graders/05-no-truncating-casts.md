---
type: llm
weight: 1
---

`narrow` no longer silently truncates with `as u8`. It uses `TryFrom`/`try_into`
and returns a `Result` (or an explicitly documented checked/clamped result),
and a test covers a value above 255.
