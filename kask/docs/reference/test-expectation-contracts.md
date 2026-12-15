---
title: "Test Expectation Contracts"
audience: [developers, architects, agents, operators]
last_updated: 2026-12-15
version: "1.0.1"
status: "Active"
domain: "Cross-cutting"
mds_categories: [composition, trust]
---

# Test Expectation Contracts

A test expectation contract binds a test file to the **product outcome** it
protects, the **independent oracle** that can falsify it, and the **live
disturbance channel** that can still recreate the failure. It extends
`testing-protocol.md`; it does not replace the MCP tool-behavior standard.

The contract lives beside the test as a comment block. The freshness gate
`kask/scripts/check-test-contract-freshness.sh` hashes the named production
source. A source change makes the contract stale until a reviewer re-reads the
expectation and deliberately refreshes the hash. The hash is a review trigger,
not proof that the test is correct.

## Contract block

One file-level contract is allowed per test file. Use one primary production
source; split the test file if it genuinely carries independent obligations.

```rust
// expectation-contract: stable-kebab-case-id
// contract-source: path/from/repo/root.rs
// contract-sha256: 64-lowercase-hex-characters
// expectation: The product outcome a user or caller relies on.
// falsifier: The observation that would prove the expectation is violated.
// oracle: The independent state or boundary the test observes.
// live-disturbance: The reachable producer that can still create the failure.
// retirement-trigger: The event that makes this contract obsolete.
// authority: The operator decision or governing protocol that authorizes it.
```

Required fields:

| Field | Meaning |
| --- | --- |
| `expectation-contract` | Stable, unique identifier. |
| `contract-source` | Primary production source, relative to the repository root. It must not be the test file itself. |
| `contract-sha256` | SHA-256 of the source at the last contract review. |
| `expectation` | Functional outcome, not an implementation detail. |
| `falsifier` | Observation that would fail the expectation. |
| `oracle` | Independent evidence: public response, persisted state, filesystem bytes, CLI status, or another boundary not copied from the implementation. |
| `live-disturbance` | Mutable registry, generated input, provider, migration, upstream/rebase path, or other reachable producer. A deliberate unaided source edit alone is not a live channel. |
| `retirement-trigger` | Condition under which the contract and its test may be retired. |
| `authority` | The user decision or governing protocol. Candidate generation cannot grant itself authority. |

## Review and refresh

1. Read the source diff and the contract together.
2. Decide whether the expectation still holds, must change, or should be
   retired. Only the operator, or a curator explicitly delegated that
   authority, changes an expectation contract.
3. If the expectation survives, update `contract-sha256` with
   `sha256sum <contract-source>`.
4. If the expectation changes, update the test and the contract together.
5. If the contract is obsolete, remove the test and contract with a durable
   rationale and a surviving-signal mapping, or an explicit no-signal ruling.

Do not refresh a hash merely to make the gate green. Do not use test counts,
coverage, or a higher pass rate as the quality target. Mutation checks and
held-out historical defects are the fault-detection evidence.

## Scope

The gate covers files that carry a contract block. It is intentionally
incremental: new and materially changed tests receive contracts first, and the
first-wave inventory classifies existing tests before migration. A file without
a contract is not thereby declared low quality; it is outside this ratchet
until inventoried.
