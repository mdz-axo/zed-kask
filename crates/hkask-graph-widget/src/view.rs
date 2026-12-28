//! The `GraphWidget` GPUI view — renders the layered event-tree DAG with
//! pan/zoom and interactive set-evidence propagation.
//!
//! Rendering: a `canvas` (sized to the viewport) draws edges + node circles in
//! graph-space pixels, transformed by a fit+zoom+pan map. Labels, the tooltip,
//! and evidence buttons are absolutely-positioned divs overlaid at the same
//! transformed coordinates. The canvas and the overlay share the same
//! transform, computed from the canvas bounds (cached on first paint via the
//! `git_graph` pattern) plus the widget's `pan`/`zoom` state, so they align
//! without per-node hit-areas.
//!
//! Interaction is centralized: `on_mouse_move` pans (left-drag) and hit-tests
//! for hover; `on_click` selects; `on_scroll` zooms around the cursor.
//! Selecting a node reveals evidence buttons (Set P≈90% / ≈10% / Reset);
//! setting evidence runs shared posterior inference on polytrees, otherwise
//! an explicitly limited forward pass. Failed inference shows no numeric value.

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, App, Bounds, ClickEvent, Context, FocusHandle, Focusable, IntoElement, MouseButton,
    MouseDownEvent, MouseMoveEvent, ParentElement, Pixels, Point, Render, Rgba, ScrollEvent,
    StatefulInteractiveElement, Styled, Window, canvas, div, point, prelude::*, px, rgb,
};
use hkask_graph_core::{
    FitPolicy, HitOrder, HitPolicy, ZoomPolicy, hit_test as graph_hit_test,
    screen_to_graph as graph_screen_to_graph, transform as graph_transform, zoom_about_cursor,
};
use theme::ActiveTheme;

use crate::block::{EvidenceKind, GraphBlockBody};
use crate::layout::LayeredLayout;
use crate::propagate;

const NODE_RADIUS: f32 = 12.0;
/// Maximum conditional-table rows rendered per dependency.
const CONDITIONAL_TABLE_MAX_ROWS: usize = 16;
/// Scroll-delta to zoom-factor coefficient and zoom bounds.
const ZOOM_POLICY: ZoomPolicy = ZoomPolicy::new(0.1, 4.0, 0.01);
const FIT_POLICY: FitPolicy = FitPolicy::Uncapped;
const HIT_POLICY: HitPolicy = HitPolicy {
    radius: NODE_RADIUS * 1.6,
    order: HitOrder::Forward,
    inclusive: false,
};

fn probability_label(value: Option<f64>) -> String {
    value.map_or_else(
        || "unavailable".to_owned(),
        |p| format!("{}%", (p * 100.0).round() as u32),
    )
}

/// A saved what-if: a snapshot of the evidence overrides the user explored.
/// The base tree is empty evidence; branches capture non-empty snapshots the
/// user can revert to, load, delete, or compare against base.
struct WhatIfBranch {
    name: String,
    evidence: HashMap<usize, EvidenceKind>,
}

/// One evidence entry exported when the user clicks "Save root evidence".
#[derive(Debug, Clone, PartialEq)]
pub struct EvidenceCommitItem {
    pub event_id: String,
    pub kind: EvidenceKind,
}

/// Callback invoked when the user commits their current what-if evidence
/// overrides back to the scenarios server.
pub type CommitEvidenceCallback =
    Arc<dyn Fn(Vec<EvidenceCommitItem>, &mut Window, &mut App) + Send + Sync>;

/// Format a node's display label with before-and-after delta when evidence
/// moved its probability by at least 0.5 percentage points.
pub(crate) fn format_node_delta_label(
    name: &str,
    base: Option<f64>,
    current: Option<f64>,
    has_evidence: bool,
) -> String {
    if has_evidence
        && let (Some(b), Some(c)) = (base, current)
        && b.is_finite()
        && c.is_finite()
    {
        let base_pct = (b * 100.0).round() as i32;
        let curr_pct = (c * 100.0).round() as i32;
        let delta = curr_pct - base_pct;
        if delta != 0 {
            return format!("{name}  {base_pct}% → {curr_pct}% ({delta:+}%)");
        }
    }
    format!("{name}  {}", probability_label(current))
}

/// Format a node's conditional probability tables as readable "If-Then" rules.
pub(crate) fn format_conditional_rules(body: &GraphBlockBody, node_idx: usize) -> Vec<String> {
    let Some(node) = body.nodes.get(node_idx) else {
        return Vec::new();
    };
    if node.depends_on.is_empty() {
        return Vec::new();
    }
    let name_by_id: HashMap<&str, String> = body
        .nodes
        .iter()
        .map(|n| {
            (
                n.id.as_str(),
                n.name.clone().unwrap_or_else(|| n.id.clone()),
            )
        })
        .collect();

    let mut lines = Vec::new();
    for dep in &node.depends_on {
        let parent_count = dep.parent_event_ids.len();
        let expected_len = 1usize.checked_shl(parent_count as u32).unwrap_or(0);
        if parent_count == 0 || dep.conditionals.len() != expected_len {
            continue;
        }
        for (mask, prob) in dep
            .conditionals
            .iter()
            .enumerate()
            .take(CONDITIONAL_TABLE_MAX_ROWS)
        {
            let clauses: Vec<String> = dep
                .parent_event_ids
                .iter()
                .enumerate()
                .map(|(bit, pid)| {
                    let pname = name_by_id
                        .get(pid.as_str())
                        .cloned()
                        .unwrap_or_else(|| pid.clone());
                    if (mask & (1usize << bit)) != 0 {
                        format!("{pname} happens")
                    } else {
                        format!("{pname} does not happen")
                    }
                })
                .collect();
            let pct = (prob.clamp(0.0, 1.0) * 100.0).round() as u32;
            lines.push(format!("If {} → {pct}%", clauses.join(" AND ")));
        }
        if dep.conditionals.len() > CONDITIONAL_TABLE_MAX_ROWS {
            lines.push(format!(
                "(+{} more combinations)",
                dep.conditionals.len() - CONDITIONAL_TABLE_MAX_ROWS
            ));
        }
    }
    lines
}

/// The graph widget view. Renders inline in agent markdown (via the D18 seam
/// composed by `hkask-viz-core`) or as a standalone panel item.
pub struct GraphWidget {
    /// The parsed block body — source of truth for edges, conditionals, and
    /// base (root) probabilities. Held so evidence overrides can re-propagate.
    body: GraphBlockBody,
    layout: LayeredLayout,
    /// Initial base marginals before any interactive what-if overrides.
    base_marginals: Vec<Option<f64>>,
    /// Evidence overrides: node index → evidence kind (hard clamp or soft
    /// likelihood-ratio update).
    evidence: HashMap<usize, EvidenceKind>,
    pan: Point<Pixels>,
    zoom: f32,
    /// Last mouse position while left-dragging, for pan deltas.
    last_mouse: Option<Point<Pixels>>,
    /// The canvas's last laid-out bounds, set during paint and read in
    /// `render()`/handlers to map between screen and graph coordinates.
    last_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    hovered: Option<usize>,
    selected: Option<usize>,
    /// Saved what-if branches: snapshots of `evidence` the user can reload or
    /// compare against the base (empty-evidence) tree.
    branches: Vec<WhatIfBranch>,
    /// Index into `branches` for the inline compare diff panel; `None` = no
    /// panel. Cleared by `revert_to_base` and `load_branch`.
    compare_branch: Option<usize>,
    /// Whether the DAG is a polytree, enabling backward inference (Pearl π-λ).
    /// Computed once in `new` from the body; used by `repropagate` to choose
    /// between `recompute_posteriors` (polytree) and `recompute_marginals`
    /// (multiply-connected fallback).
    backward_inference_available: bool,
    inference_error: Option<String>,
    /// Optional host callback to persist uncommitted what-if overrides.
    on_commit_evidence: Option<CommitEvidenceCallback>,
    focus_handle: FocusHandle,
}

impl GraphWidget {
    /// Create a new graph widget for the parsed block body.
    pub fn new(body: GraphBlockBody, cx: &mut Context<Self>) -> Self {
        let layout = match crate::layout::compute_layout(&body) {
            Ok(layout) => layout,
            Err(error) => {
                log::warn!("hkask-graph-widget: layout failed: {error}");
                LayeredLayout::empty()
            }
        };
        // Compute polytree status before `body` is moved into the struct.
        let backward_inference_available = crate::propagate::is_polytree(&body);
        // Raw signal for the reask/what-if measurement: counted via tracing
        // target `reg.widget.graph_render`.
        let node_count = body.nodes.len();
        let subject = body.subject.clone().unwrap_or_default();
        tracing::info!(
            target: "reg.widget.graph_render",
            subject = %subject,
            node_count = node_count,
            "REG"
        );
        let base_marginals = layout
            .nodes
            .iter()
            .map(|n| n.marginal_probability)
            .collect();
        Self {
            body,
            layout,
            base_marginals,
            evidence: HashMap::new(),
            pan: point(px(0.0), px(0.0)),
            zoom: 1.0,
            last_mouse: None,
            last_bounds: Rc::new(Cell::new(None)),
            hovered: None,
            selected: None,
            branches: Vec::new(),
            compare_branch: None,
            backward_inference_available,
            inference_error: None,
            on_commit_evidence: None,
            focus_handle: cx.focus_handle(),
        }
    }

    /// Register a host callback invoked when the user clicks "Save root evidence".
    pub fn set_on_commit_evidence(&mut self, callback: CommitEvidenceCallback) {
        self.on_commit_evidence = Some(callback);
    }

    /// Select a node by its event id (for synchronized selection across panel views).
    pub fn select_event(&mut self, event_id: &str, cx: &mut Context<Self>) {
        self.selected = self.body.nodes.iter().position(|n| n.id == event_id);
        cx.notify();
    }

    /// Read the applied selection for the rendering benchmark's correctness check.
    #[cfg(feature = "bench-support")]
    pub fn selected_event_id(&self) -> Option<&str> {
        self.selected
            .and_then(|index| self.body.nodes.get(index))
            .map(|node| node.id.as_str())
    }

    /// Collect the current evidence overrides in deterministic node order.
    fn commit_items(&self) -> Vec<EvidenceCommitItem> {
        let mut items: Vec<(usize, EvidenceCommitItem)> = self
            .evidence
            .iter()
            .filter_map(|(&idx, &kind)| {
                self.body.nodes.get(idx).map(|node| {
                    (
                        idx,
                        EvidenceCommitItem {
                            event_id: node.id.clone(),
                            kind,
                        },
                    )
                })
            })
            .collect();
        items.sort_by_key(|(idx, _)| *idx);
        items.into_iter().map(|(_, item)| item).collect()
    }

    /// Set a node's probability as observed hard evidence and re-propagate.
    fn set_evidence(&mut self, idx: usize, value: f64, cx: &mut Context<Self>) {
        self.set_evidence_kind(idx, EvidenceKind::Hard(value), cx);
    }

    /// Set a node's evidence as a soft likelihood-ratio update and re-propagate.
    /// `likelihood_ratio` is P(evidence | node=true) / P(evidence | node=false).
    fn set_soft_evidence(&mut self, idx: usize, likelihood_ratio: f64, cx: &mut Context<Self>) {
        self.set_evidence_kind(idx, EvidenceKind::Soft(likelihood_ratio), cx);
    }

    fn set_evidence_kind(&mut self, idx: usize, kind: EvidenceKind, cx: &mut Context<Self>) {
        self.evidence.insert(idx, kind);
        tracing::info!(
            target: "reg.widget.evidence_set",
            node_idx = idx,
            evidence_count = self.evidence.len(),
            "REG"
        );
        self.repropagate(cx);
    }

    /// Clear evidence on a node and re-propagate back to the base tree.
    fn reset_evidence(&mut self, idx: usize, cx: &mut Context<Self>) {
        self.evidence.remove(&idx);
        self.repropagate(cx);
    }

    fn marginals_for(
        &self,
        evidence: &HashMap<usize, EvidenceKind>,
    ) -> Result<Vec<f64>, hkask_forecast::posterior::PosteriorError> {
        if self.backward_inference_available && !evidence.is_empty() {
            propagate::recompute_posteriors(&self.body, &self.layout.topo_order, evidence)
        } else {
            Ok(propagate::recompute_marginals(
                &self.body,
                &self.layout.topo_order,
                evidence,
            ))
        }
    }

    /// Recompute every node's marginal from the body + evidence and refresh the
    /// display values (marginal probability + certainty tier) on the layout.
    ///
    /// Uses backward inference (`recompute_posteriors`, Pearl π-λ) when the DAG
    /// is a polytree and evidence is set — so evidence on a leaf propagates to
    /// its parents. Falls back to forward-only `recompute_marginals` for
    /// multiply-connected DAGs, with a `tracing::warn!` so an operator can
    /// distinguish "no evidence" from "backward inference unavailable."
    fn repropagate(&mut self, cx: &mut Context<Self>) {
        if self.evidence.is_empty() {
            // GI-123: when all overrides are cleared, restore the exact
            // supplied base marginals rather than recomputing an approximation
            // that may drift from the initial render.
            self.inference_error = None;
            for (i, node) in self.layout.nodes.iter_mut().enumerate() {
                node.marginal_probability = self.base_marginals.get(i).copied().flatten();
                node.certainty_tier = node
                    .marginal_probability
                    .map(|p| hkask_forecast::certainty_tier(p).to_string());
            }
            cx.notify();
            return;
        }
        if !self.backward_inference_available && !self.evidence.is_empty() {
            tracing::warn!(
                target: "hkask-graph-widget",
                "DAG is multiply-connected; backward inference requires a polytree, falling back to forward-only marginalization"
            );
        }
        let marginals = self.marginals_for(&self.evidence);
        self.inference_error = marginals.as_ref().err().map(ToString::to_string);
        if let Err(error) = &marginals {
            tracing::warn!(target: "hkask-graph-widget", %error, "posterior inference unavailable");
        }
        for (i, node) in self.layout.nodes.iter_mut().enumerate() {
            let base = self.base_marginals.get(i).copied().flatten();
            node.marginal_probability = match marginals.as_ref().ok() {
                Some(values) => match base {
                    Some(_) => values.get(i).copied(),
                    // A node whose block carried no marginal must not
                    // acquire a fabricated 0% on recompute. Hard evidence is
                    // a real observation; soft evidence cannot update an
                    // unknown prior.
                    None => match self.evidence.get(&i) {
                        Some(EvidenceKind::Hard(value)) => Some(*value),
                        _ => None,
                    },
                },
                None => None,
            };
            node.certainty_tier = node
                .marginal_probability
                .map(|p| hkask_forecast::certainty_tier(p).to_string());
        }
        cx.notify();
    }

    /// Save the current evidence overrides as a named what-if branch. No-op
    /// when evidence is empty (the base tree is not saved as a branch).
    fn save_branch(&mut self, cx: &mut Context<Self>) {
        if !self.evidence.is_empty() {
            self.branches.push(WhatIfBranch {
                name: format!("what-if {}", self.branches.len() + 1),
                evidence: self.evidence.clone(),
            });
            cx.notify();
        }
    }

    /// Discard all evidence overrides and return to the agent's base tree.
    /// Also clears the compare panel — no comparing against a branch while at
    /// base.
    fn revert_to_base(&mut self, cx: &mut Context<Self>) {
        self.evidence.clear();
        self.compare_branch = None;
        self.repropagate(cx);
    }

    /// Load a saved branch's evidence overrides as the live view. No-op on an
    /// out-of-bounds index. Clears the compare panel — the loaded branch is
    /// the live view now, not a compare target.
    fn load_branch(&mut self, idx: usize, cx: &mut Context<Self>) {
        if let Some(branch) = self.branches.get(idx) {
            self.evidence = branch.evidence.clone();
            self.compare_branch = None;
            self.repropagate(cx);
        }
    }

    /// Delete a saved branch. No-op on an out-of-bounds index. Adjusts
    /// `compare_branch` so it stays valid or clears it if it pointed at the
    /// deleted branch.
    fn delete_branch(&mut self, idx: usize, cx: &mut Context<Self>) {
        if idx >= self.branches.len() {
            return;
        }
        self.branches.remove(idx);
        match self.compare_branch {
            Some(current) if current == idx => self.compare_branch = None,
            Some(current) if current > idx => self.compare_branch = Some(current - 1),
            _ => {}
        }
        cx.notify();
    }

    /// Toggle the compare diff panel for a saved branch. No-op on an
    /// out-of-bounds index.
    fn toggle_compare(&mut self, idx: usize, cx: &mut Context<Self>) {
        if idx >= self.branches.len() {
            return;
        }
        self.compare_branch = if self.compare_branch == Some(idx) {
            None
        } else {
            Some(idx)
        };
        cx.notify();
    }

    /// Convert a screen (window) point to graph-space coordinates.
    fn screen_to_graph(
        &self,
        screen: Point<Pixels>,
        bounds: Bounds<Pixels>,
    ) -> Option<Point<Pixels>> {
        graph_screen_to_graph(
            screen,
            bounds,
            self.layout.width,
            self.layout.height,
            self.pan,
            self.zoom,
            FIT_POLICY,
        )
    }

    /// Find the node (if any) under a graph-space point.
    fn node_at(&self, graph: Point<Pixels>) -> Option<usize> {
        graph_hit_test(
            self.layout.nodes.iter().map(|node| node.position),
            graph,
            HIT_POLICY,
        )
    }

    fn handle_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) {
        // Record the press position so the next mouse-move can pan from here.
        self.last_mouse = Some(event.position);
    }

    fn handle_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(bounds) = self.last_bounds.get() else {
            return;
        };
        // Pan while the left button is held.
        if event.pressed_button == Some(MouseButton::Left) {
            if let Some(last) = self.last_mouse {
                let delta = event.position - last;
                self.pan += delta;
                self.last_mouse = Some(event.position);
                cx.notify();
            }
            return;
        }
        self.last_mouse = None;
        // Otherwise, hit-test for hover.
        let Some(graph) = self.screen_to_graph(event.position, bounds) else {
            return;
        };
        let hit = self.node_at(graph);
        if hit != self.hovered {
            self.hovered = hit;
            cx.notify();
        }
    }

    fn handle_click(&mut self, event: &ClickEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(bounds) = self.last_bounds.get() else {
            return;
        };
        let Some(graph) = self.screen_to_graph(event.position(), bounds) else {
            return;
        };
        self.selected = self.node_at(graph);
        self.last_mouse = None;
        cx.notify();
    }

    fn handle_scroll(&mut self, event: &ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(bounds) = self.last_bounds.get() else {
            return;
        };
        let delta_y = event.delta.pixel_delta(window.line_height()).y.as_f32();
        let Some((new_zoom, new_pan)) = zoom_about_cursor(
            bounds,
            self.layout.width,
            self.layout.height,
            self.pan,
            self.zoom,
            event.position,
            delta_y,
            ZOOM_POLICY,
            FIT_POLICY,
        ) else {
            return;
        };
        self.zoom = new_zoom;
        self.pan = new_pan;
        cx.notify();
    }

    /// Subject for the header (the body's subject, if any).
    fn subject_for_header(&self) -> String {
        self.body.subject.clone().unwrap_or_default()
    }

    /// The server's joint is for the base model. The preview computes only marginals.
    fn header_probability(&self) -> Option<(&'static str, f64)> {
        if self.inference_error.is_some() || !self.evidence.is_empty() {
            return None;
        }
        self.body.joint_probability.map(|p| ("joint", p))
    }

    fn comparison_rows(
        &self,
        branch: &WhatIfBranch,
    ) -> Result<Vec<String>, hkask_forecast::posterior::PosteriorError> {
        let base = self.marginals_for(&HashMap::new())?;
        let compared = self.marginals_for(&branch.evidence)?;
        Ok(self
            .body
            .nodes
            .iter()
            .enumerate()
            .map(|(i, node)| {
                let base_pct = (base[i] * 100.0).round() as i32;
                let branch_pct = (compared[i] * 100.0).round() as i32;
                let name = node.name.clone().unwrap_or_else(|| node.id.clone());
                format!(
                    "{name}: {base_pct}% → {branch_pct}% (Δ{:+}%)",
                    branch_pct - base_pct
                )
            })
            .collect())
    }

    fn inference_note(&self) -> Option<String> {
        if let Some(error) = &self.inference_error {
            Some(format!("inference unavailable: {error}"))
        } else if !self.backward_inference_available && !self.evidence.is_empty() {
            Some("backward inference unavailable for this graph shape — evidence propagates forward only".to_owned())
        } else {
            None
        }
    }
}

impl Focusable for GraphWidget {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

// A what-if the user explored (evidence was set) is being lost because the
// widget is dropped without a saved branch (the widget has no branches).
// Counted via tracing target `reg.widget.whatif_discarded`; paired with
// `reg.widget.evidence_set` to form the discard rate.
impl Drop for GraphWidget {
    fn drop(&mut self) {
        if !self.evidence.is_empty() {
            tracing::info!(
                target: "reg.widget.whatif_discarded",
                subject = %self.body.subject.clone().unwrap_or_default(),
                node_count = self.body.nodes.len(),
                evidence_count = self.evidence.len(),
                "REG",
            );
        }
    }
}

impl Render for GraphWidget {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.layout.nodes.is_empty() {
            return div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_color(cx.theme().colors().text_muted)
                .child("Empty graph — no nodes to lay out.")
                .into_any_element();
        }

        let bounds = self.last_bounds.get();

        // Canvas: draws edges + node circles using its OWN bounds (fresh each
        // paint) + the captured pan/zoom. Caches bounds for the overlay/hit-tests
        // and requests one re-render on the first paint so labels appear.
        let draw_layout = self.layout.clone();
        let draw_hovered = self.hovered;
        let draw_selected = self.selected;
        let draw_pan = self.pan;
        let draw_zoom = self.zoom;
        let last_bounds = self.last_bounds.clone();
        let graph_canvas = canvas(
            move |_, _, _| {},
            move |bounds: Bounds<Pixels>, _: (), window: &mut Window, cx: &mut App| {
                let bounds_changed = last_bounds.replace(Some(bounds)) != Some(bounds);
                let (scale, ox, oy) = graph_transform(
                    bounds,
                    draw_layout.width,
                    draw_layout.height,
                    draw_pan,
                    draw_zoom,
                    FIT_POLICY,
                );
                draw_graph(
                    &draw_layout,
                    ox,
                    oy,
                    scale,
                    draw_hovered,
                    draw_selected,
                    window,
                    cx,
                );
                if bounds_changed {
                    // Bounds became known or changed — re-render so the label overlay,
                    // which reads cached bounds, repositions on the next frame.
                    window.request_animation_frame();
                }
            },
        )
        .size_full()
        .absolute();

        // Overlay: labels + tooltip + evidence buttons, positioned from the
        // cached bounds + transform (container-relative coords).
        let mut overlays: Vec<AnyElement> = Vec::new();
        if let Some(bounds) = bounds {
            let (scale, ox, oy) = graph_transform(
                bounds,
                self.layout.width,
                self.layout.height,
                self.pan,
                self.zoom,
                FIT_POLICY,
            );
            let bx = bounds.origin.x.as_f32();
            let by = bounds.origin.y.as_f32();
            let has_evidence = !self.evidence.is_empty();
            for (idx, node) in self.layout.nodes.iter().enumerate() {
                let sx = ox + node.position.x.as_f32() * scale - bx;
                let sy = oy + node.position.y.as_f32() * scale - by;
                let base_p = self.base_marginals.get(idx).copied().flatten();
                let label = format_node_delta_label(
                    &node.name,
                    base_p,
                    node.marginal_probability,
                    has_evidence,
                );
                overlays.push(
                    div()
                        .absolute()
                        .left(px(sx + NODE_RADIUS + 6.0))
                        .top(px(sy - 8.0))
                        .text_xs()
                        .text_color(cx.theme().colors().text)
                        .child(label)
                        .into_any_element(),
                );
            }

            // Tooltip + evidence controls for the hovered/selected node.
            let focus = self.hovered.or(self.selected);
            if let Some((idx, node)) = focus.and_then(|i| self.layout.nodes.get(i).map(|n| (i, n)))
            {
                let sx = ox + node.position.x.as_f32() * scale - bx;
                let sy = oy + node.position.y.as_f32() * scale - by;
                let is_evidence = self.evidence.contains_key(&idx);
                let text_color = cx.theme().colors().text;
                let muted = cx.theme().colors().text_muted;
                let accent = cx.theme().colors().text_accent;
                let surface = cx.theme().colors().elevated_surface_background;
                let border = cx.theme().colors().border;

                let rules = format_conditional_rules(&self.body, idx);
                let approx_note = self.body.approximation_note.clone();
                let tip = div()
                    .absolute()
                    .left(px(sx + NODE_RADIUS + 10.0))
                    .top(px(sy - 70.0))
                    .p_2()
                    .bg(surface)
                    .border_1()
                    .border_color(border)
                    .max_w(px(360.0))
                    .child(
                        div()
                            .text_xs()
                            .text_color(text_color)
                            .child(node.name.clone()),
                    )
                    .when_some(node.question.as_ref(), |t, q| {
                        t.child(div().text_xs().text_color(muted).child(q.clone()))
                    })
                    .child(div().text_xs().text_color(accent).child(format!(
                        "P = {}",
                        probability_label(node.marginal_probability)
                    )))
                    .when(!rules.is_empty(), |t| {
                        let mut box_div = div()
                            .mt_1()
                            .pt_1()
                            .border_t_1()
                            .border_color(border)
                            .child(div().text_xs().text_color(muted).child("If-Then Rules:"));
                        for line in rules {
                            box_div =
                                box_div.child(div().text_xs().text_color(text_color).child(line));
                        }
                        if let Some(note) = approx_note {
                            box_div = box_div.child(div().text_xs().text_color(muted).child(note));
                        }
                        t.child(box_div)
                    })
                    .when(is_evidence, |t| {
                        t.child(div().text_xs().text_color(muted).child("evidence override"))
                    })
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_1()
                            .mt_1()
                            .child(
                                div()
                                    .id(("ev-90", idx))
                                    .text_xs()
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.set_evidence(idx, 0.9, cx);
                                        cx.stop_propagation();
                                    }))
                                    .child("Constrain P to 90%"),
                            )
                            .child(
                                div()
                                    .id(("ev-10", idx))
                                    .text_xs()
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.set_evidence(idx, 0.1, cx);
                                        cx.stop_propagation();
                                    }))
                                    .child("Constrain P to 10%"),
                            )
                            .children(
                                [(false, "Observe false"), (true, "Observe true")]
                                    .into_iter()
                                    .map(|(occurred, label)| {
                                        div()
                                            .id((
                                                if occurred { "ev-true" } else { "ev-false" },
                                                idx,
                                            ))
                                            .text_xs()
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.set_evidence(
                                                    idx,
                                                    if occurred { 1.0 } else { 0.0 },
                                                    cx,
                                                );
                                                cx.stop_propagation();
                                            }))
                                            .child(label)
                                    }),
                            )
                            .child(
                                div()
                                    .id(("ev-soft", idx))
                                    .text_xs()
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        // Soft evidence: likelihood ratio 3:1 (moderate
                                        // "I have evidence this is more likely" signal).
                                        // The Bayesian update moves the marginal toward 1
                                        // without clamping, then propagates.
                                        this.set_soft_evidence(idx, 3.0, cx);
                                        cx.stop_propagation();
                                    }))
                                    .child("Assume LR 3:1"),
                            )
                            .when(is_evidence, |t| {
                                t.child(
                                    div()
                                        .id(("ev-reset", idx))
                                        .text_xs()
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.reset_evidence(idx, cx);
                                            cx.stop_propagation();
                                        }))
                                        .child("Reset"),
                                )
                            }),
                    );
                overlays.push(tip.into_any_element());
            }
        }

        let header = div()
            .flex()
            .gap_2()
            .items_center()
            .text_xs()
            .text_color(cx.theme().colors().text_muted)
            .child(self.subject_for_header())
            .when_some(self.header_probability(), |t, (label, probability)| {
                t.child(format!(
                    "   {label} = {}%",
                    (probability * 100.0).round() as u32
                ))
            })
            .when_some(self.inference_note(), |t, note| {
                t.child(format!("   ({note})"))
            });

        // What-if branch controls: save/revert + per-branch load/compare/delete.
        let mut branch_chips: Vec<AnyElement> = Vec::new();
        for (i, branch) in self.branches.iter().enumerate() {
            let is_compare = self.compare_branch == Some(i);
            branch_chips.push(
                div()
                    .id(("whatif-load", i))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.load_branch(i, cx);
                        cx.stop_propagation();
                    }))
                    .child(format!("{}: Load", branch.name))
                    .into_any_element(),
            );
            branch_chips.push(
                div()
                    .id(("whatif-compare", i))
                    .cursor_pointer()
                    .when(is_compare, |t| {
                        t.text_color(cx.theme().colors().text_accent)
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_compare(i, cx);
                        cx.stop_propagation();
                    }))
                    .child("Compare")
                    .into_any_element(),
            );
            branch_chips.push(
                div()
                    .id(("whatif-delete", i))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.delete_branch(i, cx);
                        cx.stop_propagation();
                    }))
                    .child("×")
                    .into_any_element(),
            );
        }
        let can_commit = !self.evidence.is_empty()
            && self.on_commit_evidence.is_some()
            && self.backward_inference_available
            && self.inference_error.is_none()
            && self.evidence.keys().all(|&index| {
                self.body
                    .nodes
                    .get(index)
                    .is_some_and(|node| node.parent_ids().is_empty())
            });
        let controls = div()
            .flex()
            .flex_wrap()
            .gap_1()
            .text_xs()
            .when(can_commit, |t| {
                t.child(
                    div()
                        .id("whatif-commit")
                        .cursor_pointer()
                        .text_color(cx.theme().colors().text_accent)
                        .on_click(cx.listener(|this, _, window, cx| {
                            if let Some(cb) = this.on_commit_evidence.clone() {
                                let items = this.commit_items();
                                cb(items, window, cx);
                            }
                            cx.stop_propagation();
                        }))
                        .child("Save root evidence"),
                )
            })
            .when(!can_commit && !self.evidence.is_empty() && self.on_commit_evidence.is_some() && self.inference_error.is_none(), |t| {
                t.child(div().child("Preview only — saving requires a singly connected graph and evidence on roots only."))
            })
            .when(!self.evidence.is_empty(), |t| {
                t.child(
                    div()
                        .id("whatif-save")
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.save_branch(cx);
                            cx.stop_propagation();
                        }))
                        .child("Save what-if"),
                )
                .child(
                    div()
                        .id("whatif-revert")
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.revert_to_base(cx);
                            cx.stop_propagation();
                        }))
                        .child("Revert to base"),
                )
            })
            .children(branch_chips);

        // Compare diff panel: recompute base vs branch marginals fresh each
        // render (no stale snapshot) and list per-node deltas. Reads
        // `self.branches[idx].evidence` at render time so it tracks edits.
        let compare_panel = self
            .compare_branch
            .and_then(|idx| self.branches.get(idx).map(|branch| (idx, branch)))
            .map(|(_idx, branch)| {
                let labels = match self.comparison_rows(branch) {
                    Ok(rows) => rows,
                    Err(error) => vec![format!("Comparison unavailable: {error}")],
                };
                let rows: Vec<AnyElement> = labels
                    .into_iter()
                    .map(|row| div().child(row).into_any_element())
                    .collect();
                div()
                    .p_2()
                    .bg(cx.theme().colors().elevated_surface_background)
                    .border_1()
                    .border_color(cx.theme().colors().border)
                    .text_xs()
                    .child(div().text_color(cx.theme().colors().text).child(format!(
                        "Compare: {} vs base{}",
                        branch.name,
                        if self.backward_inference_available {
                            ""
                        } else {
                            " (forward-only estimates)"
                        }
                    )))
                    .children(rows)
            });

        div()
            .id("graph-widget")
            .size_full()
            .overflow_hidden()
            .relative()
            .flex()
            .flex_col()
            .child(header)
            .child(controls)
            .when_some(compare_panel, |t, panel| t.child(panel))
            .child(
                div()
                    .flex_1()
                    .relative()
                    .min_h_0()
                    .child(graph_canvas)
                    .children(overlays),
            )
            .on_mouse_move(cx.listener(Self::handle_mouse_move))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::handle_mouse_down))
            .on_click(cx.listener(Self::handle_click))
            .on_scroll(cx.listener(Self::handle_scroll))
            .into_any_element()
    }
}

/// Draw edges + node circles (and a highlight ring for hovered/selected) in
/// screen-space, given the transform origin and scale.
fn draw_graph(
    layout: &LayeredLayout,
    ox: f32,
    oy: f32,
    scale: f32,
    hovered: Option<usize>,
    selected: Option<usize>,
    window: &mut Window,
    cx: &App,
) {
    let edge_color = cx.theme().colors().border;

    for (parent, child) in &layout.edges {
        let from = layout.nodes[*parent].position;
        let to = layout.nodes[*child].position;
        let mut builder = gpui::PathBuilder::stroke(px(1.5));
        builder.move_to(point(
            px(ox + from.x.as_f32() * scale),
            px(oy + from.y.as_f32() * scale),
        ));
        builder.line_to(point(
            px(ox + to.x.as_f32() * scale),
            px(oy + to.y.as_f32() * scale),
        ));
        if let Ok(path) = builder.build() {
            window.paint_path(path, edge_color);
        }
    }

    for (idx, node) in layout.nodes.iter().enumerate() {
        let center = point(
            px(ox + node.position.x.as_f32() * scale),
            px(oy + node.position.y.as_f32() * scale),
        );
        let color = node_color(&node.certainty_tier);
        let radius = px(NODE_RADIUS * scale.max(0.4));
        draw_circle(center, radius, color, window);
        if hovered == Some(idx) || selected == Some(idx) {
            draw_ring(
                center,
                px(NODE_RADIUS * scale.max(0.4) + 4.0),
                cx.theme().colors().text_accent,
                window,
            );
        }
    }
}

fn node_color(certainty: &Option<String>) -> Rgba {
    match certainty.as_deref() {
        Some("proximate") => rgb(0x4CAF50), // green — ≥67%
        Some("probable") => rgb(0xFFA726),  // amber — 33–66%
        Some("possible") => rgb(0xEF5350),  // red — <33%
        _ => rgb(0x607D8B),                 // neutral — unknown/none
    }
}

fn draw_circle(center: Point<Pixels>, radius: Pixels, color: Rgba, window: &mut Window) {
    let mut builder = gpui::PathBuilder::fill();
    builder.move_to(point(center.x + radius, center.y));
    builder.arc_to(
        point(radius, radius),
        px(0.0),
        false,
        true,
        point(center.x - radius, center.y),
    );
    builder.arc_to(
        point(radius, radius),
        px(0.0),
        false,
        true,
        point(center.x + radius, center.y),
    );
    builder.close();
    if let Ok(path) = builder.build() {
        window.paint_path(path, color);
    }
}

fn draw_ring(center: Point<Pixels>, radius: Pixels, color: gpui::Hsla, window: &mut Window) {
    let mut builder = gpui::PathBuilder::stroke(px(2.0));
    builder.move_to(point(center.x + radius, center.y));
    builder.arc_to(
        point(radius, radius),
        px(0.0),
        false,
        true,
        point(center.x - radius, center.y),
    );
    builder.arc_to(
        point(radius, radius),
        px(0.0),
        false,
        true,
        point(center.x + radius, center.y),
    );
    builder.close();
    if let Ok(path) = builder.build() {
        window.paint_path(path, color);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::block::{DependencyBody, EvidenceKind, GraphBlockBody, NodeBody};

    /// Two-node body: `a` (root, P=0.5) → `b` (conditionals [0.1, 0.6]).
    /// Base P(b) = 0.1*0.5 + 0.6*0.5 = 0.35.
    fn make_body() -> GraphBlockBody {
        let a = NodeBody {
            id: "a".into(),
            name: Some("a".into()),
            question: None,
            marginal_probability: Some(0.5),
            depends_on: Vec::new(),
            parents: Vec::new(),
        };
        let b = NodeBody {
            id: "b".into(),
            name: Some("b".into()),
            question: None,
            marginal_probability: Some(0.0),
            depends_on: vec![DependencyBody {
                parent_event_ids: vec!["a".into()],
                conditionals: vec![0.1, 0.6],
            }],
            parents: Vec::new(),
        };
        GraphBlockBody {
            viz: Some("event_tree".into()),
            subject: None,
            joint_probability: None,
            approximation_note: None,
            nodes: vec![a, b],
        }
    }

    #[gpui::test]
    async fn save_branch_stores_current_evidence(cx: &mut gpui::TestAppContext) {
        let widget = cx.new(|cx| GraphWidget::new(make_body(), cx));
        widget.update(cx, |w, cx| w.set_evidence(0, 0.9, cx));
        widget.update(cx, |w, cx| w.save_branch(cx));
        assert_eq!(widget.read_with(cx, |w, _| w.branches.len()), 1);
        let evidence = widget.read_with(cx, |w, _| w.branches[0].evidence.clone());
        let mut expected = HashMap::new();
        expected.insert(0, EvidenceKind::Hard(0.9));
        assert_eq!(evidence, expected);
    }

    #[gpui::test]
    async fn saved_branch_comparison_uses_updated_ancestor(cx: &mut gpui::TestAppContext) {
        let widget = cx.new(|cx| GraphWidget::new(make_body(), cx));
        widget.update(cx, |w, cx| w.set_evidence(1, 0.9, cx));
        widget.update(cx, |w, cx| w.save_branch(cx));
        widget.update(cx, |w, cx| w.revert_to_base(cx));
        let rows = widget.read_with(cx, |w, _| {
            w.comparison_rows(&w.branches[0])
                .expect("supported saved evidence")
        });
        // .9 * (.5*.6/.35) + .1 * (.5*.4/.65) = .8021978...
        assert_eq!(rows[0], "a: 50% → 80% (Δ+30%)");
    }

    #[gpui::test]
    async fn save_branch_noop_when_evidence_empty(cx: &mut gpui::TestAppContext) {
        let widget = cx.new(|cx| GraphWidget::new(make_body(), cx));
        widget.update(cx, |w, cx| w.save_branch(cx));
        assert_eq!(widget.read_with(cx, |w, _| w.branches.len()), 0);
    }

    #[gpui::test]
    async fn revert_to_base_clears_evidence(cx: &mut gpui::TestAppContext) {
        let widget = cx.new(|cx| GraphWidget::new(make_body(), cx));
        widget.update(cx, |w, cx| w.set_evidence(0, 0.9, cx));
        assert!(!widget.read_with(cx, |w, _| w.evidence.is_empty()));
        widget.update(cx, |w, cx| w.revert_to_base(cx));
        assert!(widget.read_with(cx, |w, _| w.evidence.is_empty()));
        assert_eq!(widget.read_with(cx, |w, _| w.compare_branch), None);
    }

    #[gpui::test]
    async fn header_withholds_joint_during_evidence_preview(cx: &mut gpui::TestAppContext) {
        let mut body = make_body();
        body.joint_probability = Some(0.999);
        let widget = cx.new(|cx| GraphWidget::new(body, cx));
        assert_eq!(
            widget.read_with(cx, |w, _| w.header_probability()),
            Some(("joint", 0.999))
        );
        widget.update(cx, |w, cx| w.set_evidence(0, 0.9, cx));
        assert_eq!(widget.read_with(cx, |w, _| w.header_probability()), None);
        widget.update(cx, |w, cx| w.revert_to_base(cx));
        assert_eq!(
            widget.read_with(cx, |w, _| w.header_probability()),
            Some(("joint", 0.999))
        );
    }

    #[gpui::test]
    async fn impossible_evidence_clears_numbers_and_reset_recovers(cx: &mut gpui::TestAppContext) {
        let mut body = make_body();
        body.nodes[1].depends_on[0].conditionals = vec![0.0, 1.0];
        let widget = cx.new(|cx| GraphWidget::new(body, cx));
        widget.update(cx, |w, cx| w.set_evidence(0, 1.0, cx));
        widget.update(cx, |w, cx| w.set_evidence(1, 0.0, cx));
        widget.update(cx, |w, cx| w.save_branch(cx));
        widget.read_with(cx, |w, _| {
            assert!(
                w.layout
                    .nodes
                    .iter()
                    .all(|node| node.marginal_probability.is_none())
            );
            assert_eq!(w.header_probability(), None);
            assert!(w.comparison_rows(&w.branches[0]).is_err());
            assert!(
                w.inference_note()
                    .expect("visible error note")
                    .contains("inference unavailable")
            );
            assert_eq!(
                probability_label(w.layout.nodes[0].marginal_probability),
                "unavailable"
            );
        });
        widget.update(cx, |w, cx| w.reset_evidence(0, cx));
        widget.read_with(cx, |w, _| {
            assert!(w.inference_error.is_none());
            assert_eq!(w.layout.nodes[0].marginal_probability, Some(0.0));
            assert_eq!(
                probability_label(w.layout.nodes[0].marginal_probability),
                "0%"
            );
        });
    }

    #[gpui::test]
    async fn missing_base_marginal_stays_none_after_evidence_reset(cx: &mut gpui::TestAppContext) {
        let mut body = make_body();
        body.nodes[0].marginal_probability = None;
        let widget = cx.new(|cx| GraphWidget::new(body, cx));
        // Keep this on the forward-only path: the fixture's zero base for
        // the child makes the exact backward solver reject the evidence, and
        // this test is about preserving an unknown base, not solver errors.
        widget.update(cx, |w, _| w.backward_inference_available = false);

        widget.update(cx, |w, cx| w.set_evidence(0, 0.9, cx));
        assert_eq!(
            widget.read_with(cx, |w, _| w.layout.nodes[0].marginal_probability),
            Some(0.9),
            "hard evidence is a real observation"
        );

        widget.update(cx, |w, cx| w.reset_evidence(0, cx));
        widget.read_with(cx, |w, _| {
            assert_eq!(
                w.layout.nodes[0].marginal_probability, None,
                "clearing evidence must not turn an unknown base into 0%"
            );
            assert_eq!(w.layout.nodes[0].certainty_tier, None);
        });
    }

    #[gpui::test]
    async fn soft_evidence_updates_marginal_without_clamping(cx: &mut gpui::TestAppContext) {
        // make_body: a (root, P=0.5) → b (conditionals [0.1, 0.6]).
        // Base P(b) = 0.1*0.5 + 0.6*0.5 = 0.35.
        // Soft evidence on a with LR=3.0: P'(a) = 0.5*3 / (0.5*3 + 0.5) = 0.75.
        // Then P(b) re-propagates: 0.1*0.25 + 0.6*0.75 = 0.025 + 0.45 = 0.475.
        let widget = cx.new(|cx| GraphWidget::new(make_body(), cx));
        widget.update(cx, |w, cx| w.set_soft_evidence(0, 3.0, cx));
        let marginals = widget.read_with(cx, |w, _| {
            w.layout
                .nodes
                .iter()
                .map(|n| n.marginal_probability.unwrap_or(0.0))
                .collect::<Vec<_>>()
        });
        // P(a) should be 0.75 (Bayesian update, not clamped).
        assert!(
            (marginals[0] - 0.75).abs() < 1e-6,
            "P(a) = {}, expected 0.75",
            marginals[0]
        );
        // P(b) should re-propagate to 0.475.
        assert!(
            (marginals[1] - 0.475).abs() < 1e-6,
            "P(b) = {}, expected 0.475",
            marginals[1]
        );
    }

    #[gpui::test]
    async fn load_branch_restores_evidence(cx: &mut gpui::TestAppContext) {
        let widget = cx.new(|cx| GraphWidget::new(make_body(), cx));
        widget.update(cx, |w, cx| w.set_evidence(0, 0.9, cx));
        widget.update(cx, |w, cx| w.save_branch(cx));
        let saved = widget.read_with(cx, |w, _| w.branches[0].evidence.clone());
        widget.update(cx, |w, cx| w.revert_to_base(cx));
        assert!(widget.read_with(cx, |w, _| w.evidence.is_empty()));
        widget.update(cx, |w, cx| w.load_branch(0, cx));
        assert_eq!(widget.read_with(cx, |w, _| w.evidence.clone()), saved);
        assert_eq!(widget.read_with(cx, |w, _| w.compare_branch), None);
    }

    #[gpui::test]
    async fn delete_branch_adjusts_compare_index(cx: &mut gpui::TestAppContext) {
        let widget = cx.new(|cx| GraphWidget::new(make_body(), cx));
        widget.update(cx, |w, cx| w.set_evidence(0, 0.9, cx));
        widget.update(cx, |w, cx| w.save_branch(cx));
        widget.update(cx, |w, cx| w.set_evidence(0, 0.1, cx));
        widget.update(cx, |w, cx| w.save_branch(cx));
        assert_eq!(widget.read_with(cx, |w, _| w.branches.len()), 2);
        widget.update(cx, |w, cx| w.toggle_compare(1, cx));
        assert_eq!(widget.read_with(cx, |w, _| w.compare_branch), Some(1));
        widget.update(cx, |w, cx| w.delete_branch(0, cx));
        // The compared branch shifted from index 1 to index 0 after removal.
        assert_eq!(widget.read_with(cx, |w, _| w.compare_branch), Some(0));
        assert_eq!(widget.read_with(cx, |w, _| w.branches.len()), 1);
    }

    #[gpui::test]
    async fn toggle_compare_toggles(cx: &mut gpui::TestAppContext) {
        let widget = cx.new(|cx| GraphWidget::new(make_body(), cx));
        widget.update(cx, |w, cx| w.set_evidence(0, 0.9, cx));
        widget.update(cx, |w, cx| w.save_branch(cx));
        widget.update(cx, |w, cx| w.toggle_compare(0, cx));
        assert_eq!(widget.read_with(cx, |w, _| w.compare_branch), Some(0));
        widget.update(cx, |w, cx| w.toggle_compare(0, cx));
        assert_eq!(widget.read_with(cx, |w, _| w.compare_branch), None);
    }

    #[gpui::test]
    async fn delete_branch_clears_compare_when_pointing_at_deleted(cx: &mut gpui::TestAppContext) {
        let widget = cx.new(|cx| GraphWidget::new(make_body(), cx));
        widget.update(cx, |w, cx| w.set_evidence(0, 0.9, cx));
        widget.update(cx, |w, cx| w.save_branch(cx));
        widget.update(cx, |w, cx| w.toggle_compare(0, cx));
        assert_eq!(widget.read_with(cx, |w, _| w.compare_branch), Some(0));
        widget.update(cx, |w, cx| w.delete_branch(0, cx));
        assert_eq!(widget.read_with(cx, |w, _| w.compare_branch), None);
    }

    #[gpui::test]
    async fn out_of_bounds_indices_are_noops(cx: &mut gpui::TestAppContext) {
        let widget = cx.new(|cx| GraphWidget::new(make_body(), cx));
        widget.update(cx, |w, cx| {
            w.load_branch(7, cx);
            w.delete_branch(7, cx);
            w.toggle_compare(7, cx);
        });
        assert_eq!(widget.read_with(cx, |w, _| w.branches.len()), 0);
        assert_eq!(widget.read_with(cx, |w, _| w.compare_branch), None);
        assert!(widget.read_with(cx, |w, _| w.evidence.is_empty()));
    }

    #[test]
    fn interaction_policy_matches_the_legacy_widget() {
        assert_eq!(FIT_POLICY, FitPolicy::Uncapped);
        assert_eq!(ZOOM_POLICY.min, 0.1);
        assert_eq!(ZOOM_POLICY.max, 4.0);
        assert_eq!(HIT_POLICY.radius, NODE_RADIUS * 1.6);
        assert_eq!(HIT_POLICY.order, HitOrder::Forward);
        assert!(!HIT_POLICY.inclusive);
    }
}
