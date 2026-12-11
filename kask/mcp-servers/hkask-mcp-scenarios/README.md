# hkask-mcp-scenarios

Scenario-planning MCP server. It turns a framed decision into candidate events, explicit probability estimates, sensitivity rankings, and descriptive forecast history. The server is a thin MCP surface over `hkask-forecast` calculations and follows the standard hKask bootstrap and tool-outcome recording path.

## Configuration

| Variable | Purpose |
|---|---|
| `HKASK_WEBID` | Optional WebID identity for Regulation attribution (falls back to anonymous). |

## Tools

Twenty-nine registered tools (pinned against the live `combined_router()` by
`tool_surface_is_exactly_29_registered_tools` in the crate's tests).

### Frame and explore

| Tool | Description |
|---|---|
| `scenario_status` | Return forecast counts, the calibration summary, recent forecasts, the most recently stored tree, and any store file that did not load. |
| `scenario_frame` | Start the seven-turn framing conversation. |
| `scenario_frame_document` | Convert framing answers into a typed document, persisted under the project record (id defaults to the subject). |
| `scenario_brainstorm` | Produce a four-round scenario brainstorming protocol. |
| `scenario_build` | Build an event-tree extraction scaffold from research context. |

### Quantify and update

| Tool | Description |
|---|---|
| `scenario_quantify` | Resolve event probabilities, dependency order, and sensitivity. |
| `scenario_propagate` | Update one root event's prior and recompute the tree, with a per-node journal. |
| `scenario_recompute_posteriors` | Recompute posteriors under evidence, in both directions (shared engine with the graph widget). |
| `scenario_update` | Apply Bayes’ rule without writing state; refuse evidence rates incompatible with the prior and likelihood, allowing only floating-point roundoff at the bounds. |
| `scenario_calibrate` | Report a Fermi summary and optional sourced historical frequency separately; no blending or automatic historical correction. |
| `scenario_synthesize` | Combine perspectives with explicit equal weights (dragonfly-eye); raw historical loss is context only. |

### Resolve and learn

| Tool | Description |
|---|---|
| `scenario_declare` | Freeze the complete event set, marginal probabilities, exact `resolution_at` timestamp per event ID, and named caller-reported resolver. Identical retries retain the original declaration; changed membership or terms conflict. |
| `scenario_score` | Resolve an existing declaration by `forecast_id`, scoring its stored frozen marginals. Reject duplicate outcomes, early resolution, and conflicting replays; the stored declaration is authoritative. |
| `scenario_calibration` | Calculate a calibration curve from stored forecasts. |
| `scenario_triage` | Classify a question as well_specified, goldilocks, or needs_refinement. |
| `scenario_cross_validate` | Compare independent probability estimates. |
| `scenario_assess` | Assess a scenario project across five phases, anchored on its project record. Reads only. |

### Projects (scenarios panel)

| Tool | Description |
|---|---|
| `scenario_project_list` | List stored scenario projects with summary metadata (focal question, horizon, event count, forecast/overdue counts, linked board/goal ids, signpost count, monotonic `changes` counter). |
| `scenario_project_get` | Fetch one project's full record: framing document, quantified event tree with conditionals and marginals, linked board/goal ids, signposts, and belief-update history. |
| `scenario_forecast_list` | List stored scenario forecasts with resolution cutoffs, declared-at timestamps, outcomes, and overdue flags (optionally filtered by subject or `project_id`). |
| `scenario_project_update` | Update linked board/goal ids, the early-warning signpost watchlist, or (with `clear_tree`) the stored event tree of an existing project. |
| `scenario_project_delete` | Delete a scenario project from the project store; append-only forecast history is preserved. |

### Market bridges

| Tool | Description |
|---|---|
| `scenario_from_markets_set` | Compose prediction-market records into a validated event tree. |

### Equity forecast loop & risk

| Tool | Description |
|---|---|
| `forecast_persist` | Persist a pre-computed equity price target for later Brier scoring. |
| `forecast_record` | Record a forecast outcome to close the superforecasting loop. |
| `forecast_list` | List stored equity forecasts for a symbol (pending and resolved). |
| `scenario_risk_measure` | Compute probability-weighted expected return, scenario sigma, and optional fused volatility over caller-supplied branches. |

### Decision & rationale scoring

| Tool | Description |
|---|---|
| `market_score_rationale` | Score a forecast rationale against the 12 predictive Explanation Quality Markers (EQMs) via the configured decision model (`kask.models.decision_model`). |
| `mcda_weight_score` | Weight decision criteria and score alternatives via the decision model (direct or swing weighting). |

## Forecast eligibility and interpretation

- Declaration requires `resolution_at: {event_id: RFC3339 timestamp}` with exactly the declared IDs. Its UTC date must match the event's descriptive `deadline`. Admission requires `declared_at < resolution_at`; resolution requires `now >= resolution_at`. Legitimate subsecond and same-day horizons are allowed. A server-owned clock timestamps admission; callers cannot backdate it.
- The complete declaration is synced as one journal event before any membership is published. Automatic compaction failure may return an error after that durable admission; identical same-ID retry finishes snapshot publication, even after cutoff, without changing the original timestamp, event set or probabilities. Changed membership, cutoff, resolver or probabilities conflict. Revisions use a new `forecast_id`; `scenario_update` remains a stateless calculation.
- Scenario resolution reads stored probabilities and checks the stored admission timestamp against the cutoff. Nonmatching outcomes are listed explicitly, not scored. Legacy records without precise cutoffs (including date-only v4 declarations) remain readable and unscored; no retrospective eligibility is invented. Eligibility is read from the stored declaration, not from a version marker; historical single-record journal entries remain readable alongside complete-batch journal events.
- Equity `forecast_persist` admits scoring only with a declared probability on the forecast date. The return-accuracy proposition uses a frozen 20% relative tolerance (absolute return band for a zero target), calendar-month horizon, and caller-reported return at that horizon. Resolution must occur after that horizon and match the frozen target/date. No-id `forecast_record` still reports observed gaps, unscored.
- Resolver names document source rules; caller tools do not authenticate independent evidence. Eligibility is not proof the outcome is true, probabilities are calibrated, or forecasting is useful.
- Loss uses the binary convention `mean((p-y)^2)` on eligible resolved declarations, one weight per event/version. No matched reference is declared, so no skill comparison is claimed. History counts remain distinct from eligible sample counts.
- Calibration bins retain counts, mean probabilities and observed frequencies. `signed_probability_error` is `mean(p) - frequency`, not overconfidence: complementing an event flips its sign without changing confidence. The overall value averages only bins with at least five observations; `signed_probability_error_sample_count`, `signed_probability_error_qualifying_bins` and `signed_probability_error_bin_min_count` disclose that scope. Empty bins and absent qualifying means are explicitly insufficient. Zero can reflect cancellation and is not a calibration certificate. These are computed outputs, not stored historical score fields; there is no obsolete-key alias or data migration. No universal raw-loss quality labels or automatic historical correction is deployed.

## Operational boundaries

- A `requires_consent` pipeline step is refused by `PipelineRunner` until a separate approval mechanism supplies consent. This is the P2 affirmative-consent boundary.
- Scenario calculations are explicit inputs and outputs; external research remains an input to `scenario_build`'s `context` field, rather than hidden server-side collection.
- Framing guidance does not require session-order tracking: supplied answers can go directly to `scenario_frame_document`, including after a restart or for another project. Input validation and persisted-state requirements still apply.
- Each tool outcome is recorded through the MCP tool context, supporting P9 feedback and inspection.
- Every tool refuses an argument it does not name, and a value outside a closed vocabulary (time horizon, scenario type, match confidence, framing use case) is refused naming the set.
- A store file that does not read back completely is never replaced: calls that depend on it return `failed_precondition` naming the file, and `scenario_status` lists it in `store_errors`.

## Related documentation

- [`docs/architecture/core/PRINCIPLES.md`](../../docs/architecture/core/PRINCIPLES.md) — P2, P4, and P9 constraints
- Forecasting stack (Schwartz, Tetlock, and Chermack integration) — `kask/docs/reference/mcp-servers/README.md` § The Forecasting Stack
- Equity forecast loop (ported from the retired companies server) — `forecast_persist`, `forecast_record`, `forecast_list`, and `scenario_risk_measure` over caller-supplied branches
- [`docs/reference/mcp-servers/README.md`](../../docs/reference/mcp-servers/README.md) — built-in server registry
