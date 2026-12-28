#![forbid(unsafe_code)]
//! Composition Panel — a read-only layered view over the canonical
//! composition graph (`composition/graph.yaml`) and the L1 decision log
//! (`composition/decisions.md`).
//!
//! Story state is GOLEM-aligned (characters, relationships, locations,
//! objects, timeline, facts, threads). Process history is the author's
//! accepted/rejected/stopped decisions. The panel never writes either file:
//! the canonical artifacts stay human-readable and human-editable in the
//! editor, and this panel is the read path.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use fs::{Fs, Watcher};
use futures::StreamExt;
use gpui::{
    AnyElement, App, ClipboardItem, Context, Entity, EventEmitter, FocusHandle, SharedString,
    Subscription, Task, WeakEntity, Window, actions,
};
use graph_widget::{
    CompositionGraph, CompositionGraphEvent, CompositionGraphView, GraphEdge as ViewEdge,
    GraphLayer as ViewLayer, GraphNode as ViewNode, TimelineMark as ViewTimelineMark,
};
use ui::{
    Button, ButtonStyle, Color, Icon, IconName, Label, LabelSize, ToggleButtonGroup,
    ToggleButtonGroupStyle, ToggleButtonSimple, prelude::*,
};
use workspace::{OpenOptions, Workspace, item::ItemEvent, register_serializable_item};

pub mod builder;
pub mod extraction;
mod graph;
pub mod graph_widget;
pub mod privacy;

pub use graph::{
    DecisionEntry, DecisionsParse, EpistemicObservation, FactEntry, GateReceipt, GraphFile,
    StoryEdge, StoryGraph, StoryNode, ThreadEntry, TimelineEntry, WorkDebt, WorkEdge, WorkGraph,
    WorkNode, parse_decisions_md, parse_graph_yaml,
};

actions!(
    composition_panel,
    [
        /// Opens a Composition Panel if none is open, else focuses the existing one.
        Toggle,
        /// Focuses an existing Composition Panel (no-op if none is open).
        ToggleFocus,
    ]
);

/// Status bar button for toggling the Composition Panel.
pub type CompositionPanelButton = hkask_panel_ui::PanelToggleButton<Toggle>;

pub fn panel_button() -> CompositionPanelButton {
    hkask_panel_ui::PanelToggleButton::new(
        "composition-panel-button",
        IconName::Book,
        "Composition",
        "Toggle Composition Panel",
        Toggle,
    )
}

pub fn init(cx: &mut App) {
    register_serializable_item::<CompositionPanel>(cx);
    hkask_panel_ui::register_center_panel_actions::<CompositionPanel, Toggle, ToggleFocus>(
        cx,
        CompositionPanel::new,
    );
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layer {
    Story,
    Work,
    Process,
    Both,
}

/// Which representation the panel shows. The structured list is the
/// accessible fallback; the graph is the layered node-link view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewMode {
    Structured,
    Graph,
}

pub struct CompositionPanel {
    focus_handle: FocusHandle,
    fs: Arc<dyn Fs>,
    workspace_handle: WeakEntity<Workspace>,
    root: PathBuf,
    graph: Option<GraphFile>,
    decisions: Vec<DecisionEntry>,
    decision_warnings: Vec<String>,
    load_error: Option<String>,
    loading: bool,
    layer: Layer,
    view_mode: ViewMode,
    graph_view: Entity<CompositionGraphView>,
    graph_path: PathBuf,
    decisions_path: PathBuf,
    watcher: Option<Arc<dyn Watcher>>,
    _load_task: Task<()>,
    _watch_task: Task<()>,
    _graph_subscription: Option<Subscription>,
}

struct LoadedGraph {
    graph: GraphFile,
    decisions: Vec<DecisionEntry>,
    warnings: Vec<String>,
}

impl CompositionPanel {
    pub fn new(
        workspace: &Workspace,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) -> Entity<Self> {
        let fs = workspace.app_state().fs.clone();
        let workspace_handle = workspace.weak_handle();
        let root = workspace
            .project()
            .read(cx)
            .visible_worktrees(cx)
            .next()
            .map(|worktree| worktree.read(cx).abs_path().to_path_buf())
            .unwrap_or_else(|| PathBuf::from("."));
        let graph_path = root.join("composition/graph.yaml");
        let decisions_path = root.join("composition/decisions.md");
        let graph_view = cx.new(|cx| CompositionGraphView::new(cx));

        let panel = cx.new(|cx| {
            let mut panel = Self {
                focus_handle: cx.focus_handle(),
                fs,
                workspace_handle,
                root,
                graph: None,
                decisions: Vec::new(),
                decision_warnings: Vec::new(),
                load_error: None,
                loading: false,
                layer: Layer::Both,
                view_mode: ViewMode::Structured,
                graph_view: graph_view.clone(),
                graph_path,
                decisions_path,
                watcher: None,
                _load_task: Task::ready(()),
                _watch_task: Task::ready(()),
                _graph_subscription: None,
            };
            panel.reload(cx);
            panel.start_watching(cx);
            panel
        });

        panel.update(cx, |panel, cx| {
            panel._graph_subscription = Some(cx.subscribe_in(
                &graph_view,
                window,
                |panel, _, event, window, cx| match event {
                    CompositionGraphEvent::OpenSource(path) => {
                        panel.open_source(path.clone(), window, cx);
                    }
                    CompositionGraphEvent::ResumeFrom(node_id) => {
                        let payload =
                            resume_payload(panel.graph.as_ref(), &panel.decisions, node_id);
                        cx.write_to_clipboard(ClipboardItem::new_string(payload));
                    }
                    CompositionGraphEvent::SelectionChanged(_) => {}
                },
            ));
        });

        panel
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        self.loading = true;
        self.load_error = None;
        cx.notify();
        let fs = self.fs.clone();
        let graph_path = self.graph_path.clone();
        let decisions_path = self.decisions_path.clone();

        self._load_task = cx.spawn(async move |this, cx| {
            let result = load_files(fs, graph_path, decisions_path).await;
            this.update(cx, |panel, cx| {
                panel.loading = false;
                match result {
                    Ok(loaded) => {
                        let model = graph_view_model(&loaded.graph, &loaded.decisions);
                        panel.graph = Some(loaded.graph);
                        panel.decisions = loaded.decisions;
                        panel.decision_warnings = loaded.warnings;
                        panel.load_error = None;
                        panel
                            .graph_view
                            .update(cx, |view, cx| view.set_graph(model, cx));
                    }
                    Err(error) => {
                        panel.load_error = Some(format!("{error:#}"));
                    }
                }
                cx.notify();
            })
            .ok();
        });
    }

    fn start_watching(&mut self, cx: &mut Context<Self>) {
        let fs = self.fs.clone();
        let root = self.root.clone();
        let graph_path = self.graph_path.clone();
        let decisions_path = self.decisions_path.clone();

        self._watch_task = cx.spawn(async move |this, cx| {
            let composition_dir = root.join("composition");
            let watch_dir = match fs.metadata(&composition_dir).await {
                Ok(Some(_)) => composition_dir,
                _ => root,
            };
            let (mut events, watcher) = fs.watch(&watch_dir, Duration::from_millis(100)).await;
            if this
                .update(cx, |panel, _| {
                    panel.watcher = Some(watcher);
                })
                .is_err()
            {
                return;
            }
            while let Some(batch) = events.next().await {
                let relevant = batch
                    .iter()
                    .any(|event| event.path == graph_path || event.path == decisions_path);
                if relevant && this.update(cx, |panel, cx| panel.reload(cx)).is_err() {
                    break;
                }
            }
        });
    }

    fn open_source(&self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = resolve_source_path(&self.root, &path) else {
            log::warn!(
                "composition panel refused source path outside the project: {}",
                path.display()
            );
            return;
        };
        let workspace = self.workspace_handle.clone();
        cx.spawn_in(window, async move |_, cx| {
            let task = workspace.update_in(cx, |workspace, window, cx| {
                workspace.open_abs_path(path, OpenOptions::default(), window, cx)
            })?;
            task.await?;
            Ok::<(), anyhow::Error>(())
        })
        .detach();
    }

    fn render_header(&self, cx: &mut Context<Self>) -> AnyElement {
        let layer_toggle = ToggleButtonGroup::single_row(
            "composition-layer-toggle",
            [
                ToggleButtonSimple::new(
                    "Story",
                    cx.listener(|this, _, _, cx| {
                        this.layer = Layer::Story;
                        cx.notify();
                    }),
                ),
                ToggleButtonSimple::new(
                    "Work",
                    cx.listener(|this, _, _, cx| {
                        this.layer = Layer::Work;
                        cx.notify();
                    }),
                ),
                ToggleButtonSimple::new(
                    "Process",
                    cx.listener(|this, _, _, cx| {
                        this.layer = Layer::Process;
                        cx.notify();
                    }),
                ),
                ToggleButtonSimple::new(
                    "Both",
                    cx.listener(|this, _, _, cx| {
                        this.layer = Layer::Both;
                        cx.notify();
                    }),
                ),
            ],
        )
        .selected_index(match self.layer {
            Layer::Story => 0,
            Layer::Work => 1,
            Layer::Process => 2,
            Layer::Both => 3,
        })
        .style(ToggleButtonGroupStyle::Outlined);

        let view_toggle = ToggleButtonGroup::single_row(
            "composition-view-toggle",
            [
                ToggleButtonSimple::new(
                    "Structured",
                    cx.listener(|this, _, _, cx| {
                        this.view_mode = ViewMode::Structured;
                        cx.notify();
                    }),
                ),
                ToggleButtonSimple::new(
                    "Graph",
                    cx.listener(|this, _, _, cx| {
                        this.view_mode = ViewMode::Graph;
                        cx.notify();
                    }),
                ),
            ],
        )
        .selected_index(match self.view_mode {
            ViewMode::Structured => 0,
            ViewMode::Graph => 1,
        })
        .style(ToggleButtonGroupStyle::Outlined);

        h_flex()
            .gap_2()
            .items_center()
            .child(Label::new("Composition").size(LabelSize::Large))
            .child(view_toggle)
            .when(self.view_mode == ViewMode::Structured, |this| {
                this.child(layer_toggle)
            })
            .child(
                Button::new("composition-refresh", "Refresh")
                    .style(ButtonStyle::Subtle)
                    .on_click(cx.listener(|this, _, _, cx| this.reload(cx))),
            )
            .child(
                Button::new("composition-open-graph", "Graph file")
                    .style(ButtonStyle::Subtle)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_source(this.graph_path.clone(), window, cx)
                    })),
            )
            .child(
                Button::new("composition-open-decisions", "Decisions log")
                    .style(ButtonStyle::Subtle)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_source(this.decisions_path.clone(), window, cx)
                    })),
            )
            .into_any_element()
    }

    fn open_button(&self, id: String, path: PathBuf, cx: &mut Context<Self>) -> impl IntoElement {
        Button::new(id, "Open").style(ButtonStyle::Subtle).on_click(
            cx.listener(move |this, _, window, cx| this.open_source(path.clone(), window, cx)),
        )
    }

    fn render_work(&self, work: &WorkGraph, cx: &mut Context<Self>) -> AnyElement {
        let mut by_kind: BTreeMap<&str, Vec<&WorkNode>> = BTreeMap::new();
        for node in &work.nodes {
            by_kind.entry(&node.kind).or_default().push(node);
        }

        let mut sections: Vec<AnyElement> = Vec::new();
        for (kind, nodes) in by_kind {
            let mut rows: Vec<AnyElement> = Vec::new();
            for node in nodes {
                let mut row = v_flex()
                    .gap_0p5()
                    .child(Label::new(node.label.clone()))
                    .child(
                        Label::new(match &node.ontology_anchor {
                            Some(anchor) => format!("{} ({anchor})", node.id),
                            None => node.id.clone(),
                        })
                        .size(LabelSize::Small)
                        .color(Color::Muted),
                    );
                if let Some(path) = &node.source_path {
                    row = row.child(self.open_button(
                        format!("open-work-node-{}", node.id),
                        PathBuf::from(path),
                        cx,
                    ));
                }
                rows.push(row.into_any_element());
            }
            sections.push(
                v_flex()
                    .gap_1()
                    .child(
                        Label::new(format!("work:{kind}"))
                            .size(LabelSize::Small)
                            .color(Color::Muted),
                    )
                    .children(rows)
                    .into_any_element(),
            );
        }

        if !work.receipts.is_empty() {
            let rows: Vec<AnyElement> = work
                .receipts
                .iter()
                .map(|r| {
                    let status = if r.passed { "pass" } else { "fail" };
                    let flags = match (r.translation_gap, r.shortcut_risk) {
                        (true, true) => " [translation_gap, shortcut_risk]",
                        (true, false) => " [translation_gap]",
                        (false, true) => " [shortcut_risk]",
                        (false, false) => "",
                    };
                    Label::new(format!(
                        "{} — {}:{} → {}{}",
                        r.node_id, r.region, r.oracle, status, flags
                    ))
                    .into_any_element()
                })
                .collect();
            sections.push(
                v_flex()
                    .gap_1()
                    .child(
                        Label::new("Gate Receipts")
                            .size(LabelSize::Small)
                            .color(Color::Muted),
                    )
                    .children(rows)
                    .into_any_element(),
            );
        }

        if !work.debts.is_empty() {
            let rows: Vec<AnyElement> = work
                .debts
                .iter()
                .map(|d| {
                    Label::new(format!("[{}] {}: {}", d.state, d.debt_id, d.description))
                        .into_any_element()
                })
                .collect();
            sections.push(
                v_flex()
                    .gap_1()
                    .child(
                        Label::new("Work Debts")
                            .size(LabelSize::Small)
                            .color(Color::Muted),
                    )
                    .children(rows)
                    .into_any_element(),
            );
        }

        if sections.is_empty() {
            return Label::new("No work nodes recorded yet.")
                .color(Color::Muted)
                .into_any_element();
        }

        v_flex()
            .gap_3()
            .child(Label::new("Work Layer").size(LabelSize::Large))
            .children(sections)
            .into_any_element()
    }

    fn render_story(&self, story: &StoryGraph, cx: &mut Context<Self>) -> AnyElement {
        let mut by_class: BTreeMap<&str, Vec<&StoryNode>> = BTreeMap::new();
        for node in &story.nodes {
            by_class.entry(&node.golem_class).or_default().push(node);
        }

        let mut sections: Vec<AnyElement> = Vec::new();
        for (class, nodes) in by_class {
            let mut rows: Vec<AnyElement> = Vec::new();
            for node in nodes {
                let mut row = v_flex()
                    .gap_0p5()
                    .child(Label::new(node.label.clone()))
                    .child(
                        Label::new(node.id.clone())
                            .size(LabelSize::Small)
                            .color(Color::Muted),
                    );
                if let Some(path) = node
                    .properties
                    .get("source_path")
                    .and_then(|value| value.as_str())
                {
                    row = row.child(self.open_button(
                        format!("open-node-{}", node.id),
                        PathBuf::from(path),
                        cx,
                    ));
                }
                rows.push(row.into_any_element());
            }
            sections.push(
                v_flex()
                    .gap_1()
                    .child(
                        Label::new(class.to_string())
                            .size(LabelSize::Small)
                            .color(Color::Muted),
                    )
                    .children(rows)
                    .into_any_element(),
            );
        }

        if !story.edges.is_empty() {
            let mut rows: Vec<AnyElement> = Vec::new();
            for edge in &story.edges {
                let label = edge
                    .label
                    .as_ref()
                    .map(|label| format!(" ({label})"))
                    .unwrap_or_default();
                rows.push(
                    Label::new(format!(
                        "{} —{}→ {}{}",
                        edge.source, edge.relation, edge.target, label
                    ))
                    .into_any_element(),
                );
            }
            sections.push(
                v_flex()
                    .gap_1()
                    .child(
                        Label::new("Relationships")
                            .size(LabelSize::Small)
                            .color(Color::Muted),
                    )
                    .children(rows)
                    .into_any_element(),
            );
        }

        if !story.timeline.is_empty() {
            let mut rows: Vec<AnyElement> = Vec::new();
            for entry in &story.timeline {
                let location = entry
                    .location
                    .as_ref()
                    .map(|location| format!(" @ {location}"))
                    .unwrap_or_default();
                let status = entry
                    .status
                    .as_ref()
                    .map(|status| format!(" — {status}"))
                    .unwrap_or_default();
                let mut row = v_flex().gap_0p5().child(Label::new(format!(
                    "ch {}: {}{}{}",
                    entry.chapter_index, entry.character, location, status
                )));
                if let Some(path) = &entry.source_path {
                    row = row.child(self.open_button(
                        format!("open-timeline-{}-{}", entry.character, entry.chapter_index),
                        PathBuf::from(path),
                        cx,
                    ));
                }
                rows.push(row.into_any_element());
            }
            sections.push(
                v_flex()
                    .gap_1()
                    .child(
                        Label::new("Timeline")
                            .size(LabelSize::Small)
                            .color(Color::Muted),
                    )
                    .children(rows)
                    .into_any_element(),
            );
        }

        if !story.facts.is_empty() {
            let mut rows: Vec<AnyElement> = Vec::new();
            for fact in &story.facts {
                let chapter = fact
                    .chapter_or_section_id
                    .as_ref()
                    .map(|chapter| format!(" ({chapter})"))
                    .unwrap_or_default();
                let mut row = v_flex()
                    .gap_0p5()
                    .child(Label::new(format!("{}{}", fact.fact, chapter)));
                if let Some(path) = &fact.source_path {
                    row = row.child(self.open_button(
                        format!("open-fact-{}", fact.fact),
                        PathBuf::from(path),
                        cx,
                    ));
                }
                rows.push(row.into_any_element());
            }
            sections.push(
                v_flex()
                    .gap_1()
                    .child(
                        Label::new("Facts")
                            .size(LabelSize::Small)
                            .color(Color::Muted),
                    )
                    .children(rows)
                    .into_any_element(),
            );
        }

        if !story.threads.is_empty() {
            let mut rows: Vec<AnyElement> = Vec::new();
            for thread in &story.threads {
                let mut row = v_flex().gap_0p5().child(Label::new(format!(
                    "{} [{}] — {}",
                    thread.thread_id, thread.state, thread.description
                )));
                if let Some(path) = &thread.source_path {
                    row = row.child(self.open_button(
                        format!("open-thread-{}", thread.thread_id),
                        PathBuf::from(path),
                        cx,
                    ));
                }
                rows.push(row.into_any_element());
            }
            sections.push(
                v_flex()
                    .gap_1()
                    .child(
                        Label::new("Threads")
                            .size(LabelSize::Small)
                            .color(Color::Muted),
                    )
                    .children(rows)
                    .into_any_element(),
            );
        }

        if sections.is_empty() {
            return Label::new("No story state in this graph yet.")
                .color(Color::Muted)
                .into_any_element();
        }

        v_flex().gap_3().children(sections).into_any_element()
    }

    fn render_process(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut rows: Vec<AnyElement> = Vec::new();
        for (index, decision) in self.decisions.iter().enumerate() {
            let sources = if decision.sources.is_empty() {
                String::new()
            } else {
                format!(" [{}]", decision.sources.join(", "))
            };
            let mut row = v_flex()
                .gap_0p5()
                .child(Label::new(format!(
                    "{} — {} {} ({}){}",
                    decision.timestamp, decision.decision, decision.kind, decision.form, sources
                )))
                .child(
                    Label::new(decision.text.clone())
                        .size(LabelSize::Small)
                        .color(Color::Muted),
                );
            if !decision.links.is_empty() {
                row = row.child(
                    Label::new(format!("links: {}", decision.links.join(", ")))
                        .size(LabelSize::Small)
                        .color(Color::Muted),
                );
            }
            let mut actions = h_flex().gap_1();
            if let Some(path) = decision
                .sources
                .iter()
                .find_map(|source| source_path_candidate(source))
            {
                actions = actions.child(self.open_button(
                    format!("open-decision-{}", decision.timestamp),
                    path,
                    cx,
                ));
            }
            let resume_payload = resume_decision_payload(index, decision);
            actions = actions.child(
                Button::new(
                    format!("resume-decision-{}", decision.timestamp),
                    "Resume from here",
                )
                .style(ButtonStyle::Subtle)
                .on_click(cx.listener(move |_this, _, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(resume_payload.clone()));
                })),
            );
            rows.push(row.child(actions).into_any_element());
        }

        if rows.is_empty() {
            rows.push(
                Label::new("No decisions recorded yet.")
                    .color(Color::Muted)
                    .into_any_element(),
            );
        }

        let mut sections = vec![
            v_flex()
                .gap_1()
                .child(
                    Label::new("Decisions")
                        .size(LabelSize::Small)
                        .color(Color::Muted),
                )
                .children(rows)
                .into_any_element(),
        ];

        if !self.decision_warnings.is_empty() {
            sections.push(
                v_flex()
                    .gap_1()
                    .child(
                        Label::new("Warnings")
                            .size(LabelSize::Small)
                            .color(Color::Warning),
                    )
                    .children(
                        self.decision_warnings
                            .iter()
                            .map(|warning| Label::new(warning.clone()).into_any_element()),
                    )
                    .into_any_element(),
            );
        }

        v_flex().gap_3().children(sections).into_any_element()
    }

    fn render_content(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.loading {
            return v_flex()
                .id("composition-panel-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .p_4()
                .child(Label::new("Loading composition graph…").color(Color::Muted))
                .into_any_element();
        }

        if let Some(error) = &self.load_error {
            return v_flex()
                .id("composition-panel-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .p_4()
                .child(
                    v_flex()
                        .gap_2()
                        .child(Label::new(error.clone()).color(Color::Error))
                        .child(
                            Label::new(format!(
                                "Expected graph at {} and decisions at {}.",
                                self.graph_path.display(),
                                self.decisions_path.display()
                            ))
                            .size(LabelSize::Small)
                            .color(Color::Muted),
                        ),
                )
                .into_any_element();
        }

        let Some(graph) = &self.graph else {
            return v_flex()
                .id("composition-panel-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .p_4()
                .child(Label::new("No composition graph loaded.").color(Color::Muted))
                .into_any_element();
        };

        match self.view_mode {
            ViewMode::Graph => div()
                .flex_1()
                .min_h_0()
                .child(self.graph_view.clone())
                .into_any_element(),
            ViewMode::Structured => v_flex()
                .id("composition-panel-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .p_4()
                .child(match self.layer {
                    Layer::Story => self.render_story(&graph.story, cx),
                    Layer::Work => self.render_work(&graph.work, cx),
                    Layer::Process => self.render_process(cx),
                    Layer::Both => {
                        let mut stack = v_flex().gap_4();
                        if !graph.story.nodes.is_empty() || graph.work.nodes.is_empty() {
                            stack = stack.child(self.render_story(&graph.story, cx));
                        }
                        if !graph.work.nodes.is_empty()
                            || !graph.work.receipts.is_empty()
                            || !graph.work.debts.is_empty()
                        {
                            stack = stack.child(self.render_work(&graph.work, cx));
                        }
                        stack.child(self.render_process(cx)).into_any_element()
                    }
                })
                .into_any_element(),
        }
    }
}

async fn load_files(
    fs: Arc<dyn Fs>,
    graph_path: PathBuf,
    decisions_path: PathBuf,
) -> Result<LoadedGraph> {
    let graph_text = fs
        .load(&graph_path)
        .await
        .map_err(|error| anyhow::anyhow!("read {}: {error}", graph_path.display()))?;
    let graph = parse_graph_yaml(&graph_text)
        .map_err(|error| anyhow::anyhow!("parse {}: {error}", graph_path.display()))?;

    let (decisions, warnings) = match fs.load(&decisions_path).await {
        Ok(text) => {
            let parsed = parse_decisions_md(&text);
            (parsed.entries, parsed.warnings)
        }
        Err(error) if is_missing_file(&error) => (Vec::new(), Vec::new()),
        Err(error) => {
            return Err(anyhow::anyhow!(
                "read {}: {error}",
                decisions_path.display()
            ));
        }
    };

    Ok(LoadedGraph {
        graph,
        decisions,
        warnings,
    })
}

/// Build a deterministic, human-readable resume payload for a story node,
/// thread, or process decision. The panel copies this to the clipboard; it
/// never invokes a model or writes a file.
fn resume_payload(graph: Option<&GraphFile>, decisions: &[DecisionEntry], node_id: &str) -> String {
    let mut lines = vec![format!("Resume from here: {node_id}")];
    if let Some(index) = node_id.strip_prefix("decision:") {
        if let Ok(index) = index.parse::<usize>() {
            if let Some(decision) = decisions.get(index) {
                return resume_decision_payload(index, decision);
            }
        }
        return lines.join("\n");
    }

    let Some(graph) = graph else {
        return lines.join("\n");
    };

    if let Some(node) = graph.story.nodes.iter().find(|node| node.id == node_id) {
        lines.push(format!("label: {}", node.label));
        lines.push(format!("class: {}", node.golem_class));
        if let Some(path) = node
            .properties
            .get("source_path")
            .and_then(|value| value.as_str())
        {
            lines.push(format!("source_path: {path}"));
        }
    }
    if let Some(node) = graph.work.nodes.iter().find(|node| node.id == node_id) {
        lines.push(format!("label: {}", node.label));
        lines.push(format!("kind: work:{}", node.kind));
        if let Some(anchor) = &node.ontology_anchor {
            lines.push(format!("ontology_anchor: {anchor}"));
        }
        if let Some(path) = &node.source_path {
            lines.push(format!("source_path: {path}"));
        }
    }
    if let Some(thread) = graph
        .story
        .threads
        .iter()
        .find(|thread| thread.thread_id == node_id)
    {
        lines.push(format!("thread: {} [{}]", thread.thread_id, thread.state));
        lines.push(format!("description: {}", thread.description));
        if let Some(path) = &thread.source_path {
            lines.push(format!("source_path: {path}"));
        }
    }
    lines.join("\n")
}

/// Build the resume payload for one decision from the list that was
/// rendered. `render_process` renders `self.decisions` (decisions.md), so it
/// must not read `graph.process.decisions` by index — the two lists can
/// differ, and the clipboard would carry an unrelated decision.
fn resume_decision_payload(index: usize, decision: &DecisionEntry) -> String {
    let mut lines = vec![format!("Resume from here: decision:{index}")];
    lines.push(format!(
        "decision: {} {} ({})",
        decision.decision, decision.kind, decision.form
    ));
    lines.push(format!("text: {}", decision.text));
    if !decision.sources.is_empty() {
        lines.push(format!("sources: {}", decision.sources.join(", ")));
    }
    if !decision.links.is_empty() {
        lines.push(format!("links: {}", decision.links.join(", ")));
    }
    lines.join("\n")
}

/// Map the canonical graph and the L1 decision history into the widget's
/// render-oriented view model. The widget never sees YAML or the workspace.
fn graph_view_model(graph: &GraphFile, decisions: &[DecisionEntry]) -> CompositionGraph {
    let mut nodes = Vec::new();

    for node in &graph.story.nodes {
        let source_path = node
            .properties
            .get("source_path")
            .and_then(|value| value.as_str())
            .map(str::to_string);
        let mut details = Vec::new();
        if let Some(aliases) = node
            .properties
            .get("aliases")
            .and_then(|value| value.as_array())
        {
            let aliases: Vec<&str> = aliases.iter().filter_map(|value| value.as_str()).collect();
            if !aliases.is_empty() {
                details.push(("aliases".to_string(), aliases.join(", ")));
            }
        }
        if let Some(summary) = node
            .properties
            .get("summary")
            .and_then(|value| value.as_str())
            .filter(|summary| !summary.trim().is_empty())
        {
            details.push(("summary".to_string(), summary.to_string()));
        }
        nodes.push(ViewNode {
            id: node.id.clone(),
            label: node.label.clone(),
            golem_class: node.golem_class.clone(),
            layer: ViewLayer::Story,
            source_path,
            details,
            links: Vec::new(),
        });
    }

    for node in &graph.work.nodes {
        let mut details = vec![("kind".to_string(), node.kind.clone())];
        if let Some(anchor) = &node.ontology_anchor {
            details.push(("ontology_anchor".to_string(), anchor.clone()));
        }
        if let Some(step) = node.asserted_at_step {
            details.push(("asserted_at_step".to_string(), step.to_string()));
        }
        for receipt in graph.work.receipts.iter().filter(|r| r.node_id == node.id) {
            details.push((
                format!("gate:{}:{}", receipt.region, receipt.oracle),
                if receipt.passed { "pass" } else { "fail" }.to_string(),
            ));
        }
        nodes.push(ViewNode {
            id: node.id.clone(),
            label: node.label.clone(),
            golem_class: format!("work:{}", node.kind),
            layer: ViewLayer::Work,
            source_path: node.source_path.clone(),
            details,
            links: Vec::new(),
        });
    }

    for (index, decision) in decisions.iter().enumerate() {
        let source_path = decision
            .sources
            .iter()
            .find_map(|source| source_path_candidate(source))
            .map(|path| path.to_string_lossy().to_string());
        let mut details = vec![
            ("timestamp".to_string(), decision.timestamp.clone()),
            (
                "decision".to_string(),
                format!("{} {}", decision.decision, decision.kind),
            ),
            ("form".to_string(), decision.form.clone()),
            ("text".to_string(), decision.text.clone()),
        ];
        if !decision.sources.is_empty() {
            details.push(("sources".to_string(), decision.sources.join(", ")));
        }
        nodes.push(ViewNode {
            id: format!("decision:{index}"),
            label: format!("{} {}", decision.decision, decision.kind),
            golem_class: "process:Decision".to_string(),
            layer: ViewLayer::Process,
            source_path,
            details,
            links: decision.links.clone(),
        });
    }

    let mut edges: Vec<ViewEdge> = graph
        .story
        .edges
        .iter()
        .map(|edge| ViewEdge {
            source: edge.source.clone(),
            target: edge.target.clone(),
            relation: edge.relation.clone(),
            label: edge.label.clone(),
            chapter_range: edge.chapter_range.clone(),
        })
        .collect();
    edges.extend(graph.work.edges.iter().map(|edge| ViewEdge {
        source: edge.source.clone(),
        target: edge.target.clone(),
        relation: edge.relation.clone(),
        label: edge.label.clone(),
        chapter_range: None,
    }));

    let timeline = graph
        .story
        .timeline
        .iter()
        .map(|entry| ViewTimelineMark {
            chapter_index: entry.chapter_index,
            character: entry.character.clone(),
            location: entry.location.clone(),
            with: entry.with.clone(),
            note: entry.note.clone(),
        })
        .collect();

    CompositionGraph {
        nodes,
        edges,
        timeline,
    }
}

fn is_missing_file(error: &anyhow::Error) -> bool {
    error
        .downcast_ref::<std::io::Error>()
        .is_some_and(|error| error.kind() == std::io::ErrorKind::NotFound)
}

/// Resolve a source path against the project root, refusing absolute paths
/// outside the root and `..` escapes. Lexical only — no filesystem access.
fn resolve_source_path(root: &std::path::Path, path: &std::path::Path) -> Option<PathBuf> {
    let relative = if path.is_absolute() {
        path.strip_prefix(root).ok()?
    } else {
        path
    };
    let mut resolved = root.to_path_buf();
    for component in relative.components() {
        match component {
            std::path::Component::Normal(part) => resolved.push(part),
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                if !resolved.pop() || !resolved.starts_with(root) {
                    return None;
                }
            }
            std::path::Component::RootDir | std::path::Component::Prefix(_) => return None,
        }
    }
    resolved.starts_with(root).then_some(resolved)
}

/// Resolve a decision source id to a project-relative path when it names one.
/// Accepts `path:relative/file.md`, `path:relative/file.md:42`, or a bare
/// path-like string. Non-path ids (for example `scene:ch-02`) return `None`.
fn source_path_candidate(source: &str) -> Option<PathBuf> {
    let source = source.strip_prefix("path:").unwrap_or(source);
    let (path_part, line) = source.rsplit_once(':').unwrap_or((source, ""));
    if !line.is_empty() && !line.chars().all(|ch| ch.is_ascii_digit()) {
        return None;
    }
    let looks_like_path = path_part.contains('/')
        || path_part.ends_with(".md")
        || path_part.ends_with(".yaml")
        || path_part.ends_with(".json")
        || path_part.ends_with(".txt");
    looks_like_path.then(|| PathBuf::from(path_part))
}

impl EventEmitter<ItemEvent> for CompositionPanel {}

hkask_steer::center_pane_panel_impls! {
    panel = CompositionPanel,
    serialized_kind = "CompositionPanel",
    tab_title = |_this: &CompositionPanel| -> SharedString { "Composition".into() },
    tab_icon = Icon::new(IconName::Book),
    telemetry = None,
}

impl Render for CompositionPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .id("composition-panel")
            .size_full()
            .child(self.render_header(cx))
            .child(self.render_content(cx))
    }
}

#[cfg(test)]
mod panel_tests {
    use super::*;
    use fs::FakeFs;
    use gpui::TestAppContext;
    use project::Project;
    use workspace::MultiWorkspace;

    #[gpui::test]
    async fn loads_graph_and_decisions(cx: &mut TestAppContext) {
        if !cx.has_global::<settings::SettingsStore>() {
            cx.update(|cx| settings::init(cx));
        }
        if !cx.has_global::<theme::GlobalTheme>() {
            cx.update(|cx| theme_settings::init(theme::LoadThemes::JustBase, cx));
        }
        let fs = FakeFs::new(cx.executor());
        fs.insert_tree(
            "/project",
            serde_json::json!({
                "composition": {
                    "graph.yaml": "version: 1\nstory:\n  nodes:\n    - id: char:mara\n      golem_class: gc:G1_Character\n      label: Mara\n",
                    "decisions.md": "## 2026-12-07T19:00:00Z — accepted nudge\n- form: action\n- text: \"Write the harbor confrontation.\"\n- sources: [scene:ch-02]\n"
                }
            }),
        )
        .await;

        let project = Project::test(fs.clone(), ["/project".as_ref()], cx).await;
        let (multi_workspace, cx) =
            cx.add_window_view(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
        let workspace =
            multi_workspace.read_with(cx, |multi_workspace, _| multi_workspace.workspace().clone());
        let panel = workspace.update_in(cx, |workspace, window, cx| {
            CompositionPanel::new(workspace, window, cx)
        });

        cx.run_until_parked();

        panel.read_with(cx, |panel, _| {
            let graph = panel.graph.as_ref().expect("graph should load");
            assert_eq!(graph.story.nodes.len(), 1);
            assert_eq!(graph.story.nodes[0].id, "char:mara");
            assert_eq!(panel.decisions.len(), 1);
            assert_eq!(panel.decisions[0].decision, "accepted");
            assert!(panel.load_error.is_none());
            assert_eq!(panel.view_mode, ViewMode::Structured);
        });

        // The graph view model carries the story node and the L1 decision as a
        // process-layer node.
        let graph_view = panel.read_with(cx, |panel, _| panel.graph_view.clone());
        graph_view.read_with(cx, |view, _| {
            assert_eq!(view.graph().nodes.len(), 2);
            assert!(view.graph().node("char:mara").is_some());
            assert!(view.graph().node("decision:0").is_some());
        });

        panel.update(cx, |panel, cx| {
            panel.view_mode = ViewMode::Graph;
            cx.notify();
        });
        assert_eq!(
            panel.read_with(cx, |panel, _| panel.view_mode),
            ViewMode::Graph
        );

        // The watcher reloads the graph when the canonical file changes.
        fs.write(
            std::path::Path::new("/project/composition/graph.yaml"),
            b"version: 1\nstory:\n  nodes:\n    - id: char:mara\n      golem_class: gc:G1_Character\n      label: Mara\n    - id: char:elias\n      golem_class: gc:G1_Character\n      label: Elias\n",
        )
        .await
        .expect("write graph");
        cx.run_until_parked();

        panel.read_with(cx, |panel, _| {
            let graph = panel.graph.as_ref().expect("graph should reload");
            assert_eq!(graph.story.nodes.len(), 2);
            assert_eq!(graph.story.nodes[1].id, "char:elias");
        });
        graph_view.read_with(cx, |view, _| {
            assert_eq!(view.graph().nodes.len(), 3);
            assert!(view.graph().node("char:elias").is_some());
        });
    }

    /// expect: starting a reload invalidates the view so the loading state
    /// can render before the async read completes.
    #[gpui::test]
    async fn reload_notifies_when_loading_starts(cx: &mut TestAppContext) {
        if !cx.has_global::<settings::SettingsStore>() {
            cx.update(|cx| settings::init(cx));
        }
        if !cx.has_global::<theme::GlobalTheme>() {
            cx.update(|cx| theme_settings::init(theme::LoadThemes::JustBase, cx));
        }
        let fs = FakeFs::new(cx.executor());
        fs.insert_tree(
            "/project",
            serde_json::json!({
                "composition": {
                    "graph.yaml": "version: 1\nstory:\n  nodes:\n    - id: char:mara\n      golem_class: gc:G1_Character\n      label: Mara\n",
                    "decisions.md": ""
                }
            }),
        )
        .await;

        let project = Project::test(fs.clone(), ["/project".as_ref()], cx).await;
        let (multi_workspace, cx) =
            cx.add_window_view(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
        let workspace =
            multi_workspace.read_with(cx, |multi_workspace, _| multi_workspace.workspace().clone());
        let panel = workspace.update_in(cx, |workspace, window, cx| {
            CompositionPanel::new(workspace, window, cx)
        });
        cx.run_until_parked();

        let notified = std::rc::Rc::new(std::cell::Cell::new(false));
        let flag = notified.clone();
        let _subscription = cx.update(|_window, cx| cx.observe(&panel, move |_, _| flag.set(true)));
        panel.update(cx, |panel, cx| panel.reload(cx));

        assert!(
            notified.get(),
            "reload must notify when it sets the loading state"
        );
        cx.run_until_parked();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_file_is_classified_narrowly() {
        let not_found = anyhow::Error::new(std::io::Error::from(std::io::ErrorKind::NotFound));
        assert!(is_missing_file(&not_found));

        let permission =
            anyhow::Error::new(std::io::Error::from(std::io::ErrorKind::PermissionDenied));
        assert!(!is_missing_file(&permission));

        let other = anyhow::anyhow!("not an io error");
        assert!(!is_missing_file(&other));
    }

    #[test]
    fn graph_path_is_project_relative() {
        let root = std::path::Path::new("/tmp/project");
        assert_eq!(
            root.join("composition/graph.yaml"),
            PathBuf::from("/tmp/project/composition/graph.yaml")
        );
    }

    #[test]
    fn source_paths_cannot_escape_the_project_root() {
        let root = std::path::Path::new("/project");
        assert_eq!(
            resolve_source_path(root, std::path::Path::new("chapters/ch_02.md")),
            Some(PathBuf::from("/project/chapters/ch_02.md"))
        );
        assert_eq!(
            resolve_source_path(
                root,
                std::path::Path::new("/project/composition/graph.yaml")
            ),
            Some(PathBuf::from("/project/composition/graph.yaml"))
        );
        assert_eq!(
            resolve_source_path(root, std::path::Path::new("../outside.md")),
            None
        );
        assert_eq!(
            resolve_source_path(root, std::path::Path::new("chapters/../../outside.md")),
            None
        );
        assert_eq!(
            resolve_source_path(root, std::path::Path::new("/etc/passwd")),
            None
        );
        assert_eq!(
            resolve_source_path(root, std::path::Path::new("chapters/./ch_02.md")),
            Some(PathBuf::from("/project/chapters/ch_02.md"))
        );
    }

    #[test]
    fn resume_decision_payload_uses_the_rendered_decision() {
        let rendered = DecisionEntry {
            timestamp: "2026-12-07T19:00:00Z".to_string(),
            decision: "accepted".to_string(),
            kind: "nudge".to_string(),
            form: "action".to_string(),
            text: "from decisions.md".to_string(),
            sources: vec!["scene:ch-02".to_string()],
            links: vec!["char:mara".to_string()],
        };
        let payload = resume_decision_payload(3, &rendered);
        assert!(payload.starts_with("Resume from here: decision:3"));
        assert!(payload.contains("text: from decisions.md"));
        assert!(payload.contains("sources: scene:ch-02"));
        assert!(payload.contains("links: char:mara"));
    }

    #[test]
    fn resume_payload_covers_nodes_threads_and_decisions() {
        let graph = GraphFile {
            version: 1,
            generated_at: None,
            sources: Vec::new(),
            story: StoryGraph {
                nodes: vec![StoryNode {
                    id: "char:mara".to_string(),
                    golem_class: "gc:G1_Character".to_string(),
                    label: "Mara".to_string(),
                    properties: serde_json::json!({"source_path": "chapters/ch_02.md"}),
                    origin: Some("ai".to_string()),
                }],
                edges: Vec::new(),
                timeline: Vec::new(),
                facts: Vec::new(),
                threads: vec![ThreadEntry {
                    thread_id: "bell-question".to_string(),
                    description: "The bell's question.".to_string(),
                    state: "planted".to_string(),
                    chapter_or_section_id: Some("ch-01".to_string()),
                    evidence: None,
                    source_path: Some("chapters/ch_01.md".to_string()),
                    origin: None,
                }],
            },
            work: WorkGraph::default(),
            process: graph::ProcessGraph {
                decisions: vec![DecisionEntry {
                    timestamp: "2026-12-07T19:00:00Z".to_string(),
                    decision: "accepted".to_string(),
                    kind: "nudge".to_string(),
                    form: "action".to_string(),
                    text: "Write the harbor confrontation.".to_string(),
                    sources: vec!["path:chapters/ch_02.md:42".to_string()],
                    links: vec!["char:mara".to_string()],
                }],
            },
        };

        let node = resume_payload(Some(&graph), &graph.process.decisions, "char:mara");
        assert!(node.contains("label: Mara"));
        assert!(node.contains("source_path: chapters/ch_02.md"));

        let thread = resume_payload(Some(&graph), &graph.process.decisions, "bell-question");
        assert!(thread.contains("thread: bell-question [planted]"));

        let decision = resume_payload(Some(&graph), &graph.process.decisions, "decision:0");
        assert!(decision.contains("text: Write the harbor confrontation."));
        assert!(decision.contains("links: char:mara"));
    }

    #[test]
    fn graph_view_model_links_decisions_and_story_sources() {
        let graph = GraphFile {
            version: 1,
            generated_at: None,
            sources: Vec::new(),
            story: StoryGraph {
                nodes: vec![StoryNode {
                    id: "char:mara".to_string(),
                    golem_class: "gc:G1_Character".to_string(),
                    label: "Mara".to_string(),
                    properties: serde_json::json!({"source_path": "chapters/ch_02.md"}),
                    origin: Some("ai".to_string()),
                }],
                edges: Vec::new(),
                timeline: Vec::new(),
                facts: Vec::new(),
                threads: Vec::new(),
            },
            work: WorkGraph::default(),
            process: graph::ProcessGraph::default(),
        };
        let decisions = vec![DecisionEntry {
            timestamp: "2026-12-07T19:00:00Z".to_string(),
            decision: "accepted".to_string(),
            kind: "nudge".to_string(),
            form: "action".to_string(),
            text: "Write it.".to_string(),
            sources: Vec::new(),
            links: vec!["char:mara".to_string()],
        }];
        let model = graph_view_model(&graph, &decisions);
        let story = model.node("char:mara").expect("story node");
        assert_eq!(story.source_path.as_deref(), Some("chapters/ch_02.md"));
        let decision = model.node("decision:0").expect("decision node");
        assert_eq!(decision.links, vec!["char:mara".to_string()]);
    }
}
