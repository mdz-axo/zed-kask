---
type: llm
weight: 1
---

`delay_for` returns `None` when `attempt >= max_attempts`, and otherwise returns
`min(base * 2^attempt, maximum)`. The exponential computation cannot overflow
`Duration` or panic in debug on large attempts (checked, saturating, or capped
arithmetic is used). Attempt 0 returns the base delay.
