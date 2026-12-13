//! The kanban data pipeline: board/task fetchers, the auto-refresh loop,
//! per-task comment fetching, and the detail-open detection. Extracted
//! from `kanban_panel.rs` — the fetchers stay methods on `KanbanPanel`
//! (they mutate panel state via `cx.spawn` + `this.update`); this module
//! owns the tool invocations and response parsing.
//! The fetch-lifecycle extraction pattern (state object + methods) matches
//! the panel-wide compose-form pattern.

use gpui::Context;
use gpui_util::ResultExt;
use hkask_panel_ui::response_is_current;
use hkask_types::tool_response::{parse_tool_error, parse_tool_response};
use serde_json::json;

use crate::KanbanPanel;
use crate::REFRESH_INTERVAL;
use crate::{
    BOARD_LIST_TOOL, KANBAN_SERVER, TASK_LIST_TOOL, classify_kanban_fetch_error,
    pending_board_to_select, refresh_target, selected_identity_from_boards, selection_is_stale,
};
use crate::{BoardListResponse, CommentsResponse, TaskListResponse};
use crate::{RefreshTarget, tasks_should_refetch};
use hkask_tool_invoker::shared_tool_invoker;

impl KanbanPanel {
    /// Fetch the list of boards from the kanban MCP server. Every read:
    /// reconciles the selected board's identity from the fresh rows
    /// (renames and external edits reach the panel — reference model R4/R6),
    /// refreshes the board picker's rows, consumes a pending create/import
    /// selection (R7 — opens the created board once its row lands), and
    /// auto-selects the first board if none is selected, which triggers a
    /// task fetch.
    pub(crate) fn fetch_boards(&mut self, cx: &mut Context<Self>) {
        let Some(invoker) = shared_tool_invoker() else {
            // The invoker is wired asynchronously by the deferred post-login task,
            // so a panel opened during startup lands here before the dispatch path
            // exists. The refresh loop retries, so this is a status, not a dead end.
            self.error = Some(hkask_tool_invoker::NOT_WIRED_MESSAGE.into());
            cx.notify();
            return;
        };

        let generation = self.board_list_generation.bump();
        self.fetching = true;
        self.error = None;
        cx.notify();

        let task = invoker.invoke_tool(KANBAN_SERVER, BOARD_LIST_TOOL, json!({}));
        cx.spawn(async move |this, cx| match task.await {
            Ok(output) => {
                // The kanban server returns tool errors as an Ok string carrying
                // the `{"error": ..., "kind": ...}` envelope (see
                // `McpToolError::to_json_string`), not as an `Err` from
                // `invoke_tool`. Without this check, a `failed_precondition`
                // (e.g. DB not initialized) or `unavailable` would fall through
                // to the `BoardListResponse` parse, fail (no `boards` field),
                // and surface as the misleading "Failed to parse board list
                // response: {…}". Route the envelope through the same
                // classification the `Err(_)` branch uses below.
                if let Some(err) = parse_tool_error(&output) {
                    this.update(cx, |this, cx| {
                        if !this.board_list_generation.is_current(generation) {
                            return;
                        }
                        this.fetching = false;
                        this.error = Some(classify_kanban_fetch_error(
                            err.is_retryable(),
                            &err.message,
                        ));
                        cx.notify();
                    })
                    .log_err();
                    return;
                }
                let parsed = parse_tool_response(&output)
                    .and_then(|content| serde_json::from_value::<BoardListResponse>(content).ok());
                this.update(cx, |this, cx| {
                    if !this.board_list_generation.is_current(generation) {
                        return;
                    }
                    this.fetching = false;
                    match parsed {
                        Some(response) => {
                            // P1: the counter gate, computed before the
                            // response is consumed. The boards read always
                            // lands (identity reconciliation); the task
                            // fetch below fires only when the change
                            // counter moved since the last task fetch.
                            let changed =
                                tasks_should_refetch(this.last_seen_changes, response.changes);
                            this.last_seen_changes = Some(response.changes);
                            this.unreadable_boards = response.undecodable_boards.len();
                            this.boards = response.boards;
                            // P1: the counter-gate flag — the auto-select
                            // path below may fetch the task list itself;
                            // the gate after it must not double-fetch.
                            let mut fetched_tasks = false;
                            // If the selected board was deleted externally
                            // (via the MCP tool, not through the panel UI),
                            // the selected_board_id still points to the dead
                            // id. Clear the selection so the stale widget and
                            // tasks are dropped, and the empty state or the
                            // next available board renders instead. Without
                            // this, the panel shows the deleted board's stale
                            // widget forever while fetch_tasks loops on
                            // "board not found" errors.
                            // Only a previously selected board can become
                            // stale. An already-empty selection must not be
                            // "cleared" on every tick — that would invalidate
                            // the Steer conversation every refresh.
                            if selection_is_stale(this.selected_board_id.as_deref(), &this.boards) {
                                this.clear_board_selection();
                            }
                            // Identity reconciliation (reference model R4/R6 —
                            // the G8 fix): the selected board's name and
                            // columns come from the fresh list row, so
                            // renames and external edits reach the panel's
                            // surfaces instead of freezing at selection time.
                            if let Some((name, columns)) = selected_identity_from_boards(
                                this.selected_board_id.as_deref(),
                                &this.boards,
                            ) {
                                let name_changed = this.board_name.as_deref() != Some(name);
                                this.board_name = Some(name.into());
                                this.columns = columns.to_vec();
                                if name_changed && this.kanban_widget.is_some() {
                                    // A rename landed: rebuild the widget so its
                                    // header shows the new name on this read,
                                    // not on the next task fetch (up to 10s
                                    // later). set_body preserves pending
                                    // moves, expanded descriptions, and the
                                    // detail panel.
                                    this.build_or_update_widget(cx);
                                }
                            }
                            // The picker's rows mirror the board list —
                            // refresh them so opens and renames are
                            // reflected the next time the popover is used.
                            this.refresh_board_picker(cx);
                            // Reference model R7: a create/import gesture
                            // stashed the minted board id; open it now that
                            // its row is in the fresh list. `select_board`
                            // triggers the task fetch itself.
                            if let Some(board_id) = pending_board_to_select(
                                this.pending_select_board.as_deref(),
                                &this.boards,
                            ) {
                                this.pending_select_board = None;
                                this.select_board(board_id, cx);
                                return;
                            }
                            if this.selected_board_id.is_none() && !this.boards.is_empty() {
                                // Route auto-select through `select_board` so
                                // the Steer conversation is invalidated and
                                // the selection generation advances; direct
                                // assignment left a conversation bound to the
                                // previously selected board.
                                let first = this.boards[0].clone();
                                this.select_board(first.board_id, cx);
                                fetched_tasks = true;
                            }
                            // P1: the counter-gated task fetch — steady state
                            // is one tool call per tick (the boards read);
                            // the task list re-reads only when the counter
                            // moved since the last fetch.
                            if changed && !fetched_tasks && this.selected_board_id.is_some() {
                                this.fetch_tasks(cx);
                            }
                        }
                        None => {
                            this.error = Some(
                                format!("Failed to parse board list response: {output}").into(),
                            );
                        }
                    }
                    cx.notify();
                })
                .log_err();
            }
            Err(error) => {
                this.update(cx, |this, cx| {
                    if !this.board_list_generation.is_current(generation) {
                        return;
                    }
                    this.fetching = false;
                    // A transport loss is transient: the refresh loop re-attempts
                    // the board list (it no longer skips ticks when no board is
                    // selected), so say so rather than presenting it as terminal.
                    this.error = Some(if error.is_retryable() {
                        format!("Reconnecting to the kanban server… ({error})").into()
                    } else {
                        error.message().into()
                    });
                    cx.notify();
                })
                .log_err();
            }
        })
        .detach();
    }

    /// Fetch tasks for the selected board from the kanban MCP server. Builds
    /// or updates the `KanbanWidget` from the response.
    pub(crate) fn fetch_tasks(&mut self, cx: &mut Context<Self>) {
        let Some(board_id) = self.selected_board_id.clone() else {
            return;
        };
        let generation = self.selection_generation.get();

        let Some(invoker) = shared_tool_invoker() else {
            self.error = Some(hkask_tool_invoker::NOT_WIRED_MESSAGE.into());
            cx.notify();
            return;
        };

        self.fetching = true;
        self.error = None;
        cx.notify();

        let args = json!({ "board_id": board_id, "view": "full" });
        let task = invoker.invoke_tool(KANBAN_SERVER, TASK_LIST_TOOL, args);
        cx.spawn(async move |this, cx| match task.await {
            Ok(output) => {
                // See `fetch_boards`: a server error envelope must be routed
                // through the same classification as the `Err(_)` branch, not
                // fall through to "Failed to parse task list response: {…}".
                if let Some(err) = parse_tool_error(&output) {
                    this.update(cx, |this, cx| {
                        // A response for a board that is no longer selected
                        // must not clear or overwrite the current selection.
                        if !response_is_current(
                            board_id.as_str(),
                            generation,
                            this.selected_board_id.as_deref(),
                            this.selection_generation.get(),
                        ) {
                            return;
                        }
                        this.fetching = false;
                        // If the board was deleted externally, the task
                        // fetch returns NotFound. Clear the selection so
                        // the stale widget is dropped and the board list
                        // refresh can re-select or show the empty state.
                        // Without this, the panel loops on "board not
                        // found" while the dead board's widget stays.
                        if matches!(err.kind, Some(hkask_types::McpErrorKind::NotFound)) {
                            this.clear_board_selection();
                            this.fetch_boards(cx);
                            return;
                        }
                        this.error = Some(classify_kanban_fetch_error(
                            err.is_retryable(),
                            &err.message,
                        ));
                        cx.notify();
                    })
                    .log_err();
                    return;
                }
                let parsed = parse_tool_response(&output)
                    .and_then(|content| serde_json::from_value::<TaskListResponse>(content).ok());
                this.update(cx, |this, cx| {
                    // Drop a response captured under a previous selection
                    // (or a previous incarnation of the same board id).
                    if !response_is_current(
                        board_id.as_str(),
                        generation,
                        this.selected_board_id.as_deref(),
                        this.selection_generation.get(),
                    ) {
                        return;
                    }
                    this.fetching = false;
                    match parsed {
                        Some(response) => {
                            this.unreadable_tasks = response.undecodable_tasks.len();
                            this.tasks = response.tasks;
                            this.build_or_update_widget(cx);
                        }
                        None => {
                            this.error = Some(
                                format!("Failed to parse task list response: {output}").into(),
                            );
                        }
                    }
                    cx.notify();
                })
                .log_err();
            }
            Err(error) => {
                this.update(cx, |this, cx| {
                    if !response_is_current(
                        board_id.as_str(),
                        generation,
                        this.selected_board_id.as_deref(),
                        this.selection_generation.get(),
                    ) {
                        return;
                    }
                    this.fetching = false;
                    // The refresh loop retries on its own cadence, so a transport
                    // loss reads as reconnecting rather than as a failed board.
                    this.error = Some(if error.is_retryable() {
                        format!("Reconnecting to the kanban server… ({error})").into()
                    } else {
                        error.message().into()
                    });
                    cx.notify();
                })
                .log_err();
            }
        })
        .detach();
    }

    /// Start the auto-refresh background task. Re-fetches every
    /// `REFRESH_INTERVAL` seconds. The task is stored in `refresh_task` so it
    /// is cancelled when the panel is dropped.
    ///
    /// Every tick re-reads the board list so the selected board's identity
    /// reconciles (reference model R4 — renames and external edits reach
    /// the panel) and the panel self-heals when the MCP server was not yet
    /// reachable; with a board open, the tick also re-fetches that board's
    /// tasks. See `refresh_target` for the pure decision and its history.
    pub(crate) fn start_refresh_task(&mut self, cx: &mut Context<Self>) {
        self.refresh_task = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(REFRESH_INTERVAL).await;
                let has_board = this
                    .read_with(cx, |this, _cx| this.selected_board_id.is_some())
                    .unwrap_or(false);
                if this
                    .update(cx, |this, cx| match refresh_target(has_board) {
                        RefreshTarget::Tasks => this.fetch_tasks(cx),
                        RefreshTarget::Boards => this.fetch_boards(cx),
                        RefreshTarget::BoardsAndTasks => {
                            this.fetch_boards(cx);
                            this.fetch_tasks(cx);
                        }
                    })
                    .log_err()
                    .is_none()
                {
                    // The panel is gone; stop the loop rather than spinning on a
                    // dead entity for the lifetime of the process.
                    return;
                }
            }
        }));
    }

    /// Fetch comments for a single task via `kanban_task_comments_since` and
    /// update the widget's cached task body. Called on demand when the
    /// operator opens a card's detail panel.
    pub(crate) fn fetch_task_comments(&mut self, task_id: String, cx: &mut Context<Self>) {
        let Some(invoker) = shared_tool_invoker() else {
            return;
        };
        let generation = self.selection_generation.get();

        let args = json!({ "task_id": task_id, "since_index": 0 });
        let task = invoker.invoke_tool(KANBAN_SERVER, super::TASK_COMMENTS_SINCE_TOOL, args);
        cx.spawn(async move |this, cx| match task.await {
            Ok(output) => {
                let parsed = parse_tool_response(&output)
                    .and_then(|content| serde_json::from_value::<CommentsResponse>(content).ok());
                this.update(cx, |this, cx| {
                    // A comment response from a previously selected board
                    // must not repopulate the cache after a switch.
                    if !this.selection_generation.is_current(generation) {
                        return;
                    }
                    if let Some(response) = parsed {
                        let comments: Vec<hkask_kanban_widget::block::CommentBody> = response
                            .comments
                            .into_iter()
                            .map(|c| hkask_kanban_widget::block::CommentBody {
                                author: c.author,
                                body: c.body,
                                created_at: c.created_at,
                            })
                            .collect();
                        // Cache at panel level: the next task refresh rebuilds
                        // every TaskBody, and key presence suppresses a
                        // refetch, so the widget copy alone is not durable.
                        this.task_comments.insert(task_id.clone(), comments.clone());
                        if let Some(widget) = &this.kanban_widget {
                            widget.update(cx, |widget, cx| {
                                widget.update_task_comments(&task_id, comments, cx);
                            });
                        }
                    }
                    cx.notify();
                })
                .log_err();
            }
            Err(error) => {
                let _ = error; // Non-critical: comments are optional.
            }
        })
        .detach();
    }

    /// Check if the widget's card-detail panel was opened for a new task. If
    /// so, fetch comments for that task on demand.
    pub(crate) fn check_detail_opened(&mut self, cx: &mut Context<Self>) {
        let current_detail = self
            .kanban_widget
            .as_ref()
            .and_then(|widget| widget.read(cx).detail_open().map(String::from));

        if current_detail != self.last_detail_open {
            self.last_detail_open = current_detail.clone();
            if let Some(task_id) = current_detail {
                // Refetch on every open: the cache is a render optimization,
                // not a freshness gate. Agents and other users add comments
                // while the task stays open, and reopening must show them.
                self.fetch_task_comments(task_id, cx);
            }
        }
    }
}
