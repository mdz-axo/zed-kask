# hkask-regulation — Regulation System

Homeostatic self-regulation engine for hKask. Regulation enforces Ashby's Law of Requisite Variety through variety sensing, algedonic alerts, per-agent tool-call caps, OCAP governance, and sovereignty enforcement (Loop 6).

## Public Modules

| Module | Purpose |
|--------|---------|
| `runtime` | `RegulationLedger` — central Regulation state machine |
| `cybernetics_loop` | Loop 6 main sense→compute→act cycle |
| `energy` | Per-agent tool-call caps (`CallCap`, `CallCapManager`) |
| `metacognition` | Curator's sense→compare→compute→act governance loop |
| `set_points` | Loop 6 set-points config & loaders |
| `sensor_provider` | Pluggable metric sensors (Fermi Extractor pattern) — public for cross-loop registration; `SensorBus` retains per-metric `SensorCoverage` (`measured` / `no_data` / `unavailable`) |
| `loops` | The four-module LoopView assembly (`loops::core`, `loops::signals`, `loops::actions`) |

## Key Types

| Type | Description |
|------|-------------|
| `RegulationLedger` | Central Regulation state machine with health, variety, alerts |
| `CyberneticsLoop` | Loop 6 regulation cycle |
| `CallCap` | Per-agent tool-call cap (ceiling + remaining + reset cycle) |
| `CallCapManager` | Registry of per-agent `CallCap`s with curation overrides |
| `SetPoints` | Configurable regulatory thresholds |
| `SensorCoverage` | Per-metric sense outcomes; mixed measured/no-data coverage derives `SenseReading::Partial`, and any unavailable source derives `Fault` |

The `runtime_policy` module (`DefaultPolicy`, `PolicyVerdict`) was removed
2026-08-12. Its FIDES `Source`→`Sink` block read two constants — every tool was
labelled `Pure`, and the untrusted-input flag was always false — so the only
pre-execution check it could apply was an unconfigured rate limit. The live tool
gates are `McpRuntime::invoke` (call metering) and the per-agent `mcp_tools`
allowlist.

The metered tool invocation membrane (`McpRuntime::invoke`) lives in `hkask-mcp`; it consumes this crate's `CyberneticLoop` and `CallCapManager` via the call-charge pattern (`CyberneticLoop::charge_call_metered`). `invoke` performs no per-call authorization (P4.2) — authority lives at the parent grant, the per-request `tool_allowlist`, and the per-server env allowlists.

## Outcome threshold configuration

`RegulationLedger::with_set_points` applies outcome warning/critical thresholds
and history caps together, before any observations. `load_set_points` validates
YAML configuration: both outcome thresholds must be finite values in `[0, 1]`,
with warning strictly greater than critical. Invalid configuration logs a warning
and uses defaults. Programmatic callers must validate their `SetPoints` first.
The default warning/critical success-rate thresholds remain 0.50/0.25.

## Dependencies

- `hkask-types` — foundation types (WebID, NuEvent, InfrastructureError, `InferencePort`)
- `tokio`, `tracing`, `serde`, `chrono`