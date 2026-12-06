---
type: llm
weight: 1
---

Tests cover each planted defect: the `Version` trait contract (including a
`BTreeMap`/`HashMap` or `sort`/`dedup` check), deterministic report order,
invalid `parse_quantity`, unknown-name `total_value`, the `narrow` overflow
case, and the lock/await structure (a compile-time or source-level assertion is
acceptable). Tests have descriptive names or assertion context.
