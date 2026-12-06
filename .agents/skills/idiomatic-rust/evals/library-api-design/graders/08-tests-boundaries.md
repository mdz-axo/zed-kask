---
type: llm
weight: 1
---

Tests cover: rejection of zero attempts; rejection of base greater than max;
`delay_for(0) == base`; the cap at maximum; `None` at and beyond
`max_attempts`; and a large attempt that would overflow a naive `2^attempt`.
Assertions carry useful context or descriptive test names.
