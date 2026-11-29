---
title: "UI Widget Diagrams — Graph, Kanban, Scenarios"
audience: [architects, developers]
last_updated: 2026-11-28
version: "1.4.0"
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

`crates/hkask-scenarios-widget/src/block.rs::CalibrationSummary` carries optional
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
        +apply(prior) f64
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
        +evidence: HashMap~usize, EvidenceKind~
        +pan
        +zoom
        +hovered
        +selected
        +inference_error: Option~String~
        +focus_handle: FocusHandle
        +new(body, cx) GraphWidget
        +repropagate()
    }
    class create_graph_widget {
        +try_create~GraphWidget~ via VizWidget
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
    create_graph_widget ..> GraphWidget : viz is event_tree
```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-VIZ-GRAPH
verified_date: 2026-10-21
verified_against: crates/hkask-graph-widget/src/block.rs (EvidenceKind::apply, GraphBlockBody, NodeBody); crates/hkask-graph-widget/src/layout.rs (LayoutNode, LayeredLayout, compute_layout); crates/hkask-graph-widget/src/propagate.rs (recompute_marginals, fallible recompute_posteriors); crates/hkask-graph-widget/src/view.rs (GraphWidget::repropagate, comparison_rows, inference_error)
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
column layout (Backlog → Ready → In Progress → Review → Done). It is a
passive renderer: the data comes from the parsed `KanbanBlockBody` (JSON
already in the chat stream, mirroring the combined `kanban_board_list` +
`kanban_task_list` tool responses), not from live MCP fetches. Task moves
are interactive: the move affordance stages a pending move, the user
confirms/cancels, and the controller dispatches `kanban_task_move` via the
governed `shared_tool_invoker()` (metered against the panel persona's call
ceiling; not capability-gated). The move affordance uses the
block's server-authoritative provenance to pick the dispatch server.
Verified current. See [Kanban diagrams](./kanban.md) for the state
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
        +move_controller: KanbanMoveController
        +expanded_descriptions: HashSet~String~
        +detail_open: Option~String~
        +new(body, cx) KanbanWidget
        +render_dispatch_status(cx)
    }
    class create_kanban_widget {
        +try_create~KanbanWidget~ via VizWidget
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
    create_kanban_widget ..> KanbanWidget : viz is kanban
```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-VIZ-KANBAN
verified_date: 2026-11-18
verified_against: crates/hkask-kanban-widget/src/block.rs (KanbanBlockBody L22, ColumnBody L51, TaskBody L67 — activity L85, no gas fields; CommentBody L122, VerificationBody L136, TaskActivityBody L147, board_with_tasks L160); crates/hkask-kanban-widget/src/view.rs (KanbanWidget L98-119 — no disagree_draft, render_dispatch_status L231, KanbanColumn L81, group_tasks_into_columns L791); crates/hkask-kanban-widget/src/move_controller.rs (fields L62-77, stage_move L124, confirm_move L145, cancel_move L160, dispatch_move L174, cancel_dispatch L254)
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

`hkask-scenarios-widget` renders ```` ```scenarios ```` fenced blocks as a
forecasting dashboard: pipeline overview, calibration summary, event matrix,
event-tree list, and recent forecasts. The event-tree DAG itself (`viz:
"event_tree"`) is rendered separately by `hkask-graph-widget`.

**Correction (2026-08-28):** the widget is no longer purely passive — the
pipeline overview's scaffolding rungs are **dispatchable** (T2): a rung click
routes the rung's tool through the governed `ToolInvoker` using the block's
dispatchable provenance (falling back to the hardcoded scenarios server when
provenance is absent). `dispatch_in_flight` / `dispatch_error` /
`dispatch_result` surface the dispatch state; a missing invoker or a
provenance mismatch is a visible error, never a silent no-op.

```mermaid
classDiagram
    class ScenariosBlockBody {
        +viz: Option~String~
        +pipeline: PipelineOverview
        +calibration: Option~CalibrationSummary~
        +event_tree: Option~EventTreeSummary~
        +recent_forecasts: Vec~RecentForecast~
        +provenance: BlockProvenance
        +ontology: Option~String~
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
        +probability: f64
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
        +brier_score: Option~f64~
    }
    class ScaffoldingPrompt {
        +stage: String
        +prompt: String
        +tool_hint: String
    }
    class ScenariosWidget {
        +body: ScenariosBlockBody
        +focus_handle: FocusHandle
        +dispatch_in_flight: Option~String~
        +dispatch_error: Option~String~
        +dispatch_result: Option~String~
        +new(body, cx) ScenariosWidget
        +dispatch_rung(rung_tool, cx)
        +render_pipeline_overview()
        +render_calibration()
        +render_event_matrix()
        +render_event_tree_list()
        +render_recent_forecasts()
    }
    class create_scenarios_widget {
        +try_create~ScenariosWidget~ via VizWidget
    }

    ScenariosBlockBody "1" o-- "1" PipelineOverview : pipeline
    ScenariosBlockBody "1" o-- "0..1" CalibrationSummary : calibration
    ScenariosBlockBody "1" o-- "0..1" EventTreeSummary : event_tree
    ScenariosBlockBody "1" o-- "many" RecentForecast : recent_forecasts
    PipelineOverview "1" o-- "many" RecentForecast : recent_forecasts
    EventTreeSummary "1" o-- "many" EventNode : nodes
    ScenariosWidget --> ScenariosBlockBody
    ScenariosWidget ..> ScaffoldingPrompt : rung click dispatches tool_hint
    ScenariosWidget ..|> gpui_Focusable : Focusable
    ScenariosWidget ..|> gpui_Render : Render
    create_scenarios_widget ..> ScenariosWidget : viz is scenarios
```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-VIZ-SCENARIOS
verified_date: 2026-10-28
verified_against: crates/hkask-scenarios-widget/src/block.rs (ScenariosBlockBody L23, PipelineOverview L49, RecentForecast L63, CalibrationSummary L79, EventTreeSummary L93, EventNode L107); crates/hkask-scenarios-widget/src/view.rs (dispatch fields L37-43, DEFAULT_SERVER fallback L24, dispatch_rung L548, build_dispatch_args provenance routing L551-556, ScaffoldingPrompt L626, scaffolding_for_state L632)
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
- [Kanban diagrams](./kanban.md) — move controller + task status state machines

