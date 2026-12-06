---
type: llm
weight: 1
---

`Version`'s `Ord`, `PartialOrd`, `PartialEq`, and `Hash` all agree on the same
fields. Either `build` participates in all of them or in none of them, and the
docs state which fields equality and ordering use. A `BTreeMap`/`HashMap` or
`sort`/`dedup` cannot observe a contradiction.
