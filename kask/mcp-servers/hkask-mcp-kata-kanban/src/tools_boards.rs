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
            let _board = self.owned_board(bid, "delete")?;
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
            let _board = self.owned_board(bid, "rename")?;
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

    /// Export a kanban board as mermaid kanban markdown (structure only:
    /// columns, task titles, and column WIP limits). The markdown round-trips
    /// through
    /// `kanban_board_import`. Only the board owner can export (P12).
    ///
    /// contract: P3-svc-kanban-012
    /// expect: "I can export a kanban board I own as mermaid markdown" \[P3\]
    /// pre:  board_id is a valid board id owned by the caller
    /// post: returns the mermaid markdown plus a structural summary
    #[tool(
        description = "Export a kanban board as mermaid kanban markdown (columns, task titles, and column WIP limits)."
    )]
    pub async fn kanban_board_export(
        &self,
        Parameters(BoardExportRequest { board_id }): Parameters<BoardExportRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "kanban_board_export", async {
            let bid = parse_board_id(&board_id)?;
            let board = self.owned_board(bid, "export")?;
            let report = self
                .service
                .task_list(bid, None)
                .map_err(map_kanban_error)?;
            let task_count = report.tasks.len();
            let undecodable_count = report.undecodable.len();
            let column_count = board.columns.len();
            let markdown = kanban::mermaid::export_board_to_mermaid(&board, &report.tasks);
            serde_json::to_value(BoardExportResponse {
                markdown,
                board_id: bid.to_string(),
                board_name: board.name,
                column_count,
                task_count,
                undecodable_count,
            })
            .map_err(|e| McpToolError::internal(e.to_string()))
        })
        .await
    }

    /// Import mermaid kanban markdown as one atomic board aggregate. The MCP
    /// adapter parses the document; `KanbanService::board_import` publishes the
    /// board, task payloads, and indexes together with their parsed statuses.
    /// Replay-safe via `idempotency_key`.
    ///
    /// contract: P3-svc-kanban-013
    /// expect: "I can import mermaid kanban markdown as a new board" \[P3\]
    /// pre:  markdown contains a `kanban` directive and at least one `section`
    /// post: returns the new board id and a structural summary
    #[tool(
        description = "Import mermaid kanban markdown as a new board with tasks in parsed columns (column WIP limits round-trip via the `%% kanban column wip: N` line). Refused, with nothing created, when a column lists more tasks than the limit it declares or a task title is blank."
    )]
    pub async fn kanban_board_import(
        &self,
        Parameters(BoardImportRequest {
            markdown,
            board_name,
            idempotency_key,
            done_requires_verification,
        }): Parameters<BoardImportRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(
            self,
            "kanban_board_import",
            with_idempotency(
                &self.idempotency,
                "kanban_board_import",
                idempotency_key.as_deref(),
                &self.webid,
                serde_json::json!({
                    "markdown": markdown,
                    "board_name": board_name,
                    "done_requires_verification": done_requires_verification,
                }),
                async {
                    let mut parsed = kanban::mermaid::parse_mermaid_kanban(&markdown)
                        .map_err(|e| McpToolError::invalid_argument(e.to_string()))?;
                    let parsed_done_gate = parsed.done_requires_verification;
                    if parsed.columns.is_empty() {
                        return Err(McpToolError::invalid_argument(
                            "mermaid kanban markdown has no sections — nothing to import",
                        ));
                    }
                    let name = board_name
                        .or(parsed.name.take())
                        .unwrap_or_else(|| "Imported Board".to_string());
                    let requested_done_gate = done_requires_verification.or(parsed_done_gate);
                    let trimmed_name = kanban::KanbanService::validate_board_name(&name)
                        .map_err(map_kanban_error)?;
                    if hkask_ipc_wire::kanban_wire::is_gemba_walk_board_name(trimmed_name)
                        && requested_done_gate == Some(false)
                    {
                        return Err(McpToolError::invalid_argument(
                            "reserved board 'Gemba walk' always requires Done verification",
                        ));
                    }
                    // Pass the merged policy override to `KanbanService::board_import`,
                    // which authoritatively stamps the Gemba walk Done gate and refuses
                    // pre-completed Done tasks on verification-gated boards.
                    parsed.done_requires_verification = requested_done_gate;
                    let (board, task_count) = self
                        .service
                        .board_import(self.webid, &name, &parsed)
                        .map_err(map_kanban_error)?;
                    let column_count = board.columns.len();

                    serde_json::to_value(BoardImportResponse {
                        board_id: board.id.to_string(),
                        board_name: board.name,
                        column_count,
                        task_count,
                    })
                    .map_err(|e| McpToolError::internal(e.to_string()))
                },
            ),
        )
        .await
    }

    #[tool(
        description = "Export an opted-in board and its eligible tasks as unsigned Kanbanstr NIP-100 (kind 30301 Board + kind 30302 Card) events behind the privacy/path leak gate. Refuses Local boards unless publish_opt_in is true; permanently refuses Gemba walk (including legacy-named records) and verification-gated boards; strips local file-path deliverables and canonical goal citations. Performs zero network I/O."
    )]
    pub async fn kanban_board_export_nip100(
        &self,
        Parameters(request): Parameters<BoardExportNip100Request>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "kanban_board_export_nip100", async {
            let bid = parse_board_id(&request.board_id)?;
            let mut board = self.owned_board(bid, "export")?;
            if board.mode == kanban::BoardMode::ReadOnlyMirror {
                return Err(McpToolError::permission_denied(
                    "read-only Nostr mirror boards cannot be re-exported as owned NIP-100 boards",
                ));
            }
            let will_opt_in = board.mode == kanban::BoardMode::Local && request.publish_opt_in;
            let visibility = if board.mode == kanban::BoardMode::NostrPublic || will_opt_in {
                hkask_kanban_nostr::BoardVisibility::NostrPublic
            } else {
                hkask_kanban_nostr::BoardVisibility::Local
            };
            let policy = hkask_kanban_nostr::NostrBoardPublishPolicy {
                visibility,
                creator_pubkey_hex: request.creator_pubkey_hex.clone(),
                relay_hint: request.relay_hint.clone(),
                allow_reserved_tasks: request.allow_reserved_tasks,
            };
            let board_event = hkask_kanban_nostr::encode_board_event(&board, &policy)
                .map_err(|e| McpToolError::permission_denied(e.to_string()))?;
            let coord = hkask_kanban_nostr::BoardCoordinate::new(
                request.creator_pubkey_hex.clone(),
                board.id.to_string(),
                request.relay_hint.clone(),
            )
            .map_err(|e| McpToolError::invalid_argument(e.to_string()))?;
            let report = self
                .service
                .task_list(bid, None)
                .map_err(map_kanban_error)?;
            let mut tasks = report.tasks;
            tasks.sort_by_key(|t| t.created_at);
            let mut card_events = Vec::new();
            let mut skipped_reserved_count = 0usize;
            for (idx, task) in tasks.iter().enumerate() {
                if task.reserved && !request.allow_reserved_tasks {
                    skipped_reserved_count += 1;
                    continue;
                }
                let rank = ((idx + 1) as i64) * 10;
                let card =
                    hkask_kanban_nostr::encode_card_event(task, &board, &coord, rank, &policy)
                        .map_err(|e| McpToolError::invalid_argument(e.to_string()))?;
                card_events.push(card);
            }
            if will_opt_in {
                let d_tag = board.id.to_string();
                let relays = request.relay_hint.into_iter().collect();
                board = self
                    .service
                    .board_set_nostr_link(
                        self.webid,
                        bid,
                        kanban::BoardMode::NostrPublic,
                        Some(kanban::NostrBoardLink {
                            d_tag,
                            creator_pubkey_hex: Some(request.creator_pubkey_hex),
                            relays,
                            dirty: true,
                            last_synced_at: None,
                        }),
                    )
                    .map_err(map_kanban_error)?;
            }
            Ok(serde_json::json!({
                "board_id": bid.to_string(),
                "board_name": board.name,
                "board_a_tag": coord.to_a_tag(),
                "board_event": board_event,
                "card_events": card_events,
                "skipped_reserved_count": skipped_reserved_count,
            }))
        })
        .await
    }

    #[tool(
        description = "Cryptographically verify and import signed Kanbanstr NIP-100 (kind 30301 Board + kind 30302 Card) JSON events as a local ReadOnlyMirror board. All local mutations and agent claims are refused at the service seam on imported mirrors. Performs zero network I/O."
    )]
    pub async fn kanban_board_import_nip100(
        &self,
        Parameters(request): Parameters<BoardImportNip100Request>,
    ) -> Result<String, McpToolError> {
        let replay_request = serde_json::json!({
            "board_event_json": &request.board_event_json,
            "card_events_json": &request.card_events_json,
            "foreign_column_policy": &request.foreign_column_policy,
            "relays": &request.relays,
        });
        execute_tool(
            self,
            "kanban_board_import_nip100",
            with_idempotency(
                &self.idempotency,
                "kanban_board_import_nip100",
                request.idempotency_key.as_deref(),
                &self.webid,
                replay_request,
                async {
            let foreign_policy = match request.foreign_column_policy.as_deref() {
                None | Some("strict") => hkask_kanban_nostr::ForeignColumnPolicy::Strict,
                Some("fold_overflow") => hkask_kanban_nostr::ForeignColumnPolicy::FoldOverflow,
                Some(other) => {
                    return Err(McpToolError::invalid_argument(format!(
                        "invalid foreign_column_policy `{other}`; expected `strict` or `fold_overflow`"
                    )));
                }
            };
            let (decoded_board, creator_hex) = if let Ok(verified_board) =
                hkask_nostr_core::Event::from_json(&request.board_event_json)
            {
                let decoded =
                    hkask_kanban_nostr::decode_board_event(&verified_board, foreign_policy)
                        .map_err(|e| McpToolError::invalid_argument(e.to_string()))?;
                let hex = verified_board
                    .pubkey()
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect::<String>();
                (decoded, hex)
            } else if let Ok(wire_board) =
                serde_json::from_str::<hkask_ipc_wire::nostr_wire::WireEvent>(
                    &request.board_event_json,
                )
            {
                let decoded =
                    hkask_kanban_nostr::decode_board_wire_event(&wire_board, foreign_policy)
                        .map_err(|e| McpToolError::invalid_argument(e.to_string()))?;
                (decoded, wire_board.author)
            } else {
                return Err(McpToolError::invalid_argument(
                    "board_event_json failed verification: expected a signed NIP-01 event or server-verified WireEvent JSON",
                ));
            };
            let coord = hkask_kanban_nostr::BoardCoordinate::new(
                creator_hex.clone(),
                decoded_board.d_tag.clone(),
                None,
            )
            .map_err(|e| McpToolError::invalid_argument(e.to_string()))?;

            let mut warnings = decoded_board.warnings.clone();
            let mut decoded_cards = Vec::with_capacity(request.card_events_json.len());
            for raw_card in &request.card_events_json {
                let card = if let Ok(verified_card) = hkask_nostr_core::Event::from_json(raw_card) {
                    hkask_kanban_nostr::decode_card_event(&verified_card, &decoded_board, &coord)
                        .map_err(|e| McpToolError::invalid_argument(e.to_string()))?
                } else if let Ok(wire_card) =
                    serde_json::from_str::<hkask_ipc_wire::nostr_wire::WireEvent>(raw_card)
                {
                    hkask_kanban_nostr::decode_card_wire_event(&wire_card, &decoded_board, &coord)
                        .map_err(|e| McpToolError::invalid_argument(e.to_string()))?
                } else {
                    return Err(McpToolError::invalid_argument(
                        "card event failed verification: expected a signed NIP-01 event or server-verified WireEvent JSON",
                    ));
                };
                warnings.extend(card.warnings.clone());
                decoded_cards.push(card);
            }
            decoded_cards.sort_by_key(|c| c.rank.unwrap_or(i64::MAX));

            let mut columns = if decoded_board.columns.is_empty() {
                kanban::KanbanService::standard_columns()
            } else {
                let mut seen = std::collections::HashSet::new();
                let mut cols = Vec::new();
                for col in &decoded_board.columns {
                    if seen.insert(col.status) {
                        let mut def = kanban::ColumnDef::new(
                            col.name.clone(),
                            col.status,
                            cols.len() as u32,
                        );
                        if let Some(wip) = col.wip_limit {
                            def = def.with_wip_limit(wip);
                        }
                        cols.push(def);
                    }
                }
                cols
            };
            if columns.is_empty() {
                columns = kanban::KanbanService::standard_columns();
            }

            let cards: Vec<kanban::ImportedCard> = decoded_cards
                .iter()
                .map(|card| kanban::ImportedCard {
                    title: card.title.clone(),
                    description: card.description.clone(),
                    status: card.mapped_status,
                    labels: card.labels.clone(),
                    deliverables: card.deliverable_urls.clone(),
                    kata_state: card.kata_state.clone(),
                })
                .collect();
            let (mirrored, task_count) = self
                .service
                .board_import_cards(
                    self.webid,
                    &decoded_board.title,
                    &columns,
                    &cards,
                    Some(false),
                    kanban::BoardMode::ReadOnlyMirror,
                    Some(kanban::NostrBoardLink {
                        d_tag: decoded_board.d_tag,
                        creator_pubkey_hex: Some(creator_hex),
                        relays: request.relays,
                        dirty: false,
                        last_synced_at: Some(chrono::Utc::now()),
                    }),
                )
                .map_err(map_kanban_error)?;

            Ok(serde_json::json!({
                "board_id": mirrored.id.to_string(),
                "board_name": mirrored.name,
                "mode": "read_only_mirror",
                "column_count": mirrored.columns.len(),
                "task_count": task_count,
                "warnings": warnings,
            }))
                },
            ),
        )
        .await
    }
}
