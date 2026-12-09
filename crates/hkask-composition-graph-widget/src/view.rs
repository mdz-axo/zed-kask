//! The read-only composition graph view: layered node-link rendering with
//! pan/zoom, node selection, GOLEM-class/layer filters, and a timeline
//! scrubber.
//!
//! Rendering follows the `git_graph` pattern: a `canvas` draws edges and node
//! circles in graph space through a fit+zoom+pan transform, while labels and
//! the selection details are absolutely-positioned divs using the same
//! transform. The widget never mutates the graph; it only emits
//! [`CompositionGraphEvent`]s for the host panel.

use std::cell::Cell;
use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Bounds, ClickEvent, Context, EventEmitter, FocusHandle, Focusable,
    IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, ParentElement, PathBuilder, Pixels,
    Point, Render, Rgba, ScrollEvent, StatefulInteractiveElement, Styled, Window, canvas, div,
    point, px, rgb,
};
use hkask_bridge_ontology::golem;
use theme::ActiveTheme;
use ui::{Button, ButtonStyle, Color, Label, LabelSize, prelude::*};

use crate::layout::{
    GraphLayout, HIT_RADIUS, NODE_RADIUS, active_nodes_for_chapter, chapter_range_contains,
    compute_layout,
};
use crate::model::{CompositionGraph, GraphFilter, GraphLayer};

const ZOOM_SCROLL_FACTOR: f32 = 0.01;
const ZOOM_MIN: f32 = 0.2;
const ZOOM_MAX: f32 = 4.0;
const ZOOM_STEP: f32 = 1.25;
const CLICK_DRAG_THRESHOLD: f32 = 4.0;

/// Events the host panel may act on. The widget itself never writes files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CompositionGraphEvent {
    /// The author clicked Open on a node's `source_path`.
    OpenSource(PathBuf),
    /// The author asked to resume from the selected story node or decision.
    /// The host panel writes a deterministic resume payload to the clipboard;
    /// the widget does not touch files or models.
    ResumeFrom(String),
    /// The selected node changed (or was cleared).
    SelectionChanged(Option<String>),
}

pub struct CompositionGraphView {
    focus_handle: FocusHandle,
    graph: CompositionGraph,
    filter: GraphFilter,
    layout: GraphLayout,
    selected: Option<String>,
    hovered: Option<String>,
    timeline_chapter: Option<u32>,
    pan: Point<Pixels>,
    zoom: f32,
    last_mouse: Option<Point<Pixels>>,
    drag_distance: f32,
    last_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
}

impl EventEmitter<CompositionGraphEvent> for CompositionGraphView {}

impl CompositionGraphView {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            graph: CompositionGraph::default(),
            filter: GraphFilter::default(),
            layout: GraphLayout::default(),
            selected: None,
            hovered: None,
            timeline_chapter: None,
            pan: point(px(0.0), px(0.0)),
            zoom: 1.0,
            last_mouse: None,
            drag_distance: 0.0,
            last_bounds: Rc::new(Cell::new(None)),
        }
    }

    pub fn set_graph(&mut self, graph: CompositionGraph, cx: &mut Context<Self>) {
        if let Some(selected) = &self.selected
            && graph.node(selected).is_none()
        {
            self.selected = None;
        }
        if let Some(chapter) = self.timeline_chapter
            && !graph.chapters().contains(&chapter)
        {
            self.timeline_chapter = None;
        }
        self.graph = graph;
        self.relayout();
        cx.notify();
    }

    pub fn graph(&self) -> &CompositionGraph {
        &self.graph
    }

    pub fn layout(&self) -> &GraphLayout {
        &self.layout
    }

    pub fn filter(&self) -> &GraphFilter {
        &self.filter
    }

    pub fn selected(&self) -> Option<&str> {
        self.selected.as_deref()
    }

    pub fn timeline_chapter(&self) -> Option<u32> {
        self.timeline_chapter
    }

    pub fn zoom(&self) -> f32 {
        self.zoom
    }

    pub fn visible_node_ids(&self) -> Vec<String> {
        self.layout
            .nodes
            .iter()
            .map(|node| node.id.clone())
            .collect()
    }

    pub fn set_layer_visible(&mut self, layer: GraphLayer, visible: bool, cx: &mut Context<Self>) {
        self.filter.set_layer_visible(layer, visible);
        self.relayout();
        cx.notify();
    }

    pub fn set_class_visible(&mut self, golem_class: &str, visible: bool, cx: &mut Context<Self>) {
        self.filter.set_class_visible(golem_class, visible);
        self.relayout();
        cx.notify();
    }

    pub fn toggle_class(&mut self, golem_class: &str, cx: &mut Context<Self>) {
        let visible = self.filter.class_visible(golem_class);
        self.set_class_visible(golem_class, !visible, cx);
    }

    pub fn select_node(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        if self.selected != id {
            self.selected = id.clone();
            cx.emit(CompositionGraphEvent::SelectionChanged(id));
            cx.notify();
        }
    }

    pub fn set_timeline_chapter(&mut self, chapter: Option<u32>, cx: &mut Context<Self>) {
        if self.timeline_chapter != chapter {
            self.timeline_chapter = chapter;
            cx.notify();
        }
    }

    pub fn zoom_in(&mut self, cx: &mut Context<Self>) {
        self.zoom = (self.zoom * ZOOM_STEP).clamp(ZOOM_MIN, ZOOM_MAX);
        cx.notify();
    }

    pub fn zoom_out(&mut self, cx: &mut Context<Self>) {
        self.zoom = (self.zoom / ZOOM_STEP).clamp(ZOOM_MIN, ZOOM_MAX);
        cx.notify();
    }

    pub fn reset_view(&mut self, cx: &mut Context<Self>) {
        self.pan = point(px(0.0), px(0.0));
        self.zoom = 1.0;
        cx.notify();
    }

    /// Whether a node is highlighted by the current timeline chapter.
    pub fn is_node_active(&self, id: &str) -> bool {
        match self.timeline_chapter {
            None => true,
            Some(chapter) => active_nodes_for_chapter(&self.graph, chapter).contains(id),
        }
    }

    /// Whether an edge (by index into [`GraphLayout::edges`]) is highlighted.
    pub fn is_edge_active(&self, index: usize) -> bool {
        let Some(chapter) = self.timeline_chapter else {
            return true;
        };
        let Some(edge) = self.layout.edges.get(index) else {
            return false;
        };
        if edge
            .chapter_range
            .as_deref()
            .is_some_and(|range| chapter_range_contains(range, chapter))
        {
            return true;
        }
        let active = active_nodes_for_chapter(&self.graph, chapter);
        let source = &self.layout.nodes[edge.source].id;
        let target = &self.layout.nodes[edge.target].id;
        active.contains(source) && active.contains(target)
    }

    fn relayout(&mut self) {
        self.layout = compute_layout(&self.graph, &self.filter);
    }

    fn screen_to_graph(
        &self,
        screen: Point<Pixels>,
        bounds: Bounds<Pixels>,
    ) -> Option<Point<Pixels>> {
        let (scale, ox, oy) = transform(
            bounds,
            self.layout.width,
            self.layout.height,
            self.pan,
            self.zoom,
        );
        if scale <= 0.0 {
            return None;
        }
        Some(point(
            px((screen.x.as_f32() - ox) / scale),
            px((screen.y.as_f32() - oy) / scale),
        ))
    }

    fn node_at(&self, graph_point: Point<Pixels>) -> Option<String> {
        let gx = graph_point.x.as_f32();
        let gy = graph_point.y.as_f32();
        self.layout
            .nodes
            .iter()
            .rev()
            .find(|node| {
                let dx = node.position.x.as_f32() - gx;
                let dy = node.position.y.as_f32() - gy;
                dx * dx + dy * dy <= HIT_RADIUS * HIT_RADIUS
            })
            .map(|node| node.id.clone())
    }

    fn handle_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) {
        self.last_mouse = Some(event.position);
        self.drag_distance = 0.0;
    }

    fn handle_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.pressed_button == Some(MouseButton::Left) {
            if let Some(last) = self.last_mouse {
                let delta = event.position - last;
                self.drag_distance += delta.x.as_f32().abs() + delta.y.as_f32().abs();
                self.pan += delta;
                self.last_mouse = Some(event.position);
                cx.notify();
            }
            return;
        }
        self.last_mouse = None;
        let Some(bounds) = self.last_bounds.get() else {
            return;
        };
        let Some(graph_point) = self.screen_to_graph(event.position, bounds) else {
            return;
        };
        let hit = self.node_at(graph_point);
        if hit != self.hovered {
            self.hovered = hit;
            cx.notify();
        }
    }

    fn handle_click(&mut self, event: &ClickEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let dragged = self.drag_distance > CLICK_DRAG_THRESHOLD;
        self.last_mouse = None;
        self.drag_distance = 0.0;
        if dragged {
            return;
        }
        let Some(bounds) = self.last_bounds.get() else {
            return;
        };
        let Some(graph_point) = self.screen_to_graph(event.position(), bounds) else {
            return;
        };
        let hit = self.node_at(graph_point);
        self.select_node(hit, cx);
    }

    fn handle_scroll(&mut self, event: &ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(bounds) = self.last_bounds.get() else {
            return;
        };
        let delta_y = event.delta.pixel_delta(window.line_height()).y.as_f32();
        let factor = 1.0 - delta_y * ZOOM_SCROLL_FACTOR;
        let new_zoom = (self.zoom * factor).clamp(ZOOM_MIN, ZOOM_MAX);
        if (new_zoom - self.zoom).abs() < 1e-4 {
            return;
        }
        let (scale_old, ox_old, oy_old) = transform(
            bounds,
            self.layout.width,
            self.layout.height,
            self.pan,
            self.zoom,
        );
        if scale_old <= 0.0 {
            return;
        }
        let graph_x = (event.position.x.as_f32() - ox_old) / scale_old;
        let graph_y = (event.position.y.as_f32() - oy_old) / scale_old;
        let fit = fit_scale(bounds, self.layout.width, self.layout.height);
        let new_scale = fit * new_zoom;
        let center_offset_x =
            (bounds.size.width.as_f32() - self.layout.width.as_f32() * new_scale) / 2.0;
        let center_offset_y =
            (bounds.size.height.as_f32() - self.layout.height.as_f32() * new_scale) / 2.0;
        let new_pan_x = event.position.x.as_f32()
            - bounds.origin.x.as_f32()
            - center_offset_x
            - graph_x * new_scale;
        let new_pan_y = event.position.y.as_f32()
            - bounds.origin.y.as_f32()
            - center_offset_y
            - graph_y * new_scale;
        self.zoom = new_zoom;
        self.pan = point(px(new_pan_x), px(new_pan_y));
        cx.notify();
    }

    fn render_toolbar(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut bar = h_flex().gap_1().items_center().flex_wrap();

        for layer in [GraphLayer::Story, GraphLayer::Process] {
            let visible = self.filter.layer_visible(layer);
            bar = bar.child(
                Button::new(format!("layer-{}", layer.label()), layer.label())
                    .style(if visible {
                        ButtonStyle::Filled
                    } else {
                        ButtonStyle::Subtle
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_layer_visible(layer, !visible, cx)
                    })),
            );
        }

        bar = bar.child(div().w(px(1.0)).h(px(16.0)).bg(cx.theme().colors().border));

        for class in self.graph.classes() {
            let visible = self.filter.class_visible(&class);
            let label = class_label(&class);
            let class_for_click = class.clone();
            bar = bar.child(
                Button::new(format!("class-{class}"), label)
                    .style(if visible {
                        ButtonStyle::Filled
                    } else {
                        ButtonStyle::Subtle
                    })
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.toggle_class(&class_for_click, cx)),
                    ),
            );
        }

        let chapters = self.graph.chapters();
        if !chapters.is_empty() {
            bar = bar.child(div().w(px(1.0)).h(px(16.0)).bg(cx.theme().colors().border));
            bar = bar.child(
                Button::new("timeline-all", "All chapters")
                    .style(if self.timeline_chapter.is_none() {
                        ButtonStyle::Filled
                    } else {
                        ButtonStyle::Subtle
                    })
                    .on_click(cx.listener(|this, _, _, cx| this.set_timeline_chapter(None, cx))),
            );
            for chapter in chapters {
                let selected = self.timeline_chapter == Some(chapter);
                bar = bar.child(
                    Button::new(format!("timeline-{chapter}"), format!("Ch {chapter}"))
                        .style(if selected {
                            ButtonStyle::Filled
                        } else {
                            ButtonStyle::Subtle
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.set_timeline_chapter(Some(chapter), cx)
                        })),
                );
            }
        }

        bar = bar.child(div().flex_1());
        bar = bar.child(
            Button::new("zoom-out", "−")
                .style(ButtonStyle::Subtle)
                .on_click(cx.listener(|this, _, _, cx| this.zoom_out(cx))),
        );
        bar = bar.child(
            Button::new("zoom-reset", "Reset")
                .style(ButtonStyle::Subtle)
                .on_click(cx.listener(|this, _, _, cx| this.reset_view(cx))),
        );
        bar = bar.child(
            Button::new("zoom-in", "+")
                .style(ButtonStyle::Subtle)
                .on_click(cx.listener(|this, _, _, cx| this.zoom_in(cx))),
        );

        bar.into_any_element()
    }

    fn render_details(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let node = self
            .selected
            .as_ref()
            .and_then(|id| self.layout.nodes.iter().find(|node| &node.id == id))?;

        let mut details = v_flex()
            .gap_1()
            .child(Label::new(node.label.clone()))
            .child(
                Label::new(node.id.clone())
                    .size(LabelSize::Small)
                    .color(Color::Muted),
            )
            .child(
                Label::new(class_label(&node.golem_class))
                    .size(LabelSize::Small)
                    .color(Color::Muted),
            );

        for (key, value) in &node.details {
            details = details.child(
                Label::new(format!("{key}: {value}"))
                    .size(LabelSize::Small)
                    .color(Color::Muted),
            );
        }

        if !node.links.is_empty() {
            details = details.child(
                Label::new(format!("links: {}", node.links.join(", ")))
                    .size(LabelSize::Small)
                    .color(Color::Muted),
            );
        }

        let node_id_for_resume = node.id.clone();
        details = details.child(
            Button::new("graph-resume", "Resume from here")
                .style(ButtonStyle::Subtle)
                .on_click(cx.listener(move |_this, _, _, cx| {
                    cx.emit(CompositionGraphEvent::ResumeFrom(
                        node_id_for_resume.clone(),
                    ));
                })),
        );

        if let Some(path) = &node.source_path {
            let path_for_click = PathBuf::from(path);
            details = details
                .child(
                    Label::new(path.clone())
                        .size(LabelSize::Small)
                        .color(Color::Muted),
                )
                .child(
                    div()
                        .debug_selector(|| "composition-graph-open-source".to_string())
                        .child(
                            Button::new("graph-open-source", "Open source")
                                .style(ButtonStyle::Subtle)
                                .on_click(cx.listener(move |_this, _, _, cx| {
                                    cx.emit(CompositionGraphEvent::OpenSource(
                                        path_for_click.clone(),
                                    ));
                                })),
                        ),
                );
        }

        Some(
            div()
                .absolute()
                .top_3()
                .right_3()
                .w(px(280.0))
                .p_3()
                .bg(cx.theme().colors().elevated_surface_background)
                .border_1()
                .border_color(cx.theme().colors().border)
                .rounded_md()
                .child(details)
                .into_any_element(),
        )
    }
}

impl Focusable for CompositionGraphView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for CompositionGraphView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.layout.nodes.is_empty() {
            return v_flex()
                .id("composition-graph-view")
                .size_full()
                .child(self.render_toolbar(cx))
                .child(
                    div()
                        .flex_1()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(cx.theme().colors().text_muted)
                        .child("No graph nodes match the current filters."),
                )
                .into_any_element();
        }

        let timeline_active = self.timeline_chapter.is_some();
        let active_nodes: HashSet<String> = self
            .timeline_chapter
            .map(|chapter| active_nodes_for_chapter(&self.graph, chapter))
            .unwrap_or_default();
        let active_edges: Vec<bool> = (0..self.layout.edges.len())
            .map(|index| self.is_edge_active(index))
            .collect();

        let draw_layout = self.layout.clone();
        let draw_active_nodes = active_nodes.clone();
        let draw_active_edges = active_edges;
        let draw_selected = self.selected.clone();
        let draw_hovered = self.hovered.clone();
        let draw_pan = self.pan;
        let draw_zoom = self.zoom;
        let last_bounds = self.last_bounds.clone();
        let graph_canvas = canvas(
            move |_, _, _| {},
            move |bounds: Bounds<Pixels>, (), window: &mut Window, cx: &mut App| {
                let was_none = last_bounds.replace(Some(bounds)).is_none();
                let (scale, ox, oy) = transform(
                    bounds,
                    draw_layout.width,
                    draw_layout.height,
                    draw_pan,
                    draw_zoom,
                );
                paint_graph(
                    &draw_layout,
                    &draw_active_nodes,
                    &draw_active_edges,
                    timeline_active,
                    draw_selected.as_deref(),
                    draw_hovered.as_deref(),
                    ox,
                    oy,
                    scale,
                    window,
                    cx,
                );
                if was_none {
                    window.request_animation_frame();
                }
            },
        )
        .size_full()
        .absolute();

        let mut labels: Vec<AnyElement> = Vec::new();
        if let Some(bounds) = self.last_bounds.get() {
            let (scale, ox, oy) = transform(
                bounds,
                self.layout.width,
                self.layout.height,
                self.pan,
                self.zoom,
            );
            let bx = bounds.origin.x.as_f32();
            let by = bounds.origin.y.as_f32();
            let text_color = cx.theme().colors().text;
            let muted = cx.theme().colors().text_muted;
            for node in &self.layout.nodes {
                let sx = ox + node.position.x.as_f32() * scale - bx;
                let sy = oy + node.position.y.as_f32() * scale - by;
                let active = !timeline_active || active_nodes.contains(&node.id);
                labels.push(
                    div()
                        .absolute()
                        .left(px(sx + NODE_RADIUS * scale.max(0.4) + 6.0))
                        .top(px(sy - 8.0))
                        .text_xs()
                        .text_color(if active { text_color } else { muted })
                        .child(node.label.clone())
                        .into_any_element(),
                );
            }
        }

        let details = self.render_details(cx);

        v_flex()
            .id("composition-graph-view")
            .size_full()
            .child(self.render_toolbar(cx))
            .child(
                div()
                    .id("composition-graph-canvas-container")
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .on_mouse_down(MouseButton::Left, cx.listener(Self::handle_mouse_down))
                    .on_mouse_move(cx.listener(Self::handle_mouse_move))
                    .on_click(cx.listener(Self::handle_click))
                    .on_scroll(cx.listener(Self::handle_scroll))
                    .child(graph_canvas)
                    .children(labels)
                    .when_some(details, |this, details| this.child(details)),
            )
            .into_any_element()
    }
}

fn fit_scale(bounds: Bounds<Pixels>, graph_w: Pixels, graph_h: Pixels) -> f32 {
    let bw = bounds.size.width.as_f32();
    let bh = bounds.size.height.as_f32();
    let gw = graph_w.as_f32();
    let gh = graph_h.as_f32();
    if gw <= 0.0 || gh <= 0.0 {
        return 1.0;
    }
    (bw / gw).min(bh / gh).min(1.0)
}

/// The fit+zoom+pan map: graph-space → screen-space.
fn transform(
    bounds: Bounds<Pixels>,
    graph_w: Pixels,
    graph_h: Pixels,
    pan: Point<Pixels>,
    zoom: f32,
) -> (f32, f32, f32) {
    let gw = graph_w.as_f32();
    let gh = graph_h.as_f32();
    if gw <= 0.0 || gh <= 0.0 {
        return (1.0, bounds.origin.x.as_f32(), bounds.origin.y.as_f32());
    }
    let scale = fit_scale(bounds, graph_w, graph_h) * zoom;
    let ox =
        bounds.origin.x.as_f32() + (bounds.size.width.as_f32() - gw * scale) / 2.0 + pan.x.as_f32();
    let oy = bounds.origin.y.as_f32()
        + (bounds.size.height.as_f32() - gh * scale) / 2.0
        + pan.y.as_f32();
    (scale, ox, oy)
}

#[allow(clippy::too_many_arguments)]
fn paint_graph(
    layout: &GraphLayout,
    active_nodes: &HashSet<String>,
    active_edges: &[bool],
    timeline_active: bool,
    selected: Option<&str>,
    hovered: Option<&str>,
    ox: f32,
    oy: f32,
    scale: f32,
    window: &mut Window,
    cx: &App,
) {
    let edge_color = cx.theme().colors().border;
    let accent = cx.theme().colors().text_accent;

    for (index, edge) in layout.edges.iter().enumerate() {
        let from = layout.nodes[edge.source].position;
        let to = layout.nodes[edge.target].position;
        let mut color = edge_color;
        if timeline_active && !active_edges.get(index).copied().unwrap_or(false) {
            color.a = 0.15;
        }
        let mut builder = PathBuilder::stroke(px(1.5));
        builder.move_to(point(
            px(ox + from.x.as_f32() * scale),
            px(oy + from.y.as_f32() * scale),
        ));
        builder.line_to(point(
            px(ox + to.x.as_f32() * scale),
            px(oy + to.y.as_f32() * scale),
        ));
        if let Ok(path) = builder.build() {
            window.paint_path(path, color);
        }
    }

    for node in &layout.nodes {
        let center = point(
            px(ox + node.position.x.as_f32() * scale),
            px(oy + node.position.y.as_f32() * scale),
        );
        let mut color = class_color(&node.golem_class);
        if timeline_active && !active_nodes.contains(&node.id) {
            color.a = 0.2;
        }
        let radius = px(NODE_RADIUS * scale.max(0.4));
        draw_circle(center, radius, color, window);
        if selected == Some(node.id.as_str()) || hovered == Some(node.id.as_str()) {
            draw_ring(center, radius + px(4.0), accent, window);
        }
    }
}

fn class_color(golem_class: &str) -> Rgba {
    match golem_class {
        golem::CHARACTER => rgb(0x4C9AFF),
        golem::SOCIAL_RELATIONSHIP => rgb(0xEC407A),
        golem::NARRATIVE_SEQUENCE | golem::NARRATIVE_UNIT => rgb(0x26A69A),
        golem::SETTING => rgb(0xAB47BC),
        golem::NARRATIVE_LOCATION => rgb(0x4CAF50),
        golem::OBJECT => rgb(0xFFA726),
        "process:Decision" => rgb(0x90A4AE),
        _ => rgb(0x78909C),
    }
}

/// Short human label for a GOLEM class or the process pseudo-class.
pub fn class_label(golem_class: &str) -> String {
    if golem_class == "process:Decision" {
        return "Decision".to_string();
    }
    let without_prefix = golem_class.strip_prefix("gc:").unwrap_or(golem_class);
    let without_code = match without_prefix.split_once('_') {
        Some((code, rest))
            if code.starts_with('G') && code[1..].chars().all(|ch| ch.is_ascii_digit()) =>
        {
            rest
        }
        _ => without_prefix,
    };
    without_code.replace('_', " ")
}

fn draw_circle(center: Point<Pixels>, radius: Pixels, color: Rgba, window: &mut Window) {
    let mut builder = PathBuilder::fill();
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
    let mut builder = PathBuilder::stroke(px(2.0));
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
    use crate::model::{GraphEdge, GraphNode, TimelineMark};

    fn node(id: &str, class: &str, layer: GraphLayer) -> GraphNode {
        GraphNode {
            id: id.to_string(),
            label: id.to_string(),
            golem_class: class.to_string(),
            layer,
            source_path: None,
            details: Vec::new(),
            links: Vec::new(),
        }
    }

    fn sample_graph() -> CompositionGraph {
        CompositionGraph {
            nodes: vec![
                node("char:mara", golem::CHARACTER, GraphLayer::Story),
                node("char:elias", golem::CHARACTER, GraphLayer::Story),
                node("loc:harbor", golem::NARRATIVE_LOCATION, GraphLayer::Story),
                node("decision:0", "process:Decision", GraphLayer::Process),
            ],
            edges: vec![GraphEdge {
                source: "char:mara".to_string(),
                target: "char:elias".to_string(),
                relation: golem::SOCIAL_RELATIONSHIP.to_string(),
                label: Some("distrusts".to_string()),
                chapter_range: Some("ch-01..ch-02".to_string()),
            }],
            timeline: vec![TimelineMark {
                chapter_index: 2,
                character: "char:mara".to_string(),
                location: Some("loc:harbor".to_string()),
                with: vec!["char:elias".to_string()],
                note: Some("Finds the ledger.".to_string()),
            }],
        }
    }

    #[gpui::test]
    async fn layout_is_deterministic_and_layered(cx: &mut gpui::TestAppContext) {
        let view = cx.new(|cx| {
            let mut view = CompositionGraphView::new(cx);
            view.set_graph(sample_graph(), cx);
            view
        });
        let first = view.read_with(cx, |view, _| {
            view.layout()
                .nodes
                .iter()
                .map(|node| (node.id.clone(), node.position))
                .collect::<Vec<_>>()
        });
        view.update(cx, |view, cx| view.set_graph(sample_graph(), cx));
        let second = view.read_with(cx, |view, _| {
            view.layout()
                .nodes
                .iter()
                .map(|node| (node.id.clone(), node.position))
                .collect::<Vec<_>>()
        });
        assert_eq!(first, second);
        assert_eq!(
            view.read_with(cx, |view, _| view.layout().story_layers.len()),
            2
        );
    }

    #[gpui::test]
    async fn selection_tracks_node_ids(cx: &mut gpui::TestAppContext) {
        let view = cx.new(|cx| {
            let mut view = CompositionGraphView::new(cx);
            view.set_graph(sample_graph(), cx);
            view
        });
        view.update(cx, |view, cx| {
            view.select_node(Some("char:mara".to_string()), cx)
        });
        assert_eq!(
            view.read_with(cx, |view, _| view.selected().map(str::to_string)),
            Some("char:mara".to_string())
        );
        view.update(cx, |view, cx| view.select_node(None, cx));
        assert_eq!(
            view.read_with(cx, |view, _| view.selected().map(str::to_string)),
            None
        );
    }

    #[gpui::test]
    async fn class_and_layer_filters_hide_nodes(cx: &mut gpui::TestAppContext) {
        let view = cx.new(|cx| {
            let mut view = CompositionGraphView::new(cx);
            view.set_graph(sample_graph(), cx);
            view
        });
        view.update(cx, |view, cx| {
            view.set_class_visible(golem::NARRATIVE_LOCATION, false, cx)
        });
        let ids = view.read_with(cx, |view, _| view.visible_node_ids());
        assert!(!ids.contains(&"loc:harbor".to_string()));
        assert!(ids.contains(&"char:mara".to_string()));

        view.update(cx, |view, cx| {
            view.set_layer_visible(GraphLayer::Process, false, cx)
        });
        let ids = view.read_with(cx, |view, _| view.visible_node_ids());
        assert!(!ids.contains(&"decision:0".to_string()));
        assert!(ids.contains(&"char:mara".to_string()));
    }

    #[gpui::test]
    async fn timeline_scrubber_highlights_chapter_nodes(cx: &mut gpui::TestAppContext) {
        let view = cx.new(|cx| {
            let mut view = CompositionGraphView::new(cx);
            view.set_graph(sample_graph(), cx);
            view
        });
        view.update(cx, |view, cx| view.set_timeline_chapter(Some(2), cx));
        view.read_with(cx, |view, _| {
            assert!(view.is_node_active("char:mara"));
            assert!(view.is_node_active("char:elias"));
            assert!(view.is_node_active("loc:harbor"));
            assert!(!view.is_node_active("decision:0"));
            assert!(view.is_edge_active(0));
        });
        view.update(cx, |view, cx| view.set_timeline_chapter(Some(9), cx));
        view.read_with(cx, |view, _| {
            assert!(!view.is_node_active("char:mara"));
            assert!(!view.is_edge_active(0));
        });
    }

    #[gpui::test]
    async fn smoke_renders_filters_and_emits_open_source(cx: &mut gpui::TestAppContext) {
        use gpui::Modifiers;
        use std::cell::RefCell;
        use std::rc::Rc;

        if !cx.has_global::<settings::SettingsStore>() {
            cx.update(|cx| settings::init(cx));
        }
        if !cx.has_global::<theme::GlobalTheme>() {
            cx.update(|cx| theme_settings::init(theme::LoadThemes::JustBase, cx));
        }

        let mut graph = sample_graph();
        graph.nodes[0].source_path = Some("chapters/ch_02.md".to_string());

        let (view, cx) = cx.add_window_view(|_window, cx| {
            let mut view = CompositionGraphView::new(cx);
            view.set_graph(graph, cx);
            view
        });
        cx.run_until_parked();

        let events: Rc<RefCell<Vec<CompositionGraphEvent>>> = Rc::new(RefCell::new(Vec::new()));
        let events_for_subscription = events.clone();
        let subscription = cx.update(|_window, cx| {
            cx.subscribe(&view, move |_, event, _| {
                events_for_subscription.borrow_mut().push(event.clone());
            })
        });

        view.update(cx, |view, cx| {
            view.select_node(Some("char:mara".to_string()), cx);
            view.set_class_visible(golem::NARRATIVE_LOCATION, false, cx);
            view.set_timeline_chapter(Some(2), cx);
            view.zoom_in(cx);
        });
        cx.run_until_parked();

        let bounds = cx
            .debug_bounds("composition-graph-open-source")
            .expect("open-source button should render for a selected node with a source path");
        cx.simulate_click(bounds.center(), Modifiers::none());
        cx.run_until_parked();

        assert!(
            events
                .borrow()
                .contains(&CompositionGraphEvent::OpenSource(PathBuf::from(
                    "chapters/ch_02.md"
                )))
        );
        drop(subscription);
    }

    #[gpui::test]
    async fn zoom_clamps_and_resets(cx: &mut gpui::TestAppContext) {
        let view = cx.new(|cx| CompositionGraphView::new(cx));
        for _ in 0..20 {
            view.update(cx, |view, cx| view.zoom_in(cx));
        }
        assert_eq!(view.read_with(cx, |view, _| view.zoom()), ZOOM_MAX);
        for _ in 0..20 {
            view.update(cx, |view, cx| view.zoom_out(cx));
        }
        assert_eq!(view.read_with(cx, |view, _| view.zoom()), ZOOM_MIN);
        view.update(cx, |view, cx| view.reset_view(cx));
        assert_eq!(view.read_with(cx, |view, _| view.zoom()), 1.0);
    }

    #[test]
    fn class_labels_are_human_readable() {
        assert_eq!(class_label(golem::CHARACTER), "Character");
        assert_eq!(class_label(golem::NARRATIVE_LOCATION), "Narrative Location");
        assert_eq!(class_label("process:Decision"), "Decision");
        assert_eq!(class_label("custom"), "custom");
    }
}
