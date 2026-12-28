//! Searchable project picker for `scenarios_panel` (mirrors `kanban_panel/src/board_picker.rs`).

use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use fuzzy::{StringMatchCandidate, match_strings};
use gpui::{App, Context, DismissEvent, SharedString, Task, Window};
use picker::{Picker, PickerDelegate};
use ui::prelude::*;

pub(crate) type ProjectSelectHandler = Rc<dyn Fn(String, &mut Window, &mut App)>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PickerProject {
    pub project_id: String,
    pub subject: String,
    pub focal_question: Option<String>,
    pub overdue_count: usize,
    pub event_count: usize,
}

pub(crate) struct ProjectPickerDelegate {
    projects: Vec<PickerProject>,
    candidates: Arc<Vec<StringMatchCandidate>>,
    matches: Vec<usize>,
    selected_index: usize,
    query: String,
    on_select: ProjectSelectHandler,
    background: gpui::BackgroundExecutor,
}

impl ProjectPickerDelegate {
    pub(crate) fn new(
        projects: Vec<PickerProject>,
        selected_project_id: Option<&str>,
        on_select: ProjectSelectHandler,
        cx: &App,
    ) -> Self {
        let candidates = Arc::new(
            projects
                .iter()
                .enumerate()
                .map(|(idx, p)| {
                    let haystack = match &p.focal_question {
                        Some(q) => format!("{} {} {}", p.project_id, p.subject, q),
                        None => format!("{} {}", p.project_id, p.subject),
                    };
                    StringMatchCandidate::new(idx, &haystack)
                })
                .collect::<Vec<_>>(),
        );
        let matches: Vec<usize> = (0..projects.len()).collect();
        let selected_index = selected_project_id
            .and_then(|id| projects.iter().position(|p| p.project_id == id))
            .unwrap_or(0);
        Self {
            projects,
            candidates,
            matches,
            selected_index,
            query: String::new(),
            on_select,
            background: cx.background_executor().clone(),
        }
    }

    pub(crate) fn sync_projects(
        &mut self,
        projects: Vec<PickerProject>,
        selected_project_id: Option<&str>,
    ) -> bool {
        if self.projects == projects {
            return false;
        }
        self.candidates = Arc::new(
            projects
                .iter()
                .enumerate()
                .map(|(idx, p)| {
                    let haystack = match &p.focal_question {
                        Some(q) => format!("{} {} {}", p.project_id, p.subject, q),
                        None => format!("{} {}", p.project_id, p.subject),
                    };
                    StringMatchCandidate::new(idx, &haystack)
                })
                .collect::<Vec<_>>(),
        );
        self.projects = projects;
        if self.query.is_empty() {
            self.matches = (0..self.projects.len()).collect();
            self.selected_index = selected_project_id
                .and_then(|id| self.projects.iter().position(|p| p.project_id == id))
                .unwrap_or(0);
        } else {
            let needle = self.query.to_lowercase();
            self.matches = self
                .projects
                .iter()
                .enumerate()
                .filter(|(_, p)| {
                    p.project_id.to_lowercase().contains(&needle)
                        || p.subject.to_lowercase().contains(&needle)
                        || p.focal_question
                            .as_deref()
                            .is_some_and(|q| q.to_lowercase().contains(&needle))
                })
                .map(|(idx, _)| idx)
                .collect();
            self.selected_index = self
                .selected_index
                .min(self.matches.len().saturating_sub(1));
        }
        true
    }
}

impl PickerDelegate for ProjectPickerDelegate {
    type ListItem = ui::ListItem;

    fn name() -> &'static str {
        "scenario-project-picker"
    }

    fn match_count(&self) -> usize {
        self.matches.len()
    }

    fn selected_index(&self) -> usize {
        self.selected_index
    }

    fn set_selected_index(
        &mut self,
        ix: usize,
        _window: &mut Window,
        cx: &mut Context<Picker<Self>>,
    ) {
        self.selected_index = ix;
        cx.notify();
    }

    fn placeholder_text(&self, _window: &mut Window, _cx: &mut App) -> Arc<str> {
        Arc::from("Switch scenario project…")
    }

    fn update_matches(
        &mut self,
        query: String,
        window: &mut Window,
        cx: &mut Context<Picker<Self>>,
    ) -> Task<()> {
        self.query = query.clone();
        if query.is_empty() {
            self.matches = (0..self.projects.len()).collect();
            self.selected_index = 0;
            cx.notify();
            return Task::ready(());
        }
        let candidates = self.candidates.clone();
        let bg = self.background.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        cx.spawn_in(window, async move |picker, cx| {
            let scored =
                match_strings(candidates.as_slice(), &query, false, true, 100, &cancel, bg).await;
            let indices: Vec<usize> = scored.into_iter().map(|m| m.candidate_id).collect();
            let _ = picker.update(cx, |picker, cx| {
                picker.delegate.matches = indices;
                picker.delegate.selected_index = 0;
                cx.notify();
            });
        })
    }

    fn confirm(&mut self, _secondary: bool, window: &mut Window, cx: &mut Context<Picker<Self>>) {
        if let Some(project) = self
            .matches
            .get(self.selected_index)
            .and_then(|&idx| self.projects.get(idx))
        {
            (self.on_select)(project.project_id.clone(), window, cx);
        }
        cx.emit(DismissEvent);
    }

    fn dismissed(&mut self, _window: &mut Window, _cx: &mut Context<Picker<Self>>) {}

    fn render_match(
        &self,
        ix: usize,
        selected: bool,
        _window: &mut Window,
        _cx: &mut Context<Picker<Self>>,
    ) -> Option<Self::ListItem> {
        let project = self.matches.get(ix).and_then(|&i| self.projects.get(i))?;
        let subtitle: SharedString = if project.overdue_count > 0 {
            format!(
                "{} events · {} overdue",
                project.event_count, project.overdue_count
            )
            .into()
        } else {
            format!("{} events", project.event_count).into()
        };
        Some(
            ui::ListItem::new(ix)
                .inset(true)
                .spacing(ui::ListItemSpacing::Sparse)
                .toggle_state(selected)
                .child(
                    v_flex()
                        .gap_0p5()
                        .child(Label::new(project.project_id.clone()).size(LabelSize::Small))
                        .child(Label::new(subtitle).size(LabelSize::XSmall).color(
                            if project.overdue_count > 0 {
                                Color::Error
                            } else {
                                Color::Muted
                            },
                        )),
                ),
        )
    }
}
