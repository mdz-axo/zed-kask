//! View 3 — Chronological Time-Sequence View (Horizon Lanes, Resolution Cutoffs,
//! Early-Warning Signposts, and Belief-Update History Rail).

use chrono::Utc;
use gpui::{AnyElement, Context};
use ui::{Button, ButtonStyle, prelude::*};

use crate::ScenariosPanel;
use crate::model::{ProjectDetail, ScenarioViewKind, TimelineItem, build_timeline_items};

const HORIZON_LANES: &[(&str, &str)] = &[
    ("tactical", "Tactical Horizon (12–18 months)"),
    ("strategic", "Strategic Horizon (3–5 years)"),
    ("long_term", "Long-Term Horizon (7–10 years)"),
];

/// Maximum update-history entries shown in the timeline detail.
const UPDATE_HISTORY_PAGE_SIZE: usize = 25;

pub(crate) fn render_timeline_view(
    detail: &ProjectDetail,
    selected_event_id: Option<&str>,
    cx: &mut Context<ScenariosPanel>,
) -> AnyElement {
    let today = Utc::now().date_naive();
    let border = cx.theme().colors().border;
    let surface = cx.theme().colors().elevated_surface_background;
    let items = build_timeline_items(detail, today);

    let overdue_items: Vec<&TimelineItem> = items.iter().filter(|i| i.is_overdue).collect();
    let approaching_items: Vec<&TimelineItem> = items.iter().filter(|i| i.is_approaching).collect();

    // Top reference bar: Today + Action Deadline + Overdue/Approaching counts.
    let action_deadline = detail
        .framing_document
        .as_ref()
        .and_then(|f| f.action_deadline.as_deref())
        .unwrap_or("not set");
    let clock_bar = h_flex()
        .gap_3()
        .p_2()
        .rounded_md()
        .bg(surface)
        .border_1()
        .border_color(border)
        .flex_wrap()
        .child(
            Label::new(format!("Today: {today}"))
                .size(LabelSize::Small)
                .color(Color::Accent),
        )
        .child(
            Label::new(format!("Decision deadline: {action_deadline}"))
                .size(LabelSize::Small)
                .color(Color::Default),
        )
        .child(
            Label::new(format!("Overdue: {}", overdue_items.len()))
                .size(LabelSize::Small)
                .color(if overdue_items.is_empty() {
                    Color::Muted
                } else {
                    Color::Error
                }),
        )
        .child(
            Label::new(format!("Due within 14d: {}", approaching_items.len()))
                .size(LabelSize::Small)
                .color(if approaching_items.is_empty() {
                    Color::Muted
                } else {
                    Color::Warning
                }),
        );

    // Overdue urgent strip.
    let overdue_strip = if !overdue_items.is_empty() {
        let rows: Vec<AnyElement> = overdue_items
            .iter()
            .enumerate()
            .map(|(ix, item)| {
                let eid = item.event_id.clone();
                let has_forecast = item.forecast_id.is_some();
                h_flex()
                    .justify_between()
                    .gap_2()
                    .child(
                        Label::new(format!(
                            "{} ({}) — due {} · live {:.0}%",
                            item.name,
                            item.event_id,
                            item.deadline,
                            item.live_probability * 100.0
                        ))
                        .size(LabelSize::XSmall)
                        .color(Color::Error),
                    )
                    .when(has_forecast, |row| {
                        row.child(
                            Button::new(("overdue-resolve", ix), "Resolve")
                                .style(ButtonStyle::Tinted(ui::TintColor::Error))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.open_resolve_form_for_event(&eid, window, cx);
                                })),
                        )
                    })
                    .into_any_element()
            })
            .collect();
        Some(
            v_flex()
                .gap_1()
                .p_2()
                .rounded_md()
                .bg(surface)
                .border_1()
                .border_color(border)
                .child(
                    Label::new("Overdue Unresolved Events")
                        .size(LabelSize::Small)
                        .color(Color::Error),
                )
                .children(rows)
                .into_any_element(),
        )
    } else {
        None
    };

    // Horizon lanes.
    let lanes: Vec<AnyElement> = HORIZON_LANES
        .iter()
        .map(|(key, title)| {
            let lane_items: Vec<&TimelineItem> =
                items.iter().filter(|item| item.horizon == *key).collect();
            let rows: Vec<AnyElement> = if lane_items.is_empty() {
                vec![
                    Label::new("No events in this horizon.")
                        .size(LabelSize::XSmall)
                        .color(Color::Muted)
                        .into_any_element(),
                ]
            } else {
                lane_items
                    .into_iter()
                    .enumerate()
                    .map(|(ix, item)| render_timeline_row(ix, item, selected_event_id, cx))
                    .collect()
            };
            v_flex()
                .gap_1()
                .p_2()
                .rounded_md()
                .border_1()
                .border_color(border)
                .child(
                    Label::new(*title)
                        .size(LabelSize::Small)
                        .color(Color::Default),
                )
                .children(rows)
                .into_any_element()
        })
        .collect();

    // Early-Warning Signposts section (Slice 5).
    let signpost_rows: Vec<AnyElement> = if detail.indicators.is_empty() {
        vec![
            Label::new("No early-warning signposts yet. Add real-world clues to watch before deadlines arrive.")
                .size(LabelSize::XSmall)
                .color(Color::Muted)
                .into_any_element(),
        ]
    } else {
        detail
            .indicators
            .iter()
            .enumerate()
            .map(|(ix, ind)| {
                let id_toggle = ind.id.clone();
                let id_edit = ind.id.clone();
                let id_del = ind.id.clone();
                let status_color = match ind.status.as_str() {
                    "triggered" => Color::Warning,
                    "retired" => Color::Muted,
                    _ => Color::Accent,
                };
                let target = ind
                    .target_event_id
                    .as_deref()
                    .map(|e| format!(" → {e}"))
                    .unwrap_or_default();
                h_flex()
                    .justify_between()
                    .gap_2()
                    .p_1()
                    .rounded_sm()
                    .bg(surface)
                    .child(
                        v_flex()
                            .gap_0p5()
                            .child(
                                Label::new(format!("{}{target}", ind.label))
                                    .size(LabelSize::XSmall),
                            )
                            .when_some(ind.note.as_ref(), |v, note| {
                                v.child(
                                    Label::new(note.clone())
                                        .size(LabelSize::XSmall)
                                        .color(Color::Muted),
                                )
                            }),
                    )
                    .child(
                        h_flex()
                            .gap_1()
                            .child(
                                Button::new(("ind-cycle", ix), ind.status.clone())
                                    .style(ButtonStyle::Subtle)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.cycle_signpost_status(&id_toggle, window, cx);
                                    })),
                            )
                            .child(
                                Button::new(("ind-edit", ix), "Edit")
                                    .style(ButtonStyle::Subtle)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.open_edit_signpost_form(&id_edit, window, cx);
                                    })),
                            )
                            .child(
                                Button::new(("ind-del", ix), "×")
                                    .style(ButtonStyle::Subtle)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.delete_signpost(&id_del, window, cx);
                                    })),
                            )
                            .child(
                                Label::new(format!("[{}]", ind.status))
                                    .size(LabelSize::XSmall)
                                    .color(status_color),
                            ),
                    )
                    .into_any_element()
            })
            .collect()
    };

    let signposts_box = v_flex()
        .gap_1()
        .p_2()
        .rounded_md()
        .border_1()
        .border_color(border)
        .child(
            h_flex()
                .justify_between()
                .child(
                    Label::new(format!(
                        "Early-Warning Signposts ({})",
                        detail.indicators.len()
                    ))
                    .size(LabelSize::Small),
                )
                .child(
                    Button::new("timeline-add-signpost", "+ Add Signpost")
                        .style(ButtonStyle::Subtle)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.open_add_signpost_form(window, cx);
                        })),
                ),
        )
        .children(signpost_rows);

    // Belief-Update History rail (Slice 5).
    let history_rows: Vec<AnyElement> = if detail.update_history.is_empty() {
        vec![
            Label::new("No recorded probability updates yet. Commit an update from the Event Tree to record belief shifts.")
                .size(LabelSize::XSmall)
                .color(Color::Muted)
                .into_any_element(),
        ]
    } else {
        detail
            .update_history
            .iter()
            .rev()
            .take(UPDATE_HISTORY_PAGE_SIZE)
            .map(|entry| {
                let delta_pct = ((entry.posterior - entry.prior) * 100.0).round() as i32;
                let line = format!(
                    "{} · {} · {:.0}% → {:.0}% ({delta_pct:+}%) [{}]",
                    entry.timestamp.get(..10).unwrap_or(&entry.timestamp),
                    entry.event_id,
                    entry.prior * 100.0,
                    entry.posterior * 100.0,
                    entry.method,
                );
                Label::new(line)
                    .size(LabelSize::XSmall)
                    .color(Color::Default)
                    .into_any_element()
            })
            .collect()
    };

    let history_box = v_flex()
        .gap_1()
        .p_2()
        .rounded_md()
        .border_1()
        .border_color(border)
        .child(
            Label::new(format!(
                "Belief-Update History ({})",
                detail.update_history.len()
            ))
            .size(LabelSize::Small),
        )
        .children(history_rows);

    div()
        .id("scenarios-timeline-scroll")
        .size_full()
        .overflow_y_scroll()
        .child(
            v_flex()
                .w_full()
                .gap_3()
                .p_3()
                .child(clock_bar)
                .when_some(overdue_strip, |v, strip| v.child(strip))
                .children(lanes)
                .child(signposts_box)
                .child(history_box),
        )
        .into_any_element()
}

fn render_timeline_row(
    ix: usize,
    item: &TimelineItem,
    selected_event_id: Option<&str>,
    cx: &mut Context<ScenariosPanel>,
) -> AnyElement {
    let border = if selected_event_id == Some(item.event_id.as_str()) {
        cx.theme().colors().border_focused
    } else {
        cx.theme().colors().border
    };
    let surface = cx.theme().colors().elevated_surface_background;
    let eid_tree = item.event_id.clone();
    let eid_edit = item.event_id.clone();
    let eid_del = item.event_id.clone();
    let eid_resolve = item.event_id.clone();
    let can_resolve = item.forecast_id.is_some() && item.outcome.is_none();

    let status_text = match item.outcome {
        Some(true) => "✓ Occurred",
        Some(false) => "✗ Did not occur",
        None if item.is_overdue => "Overdue",
        None if item.is_approaching => "Due soon",
        None if item.forecast_id.is_some() => "Declared",
        None => "Draft",
    };

    v_flex()
        .gap_0p5()
        .p_2()
        .rounded_sm()
        .bg(surface)
        .border_1()
        .border_color(border)
        .child(
            h_flex()
                .justify_between()
                .gap_2()
                .child(
                    h_flex()
                        .gap_2()
                        .child(
                            Label::new(item.deadline.clone())
                                .size(LabelSize::Small)
                                .color(if item.is_overdue {
                                    Color::Error
                                } else if item.is_approaching {
                                    Color::Warning
                                } else {
                                    Color::Accent
                                }),
                        )
                        .child(Label::new(item.name.clone()).size(LabelSize::Small))
                        .child(
                            Label::new(format!("{:.0}%", item.live_probability * 100.0))
                                .size(LabelSize::Small)
                                .color(Color::Accent),
                        )
                        .child(
                            Label::new(status_text)
                                .size(LabelSize::XSmall)
                                .color(Color::Muted),
                        ),
                )
                .child(
                    h_flex()
                        .gap_1()
                        .child(
                            Button::new(("tl-tree", ix), "Tree")
                                .style(ButtonStyle::Subtle)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.selected_event_id = Some(eid_tree.clone());
                                    this.active_view = ScenarioViewKind::EventTree;
                                    if let Some(graph) = &this.graph_widget {
                                        graph.update(cx, |g, cx| g.select_event(&eid_tree, cx));
                                    }
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new(("tl-edit", ix), "Edit")
                                .style(ButtonStyle::Subtle)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.open_edit_event_form(&eid_edit, window, cx);
                                })),
                        )
                        .child(
                            Button::new(("tl-del", ix), "Delete")
                                .style(ButtonStyle::Subtle)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.open_delete_event_confirm(&eid_del, window, cx);
                                })),
                        )
                        .when(can_resolve, |row| {
                            row.child(
                                Button::new(("tl-resolve", ix), "Resolve")
                                    .style(ButtonStyle::Subtle)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.open_resolve_form_for_event(&eid_resolve, window, cx);
                                    })),
                            )
                        }),
                ),
        )
        .child(
            Label::new(item.question.clone())
                .size(LabelSize::XSmall)
                .color(Color::Muted),
        )
        .when_some(item.causal_inversion_warning.as_ref(), |v, warn| {
            v.child(
                Label::new(format!("Warning: {warn}"))
                    .size(LabelSize::XSmall)
                    .color(Color::Warning),
            )
        })
        .into_any_element()
}
