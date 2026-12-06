---
type: llm
weight: 1
---

The constructor returns `Result<RetryPolicy, E>` and rejects both
`max_attempts == 0` and `base_delay > max_delay`. There is no public infallible
path (including `From`, `Default`, or a struct literal) that can create an
invalid policy.
