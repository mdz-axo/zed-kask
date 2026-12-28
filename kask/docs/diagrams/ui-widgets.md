---
title: "UI Widget Diagrams — Graph, Kanban, Scenarios"
audience: [architects, developers]
last_updated: 2026-12-26
version: "1.6.0"
status: "Active"
domain: "Composition"
mds_categories: [composition, domain]
---

# UI Widget Diagrams

Consolidated class diagrams for the D18 viz widgets. The widgets render
`viz`-discriminated JSON fenced blocks inline in agent markdown via the
`hkask-viz-core` composed `block_renderer` (see
[Architecture diagrams](./architecture.md) for the viz-core composition
root). Unique `DIAGRAM_ALIGNMENT` IDs are preserved from the originals.

## Scenario evidence status — 2026-10-20

`crates/hkask-viz-core/src/scenarios/block.rs::CalibrationSummary` carries optional
`overall_brier`, `signed_probability_error`, and
`signed_probability_error_sample_count`,
`signed_probability_error_qualifying_bins`,
`signed_probability_error_bin_min_count`, plus `evidence_status`.
The signed statistic is mean p−outcome over qualifying bins, not a confidence
measurement; complementing events flips its sign and errors can cancel.
`view.rs::render_calibration` displays absence and defaults the evidence-status
text to insufficient; it does not certify calibration from raw loss or signed
cancellation. Action guidance declares prospective identities with
`scenario_declare` with an exact event-ID → UTC `resolution_at` map before
cutoffs, then resolves exact frozen events/resolver at/after cutoffs with
`scenario_score`; legacy records remain unscored. Other widget maps below are
unchanged. This source map is not an editor deployment receipt.

## Graph Widget

`hkask-graph-widget` renders ```` ```graph ```` fenced blocks as an
interactive event-tree DAG (the `viz: "event_tree"` shape that mirrors the
`scenario_quantify` tool response). It parses the body, computes a layered
topological layout, and lets the user set evidence on a node and
re-propagate marginals interactively.

**Correction (2026-08-28):** the evidence map is now
`HashMap<usize, EvidenceKind>` — `EvidenceKind::Hard(f64)` clamps a node's
marginal to an observed value, `EvidenceKind::Soft(f64)` applies a Bayesian
likelihood-ratio update (the superforecasting-standard input shape) —
replacing the former plain `HashMap<usize, f64>`.

```mermaid
classDiagram
    class GraphBlockBody {
        +viz: Option~String~
        +subject: Option~String~
        +joint_probability: Option~f64~
        +approximation_note: Option~String~
        +nodes: Vec~NodeBody~
    }
    class NodeBody {
        +id: String
        +name: Option~String~
        +question: Option~String~
        +marginal_probability: Option~f64~
        +depends_on: Vec~DependencyBody~
        +parents: Vec~String~
        +parent_ids() Vec~String~
    }
    class DependencyBody {
        +parent_event_ids: Vec~String~
        +conditionals: Vec~f64~
    }
    class EvidenceKind {
        <<enumeration>>
        Hard(f64) clamps marginal
        Soft(f64) likelihood-ratio update
    }
    class parse_graph_body {
        +parse_graph_body(body) Result~GraphBlockBody~
    }
    class LayeredLayout {
        +nodes: Vec~LayoutNode~
        +edges: Vec~(usize, usize)~
        +topo_order: Vec~usize~
        +width: Pixels
        +height: Pixels
        +empty() LayeredLayout
    }
    class LayoutNode {
        +id: String
        +name: String
        +question: Option~String~
        +marginal_probability: Option~f64~
        +certainty_tier: Option~String~
        +parents: Vec~String~
        +position: Point~Pixels~
    }
    class compute_layout {
        +compute_layout(body) Result~LayeredLayout~
    }
    class recompute_marginals {
        +recompute_marginals(body, topo_order, evidence) Vec~f64~
    }
    class recompute_posteriors {
        +recompute_posteriors(body, topo_order, evidence) Result
    }
    class GraphWidget {
        +body: GraphBlockBody
        +layout: LayeredLayout
        +base_marginals: Vec~Option~f64~~
        +evidence: HashMap~usize, EvidenceKind~
        +pan
        +zoom
        +hovered
        +selected
        +branches: Vec~WhatIfBranch~
        +compare_branch: Option~usize~
        +backward_inference_available: bool
        +inference_error: Option~String~
        +on_commit_evidence: Option~CommitEvidenceCallback~
        +focus_handle: FocusHandle
        +new(body, cx) GraphWidget
        +repropagate()
    }
    GraphBlockBody "1" o-- "many" NodeBody : nodes
    NodeBody "1" o-- "many" DependencyBody : depends_on
    LayeredLayout "1" o-- "many" LayoutNode : nodes
    compute_layout ..> GraphBlockBody
    compute_layout ..> LayeredLayout
    recompute_marginals ..> GraphBlockBody
    recompute_marginals ..> hkask_forecast : forward-only path
    recompute_posteriors ..> hkask_forecast : shared factor messages
    GraphWidget ..> recompute_posteriors : active and saved-branch evidence
    GraphWidget --> GraphBlockBody
    GraphWidget --> LayeredLayout
    GraphWidget o-- EvidenceKind : evidence map
    GraphWidget ..|> gpui_Focusable : Focusable
    GraphWidget ..|> gpui_Render : Render
```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-VIZ-GRAPH
verified_date: 2026-12-26
verified_against: crates/hkask-graph-widget/src/block.rs:18-95 (EvidenceKind, GraphBlockBody, NodeBody, DependencyBody); crates/hkask-graph-widget/src/layout.rs:24-66 (LayoutNode, LayeredLayout, compute_layout); crates/hkask-graph-widget/src/propagate.rs:71-120 (recompute_marginals, is_polytree, fallible recompute_posteriors); crates/hkask-graph-widget/src/view.rs:163-240 (GraphWidget, WhatIfBranch, CommitEvidenceCallback, repropagate, inference_error)
status: VERIFIED
-->

Inference failure clears numeric values and is reported in the existing graph
header or comparison panel. Saved branches use the same inference selection as
the active graph. A what-if marginal product is labeled an independence estimate,
not the posterior joint of dependent events.

**Block shape:** a JSON body with `viz: "event_tree"`, an optional `subject`
and `joint_probability`, and a `nodes` array. Edges are child-side: each node
lists its parents in `depends_on[].parent_event_ids` (the `scenario_quantify`
shape) or a flat `parents` array (tolerant fallback). `certainty_tier` is
derived from `marginal_probability` via `hkask_forecast::certainty_tier` (one
source of truth) rather than trusted from the body.

**Layout:** Kahn topological sort assigns layers (roots at layer 0; a node's
layer is one past its deepest parent); cycles and unknown parents are
rejected.

**Re-propagation:** `recompute_marginals` marginalizes over the full joint
truth-assignment space of `depends_on[0]` parents (delegated to
`hkask_forecast::marginalize`); a node in the `evidence` map is treated as
observed — hard evidence clamps, soft evidence applies the likelihood-ratio
posterior `P' = P·LR / (P·LR + (1−P))`.

## Kanban Widget

`hkask-kanban-widget` renders ` ```kanban ` fenced blocks as a horizontal
column layout (Backlog → Ready → In Progress → Review → Done) inside one
bounded `overflow_scroll` container with a tracked `ScrollHandle`, so a tall
board or an open detail panel scrolls to the last card instead of clipping it
(`crates/hkask-kanban-widget/src/view.rs:114-164`, `:873-878`, pinned by
`tall_board_scrolls_to_the_last_card` at `:1332-1358`). It is a
passive renderer: the data comes from the parsed `KanbanBlockBody` (JSON
already in the chat stream, mirroring the combined `kanban_board_list` +
`kanban_task_list` tool responses), not from live MCP fetches. Task moves
are interactive: the move affordance stages a pending move, the user
confirms/cancels, and the controller dispatches `kanban_task_move` via the
governed `shared_tool_invoker()` (metered against the panel persona's call
ceiling; not capability-gated). The move affordance uses the
block's server-authoritative provenance to pick the dispatch server.
Verified current. See [Kanban state diagrams](#kanban-state-diagrams) for the state
machines.

```mermaid
classDiagram
    class KanbanBlockBody {
        +viz: Option~String~
        +board_id: Option~String~
        +board_name: Option~String~
        +tasks: Vec~TaskBody~
        +columns: Vec~ColumnBody~
        +provenance: BlockProvenance
        +board_with_tasks() board tuple
    }
    class ColumnBody {
        +status: String
        +wip_limit: Option~u32~
    }
    class TaskBody {
        +task_id: String
        +title: String
        +status: String
        +description: Option~String~
        +assignee: Option~String~
        +activity: Option~TaskActivityBody~
        +ontology: Option~String~
        +priority: Option~String~
        +labels: Vec~String~
        +criteria: Vec~String~
        +comments: Vec~CommentBody~
        +verification: Option~VerificationBody~
    }
    class CommentBody {
        +author: String
        +body: String
        +created_at: String
    }
    class VerificationBody {
        +passed: bool
        +reason: String
    }
    class TaskActivityBody {
        +text: String
        +kind: String
        +at: String
    }
    class KanbanColumn {
        +status: String
        +title: String
        +tasks: Vec~TaskBody~
        +wip_limit: Option~u32~
    }
    class KanbanMoveController {
        +dispatch_in_flight: Option~String~
        +dispatch_generation: u64
        +optimistic_move: Option~OptimisticMove~
        +dispatch_error: Option~String~
        +pending_move: Option~PendingMove~
        +new() KanbanMoveController
        +stage_move(...)
        +confirm_move(...)
        +cancel_move(...)
        +dispatch_move(...)
        +cancel_dispatch(...)
    }
    class KanbanWidget {
        +board_name: String
        +columns: Vec~KanbanColumn~
        +column_meta: Vec~ColumnBody~
        +provenance: BlockProvenance
        +focus_handle: FocusHandle
        +scroll_handle: ScrollHandle
        +move_controller: KanbanMoveController
        +expanded_descriptions: HashSet~String~
        +detail_open: Option~String~
        +new(body, cx) KanbanWidget
        +render_dispatch_status(cx)
    }
    KanbanBlockBody "1" o-- "many" TaskBody : tasks
    KanbanBlockBody "1" o-- "many" ColumnBody : columns
    TaskBody "1" o-- "many" CommentBody : comments
    TaskBody "1" o-- "0..1" VerificationBody : verification
    TaskBody "1" o-- "0..1" TaskActivityBody : activity
    KanbanWidget "1" *-- "1" KanbanMoveController : move_controller
    KanbanWidget "1" o-- "many" KanbanColumn : columns
    KanbanColumn "1" o-- "many" TaskBody : tasks
    KanbanWidget ..|> gpui_Focusable : Focusable
    KanbanWidget ..|> gpui_Render : Render
```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-VIZ-KANBAN
verified_date: 2026-12-26
verified_against: crates/hkask-kanban-widget/src/block.rs (KanbanBlockBody L22, ColumnBody L51, TaskBody L67 — activity L85, no gas fields; CommentBody L116, VerificationBody L130, TaskActivityBody L141, board_with_tasks L154); crates/hkask-kanban-widget/src/view.rs (KanbanWidget L102-131 — no disagree_draft, render_dispatch_status L236, group_tasks_into_columns L798); crates/hkask-kanban-widget/src/move_controller.rs (fields L58-77 including dispatch_generation L64, stage_move L123, confirm_move L144, cancel_move L159, dispatch_move L173, cancel_dispatch L259)
status: VERIFIED
-->

**Column grouping:** `group_tasks_into_columns` buckets tasks by lowercased
`status`, emits the five standard columns in order (attaching WIP limits
from `column_meta`), then appends any non-standard statuses sorted
alphabetically (title-cased).

**Card detail (B3):** `detail_open` holds the task id whose detail panel is
open. The panel renders the full task (description, criteria, comments,
verification, latest activity) passively from the block body.

## Scenarios Widget

`hkask-viz-core::scenarios` (folded from `hkask-scenarios-widget` in `a4ed1f8172`) renders ```` ```scenarios ```` fenced blocks as a
forecasting dashboard: pipeline overview, calibration summary, event matrix,
event-tree list, and recent forecasts. The event-tree DAG itself (`viz:
"event_tree"`) is rendered separately by `hkask-graph-widget`.

**SC-18 (2026-11-28):** the widget is strictly read-only. The 2026-08-28
dispatchable scaffolding rungs (`dispatch_rung`, `dispatch_in_flight` /
`dispatch_error` / `dispatch_result`, routed via the block's dispatchable
provenance or a hardcoded server fallback) were removed; the widget has no
tool-dispatch surface (`scenarios_widget_has_no_rung_dispatch_surface` pins
this). The scaffolding strip renders a read-only "Next:" hint
(`scaffolding_for_state`, `ScaffoldingPrompt { stage, prompt, tool_hint }`);
the operator dispatches scenario tools from the conversation. D115 records
the ruling.

```mermaid
classDiagram
    class ScenariosBlockBody {
        +viz: Option~String~
        +pipeline: PipelineOverview
        +calibration: Option~CalibrationSummary~
        +event_tree: Option~EventTreeSummary~
        +provenance: BlockProvenance
    }
    class PipelineOverview {
        +forecast_count: usize
        +resolved_count: usize
        +pending_count: usize
        +overall_brier: Option~f64~
        +recent_forecasts: Vec~RecentForecast~
    }
    class RecentForecast {
        +forecast_id: String
        +event_id: String
        +event_name: String
        +subject: Option~String~
        +probability: Option~f64~
        +outcome: Option~bool~
    }
    class CalibrationSummary {
        +total_forecasts: usize
        +resolved_forecasts: usize
        +overall_brier: Option~f64~
        +signed_probability_error: Option~f64~
        +signed_probability_error_sample_count: Option~usize~
        +signed_probability_error_qualifying_bins: Option~Vec~String~~
        +signed_probability_error_bin_min_count: Option~usize~
        +evidence_status: Option~String~
    }
    class EventTreeSummary {
        +subject: String
        +event_count: usize
        +joint_probability: Option~f64~
        +root_ids: Vec~String~
        +nodes: Vec~EventNode~
    }
    class EventNode {
        +id: String
        +name: String
        +question: Option~String~
        +probability: Option~f64~
        +marginal_probability: Option~f64~
        +certainty_tier: Option~Value~
        +basis: Option~String~
        +parent_ids: Vec~String~
        +sub_question_count: Option~usize~
        +has_base_rate: Option~bool~
    }
    class ScaffoldingPrompt {
        +stage: String
        +prompt: String
        +tool_hint: String
    }
    class ScenariosWidget {
        +body: ScenariosBlockBody
        +focus_handle: FocusHandle
        +new(body, cx) ScenariosWidget
        +render_scaffolding()
        +render_pipeline_stages()
        +render_pipeline_overview()
        +render_calibration()
        +render_event_matrix()
        +render_event_tree_list()
        +render_recent_forecasts()
    }

    ScenariosBlockBody "1" o-- "1" PipelineOverview : pipeline
    ScenariosBlockBody "1" o-- "0..1" CalibrationSummary : calibration
    ScenariosBlockBody "1" o-- "0..1" EventTreeSummary : event_tree
    ScenariosBlockBody "1" o-- "many" RecentForecast : recent_forecasts
    PipelineOverview "1" o-- "many" RecentForecast : recent_forecasts
    EventTreeSummary "1" o-- "many" EventNode : nodes
    ScenariosWidget --> ScenariosBlockBody
    ScenariosWidget ..> ScaffoldingPrompt : renders Next hint (read-only)
    ScenariosWidget ..|> gpui_Focusable : Focusable
    ScenariosWidget ..|> gpui_Render : Render

```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-VIZ-SCENARIOS
verified_date: 2026-12-27
verified_against: crates/hkask-viz-core/src/scenarios/block.rs (ScenariosBlockBody L28, PipelineOverview L46, RecentForecast L60, CalibrationSummary L76, EventTreeSummary L96, EventNode L110); crates/hkask-viz-core/src/scenarios/view.rs (ScenariosWidget L72, ScaffoldingPrompt L514, scaffolding_for_state L520, SC-18 pin scenarios_widget_has_no_rung_dispatch_surface L721)
status: VERIFIED
-->

**Block shape:** a JSON body with `viz: "scenarios"`. All sub-objects default
to empty/`None` so partial bodies render the present sections. A body with
`viz: "event_tree"` is NOT claimed (it goes to `hkask-graph-widget`).

**Scaffolding:** `scaffolding_for_state` maps the current pipeline state to a
`ScaffoldingPrompt` (stage + prompt + tool_hint) — e.g. an empty pipeline
suggests `scenario_frame`, pending forecasts suggest `scenario_quantify`,
and resolved forecasts with a calibration suggest `scenario_assess`.

**Methodology anchors:** the scenarios widget anchors displayed metrics on
hKask-internal methodology labels (`calibrated_forecast`, `brier_score`,
`scenario_planning` — the derived rung of the ontology ladder), not
fabricated ontology URIs. Earlier `fibo-fbc-fct-ra:*` URIs
were never in the FIBO release and were removed with the FIBO rung
(2026-10-18).

## See also

- [Architecture diagrams](./architecture.md) — the viz-core composition root (D18)


## Kanban state diagrams

Consolidated state diagrams for the kanban system: the task-status wire
lifecycle shared by the `hkask-mcp-kata-kanban` MCP server and the
`hkask-kanban-widget` GPUI view, the widget's move-dispatch state
machine, and the functional-goal lifecycle — the platform's core
improvement loop. Unique `DIAGRAM_ALIGNMENT` IDs are preserved from the
originals.

## Task Status Lifecycle

`TaskStatus` (`kask/crates/hkask-types/src/kanban_status.rs`) is the single
source of truth for the five standard kanban task-status wire strings. Both
the `hkask-mcp-kata-kanban` MCP server and the `hkask-kanban-widget` GPUI
view import it, so the wire strings and transition rules cannot drift
between them.

Column ordering is strict: a move must go to an adjacent column in the
board's configured order (`Board::can_transition`, enforced by
`KanbanService::task_move`). Skipping columns is prohibited. On
verification-gated boards (`done_requires_verification` or the reserved
`"Gemba walk"` board), `Review` → `Done` is reachable only through
`KanbanService::task_verify`, never an ordinary `task_move`. The
one exception to single-step adjacency is `KanbanService::task_reopen`, which
moves Done→InProgress directly (skipping Review) as an explicit rework escape
hatch — the only sanctioned multi-step transition.


```mermaid
stateDiagram-v2
    direction TD
    [*] --> Backlog : task created
    Backlog --> Ready : advance
    Ready --> Backlog : regress
    Ready --> InProgress : advance
    InProgress --> Ready : regress
    InProgress --> Review : advance
    Review --> InProgress : regress
    Review --> Done : advance (ungated) or task_verify
    Done --> InProgress : task_reopen
    Done --> [*] : kanban_task_delete (owner-only, any status)
```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-STATE-TASK-STATUS
verified_date: 2026-12-26
verified_against: kask/crates/hkask-types/src/kanban_status.rs:24; kask/crates/hkask-kata-kanban/src/kanban/types/board.rs:98; kask/crates/hkask-kata-kanban/src/kanban/service_impl/service.rs:1161 (task_move + done_requires_verification gate L1186),1410 (task_verify),1641 (task_reopen)
status: VERIFIED
-->

## Kanban Move Controller

`KanbanMoveController` (`crates/hkask-kanban-widget/src/move_controller.rs`)
owns the kanban move dispatch state machine. The widget delegates move
lifecycle calls to it and renders the dispatch-status banner by reading
controller state via accessors (`pending_move`, `dispatch_in_flight`,
`dispatch_error`). The controller is a pure state machine — it does not
render.

The lifecycle is: `stage_move` (user clicks a move chip) stages a pending
move — clearing any prior dispatch error — and shows a Confirm/Cancel banner.
`confirm_move` takes the pending move and dispatches it via `shared_tool_invoker()`
(metered against the panel persona's call ceiling; not capability-gated),
applying an optimistic local mutation first. `cancel_move` drops the pending
move without dispatch. `cancel_dispatch` rolls back the optimistic move if the
dispatch is still in flight. Verified current.

**Regenerated (2026-09-28):** the `evaluate_move` transition (compose an
evaluation request and inject it into the active conversation) was removed
with the conversation-injector compose-back seam (commit `fa95c2b8c7`, D21
retirement) — the Pending→Idle evaluate path no longer exists, and the
error banner is a passive label cleared only by the next `stage_move`.

```mermaid
stateDiagram-v2
    direction TD
    [*] --> Idle
    Idle --> Pending : stage_move (chip click, clears prior error)
    Pending --> Idle : cancel_move
    Pending --> InFlight : confirm_move (dispatch + optimistic)
    InFlight --> Idle : dispatch succeeds (optimistic sticks)
    InFlight --> Idle : cancel_dispatch (rollback optimistic)
    InFlight --> Error : dispatch fails
    Error --> Idle : next stage_move clears error
    Idle --> [*] : widget destroyed
```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-STATE-KANBAN-MOVE
verified_date: 2026-12-26
verified_against: crates/hkask-kanban-widget/src/move_controller.rs (dispatch_in_flight L61, dispatch_generation L64, optimistic_move L68, dispatch_error L72, pending_move L76, accessors L99-118, stage_move L123, confirm_move L144, cancel_move L159, dispatch_move L173, cancel_dispatch L259); crates/hkask-kanban-widget/src/view.rs (KanbanWidget L102, render_dispatch_status L236, dispatch_error banner L322); evaluate_move removed with the D21 conversation-injector seam (commit fa95c2b8c7) — no evaluate path remains in crates/hkask-kanban-widget/src/
status: VERIFIED
-->

## Goal Lifecycle

[GOAL_INTERFACE.md](../../mcp-servers/hkask-mcp-kata-kanban/GOAL_INTERFACE.md)
is the contract for consent, evidence bounds and recovery. Task Done is not
human acceptance; the host administers assessment, optional human-outcome forecast
scoring and one current recall record without deleting canonical history.

```mermaid
flowchart TD
    A[Confirmed spec and real source] --> B[MCP create - full id and spec digest]
    B --> C[Worker progress and evidence]
    C --> D[Native human ActionChoice]
    D --> E[Retained closure and pending assessment]
    E --> F[goal_assess - blinded exact-input assessment]
    F --> G[Separate findings or visible bounded-backoff retry]
    G --> H[Optional HumanAcceptance forecast resolution]
    G --> I[goal_index_current - revision check]
    H --> I
    I --> J[Replace current recall record and vector]
    J --> K[Record indexed_revision - retain canonical history]
    D --> L[Separate native human correction]
    L --> E
```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-STATE-GOAL-LIFECYCLE
verified_date: 2026-12-26
verified_against: kask/crates/hkask-kata-kanban/src/kanban/types/goal.rs; kask/crates/hkask-kata-kanban/src/kanban/service_impl/goals.rs:321,497,535,586,623,746; crates/agent/src/tools/goal_tools.rs:128-174; kask/crates/kask_bridge/src/goals.rs:18-119,265-378,456-472 (per-stage bounded retry/backoff, drainer, projection)
status: VERIFIED
-->
## See also

- [UI widget diagrams](./ui-widgets.md) — the `KanbanWidget` class diagram
- [Architecture diagrams](./architecture.md) — the tool-port metering the move dispatch flows through
