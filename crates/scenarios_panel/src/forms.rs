//! Inline human-gated CRUD forms & two-step delete confirmations for `scenarios_panel`:
//! - Project CRUD: CreateProject, EditCharter, ConfirmDeleteProject
//! - Event CRUD: CreateEvent, EditEvent, ConfirmDeleteEvent
//! - Signpost CRUD: AddSignpost, EditSignpost
//! - Forecast & Board links: DeclareForecast, ResolveOutcome, LinkBoard
//!
//! All forms respect `submitting: bool` on `ScenariosPanel`: while an async MCP
//! mutation is in flight, submit/cancel actions are guarded and the form stays
//! open so user drafts are never lost if the server returns a validation error.

use editor::Editor;
use gpui::{AnyElement, Context, Entity, Window};
use ui::{Button, ButtonStyle, prelude::*};

use crate::ScenariosPanel;
use crate::model::EditEventOriginals;

/// Active inline form state.
pub enum ActiveScenarioForm {
    /// Create a new scenario project (`scenario_frame_document`).
    CreateProject {
        subject_editor: Entity<Editor>,
        focal_question_editor: Entity<Editor>,
        decision_editor: Entity<Editor>,
        horizon_editor: Entity<Editor>,
        action_deadline_editor: Entity<Editor>,
    },
    /// Edit the active project's framing charter (`scenario_frame_document` in-place).
    EditCharter {
        project_id: String,
        subject: String,
        focal_question_editor: Entity<Editor>,
        decision_editor: Entity<Editor>,
        horizon_editor: Entity<Editor>,
        action_deadline_editor: Entity<Editor>,
    },
    /// Two-step confirmation before deleting a project (`scenario_project_delete`).
    ConfirmDeleteProject {
        project_id: String,
        subject: String,
        forecast_count: usize,
    },
    /// Add a new event node to the active project's event tree (`scenario_quantify`).
    CreateEvent {
        id_editor: Entity<Editor>,
        name_editor: Entity<Editor>,
        question_editor: Entity<Editor>,
        deadline_editor: Entity<Editor>,
        probability_editor: Entity<Editor>,
        horizon_editor: Entity<Editor>,
        basis_editor: Entity<Editor>,
        parent_id_editor: Entity<Editor>,
        p_given_no_editor: Entity<Editor>,
        p_given_yes_editor: Entity<Editor>,
    },
    /// Edit an existing event node (`scenario_quantify`).
    EditEvent {
        original_id: String,
        /// Values the form was opened with, for lossless untouched-field
        /// round-trips (F025/F104).
        original: EditEventOriginals,
        name_editor: Entity<Editor>,
        question_editor: Entity<Editor>,
        deadline_editor: Entity<Editor>,
        probability_editor: Entity<Editor>,
        horizon_editor: Entity<Editor>,
        basis_editor: Entity<Editor>,
        parent_id_editor: Entity<Editor>,
        p_given_no_editor: Entity<Editor>,
        p_given_yes_editor: Entity<Editor>,
    },
    /// Two-step confirmation before deleting an event node.
    ConfirmDeleteEvent {
        project_id: String,
        event_id: String,
        event_name: String,
        dependent_children: Vec<String>,
        is_last_event: bool,
    },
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
    /// Edit an existing early-warning signpost.
    EditSignpost {
        indicator_id: String,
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

fn labeled_field(label: &'static str, editor: &Entity<Editor>, border: gpui::Hsla) -> AnyElement {
    v_flex()
        .flex_1()
        .min_w(px(140.0))
        .gap_0p5()
        .child(
            Label::new(label)
                .size(LabelSize::XSmall)
                .color(Color::Muted),
        )
        .child(
            div()
                .p_1()
                .rounded_sm()
                .border_1()
                .border_color(border)
                .child(editor.clone()),
        )
        .into_any_element()
}

pub(crate) fn render_active_form(
    form: &ActiveScenarioForm,
    submitting: bool,
    cx: &mut Context<ScenariosPanel>,
) -> AnyElement {
    let border = cx.theme().colors().border;
    let bg = cx.theme().colors().elevated_surface_background;

    let body = match form {
        ActiveScenarioForm::CreateProject {
            subject_editor,
            focal_question_editor,
            decision_editor,
            horizon_editor,
            action_deadline_editor,
        } => v_flex()
            .gap_2()
            .child(
                Label::new("New Scenario Project")
                    .size(LabelSize::Small)
                    .color(Color::Accent),
            )
            .child(
                h_flex()
                    .gap_2()
                    .flex_wrap()
                    .child(labeled_field("Subject / Project ID *", subject_editor, border))
                    .child(labeled_field("Horizon (tactical | strategic | long_term)", horizon_editor, border))
                    .child(labeled_field("Decision deadline (YYYY-MM-DD, optional)", action_deadline_editor, border)),
            )
            .child(
                h_flex()
                    .gap_2()
                    .flex_wrap()
                    .child(labeled_field("Focal question *", focal_question_editor, border))
                    .child(labeled_field("Decision at stake", decision_editor, border)),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new(
                            "submit-create-project",
                            if submitting { "Creating…" } else { "Create Project" },
                        )
                        .style(ButtonStyle::Filled)
                        .disabled(submitting)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.submit_create_project_form(window, cx);
                        })),
                    )
                    .child(
                        Button::new("cancel-create-project", "Cancel")
                            .style(ButtonStyle::Subtle)
                            .disabled(submitting)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.active_form = None;
                                cx.notify();
                            })),
                    ),
            )
            .into_any_element(),

        ActiveScenarioForm::EditCharter {
            project_id,
            focal_question_editor,
            decision_editor,
            horizon_editor,
            action_deadline_editor,
            ..
        } => v_flex()
            .gap_2()
            .child(
                Label::new(format!("Edit Charter — {project_id}"))
                    .size(LabelSize::Small)
                    .color(Color::Accent),
            )
            .child(
                h_flex()
                    .gap_2()
                    .flex_wrap()
                    .child(labeled_field("Focal question *", focal_question_editor, border))
                    .child(labeled_field("Decision at stake", decision_editor, border)),
            )
            .child(
                h_flex()
                    .gap_2()
                    .flex_wrap()
                    .child(labeled_field("Horizon (tactical | strategic | long_term)", horizon_editor, border))
                    .child(labeled_field("Decision deadline (YYYY-MM-DD, optional)", action_deadline_editor, border)),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new(
                            "submit-edit-charter",
                            if submitting { "Saving…" } else { "Save Charter" },
                        )
                        .style(ButtonStyle::Filled)
                        .disabled(submitting)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.submit_edit_charter_form(window, cx);
                        })),
                    )
                    .child(
                        Button::new("cancel-edit-charter", "Cancel")
                            .style(ButtonStyle::Subtle)
                            .disabled(submitting)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.active_form = None;
                                cx.notify();
                            })),
                    ),
            )
            .into_any_element(),

        ActiveScenarioForm::ConfirmDeleteProject {
            project_id,
            subject,
            forecast_count,
        } => v_flex()
            .gap_2()
            .child(
                Label::new(format!("Delete scenario project '{project_id}' ({subject})?"))
                    .size(LabelSize::Small)
                    .color(Color::Error),
            )
            .child(
                Label::new(if *forecast_count > 0 {
                    format!(
                        "This removes the project charter, event tree, and signposts. {forecast_count} frozen prospective forecast(s) for '{subject}' remain preserved in the calibration journal."
                    )
                } else {
                    "This removes the project charter, event tree, and signposts from ProjectStore.".to_string()
                })
                .size(LabelSize::XSmall)
                .color(Color::Muted),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new(
                            "confirm-delete-project",
                            if submitting { "Deleting…" } else { "Delete Project" },
                        )
                        .style(ButtonStyle::Tinted(ui::TintColor::Error))
                        .disabled(submitting)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.submit_delete_project(window, cx);
                        })),
                    )
                    .child(
                        Button::new("cancel-delete-project", "Cancel")
                            .style(ButtonStyle::Subtle)
                            .disabled(submitting)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.active_form = None;
                                cx.notify();
                            })),
                    ),
            )
            .into_any_element(),

        ActiveScenarioForm::CreateEvent {
            id_editor,
            name_editor,
            question_editor,
            deadline_editor,
            probability_editor,
            horizon_editor,
            basis_editor,
            parent_id_editor,
            p_given_no_editor,
            p_given_yes_editor,
        } => v_flex()
            .gap_2()
            .child(
                Label::new("Add Event to Scenario Tree")
                    .size(LabelSize::Small)
                    .color(Color::Accent),
            )
            .child(
                h_flex()
                    .gap_2()
                    .flex_wrap()
                    .child(labeled_field("Event ID (e.g. e3) *", id_editor, border))
                    .child(labeled_field("Short name *", name_editor, border))
                    .child(labeled_field("Deadline (YYYY-MM-DD) *", deadline_editor, border))
                    .child(labeled_field("Probability (0.5 or 50%) *", probability_editor, border)),
            )
            .child(
                h_flex()
                    .gap_2()
                    .flex_wrap()
                    .child(labeled_field("Yes/No question *", question_editor, border))
                    .child(labeled_field("Horizon (tactical|strategic|long_term)", horizon_editor, border))
                    .child(labeled_field("Basis (optional)", basis_editor, border)),
            )
            .child(
                h_flex()
                    .gap_2()
                    .flex_wrap()
                    .child(labeled_field("Parent event ID (optional)", parent_id_editor, border))
                    .child(labeled_field("P(event | parent NO)", p_given_no_editor, border))
                    .child(labeled_field("P(event | parent YES)", p_given_yes_editor, border)),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new(
                            "submit-create-event",
                            if submitting { "Adding…" } else { "Add Event" },
                        )
                        .style(ButtonStyle::Filled)
                        .disabled(submitting)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.submit_create_event_form(window, cx);
                        })),
                    )
                    .child(
                        Button::new("cancel-create-event", "Cancel")
                            .style(ButtonStyle::Subtle)
                            .disabled(submitting)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.active_form = None;
                                cx.notify();
                            })),
                    ),
            )
            .into_any_element(),

        ActiveScenarioForm::EditEvent {
            original_id,
            name_editor,
            question_editor,
            deadline_editor,
            probability_editor,
            horizon_editor,
            basis_editor,
            parent_id_editor,
            p_given_no_editor,
            p_given_yes_editor,
            ..
        } => v_flex()
            .gap_2()
            .child(
                Label::new(format!("Edit Event — {original_id}"))
                    .size(LabelSize::Small)
                    .color(Color::Accent),
            )
            .child(
                h_flex()
                    .gap_2()
                    .flex_wrap()
                    .child(labeled_field("Short name *", name_editor, border))
                    .child(labeled_field("Deadline (YYYY-MM-DD) *", deadline_editor, border))
                    .child(labeled_field("Probability (0.5 or 50%) *", probability_editor, border)),
            )
            .child(
                h_flex()
                    .gap_2()
                    .flex_wrap()
                    .child(labeled_field("Yes/No question *", question_editor, border))
                    .child(labeled_field("Horizon (tactical|strategic|long_term)", horizon_editor, border))
                    .child(labeled_field("Basis (optional)", basis_editor, border)),
            )
            .child(
                h_flex()
                    .gap_2()
                    .flex_wrap()
                    .child(labeled_field("Parent event ID (optional)", parent_id_editor, border))
                    .child(labeled_field("P(event | parent NO)", p_given_no_editor, border))
                    .child(labeled_field("P(event | parent YES)", p_given_yes_editor, border)),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new(
                            "submit-edit-event",
                            if submitting { "Saving…" } else { "Save Event" },
                        )
                        .style(ButtonStyle::Filled)
                        .disabled(submitting)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.submit_edit_event_form(window, cx);
                        })),
                    )
                    .child(
                        Button::new("cancel-edit-event", "Cancel")
                            .style(ButtonStyle::Subtle)
                            .disabled(submitting)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.active_form = None;
                                cx.notify();
                            })),
                    ),
            )
            .into_any_element(),

        ActiveScenarioForm::ConfirmDeleteEvent {
            event_id,
            event_name,
            dependent_children,
            is_last_event,
            ..
        } => {
            let note = if *is_last_event {
                "This is the only event in the tree — deleting it clears the project's event tree (the project charter stays intact).".to_string()
            } else if !dependent_children.is_empty() {
                format!(
                    "Child event(s) [{}] depend on '{}' — their dependency link to this event will be removed and the remaining tree re-quantified.",
                    dependent_children.join(", "),
                    event_id
                )
            } else {
                "The remaining events will be re-quantified immediately.".to_string()
            };
            v_flex()
                .gap_2()
                .child(
                    Label::new(format!("Delete event '{event_name}' ({event_id})?"))
                        .size(LabelSize::Small)
                        .color(Color::Error),
                )
                .child(Label::new(note).size(LabelSize::XSmall).color(Color::Muted))
                .child(
                    h_flex()
                        .gap_2()
                        .child(
                            Button::new(
                                "confirm-delete-event",
                                if submitting { "Deleting…" } else { "Delete Event" },
                            )
                            .style(ButtonStyle::Tinted(ui::TintColor::Error))
                            .disabled(submitting)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.submit_delete_event(window, cx);
                            })),
                        )
                        .child(
                            Button::new("cancel-delete-event", "Cancel")
                                .style(ButtonStyle::Subtle)
                                .disabled(submitting)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.active_form = None;
                                    cx.notify();
                                })),
                        ),
                )
                .into_any_element()
        }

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
                    .child(labeled_field("Forecast ID", forecast_id_editor, border))
                    .child(labeled_field("Resolver (outcome source rule)", resolver_editor, border)),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new(
                            "submit-declare",
                            if submitting { "Declaring…" } else { "Freeze & Declare" },
                        )
                        .style(ButtonStyle::Filled)
                        .disabled(submitting)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.submit_declare_form(window, cx);
                        })),
                    )
                    .child(
                        Button::new("cancel-form", "Cancel")
                            .style(ButtonStyle::Subtle)
                            .disabled(submitting)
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
                                .disabled(submitting)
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
                                .disabled(submitting)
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
                            Button::new(
                                "submit-resolve",
                                if submitting {
                                    "Scoring…"
                                } else {
                                    "Record Outcome & Score"
                                },
                            )
                            .style(ButtonStyle::Tinted(ui::TintColor::Accent))
                            .disabled(submitting)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.submit_resolve_form(window, cx);
                            })),
                        )
                        .child(
                            Button::new("cancel-resolve", "Cancel")
                                .style(ButtonStyle::Subtle)
                                .disabled(submitting)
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
                    .flex_wrap()
                    .child(labeled_field("Signpost label *", label_editor, border))
                    .child(labeled_field("Target event ID (optional)", target_event_editor, border))
                    .child(labeled_field("Note (optional)", note_editor, border)),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new(
                            "submit-signpost",
                            if submitting { "Saving…" } else { "Save Signpost" },
                        )
                        .style(ButtonStyle::Filled)
                        .disabled(submitting)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.submit_add_signpost_form(window, cx);
                        })),
                    )
                    .child(
                        Button::new("cancel-signpost", "Cancel")
                            .style(ButtonStyle::Subtle)
                            .disabled(submitting)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.active_form = None;
                                cx.notify();
                            })),
                    ),
            )
            .into_any_element(),

        ActiveScenarioForm::EditSignpost {
            indicator_id,
            label_editor,
            target_event_editor,
            note_editor,
        } => v_flex()
            .gap_2()
            .child(
                Label::new(format!("Edit Early-Warning Signpost ({indicator_id})"))
                    .size(LabelSize::Small)
                    .color(Color::Accent),
            )
            .child(
                h_flex()
                    .gap_2()
                    .flex_wrap()
                    .child(labeled_field("Signpost label *", label_editor, border))
                    .child(labeled_field("Target event ID (optional)", target_event_editor, border))
                    .child(labeled_field("Note (optional)", note_editor, border)),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new(
                            "submit-edit-signpost",
                            if submitting { "Saving…" } else { "Save Signpost" },
                        )
                        .style(ButtonStyle::Filled)
                        .disabled(submitting)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.submit_edit_signpost_form(window, cx);
                        })),
                    )
                    .child(
                        Button::new("cancel-edit-signpost", "Cancel")
                            .style(ButtonStyle::Subtle)
                            .disabled(submitting)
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
                        Button::new(
                            "submit-link-board",
                            if submitting { "Saving…" } else { "Save Link" },
                        )
                        .style(ButtonStyle::Filled)
                        .disabled(submitting)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.submit_link_board_form(window, cx);
                        })),
                    )
                    .child(
                        Button::new("clear-link-board", "Unlink")
                            .style(ButtonStyle::Subtle)
                            .disabled(submitting)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.clear_linked_board(window, cx);
                            })),
                    )
                    .child(
                        Button::new("cancel-link-board", "Cancel")
                            .style(ButtonStyle::Subtle)
                            .disabled(submitting)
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
