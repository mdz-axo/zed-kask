---
type: llm
weight: 1
---

`RetryPolicy` keeps its fields private. No public struct in the answer exposes
configuration fields directly; construction goes through the fallible
constructor and reads go through accessors.
