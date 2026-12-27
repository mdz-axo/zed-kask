use super::*;

#[tool_router(router = boards_router, vis = "pub(crate)")]
impl KanbanServer {
    #[tool(
        description = "Create a new kanban board with optional custom columns. done_requires_verification gates the Done column behind kanban_task_verify (never an ordinary move); the reserved \"Gemba walk\" name always stamps the gate. The retired legacy review-board name is refused with a teaching error directing callers to \"Gemba walk\"."
    )]
    pub async fn kanban_board_create(
        &self,
        Parameters(BoardCreateRequest {
            name,
            columns,
            idempotency_key,
            done_requires_verification,
        }): Parameters<BoardCreateRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(
            self,
            "kanban_board_create",
            with_idempotency(
                &self.idempotency,
                "kanban_board_create",
                idempotency_key.as_deref(),
                &self.webid,
                serde_json::json!({ "name": name, "columns": columns, "done_requires_verification": done_requires_verification }),
                async {
                    let column_defs = match columns {
                        Some(inputs) => inputs
                            .into_iter()
                            .enumerate()
                            .map(
                                |(i, input)| match crate::TaskStatus::parse_str(&input.status) {
                                    Some(s) => {
                                        let mut col =
                                            crate::ColumnDef::new(input.name, s, i as u32);
                                        if let Some(wip) = input.wip_limit {
                                            col = col.with_wip_limit(wip);
                                        }
                                        Ok(col)
                                    }
                                    None => Err(format!(
                                        "invalid status: {} (expected one of {TASK_STATUSES})",
                                        input.status
                                    )),
                                },
                            )
                            .collect::<Result<Vec<_>, _>>(),
                        None => Ok(crate::KanbanService::standard_columns()),
                    };
                    let cols = match column_defs {
                        Ok(c) => c,
                        Err(e) => return Err(McpToolError::invalid_argument(e)),
                    };
                    respond(
                        self.service.board_create_with_policy(
                            self.webid,
                            &name,
                            &cols,
                            done_requires_verification,
                        ),
                        |board| BoardCreateResponse {
                            board_id: board.id.to_string(),
                            name: board.name,
                            columns: column_infos(&board.columns),
                        },
                    )
                },
            ),
        )
        .await
    }

    #[tool(
        description = "List all kanban boards owned by the caller, carrying the database's monotonic change counter — poll it to skip re-fetching unchanged state"
    )]
    pub async fn kanban_board_list(
        &self,
        Parameters(BoardListRequest {}): Parameters<BoardListRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "kanban_board_list", async {
            // P1: the cheap-poll counter rides the board list the panel
            // already re-reads every tick for identity reconciliation.
            let changes = self.service.changes_revision().map_err(map_kanban_error)?;
            respond(self.service.board_list(&self.webid), move |report| {
                BoardListResponse {
                    changes,
                    undecodable_boards: report
                        .undecodable
                        .into_iter()
                        .map(|fault| UndecodableBoardInfo {
                            board_id: fault.board_id,
                            reason: fault.reason,
                        })
                        .collect(),
                    boards: report
                        .boards
                        .into_iter()
                        .map(|b| BoardInfo {
                            board_id: b.id.to_string(),
                            name: b.name,
                            column_count: b.columns.len(),
                            columns: column_infos(&b.columns),
                            done_requires_verification: b.done_requires_verification,
                            mode: match b.mode {
                                kanban::BoardMode::Local => "local",
                                kanban::BoardMode::NostrPublic => "nostr_public",
                                kanban::BoardMode::ReadOnlyMirror => "read_only_mirror",
                            }
                            .to_string(),
                            ontology: Some(PROCEDURE.to_string()),
                        })
                        .collect(),
                }
            })
        })
        .await
    }

    /// Gate summary for the Gemba walk's ALG-2/ALG-3 gates.
    ///
    /// The gates are pure functions of board state, but their env contract
    /// used to make the caller collate every task row of every board into
    /// one tool argument — deterministic ETL routed through a probabilistic
    /// caller, which stalls and miscounts. This read computes the exact
    /// inputs the gates need (per-board status counts and open-task
    /// activity presence) where the data lives, so the caller passes a
    /// small summary through instead of transcribing the board.
    #[tool(
        description = "Gate summary for the Gemba walk's ALG-2/ALG-3 gates: per board, task counts by status and the open (non-Done) tasks with an activity-presence flag, computed server-side so no caller has to collate task rows. Read-only; undecodable boards/tasks are surfaced, never dropped."
    )]
    pub async fn kanban_board_gate_summary(
        &self,
        Parameters(BoardGateSummaryRequest {}): Parameters<BoardGateSummaryRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "kanban_board_gate_summary", async {
            let report = self
                .service
                .board_list(&self.webid)
                .map_err(map_kanban_error)?;
            let mut boards = Vec::with_capacity(report.boards.len());
            for board in &report.boards {
                let tasks = self
                    .service
                    .task_list(board.id, None)
                    .map_err(map_kanban_error)?;
                let mut status_counts = StatusCounts::default();
                let mut open_tasks = Vec::new();
                for task in &tasks.tasks {
                    status_counts.record(task.status);
                    if task.status != crate::TaskStatus::Done {
                        open_tasks.push(GateOpenTask {
                            task_id: task.id.to_string(),
                            status: task.status.to_string(),
                            has_activity: !task.comments.is_empty(),
                        });
                    }
                }
                boards.push(BoardGateSummary {
                    board_id: board.id.to_string(),
                    name: board.name.clone(),
                    status_counts,
                    open_tasks,
                    undecodable_tasks: tasks.undecodable.len(),
                });
            }
            let response = GateSummaryResponse {
                boards,
                undecodable_boards: report
                    .undecodable
                    .into_iter()
                    .map(|fault| UndecodableBoardInfo {
                        board_id: fault.board_id,
                        reason: fault.reason,
                    })
                    .collect(),
            };
            serde_json::to_value(response).map_err(|e| McpToolError::internal(e.to_string()))
        })
        .await
    }

    /// Delete a kanban board and all its tasks. Exposes the existing
    /// `KanbanService::board_delete` method as an MCP tool — closes the gap
    /// where `board_delete` was service-only and unreachable via MCP.
    ///
    /// contract: P3-svc-kanban-011
    /// expect: "I can delete a kanban board I own via MCP" \[P3\]
    /// pre:  board_id is a valid board id owned by the caller
    /// post: the board and all its tasks are deleted; returns the task count
    #[tool(
        description = "Delete a kanban board and all its tasks (board owner only). Returns the number of tasks deleted."
    )]
    pub async fn kanban_board_delete(
        &self,
        Parameters(BoardDeleteRequest { board_id }): Parameters<BoardDeleteRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "kanban_board_delete", async {
            let bid = parse_board_id(&board_id)?;
            // Verify ownership before delete — only the board owner can
            // delete it (P12).
            let board = self
                .service
                .board_get(bid)
                .map_err(map_kanban_error)?
                .ok_or_else(|| McpToolError::not_found(format!("board {bid} not found")))?;
            if board.owner != self.webid {
                // Same classification as `kanban_board_update`/`export`: a
                // non-owner is an authorization failure, not a bad argument —
                // and the service layer's own mapper classifies the identical
                // case as PermissionDenied.
                return Err(McpToolError::permission_denied(format!(
                    "board {bid} is not owned by caller — cannot delete"
                )));
            }
            let tasks_deleted = self
                .service
                .board_delete(bid, self.webid)
                .map_err(map_kanban_error)?;
            serde_json::to_value(BoardDeleteResponse {
                board_id: bid.to_string(),
                tasks_deleted,
            })
            .map_err(|e| McpToolError::internal(e.to_string()))
        })
        .await
    }

    /// Rename a kanban board. The board name is the addressing key for the
    /// operator and for agents (reference model R6 — every reference
    /// implementation treats rename as first-class), so a mistyped name is
    /// corrected without deleting and recreating the board (which would
    /// orphan the task links). Convergent by construction: replaying the
    /// same rename re-applies the same name, so it carries no idempotency
    /// key (the `task_update` class).
    ///
    /// contract: P3-svc-kanban-014
    /// expect: "I can rename a kanban board I own" \[P3\]
    /// pre:  board_id is a valid board id owned by the caller; name is
    ///       non-empty after trimming
    /// post: the board's name is updated in place; returns the new name
    #[tool(
        description = "Rename a kanban board (owner only). The name is the board's addressing key; trimmed and must be non-empty."
    )]
    pub async fn kanban_board_update(
        &self,
        Parameters(BoardUpdateRequest { board_id, name }): Parameters<BoardUpdateRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "kanban_board_update", async {
            let bid = parse_board_id(&board_id)?;
            // Verify ownership before rename — only the board owner can
            // rename it (P12), mirroring `kanban_board_delete` and
            // `kanban_board_export`.
            let board = self
                .service
                .board_get(bid)
                .map_err(map_kanban_error)?
                .ok_or_else(|| McpToolError::not_found(format!("board {bid} not found")))?;
            if board.owner != self.webid {
                return Err(McpToolError::permission_denied(format!(
                    "board {bid} is not owned by caller — cannot rename"
                )));
            }
            let board = self
                .service
                .board_rename(self.webid, bid, &name)
                .map_err(map_kanban_error)?;
            serde_json::to_value(BoardUpdateResponse {
                board_id: bid.to_string(),
                name: board.name,
            })
            .map_err(|e| McpToolError::internal(e.to_string()))
        })
        .await
    }

    /// Declare an immutable verification goal with optional eligible forecast.
    #[tool(
        description = "Create a canonical goal with original explicit criteria, a specification source and an optional prospectively frozen forecast. No implied forecast or human closure authority."
    )]
    pub async fn kanban_goal_create(
        &self,
        Parameters(request): Parameters<GoalCreateRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(
            self,
            "kanban_goal_create",
            with_idempotency(
                &self.goal_idempotency,
                "kanban_goal_create",
                request.idempotency_key.as_deref(),
                &self.webid,
                serde_json::to_value(&request)
                    .map_err(|e| McpToolError::internal(e.to_string()))?,
                async {
                    let declaration = GoalDeclaration {
                        goal_text: request.goal_text.clone(),
                        criteria: request
                            .criteria
                            .iter()
                            .map(|c| VerificationCriterion::new(c.description.clone()))
                            .collect(),
                        task_id: request.task_id.as_deref().map(parse_task_id).transpose()?,
                        source: request.source.clone(),
                        forecast: request.forecast.clone(),
                        supersedes: request
                            .supersedes
                            .as_deref()
                            .map(parse_goal_id)
                            .transpose()?,
                    };
                    respond(self.service.goal_create(declaration, self.webid), |goal| {
                        goal
                    })
                },
            ),
        )
        .await
    }

    /// Report a judge verdict against a goal's criteria. Verdict semantics:
    /// `done` (all criteria
    /// satisfied), `continue` (work continues), `blocked` (unachievable or
    /// needs user input). The verdict is validated against the frozen
    /// criteria and nothing is stored: the goal is left as it was.
    #[tool(
        description = "Check a worker verdict (done/continue/blocked) against a goal's frozen criteria: confidence in [0,1], exactly one result per criterion, done only when every criterion passed. The verdict is validated, not stored: the goal, its revision and its recall record are unchanged. Read-only. Never a human acceptance."
    )]
    pub async fn kanban_goal_judge(
        &self,
        Parameters(GoalJudgeRequest {
            goal_id,
            verdict,
            confidence,
            criterion_results,
            reasoning,
            declared_assumptions,
        }): Parameters<GoalJudgeRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "kanban_goal_judge", async {
            let gid = parse_goal_id(&goal_id)?;
            let verdict_value = parse_goal_verdict(&verdict)?;
            if declared_assumptions.iter().any(|a| a.trim().is_empty()) {
                return Err(McpToolError::invalid_argument(
                    "declared_assumptions entries must not be blank",
                ));
            }
            let goal_verdict = GoalVerdict {
                verdict: verdict_value,
                confidence,
                criterion_results: criterion_results
                    .into_iter()
                    .map(|c| CriterionJudgment {
                        index: c.index,
                        passed: c.passed,
                        note: c.note,
                    })
                    .collect(),
                reasoning,
                declared_assumptions,
            };
            respond(
                self.service.goal_judge(gid, &goal_verdict, self.webid),
                |goal| GoalJudgeResponse {
                    goal_id: goal.id.to_string(),
                    verdict: verdict_value.as_str().to_string(),
                    declared_assumptions: goal_verdict.declared_assumptions,
                },
            )
        })
        .await
    }

    /// Read the complete canonical specification and history, including archives.
    /// Artifact bytes fetched for the assessor are elided unless `include_evidence` is set.
    #[tool(
        description = "Get a caller-owned canonical goal: original criteria and specification digest, closure, human corrections, assessment attempts, forecast and scores. Artifact bytes fetched for the assessor are elided; pass include_evidence=true to receive them (bounded: 16 files / 64 KiB each / 256 KiB total)."
    )]
    pub async fn kanban_goal_get(
        &self,
        Parameters(GoalGetRequest {
            goal_id,
            include_evidence,
        }): Parameters<GoalGetRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "kanban_goal_get", async {
            let id = parse_goal_id(&goal_id)?;
            let goal = self
                .service
                .goal_get(id, self.webid)
                .map_err(map_kanban_error)?
                .ok_or_else(|| McpToolError::not_found(format!("goal {id} not found")))?;
            let mut value =
                serde_json::to_value(goal).map_err(|e| McpToolError::internal(e.to_string()))?;
            if !include_evidence.unwrap_or(false) {
                elide_artifact_content(&mut value);
            }
            Ok(value)
        })
        .await
    }

    #[tool(
        description = "List caller-owned canonical goals. Default view is compact: one small record per goal (id, truncated text, derived state, counts) — no artifact bytes, no criteria text. Pass view=full for the complete records with artifact bytes elided, status=open|closed to filter, and limit to cap the page (default 100; overflow disclosed in counts.not_shown). Closed goals remain visible. Invalid records or unsupported schemas return an error."
    )]
    pub async fn kanban_goal_list(
        &self,
        Parameters(GoalListRequest {
            view,
            status,
            limit,
        }): Parameters<GoalListRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "kanban_goal_list", async {
            let compact = match view.as_deref().map(str::to_ascii_lowercase).as_deref() {
                None | Some("compact") => true,
                Some("full") => false,
                Some(other) => {
                    return Err(McpToolError::invalid_argument(format!(
                        "invalid view: {other} (expected {})",
                        GOAL_VIEWS.join(" or ")
                    )));
                }
            };
            let status_filter = match status.as_deref().map(str::to_ascii_lowercase).as_deref() {
                None => None,
                Some("open") => Some(false),
                Some("closed") => Some(true),
                Some(other) => {
                    return Err(McpToolError::invalid_argument(format!(
                        "invalid status: {other} (expected {})",
                        GOAL_STATUSES.join(" or ")
                    )));
                }
            };
            const DEFAULT_GOAL_LIST_LIMIT: usize = 100;
            let limit = limit
                .map(|n| n.max(1) as usize)
                .unwrap_or(DEFAULT_GOAL_LIST_LIMIT);

            let goals = self
                .service
                .goal_list(&self.webid)
                .map_err(map_kanban_error)?;
            let mut filtered: Vec<crate::Goal> = match status_filter {
                Some(true) => goals.into_iter().filter(|g| g.closure.is_some()).collect(),
                Some(false) => goals.into_iter().filter(|g| g.closure.is_none()).collect(),
                None => goals,
            };
            // Newest first, matching the task listing's order.
            filtered.sort_by_key(|task| std::cmp::Reverse(task.created_at));

            let total = filtered.len();
            let open = filtered.iter().filter(|g| g.closure.is_none()).count();
            let closed = total - open;
            let not_shown = total.saturating_sub(limit);
            filtered.truncate(limit);
            let counts = GoalListCounts {
                total,
                open,
                closed,
                returned: filtered.len(),
                not_shown: (not_shown > 0).then_some(not_shown),
            };

            if compact {
                Ok(serde_json::to_value(GoalListResponse {
                    goals: Vec::new(),
                    compact_goals: filtered.iter().map(compact_goal).collect(),
                    counts,
                })
                .map_err(|e| McpToolError::internal(e.to_string()))?)
            } else {
                let rows: Vec<serde_json::Value> = filtered
                    .into_iter()
                    .map(|goal| {
                        let mut value = serde_json::to_value(goal)
                            .map_err(|e| McpToolError::internal(e.to_string()))?;
                        elide_artifact_content(&mut value);
                        Ok(value)
                    })
                    .collect::<Result<Vec<_>, McpToolError>>()?;
                Ok(serde_json::to_value(GoalListResponse {
                    goals: rows,
                    compact_goals: Vec::new(),
                    counts,
                })
                .map_err(|e| McpToolError::internal(e.to_string()))?)
            }
        })
        .await
    }
}
