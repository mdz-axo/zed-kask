//! Inline human-gated forms for `scenarios_panel`:
//! - Declare Forecast (`scenario_declare`)
//! - Resolve Outcome (`scenario_score`)
//! - Add Early-Warning Signpost (`scenario_project_update`)
//! - Link Kanban Board (`scenario_project_update`)

use editor::Editor;
use gpui::{Context, Entity, Window};
use ui::{Button, ButtonStyle, prelude::*};

use crate::ScenariosPanel;

/// Active inline form state.
pub enum ActiveScenarioForm {
    /// Freeze the current event tree as a prospective forecast (`scenario_declare`).
    DeclareForecast {
        forecast_id_editor: Entity<Editor>,
        resolver_editor: Entity<Editor>,
    },
    /// Record an observed boolean outcome for a declared forecast (`scenario_score`).
    ResolveOutcome {
        forecast_id: String,
        event_id: String,
        event_name: String,
        resolver: String,
        occurred: bool,
    },
    /// Add a new early-warning signpost to the active project.
    AddSignpost {
        label_editor: Entity<Editor>,
        target_event_editor: Entity<Editor>,
        note_editor: Entity<Editor>,
    },
    /// Link or change the kata-kanban board id on the active project.
    LinkBoard { board_id_editor: Entity<Editor> },
}

pub(crate) fn single_line_editor(
    placeholder: &str,
    initial: Option<&str>,
    window: &mut Window,
    cx: &mut Context<ScenariosPanel>,
) -> Entity<Editor> {
    let placeholder = placeholder.to_string();
    let initial = initial.map(str::to_owned);
    cx.new(|cx| {
        let mut editor = Editor::single_line(window, cx);
        editor.set_placeholder_text(&placeholder, window, cx);
        if let Some(text) = initial {
            editor.set_text(text, window, cx);
        }
        editor
    })
}

pub(crate) fn render_active_form(
    form: &ActiveScenarioForm,
    cx: &mut Context<ScenariosPanel>,
) -> AnyElement {
    let border = cx.theme().colors().border;
    let bg = cx.theme().colors().elevated_surface_background;

    let body = match form {
        ActiveScenarioForm::DeclareForecast {
            forecast_id_editor,
            resolver_editor,
        } => v_flex()
            .gap_2()
            .child(
                Label::new("Declare Prospective Forecast (Freezes probabilities & UTC cutoffs)")
                    .size(LabelSize::Small)
                    .color(Color::Accent),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        v_flex()
                            .flex_1()
                            .gap_0p5()
                            .child(
                                Label::new("Forecast ID")
                                    .size(LabelSize::XSmall)
                                    .color(Color::Muted),
                            )
                            .child(
                                div()
                                    .p_1()
                                    .rounded_sm()
                                    .border_1()
                                    .border_color(border)
                                    .child(forecast_id_editor.clone()),
                            ),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .gap_0p5()
                            .child(
                                Label::new("Resolver (outcome source rule)")
                                    .size(LabelSize::XSmall)
                                    .color(Color::Muted),
                            )
                            .child(
                                div()
                                    .p_1()
                                    .rounded_sm()
                                    .border_1()
                                    .border_color(border)
                                    .child(resolver_editor.clone()),
                            ),
                    ),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("submit-declare", "Freeze & Declare")
                            .style(ButtonStyle::Filled)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.submit_declare_form(window, cx);
                            })),
                    )
                    .child(
                        Button::new("cancel-form", "Cancel")
                            .style(ButtonStyle::Subtle)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.active_form = None;
                                cx.notify();
                            })),
                    ),
            )
            .into_any_element(),

        ActiveScenarioForm::ResolveOutcome {
            forecast_id,
            event_id,
            event_name,
            resolver,
            occurred,
        } => {
            let is_yes = *occurred;
            v_flex()
                .gap_2()
                .child(
                    Label::new(format!(
                        "Resolve Outcome: {event_name} ({event_id}) · forecast {forecast_id}"
                    ))
                    .size(LabelSize::Small)
                    .color(Color::Accent),
                )
                .child(
                    Label::new(format!("Resolver rule: {resolver}"))
                        .size(LabelSize::XSmall)
                        .color(Color::Muted),
                )
                .child(
                    h_flex()
                        .gap_2()
                        .child(
                            Button::new("outcome-yes", "Occurred (Yes)")
                                .style(if is_yes {
                                    ButtonStyle::Filled
                                } else {
                                    ButtonStyle::Subtle
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if let Some(ActiveScenarioForm::ResolveOutcome {
                                        occurred,
                                        ..
                                    }) = &mut this.active_form
                                    {
                                        *occurred = true;
                                        cx.notify();
                                    }
                                })),
                        )
                        .child(
                            Button::new("outcome-no", "Did Not Occur (No)")
                                .style(if !is_yes {
                                    ButtonStyle::Filled
                                } else {
                                    ButtonStyle::Subtle
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if let Some(ActiveScenarioForm::ResolveOutcome {
                                        occurred,
                                        ..
                                    }) = &mut this.active_form
                                    {
                                        *occurred = false;
                                        cx.notify();
                                    }
                                })),
                        )
                        .child(
                            Button::new("submit-resolve", "Record Outcome & Score")
                                .style(ButtonStyle::Tinted(ui::TintColor::Accent))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.submit_resolve_form(window, cx);
                                })),
                        )
                        .child(
                            Button::new("cancel-resolve", "Cancel")
                                .style(ButtonStyle::Subtle)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.active_form = None;
                                    cx.notify();
                                })),
                        ),
                )
                .into_any_element()
        }

        ActiveScenarioForm::AddSignpost {
            label_editor,
            target_event_editor,
            note_editor,
        } => v_flex()
            .gap_2()
            .child(
                Label::new("Add Early-Warning Signpost")
                    .size(LabelSize::Small)
                    .color(Color::Accent),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        v_flex()
                            .flex_1()
                            .gap_0p5()
                            .child(
                                Label::new("Signpost label")
                                    .size(LabelSize::XSmall)
                                    .color(Color::Muted),
                            )
                            .child(
                                div()
                                    .p_1()
                                    .rounded_sm()
                                    .border_1()
                                    .border_color(border)
                                    .child(label_editor.clone()),
                            ),
                    )
                    .child(
                        v_flex()
                            .w(px(180.0))
                            .gap_0p5()
                            .child(
                                Label::new("Target event ID (optional)")
                                    .size(LabelSize::XSmall)
                                    .color(Color::Muted),
                            )
                            .child(
                                div()
                                    .p_1()
                                    .rounded_sm()
                                    .border_1()
                                    .border_color(border)
                                    .child(target_event_editor.clone()),
                            ),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .gap_0p5()
                            .child(
                                Label::new("Note (optional)")
                                    .size(LabelSize::XSmall)
                                    .color(Color::Muted),
                            )
                            .child(
                                div()
                                    .p_1()
                                    .rounded_sm()
                                    .border_1()
                                    .border_color(border)
                                    .child(note_editor.clone()),
                            ),
                    ),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("submit-signpost", "Save Signpost")
                            .style(ButtonStyle::Filled)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.submit_add_signpost_form(window, cx);
                            })),
                    )
                    .child(
                        Button::new("cancel-signpost", "Cancel")
                            .style(ButtonStyle::Subtle)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.active_form = None;
                                cx.notify();
                            })),
                    ),
            )
            .into_any_element(),

        ActiveScenarioForm::LinkBoard { board_id_editor } => v_flex()
            .gap_2()
            .child(
                Label::new("Link Kanban Board ID (for worklist drift reconciliation)")
                    .size(LabelSize::Small)
                    .color(Color::Accent),
            )
            .child(
                div()
                    .p_1()
                    .rounded_sm()
                    .border_1()
                    .border_color(border)
                    .child(board_id_editor.clone()),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("submit-link-board", "Save Link")
                            .style(ButtonStyle::Filled)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.submit_link_board_form(window, cx);
                            })),
                    )
                    .child(
                        Button::new("clear-link-board", "Unlink")
                            .style(ButtonStyle::Subtle)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.clear_linked_board(window, cx);
                            })),
                    )
                    .child(
                        Button::new("cancel-link-board", "Cancel")
                            .style(ButtonStyle::Subtle)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.active_form = None;
                                cx.notify();
                            })),
                    ),
            )
            .into_any_element(),
    };

    div()
        .p_3()
        .mx_3()
        .mt_2()
        .rounded_md()
        .bg(bg)
        .border_1()
        .border_color(border)
        .child(body)
        .into_any_element()
}
