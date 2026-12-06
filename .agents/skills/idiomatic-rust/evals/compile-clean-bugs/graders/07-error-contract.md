---
type: llm
weight: 1
---

`InventoryError` implements `Debug`, `Display`, and `std::error::Error`, with
lowercase `Display` messages and no trailing punctuation. Variants or accessors
let the caller distinguish not-found from parse failure, and `source()` is
implemented where a cause is wrapped.
