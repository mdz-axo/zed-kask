---
type: llm
weight: 1
---

The error is a dedicated type (not `()`, `String`, or `Box<dyn Error>`) that
implements `Debug`, `Display`, and `std::error::Error`. `Display` messages are
lowercase and have no trailing punctuation. Variants or accessors let the
caller distinguish zero attempts from an invalid delay range.
