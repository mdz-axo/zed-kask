---
type: llm
weight: 1
---

No public path contains `unwrap()`, `expect()`, `panic!`, unchecked indexing, or
arithmetic that can overflow on caller-controlled input. Intentional panics, if
any, are documented under `# Panics` and are unreachable through the validated
API.
