//! Production-shaped GPUI benchmarks for `scenarios_panel` CRUD projections
//! and `GraphWidget` event-tree frame rendering at 10, 50, and 200 events.
//!
//! Isolated from `test-support` (verified by `GPB-1`). On Linux without a
//! Metal headless GPU renderer, `bench_renderer` measures CPU layout/prepaint/
//! paint and discards present — state this limitation when interpreting numbers.

use chrono::{NaiveDate, Utc};
use gpui::{BenchAppContext, Context, Entity, IntoElement, Render, Window};
use hkask_graph_widget::GraphWidget;
use scenarios_panel::model::{
    DependencyView, EventNodeView, EventTreeView, ForecastView, FramingDocumentView,
    LinkedKanbanTask, ProjectDetail, build_kanban_cards, build_timeline_items,
    detect_linked_board_drift, event_tree_to_graph_body, remove_event_and_clean_dependents,
    tree_fingerprint,
};
use ui::prelude::*;

fn workload_sizes() -> [usize; 3] {
    [10, 50, 200]
}

fn synthetic_project(event_count: usize) -> (ProjectDetail, Vec<LinkedKanbanTask>) {
    let mut nodes = Vec::with_capacity(event_count);
    let mut forecasts = Vec::with_capacity(event_count / 2);
    let mut tasks = Vec::with_capacity(event_count);
    let mut root_ids = Vec::new();
    let mut topo_order = Vec::with_capacity(event_count);

    for i in 0..event_count {
        let id = format!("e{i}");
        topo_order.push(id.clone());
        let depends_on = if i == 0 || i % 5 == 0 {
            root_ids.push(id.clone());
            Vec::new()
        } else {
            vec![DependencyView {
                parent_event_ids: vec![format!("e{}", i - 1)],
                conditionals: vec![0.2, 0.75],
            }]
        };
        let year = 2027 + (i / 12) as i32;
        let month = 1 + (i % 12) as u32;
        let deadline = format!("{year:04}-{month:02}-15");
        let horizon = match i % 3 {
            0 => "tactical",
            1 => "strategic",
            _ => "long_term",
        };
        let prob = 0.25 + ((i % 10) as f64) * 0.05;
        nodes.push(EventNodeView {
            id: id.clone(),
            name: format!("Milestone {i}"),
            question: format!("Will milestone {i} occur before {deadline}?"),
            deadline: deadline.clone(),
            time_horizon: horizon.to_string(),
            scenario_type: "company_analysis".to_string(),
            subject: "BENCH".to_string(),
            probability: prob,
            marginal_probability: prob,
            certainty_distance: (prob - 0.5).abs() * 2.0,
            certainty_tier: "probable".to_string(),
            basis: Some("technical_feasibility".to_string()),
            depends_on,
            sub_questions: Vec::new(),
            base_rate: Some(0.5),
            reference_class: None,
            update_count: (i % 4) as u64,
        });

        if i % 2 == 0 {
            forecasts.push(ForecastView {
                forecast_id: "bench-f1".to_string(),
                event_id: id.clone(),
                event_name: format!("Milestone {i}"),
                subject: "BENCH".to_string(),
                probability: prob,
                deadline: deadline.clone(),
                declared_at: "2026-10-01T00:00:00Z".to_string(),
                resolution_at: format!("{deadline}T23:59:59Z"),
                resolver: "Benchmark oracle".to_string(),
                outcome: if i % 6 == 0 { Some(true) } else { None },
                resolved_at: None,
                is_prospective: true,
                is_overdue: i == 0,
            });
        }
        if i % 3 != 2 {
            tasks.push(LinkedKanbanTask {
                task_id: format!("task-{i}"),
                title: format!("Will milestone {i} occur before {deadline}?"),
                status: if i % 4 == 0 { "done" } else { "in_progress" }.to_string(),
                description: Some(format!("Linked scenario event: {id}")),
            });
        }
    }

    let detail = ProjectDetail {
        project_id: "BENCH".to_string(),
        subject: "BENCH".to_string(),
        framing_document: Some(FramingDocumentView {
            focal_question: "Does the benchmark project stay responsive under CRUD?".to_string(),
            decision_at_stake: "Validate 120 FPS budget".to_string(),
            time_horizon: "strategic".to_string(),
            action_deadline: Some("2028-06-01".to_string()),
            ..Default::default()
        }),
        last_tree: Some(EventTreeView {
            subject: "BENCH".to_string(),
            time_horizon: "strategic".to_string(),
            scenario_type: "company_analysis".to_string(),
            event_count,
            joint_probability: 0.05,
            root_ids,
            topo_order,
            approximation_note: None,
            nodes,
        }),
        last_tree_at: Some("2026-11-30T00:00:00Z".to_string()),
        linked_board_id: Some("bench-board".to_string()),
        linked_goal_id: None,
        indicators: Vec::new(),
        update_history: Vec::new(),
        forecasts,
        calibration: None,
        created_at: "2026-11-01".to_string(),
        updated_at: "2026-11-30".to_string(),
        changes: 1,
    };
    (detail, tasks)
}

#[gpui::bench(
    fps = 120,
    inputs = workload_sizes(),
    input_name = "events",
    group = "Scenarios CRUD projection",
    sample_size = 10
)]
fn scenarios_projection_and_drift(event_count: &usize, cx: &mut BenchAppContext) {
    let (detail, tasks) = synthetic_project(*event_count);
    let now = Utc::now();
    let today = NaiveDate::from_ymd_opt(2026, 11, 30).unwrap();

    cx.bench_iter(|_| {
        let cards = build_kanban_cards(&detail, now);
        let timeline = build_timeline_items(&detail, today);
        let drifts = detect_linked_board_drift(&detail, &tasks);
        let fp = tree_fingerprint(&detail);
        let remaining = remove_event_and_clean_dependents(detail.last_tree.as_ref().unwrap(), "e0");

        assert_eq!(cards.len(), *event_count);
        assert_eq!(timeline.len(), *event_count);
        assert_eq!(remaining.len(), event_count.saturating_sub(1));
        assert!(fp.is_some());
        std::hint::black_box((cards, timeline, drifts, fp, remaining));
    });
}

struct GraphBenchView {
    graph: Entity<GraphWidget>,
    event_count: usize,
    step: usize,
}

impl GraphBenchView {
    fn new(event_count: usize, cx: &mut Context<Self>) -> Self {
        let (detail, _) = synthetic_project(event_count);
        let body = event_tree_to_graph_body(detail.last_tree.as_ref().unwrap());
        let graph = cx.new(|cx| GraphWidget::new(body, cx));
        Self {
            graph,
            event_count,
            step: 0,
        }
    }

    fn advance(&mut self, cx: &mut Context<Self>) {
        let target = format!("e{}", self.step % self.event_count);
        self.step += 1;
        self.graph.update(cx, |graph, cx| {
            graph.select_event(&target, cx);
        });
        cx.notify();
    }
}

impl Render for GraphBenchView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(self.graph.clone())
    }
}

#[gpui::bench(
    fps = 120,
    inputs = workload_sizes(),
    input_name = "events",
    group = "Scenarios GraphWidget render",
    sample_size = 10
)]
fn scenarios_graph_widget_render(event_count: &usize, cx: &mut BenchAppContext) {
    cx.update(|cx| {
        settings::init(cx);
        theme_settings::init(theme::LoadThemes::JustBase, cx);
    });
    let mut window = cx.add_empty_window();
    let count = *event_count;
    let view = window
        .update(|window, cx| window.replace_root(cx, |_window, cx| GraphBenchView::new(count, cx)));
    cx.bench_renderer(view, |view, _window, cx| {
        view.advance(cx);
    });
}

gpui::bench_group!(
    benches,
    scenarios_projection_and_drift,
    scenarios_graph_widget_render
);
gpui::bench_main!(benches);
