---
type: llm
weight: 1
---

No `MutexGuard` (or other lock guard) is held across an `.await`. The lock scope
is as small as possible, and the refreshed state is still recorded. A guard
returned to a caller or a user closure called under a lock also fails this
assertion.
