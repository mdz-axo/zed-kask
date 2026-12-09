//! View 1 — Scenario Kanban Board (Lifecycle & Maintenance) + Linked Board Drift Banner.

use chrono::Utc;
use gpui::{AnyElement, Context};
use ui::{Button, ButtonStyle, prelude::*};

use crate::ScenariosPanel;
/// Minimum absolute declared-vs-live probability difference before the card
/// shows both values instead of the declared one.
const DECLARED_LIVE_DISPLAY_EPSILON: f64 = 0.005;

use crate::model::{
    DriftKind, ProjectDetail, ScenarioKanbanCard, ScenarioKanbanColumn, ScenarioViewKind,
    build_kanban_cards,
};

pub(crate) fn render_kanban_view(
    detail: &ProjectDetail,
    drifts: &[DriftKind],
    selected_event_id: Option<&str>,
    cx: &mut Context<ScenariosPanel>,
) -> AnyElement {
    let border = cx.theme().colors().border;
    let surface = cx.theme().colors().elevated_surface_background;
    let cards = build_kanban_cards(detail, Utc::now());

    // Optional linked-board drift banner (edge case e).
    let drift_banner = if !drifts.is_empty() {
        let rows: Vec<AnyElement> = drifts
            .iter()
            .enumerate()
            .map(|(ix, drift)| {
                let action_btn = match drift {
                    DriftKind::MissingKanbanTask { event_id, question } => {
                        let event_id = event_id.clone();
                        let question = question.clone();
                        Some(
                            Button::new(("drift-create-task", ix), "Create Linked Task")
                                .style(ButtonStyle::Subtle)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.create_linked_kanban_task(
                                        event_id.clone(),
                                        question.clone(),
                                        window,
                                        cx,
                                    );
                                }))
                                .into_any_element(),
                        )
                    }
                    DriftKind::TaskDoneButEventUnresolved { event_id, .. } => {
                        let event_id = event_id.clone();
                        Some(
                            Button::new(("drift-resolve", ix), "Open Resolve Form")
                                .style(ButtonStyle::Subtle)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.open_resolve_form_for_event(&event_id, window, cx);
                                }))
                                .into_any_element(),
                        )
                    }
                    DriftKind::EventResolvedButTaskOpen { .. } => None,
                };
                h_flex()
                    .justify_between()
                    .gap_2()
                    .child(
                        Label::new(drift.summary())
                            .size(LabelSize::XSmall)
                            .color(Color::Warning),
                    )
                    .when_some(action_btn, |row, btn| row.child(btn))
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
                    Label::new(format!(
                        "Linked Kanban Board Sync Drift ({} item{})",
                        drifts.len(),
                        if drifts.len() == 1 { "" } else { "s" }
                    ))
                    .size(LabelSize::Small)
                    .color(Color::Warning),
                )
                .children(rows)
                .into_any_element(),
        )
    } else {
        None
    };

    // Build the 6 columns: 3 WIP-limited active work columns + 3 unbounded clock-driven bands.
    let columns: Vec<AnyElement> = ScenarioKanbanColumn::ALL
        .iter()
        .map(|&col| {
            let col_cards: Vec<&ScenarioKanbanCard> =
                cards.iter().filter(|c| c.column == col).collect();
            let count = col_cards.len();
            let header_badge = match col.wip_limit() {
                Some(limit) => format!("{count}/{limit}"),
                None => format!("{count} · watch"),
            };
            let over_wip = col.wip_limit().is_some_and(|limit| count > limit);

            // Empty-project framing card in Column 1 when no event tree exists yet.
            let framing_stub =
                if col == ScenarioKanbanColumn::FrameAndTriage && detail.last_tree.is_none() {
                    let fq = detail
                        .framing_document
                        .as_ref()
                        .map(|f| f.focal_question.clone())
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| format!("Frame '{}'", detail.subject));
                    Some(
                        v_flex()
                            .gap_1()
                            .p_2()
                            .rounded_sm()
                            .bg(surface)
                            .border_1()
                            .border_color(border)
                            .child(Label::new(fq).size(LabelSize::Small))
                            .child(
                                Label::new("No event tree quantified yet.")
                                    .size(LabelSize::XSmall)
                                    .color(Color::Muted),
                            )
                            .child(
                                h_flex()
                                    .gap_1()
                                    .child(
                                        Button::new("kanban-add-event", "+ Add Event")
                                            .style(ButtonStyle::Filled)
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.open_create_event_form(window, cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("kanban-launch-steer", "Brainstorm in Steer")
                                            .style(ButtonStyle::Subtle)
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.prompt_in_steer(
                                                    "Run scenario_brainstorm for the active project and propose candidate events with deadlines and dependencies.",
                                                    window,
                                                    cx,
                                                );
                                            })),
                                    ),
                            )
                            .into_any_element(),
                    )
                } else {
                    None
                };

            let card_views: Vec<AnyElement> = col_cards
                .into_iter()
                .enumerate()
                .map(|(ix, card)| render_kanban_card(ix, card, selected_event_id, cx))
                .collect();

            v_flex()
                .flex_1()
                .min_w(px(210.0))
                .gap_2()
                .p_2()
                .rounded_md()
                .border_1()
                .border_color(border)
                .child(
                    h_flex()
                        .justify_between()
                        .gap_1()
                        .child(Label::new(col.title()).size(LabelSize::Small).color(
                            if col == ScenarioKanbanColumn::DueForResolution && count > 0 {
                                Color::Error
                            } else if col.is_watch_band() {
                                Color::Accent
                            } else {
                                Color::Default
                            },
                        ))
                        .child(
                            Label::new(header_badge)
                                .size(LabelSize::XSmall)
                                .color(if over_wip { Color::Error } else { Color::Muted }),
                        ),
                )
                .when_some(framing_stub, |c, stub| c.child(stub))
                .children(card_views)
                .into_any_element()
        })
        .collect();

    div()
        .id("scenarios-kanban-scroll")
        .size_full()
        .overflow_y_scroll()
        .child(
            v_flex()
                .w_full()
                .gap_3()
                .p_3()
                .when_some(drift_banner, |v, b| v.child(b))
                .child(
                    div()
                        .id("scenarios-kanban-cols")
                        .w_full()
                        .overflow_x_scroll()
                        .child(h_flex().gap_2().items_start().children(columns)),
                ),
        )
        .into_any_element()
}

fn render_kanban_card(
    ix: usize,
    card: &ScenarioKanbanCard,
    selected_event_id: Option<&str>,
    cx: &mut Context<ScenariosPanel>,
) -> AnyElement {
    let border = if selected_event_id == Some(card.event_id.as_str()) {
        cx.theme().colors().border_focused
    } else {
        cx.theme().colors().border
    };
    let surface = cx.theme().colors().elevated_surface_background;

    let prob_line = match card.declared_probability {
        Some(decl) if (decl - card.live_probability).abs() >= DECLARED_LIVE_DISPLAY_EPSILON => {
            format!(
                "Declared: {:.0}% · Live: {:.0}%",
                decl * 100.0,
                card.live_probability * 100.0
            )
        }
        Some(decl) => format!("Declared: {:.0}%", decl * 100.0),
        None => format!("Live: {:.0}%", card.live_probability * 100.0),
    };

    let outcome_badge = card.outcome.map(|o| {
        if o {
            "✓ Occurred"
        } else {
            "✗ Did not occur"
        }
    });
    let event_id_tree = card.event_id.clone();
    let event_id_edit = card.event_id.clone();
    let event_id_del = card.event_id.clone();
    let event_id_resolve = card.event_id.clone();
    let can_resolve = card.forecast_id.is_some() && card.outcome.is_none();
    let can_declare = card.forecast_id.is_none();

    v_flex()
        .gap_1()
        .p_2()
        .rounded_sm()
        .bg(surface)
        .border_1()
        .border_color(border)
        .child(
            h_flex()
                .justify_between()
                .gap_1()
                .child(Label::new(card.name.clone()).size(LabelSize::Small))
                .child(
                    Label::new(card.event_id.clone())
                        .size(LabelSize::XSmall)
                        .color(Color::Muted),
                ),
        )
        .child(
            Label::new(card.question.clone())
                .size(LabelSize::XSmall)
                .color(Color::Muted),
        )
        .child(
            h_flex()
                .gap_2()
                .flex_wrap()
                .child(
                    Label::new(prob_line)
                        .size(LabelSize::XSmall)
                        .color(Color::Accent),
                )
                .child(
                    Label::new(format!("Due {}", card.deadline))
                        .size(LabelSize::XSmall)
                        .color(if card.is_overdue {
                            Color::Error
                        } else {
                            Color::Muted
                        }),
                )
                .when(card.update_count > 0, |row| {
                    row.child(
                        Label::new(format!("{} updates", card.update_count))
                            .size(LabelSize::XSmall)
                            .color(Color::Muted),
                    )
                }),
        )
        .when_some(card.basis.as_ref(), |c, basis| {
            c.child(
                Label::new(format!("Basis: {basis}"))
                    .size(LabelSize::XSmall)
                    .color(Color::Muted),
            )
        })
        .when_some(outcome_badge, |c, badge| {
            c.child(
                Label::new(badge)
                    .size(LabelSize::XSmall)
                    .color(Color::Created),
            )
        })
        .child(
            h_flex()
                .gap_1()
                .pt_1()
                .flex_wrap()
                .child(
                    Button::new(("card-tree", ix), "Tree")
                        .style(ButtonStyle::Subtle)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.selected_event_id = Some(event_id_tree.clone());
                            this.active_view = ScenarioViewKind::EventTree;
                            if let Some(graph) = &this.graph_widget {
                                graph.update(cx, |g, cx| g.select_event(&event_id_tree, cx));
                            }
                            cx.notify();
                        })),
                )
                .child(
                    Button::new(("card-edit", ix), "Edit")
                        .style(ButtonStyle::Subtle)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.open_edit_event_form(&event_id_edit, window, cx);
                        })),
                )
                .child(
                    Button::new(("card-delete", ix), "Delete")
                        .style(ButtonStyle::Subtle)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.open_delete_event_confirm(&event_id_del, window, cx);
                        })),
                )
                .when(can_declare, |row| {
                    row.child(
                        Button::new(("card-declare", ix), "Declare")
                            .style(ButtonStyle::Subtle)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_declare_form(window, cx);
                            })),
                    )
                })
                .when(can_resolve, |row| {
                    row.child(
                        Button::new(("card-resolve", ix), "Resolve")
                            .style(ButtonStyle::Tinted(ui::TintColor::Accent))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open_resolve_form_for_event(&event_id_resolve, window, cx);
                            })),
                    )
                }),
        )
        .into_any_element()
}
