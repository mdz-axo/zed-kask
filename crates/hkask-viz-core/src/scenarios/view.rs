//! The `ScenariosWidget` GPUI view — renders the scenario pipeline overview,
//! calibration summary, event matrix, event tree list, and recent forecasts
//! inline in agent markdown. Read-only.
//!
//! Data comes from the parsed `ScenariosBlockBody` — the agent (curator) calls
//! `scenario_status` and emits the result as a ```scenarios fenced block.

use gpui::{
    AnyElement, App, Context, FocusHandle, Focusable, IntoElement, ParentElement, Render, Styled,
    Window, div,
};
use theme::ActiveTheme;
use ui::{Color, Label, LabelCommon, LabelSize, prelude::*};

/// Uncertainty above this colors the node as a warning. On the 0..1
/// uncertainty scale (0 at certainty, 1 at even odds), 0.4 corresponds to
/// `|p - 0.5| < 0.3` — the near-50% band the old distance metric intended
/// to flag.
const UNCERTAINTY_WARNING_THRESHOLD: f64 = 0.4;
/// Probability above this colors the node as created/positive.
const PROBABILITY_POSITIVE_THRESHOLD: f64 = 0.5;

/// Uncertainty on a 0..1 scale: 0 at certainty (p = 0 or 1), 1 at even odds
/// (p = 0.5). The previous `|p - 0.5|` metric was inverted — it reported
/// 0% at maximum uncertainty and warned on near-certain events.
fn uncertainty_metric(probability: f64) -> f64 {
    (1.0 - 2.0 * (probability - 0.5).abs()).clamp(0.0, 1.0)
}

fn uncertainty_warns(probability: f64) -> bool {
    uncertainty_metric(probability) > UNCERTAINTY_WARNING_THRESHOLD
}

use super::block::{
    ANCHOR_BRIER_SCORE, ANCHOR_FORECAST_ID, ANCHOR_SCENARIO_PROBABILITY, CalibrationSummary,
    EventNode, ScenariosBlockBody,
};

fn probability_text(probability: Option<f64>) -> String {
    probability
        .filter(|p| p.is_finite())
        .map(|p| format!("{:.0}%", p * 100.0))
        .unwrap_or_else(|| "unknown".to_string())
}

fn signed_probability_error_text(calibration: &CalibrationSummary) -> String {
    match calibration.signed_probability_error {
        Some(error) => {
            let samples = calibration
                .signed_probability_error_sample_count
                .map(|n| n.to_string())
                .unwrap_or_else(|| "unknown".into());
            let minimum = calibration
                .signed_probability_error_bin_min_count
                .map(|n| n.to_string())
                .unwrap_or_else(|| "unknown".into());
            let bins = calibration
                .signed_probability_error_qualifying_bins
                .as_ref()
                .map(|bins| bins.len().to_string())
                .unwrap_or_else(|| "unknown".into());
            format!(
                "Signed probability error: {error:+.3} ({samples} samples, {bins} qualifying bins, min {minimum}/bin)"
            )
        }
        None => "Signed probability error: insufficient".into(),
    }
}

/// The scenarios widget view. Renders inline in agent markdown (via the D18
/// seam composed by `hkask-viz-core`).
pub struct ScenariosWidget {
    body: ScenariosBlockBody,
    focus_handle: FocusHandle,
}

impl ScenariosWidget {
    /// Create a new scenarios widget for the parsed block body.
    pub fn new(body: ScenariosBlockBody, cx: &mut Context<Self>) -> Self {
        hkask_types::render_probe::record_render(
            body.provenance.tool.clone(),
            body.provenance.span_id.clone(),
        );
        tracing::info!(
            target: "reg.widget.render",
            tool = body.provenance.tool.as_deref().unwrap_or(""),
            span_id = body.provenance.span_id.as_deref().unwrap_or(""),
            "REG",
        );
        Self {
            body,
            focus_handle: cx.focus_handle(),
        }
    }

    fn render_scaffolding(&self, cx: &mut Context<Self>) -> AnyElement {
        let border_color = cx.theme().colors().border;
        let prompt = scaffolding_for_state(&self.body);

        v_flex()
            .gap_2()
            .p_3()
            .rounded_md()
            .border_1()
            .border_color(border_color)
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Label::new(format!("Next: {}", prompt.stage))
                            .size(LabelSize::Small)
                            .color(Color::Accent),
                    )
                    .child(
                        Label::new(format!("→ /{}", prompt.tool_hint))
                            .size(LabelSize::XSmall)
                            .color(Color::Muted),
                    ),
            )
            .child(
                Label::new(prompt.prompt)
                    .size(LabelSize::Small)
                    .color(Color::Default),
            )
            .into_any_element()
    }

    fn render_pipeline_stages(&self, cx: &mut Context<Self>) -> AnyElement {
        let border_color = cx.theme().colors().border;
        let stages: Vec<AnyElement> = PIPELINE_STAGES
            .iter()
            .map(|(stage, tool, desc)| {
                v_flex()
                    .gap_0p5()
                    .child(
                        h_flex()
                            .gap_1()
                            .child(
                                Label::new(*stage)
                                    .size(LabelSize::XSmall)
                                    .color(Color::Default),
                            )
                            .child(
                                Label::new(format!("/{tool}"))
                                    .size(LabelSize::XSmall)
                                    .color(Color::Muted),
                            ),
                    )
                    .child(
                        Label::new(*desc)
                            .size(LabelSize::XSmall)
                            .color(Color::Muted),
                    )
                    .into_any_element()
            })
            .collect();

        v_flex()
            .gap_1()
            .p_3()
            .rounded_md()
            .border_1()
            .border_color(border_color)
            .child(
                Label::new("Scenario Pipeline (Schwartz → Tetlock → Chermack)")
                    .size(LabelSize::Small)
                    .color(Color::Muted),
            )
            .children(stages)
            .into_any_element()
    }

    fn render_pipeline_overview(&self, cx: &mut Context<Self>) -> AnyElement {
        let border_color = cx.theme().colors().border;
        let pipeline = &self.body.pipeline;

        let brier_text = pipeline
            .overall_brier
            .map(|b| format!("{b:.3}"))
            .unwrap_or_else(|| "—".to_string());

        let tiles = vec![
            ("Forecasts", format!("{}", pipeline.forecast_count)),
            ("Resolved", format!("{}", pipeline.resolved_count)),
            ("Pending", format!("{}", pipeline.pending_count)),
            ("Brier", brier_text),
        ];

        let tile_elements: Vec<AnyElement> = tiles
            .into_iter()
            .map(|(label, value)| {
                v_flex()
                    .p_2()
                    .gap_0p5()
                    .rounded_sm()
                    .border_1()
                    .border_color(border_color)
                    .child(
                        Label::new(label)
                            .size(LabelSize::XSmall)
                            .color(Color::Muted),
                    )
                    .child(
                        Label::new(value)
                            .size(LabelSize::Large)
                            .color(Color::Default),
                    )
                    .into_any_element()
            })
            .collect();

        h_flex()
            .gap_2()
            .flex_wrap()
            .children(tile_elements)
            .into_any_element()
    }

    fn render_calibration(&self, cx: &mut Context<Self>) -> AnyElement {
        let border_color = cx.theme().colors().border;
        let Some(cal) = &self.body.calibration else {
            return div().into_any_element();
        };

        let brier_text = cal
            .overall_brier
            .map(|b| format!("{b:.3}"))
            .unwrap_or_else(|| "—".to_string());
        let signed_error_text = signed_probability_error_text(cal);
        let interp = cal.evidence_status.as_deref().unwrap_or("insufficient");

        v_flex()
            .gap_1()
            .p_3()
            .rounded_md()
            .border_1()
            .border_color(border_color)
            .child(
                Label::new(format!("Calibration ({ANCHOR_BRIER_SCORE})"))
                    .size(LabelSize::Small)
                    .color(Color::Muted),
            )
            .child(
                h_flex()
                    .gap_3()
                    .child(
                        Label::new(format!("Brier: {brier_text}"))
                            .size(LabelSize::XSmall)
                            .color(Color::Default),
                    )
                    .child(
                        Label::new(signed_error_text)
                            .size(LabelSize::XSmall)
                            .color(Color::Default),
                    )
                    .child(
                        Label::new(format!(
                            "{}/{} resolved",
                            cal.resolved_forecasts, cal.total_forecasts
                        ))
                        .size(LabelSize::XSmall)
                        .color(Color::Muted),
                    ),
            )
            .child(
                Label::new(interp)
                    .size(LabelSize::XSmall)
                    .color(Color::Muted),
            )
            .into_any_element()
    }

    fn render_event_matrix(&self, cx: &mut Context<Self>) -> AnyElement {
        let border_color = cx.theme().colors().border;
        let Some(tree) = &self.body.event_tree else {
            return div().into_any_element();
        };
        if tree.nodes.is_empty() {
            return div().into_any_element();
        }

        let nodes: Vec<&EventNode> = tree.nodes.iter().collect();

        let dots: Vec<AnyElement> = nodes
            .iter()
            .map(|node| {
                let prob = node.marginal_probability.or(node.probability);
                let uncertainty = prob.map(uncertainty_metric);
                let color = if prob.is_some_and(uncertainty_warns) {
                    Color::Warning
                } else if prob.is_some_and(|p| p > PROBABILITY_POSITIVE_THRESHOLD) {
                    Color::Created
                } else {
                    Color::Muted
                };
                let prob_pct = probability_text(prob);
                let unc_pct = probability_text(uncertainty);

                h_flex()
                    .gap_2()
                    .child(
                        Label::new(node.name.clone())
                            .size(LabelSize::XSmall)
                            .color(Color::Default),
                    )
                    .child(
                        Label::new(format!("P={prob_pct}"))
                            .size(LabelSize::XSmall)
                            .color(color),
                    )
                    .child(
                        Label::new(format!("unc={unc_pct}"))
                            .size(LabelSize::XSmall)
                            .color(Color::Muted),
                    )
                    .into_any_element()
            })
            .collect();

        v_flex()
            .gap_1()
            .p_3()
            .rounded_md()
            .border_1()
            .border_color(border_color)
            .child(
                Label::new(format!(
                    "Event Matrix ({ANCHOR_SCENARIO_PROBABILITY}) — {} events",
                    tree.nodes.len()
                ))
                .size(LabelSize::Small)
                .color(Color::Muted),
            )
            .child(
                Label::new("Events sorted by probability. High-uncertainty events (near 50%) are worth calibrating.")
                    .size(LabelSize::XSmall)
                    .color(Color::Muted),
            )
            .children(dots)
            .into_any_element()
    }

    fn render_event_tree_list(&self, cx: &mut Context<Self>) -> AnyElement {
        let border_color = cx.theme().colors().border;
        let Some(tree) = &self.body.event_tree else {
            return div().into_any_element();
        };

        let joint_text = tree
            .joint_probability
            .map(|j| format!("{j:.4}"))
            .unwrap_or_else(|| "—".to_string());

        let nodes: Vec<AnyElement> = tree
            .nodes
            .iter()
            .map(|node| {
                let prob_pct = probability_text(node.marginal_probability.or(node.probability));
                let tier = node
                    .certainty_tier
                    .as_ref()
                    .and_then(|v| v.as_str())
                    .unwrap_or("unknown");
                let parents = if node.parent_ids.is_empty() {
                    "root".to_string()
                } else {
                    format!("← {}", node.parent_ids.join(", "))
                };

                v_flex()
                    .gap_0p5()
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                Label::new(node.name.clone())
                                    .size(LabelSize::XSmall)
                                    .color(Color::Default),
                            )
                            .child(
                                Label::new(prob_pct)
                                    .size(LabelSize::XSmall)
                                    .color(Color::Accent),
                            )
                            .child(Label::new(tier).size(LabelSize::XSmall).color(Color::Muted))
                            .child(
                                Label::new(parents)
                                    .size(LabelSize::XSmall)
                                    .color(Color::Muted),
                            ),
                    )
                    .when_some(node.question.as_ref(), |this, q| {
                        this.child(Label::new(q).size(LabelSize::XSmall).color(Color::Muted))
                    })
                    .into_any_element()
            })
            .collect();

        v_flex()
            .gap_1()
            .p_3()
            .rounded_md()
            .border_1()
            .border_color(border_color)
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Label::new(format!("Event Tree: {}", tree.subject))
                            .size(LabelSize::Small)
                            .color(Color::Muted),
                    )
                    .child(
                        Label::new(format!("Joint P={joint_text}"))
                            .size(LabelSize::XSmall)
                            .color(Color::Accent),
                    )
                    .child(
                        Label::new(format!("{} events", tree.event_count))
                            .size(LabelSize::XSmall)
                            .color(Color::Muted),
                    ),
            )
            .children(nodes)
            .into_any_element()
    }

    fn render_recent_forecasts(&self, cx: &mut Context<Self>) -> AnyElement {
        let border_color = cx.theme().colors().border;
        let recent = &self.body.pipeline.recent_forecasts;
        if recent.is_empty() {
            return div().into_any_element();
        }

        let rows: Vec<AnyElement> = recent
            .iter()
            .map(|f| {
                let prob_pct = probability_text(f.probability);
                let outcome_text = f
                    .outcome
                    .map(|o| if o { "✓ occurred" } else { "✗ didn't" })
                    .unwrap_or("pending");
                let color = if f.outcome.is_some() {
                    Color::Muted
                } else {
                    Color::Accent
                };

                h_flex()
                    .gap_2()
                    .child(
                        Label::new(f.event_name.clone())
                            .size(LabelSize::XSmall)
                            .color(Color::Default),
                    )
                    .child(Label::new(prob_pct).size(LabelSize::XSmall).color(color))
                    .child(
                        Label::new(outcome_text)
                            .size(LabelSize::XSmall)
                            .color(Color::Muted),
                    )
                    .into_any_element()
            })
            .collect();

        v_flex()
            .gap_1()
            .p_3()
            .rounded_md()
            .border_1()
            .border_color(border_color)
            .child(
                Label::new(format!("Recent Forecasts ({ANCHOR_FORECAST_ID})"))
                    .size(LabelSize::Small)
                    .color(Color::Muted),
            )
            .children(rows)
            .into_any_element()
    }
}

impl Focusable for ScenariosWidget {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for ScenariosWidget {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .size_full()
            .p_4()
            .gap_3()
            .track_focus(&self.focus_handle)
            .child(
                h_flex().gap_2().child(
                    Label::new("Scenario Planning")
                        .size(LabelSize::Large)
                        .color(Color::Default),
                ),
            )
            .child(self.render_scaffolding(cx))
            .child(self.render_pipeline_stages(cx))
            .child(self.render_pipeline_overview(cx))
            .child(self.render_calibration(cx))
            .child(self.render_event_matrix(cx))
            .child(self.render_event_tree_list(cx))
            .child(self.render_recent_forecasts(cx))
    }
}

// ── Instruction scaffolding ───────────────────────────────────────────────

struct ScaffoldingPrompt {
    stage: &'static str,
    prompt: String,
    tool_hint: String,
}

fn scaffolding_for_state(body: &ScenariosBlockBody) -> ScaffoldingPrompt {
    let p = &body.pipeline;

    if p.forecast_count == 0 {
        return ScaffoldingPrompt {
            stage: "Frame",
            prompt: "No forecasts recorded. Run scenario_frame to start a 7-turn coaching conversation that scopes your decision. Then scenario_brainstorm to generate candidate events.".to_string(),
            tool_hint: "scenario_frame".to_string(),
        };
    }

    if p.resolved_count == 0 {
        return ScaffoldingPrompt {
            stage: "Calibrate",
            prompt: format!(
                "You have {} pending forecast(s). Use scenario_quantify to compute model probabilities. Use scenario_calibrate to compare the Fermi summary with a separate, sourced historical frequency.",
                p.pending_count
            ),
            tool_hint: "scenario_quantify".to_string(),
        };
    }

    let brier_text = p
        .overall_brier
        .map(|b| format!("Overall Brier: {b:.3}"))
        .unwrap_or_else(|| "No Brier score yet".to_string());

    if let Some(ref cal) = body.calibration {
        let interp = cal.evidence_status.as_deref().unwrap_or("insufficient");
        return ScaffoldingPrompt {
            stage: "Learn",
            prompt: format!(
                "{brier_text} — {interp}. {}/{} forecasts resolved. Run scenario_assess to evaluate the project across Chermack's five phases, or scenario_cross_validate to compare independent estimates.",
                cal.resolved_forecasts, cal.total_forecasts
            ),
            tool_hint: "scenario_assess".to_string(),
        };
    }

    ScaffoldingPrompt {
        stage: "Score",
        prompt: format!(
            "{brier_text}. {}/{} resolved. Run scenario_score to compute Brier scores, then scenario_calibration to build your calibration curve.",
            p.resolved_count, p.forecast_count
        ),
        tool_hint: "scenario_score".to_string(),
    }
}

/// Pipeline stage guidance — the full Schwartz/Tetlock/Chermack flow.
const PIPELINE_STAGES: &[(&str, &str, &str)] = &[
    (
        "1. Frame",
        "scenario_frame",
        "7-turn coaching conversation: what decision hangs on this?",
    ),
    (
        "2. Brainstorm",
        "scenario_brainstorm",
        "4-round protocol: diverge → ground → link → prune",
    ),
    (
        "3. Build",
        "scenario_build",
        "Extract events from research into a dependency tree",
    ),
    (
        "4. Quantify",
        "scenario_quantify",
        "Resolve marginal + joint probabilities, sensitivity ranking",
    ),
    (
        "5. Calibrate",
        "scenario_calibrate",
        "Fermi summary and sourced historical frequency, reported separately",
    ),
    (
        "6. Declare",
        "scenario_declare",
        "Freeze events, probabilities, deadlines and resolver before outcomes",
    ),
    (
        "7. Score",
        "scenario_score",
        "Resolve declared identities; legacy observations remain unscored",
    ),
    (
        "8. Assess",
        "scenario_assess",
        "Chermack 5-phase project assessment",
    ),
];

#[cfg(test)]
mod tests {
    use super::super::block::{CalibrationSummary, PipelineOverview};
    use super::*;

    #[test]
    fn scaffolding_empty_pipeline_suggests_frame() {
        let body = ScenariosBlockBody::default();
        let prompt = scaffolding_for_state(&body);
        assert_eq!(prompt.stage, "Frame");
        assert_eq!(prompt.tool_hint, "scenario_frame");
    }

    #[test]
    fn signed_probability_error_label_preserves_sample_scope_without_confidence_claim() {
        let calibration: CalibrationSummary = serde_json::from_value(serde_json::json!({
            "signed_probability_error": 0.0,
            "signed_probability_error_sample_count": 10,
            "signed_probability_error_qualifying_bins": ["10–20%", "90–100%"],
            "signed_probability_error_bin_min_count": 5,
        }))
        .expect("summary");
        let label = signed_probability_error_text(&calibration);
        assert_eq!(
            label,
            "Signed probability error: +0.000 (10 samples, 2 qualifying bins, min 5/bin)"
        );
        let incomplete: CalibrationSummary = serde_json::from_value(serde_json::json!({
            "signed_probability_error": 0.0
        }))
        .expect("incomplete summary");
        assert!(
            signed_probability_error_text(&incomplete)
                .contains("unknown samples, unknown qualifying bins")
        );
    }

    #[test]
    fn absent_probability_renders_unknown_and_present_zero_remains_zero() {
        assert_eq!(probability_text(None), "unknown");
        assert_eq!(probability_text(Some(0.0)), "0%");
        assert_eq!(probability_text(Some(0.5)), "50%");
    }

    /// F099: uncertainty is 0 at certainty and 1 at even odds, and the
    /// warning fires near 50% rather than at the extremes.
    #[test]
    fn uncertainty_metric_is_zero_at_certainty_and_one_at_even_odds() {
        assert_eq!(uncertainty_metric(0.0), 0.0);
        assert_eq!(uncertainty_metric(1.0), 0.0);
        assert_eq!(uncertainty_metric(0.5), 1.0);
        assert!((uncertainty_metric(0.95) - 0.1).abs() < 1e-12);
        assert!((uncertainty_metric(0.05) - 0.1).abs() < 1e-12);
    }

    #[test]
    fn uncertainty_warning_fires_near_even_odds_not_at_extremes() {
        assert!(!uncertainty_warns(0.0));
        assert!(!uncertainty_warns(1.0));
        assert!(!uncertainty_warns(0.95));
        assert!(uncertainty_warns(0.5));
        assert!(uncertainty_warns(0.4));
    }

    #[test]
    fn scaffolding_pending_forecasts_suggests_quantify() {
        let body = ScenariosBlockBody {
            viz: Some("scenarios".into()),
            pipeline: PipelineOverview {
                forecast_count: 3,
                resolved_count: 0,
                pending_count: 3,
                ..Default::default()
            },
            ..Default::default()
        };
        let prompt = scaffolding_for_state(&body);
        assert_eq!(prompt.stage, "Calibrate");
        assert_eq!(prompt.tool_hint, "scenario_quantify");
    }

    #[test]
    fn scaffolding_resolved_with_calibration_suggests_assess() {
        let body = ScenariosBlockBody {
            viz: Some("scenarios".into()),
            pipeline: PipelineOverview {
                forecast_count: 5,
                resolved_count: 3,
                pending_count: 2,
                overall_brier: Some(0.12),
                ..Default::default()
            },
            calibration: Some(CalibrationSummary {
                total_forecasts: 5,
                resolved_forecasts: 3,
                overall_brier: Some(0.12),
                signed_probability_error: None,
                signed_probability_error_sample_count: Some(0),
                signed_probability_error_qualifying_bins: Some(Vec::new()),
                signed_probability_error_bin_min_count: Some(5),
                evidence_status: Some("insufficient".to_string()),
            }),
            ..Default::default()
        };
        let prompt = scaffolding_for_state(&body);
        assert_eq!(prompt.stage, "Learn");
        assert_eq!(prompt.tool_hint, "scenario_assess");
    }

    #[test]
    fn scenarios_widget_has_no_rung_dispatch_surface() {
        let source = include_str!("view.rs");
        let prod = source
            .split("#[cfg(test)]")
            .next()
            .expect("view.rs has a test module");
        assert!(
            !prod.contains("dispatch_rung"),
            "SC-18: ScenariosWidget must not define or call dispatch_rung"
        );
        assert!(
            !prod.contains(".on_click("),
            "SC-18: ScenariosWidget must not wire clickable rung dispatches"
        );
        assert!(
            !prod.contains("shared_tool_invoker"),
            "SC-18: ScenariosWidget must not invoke tools from rung clicks"
        );
        assert!(
            !prod.contains("json!({})"),
            "SC-18: ScenariosWidget must not dispatch tools with empty {{}} arguments"
        );
    }
}
