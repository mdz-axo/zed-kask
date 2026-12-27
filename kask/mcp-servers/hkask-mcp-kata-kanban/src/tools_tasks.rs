use super::*;

#[tool_router(router = tasks_router, vis = "pub(crate)")]
impl KanbanServer {
    #[tool(description = "Create a new task on a kanban board")]
    pub async fn kanban_task_create(
        &self,
        Parameters(TaskCreateRequest {
            board_id,
            title,
            description,
            criteria,
            advances,
            idempotency_key,
        }): Parameters<TaskCreateRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(
            self,
            "kanban_task_create",
            with_idempotency(
                &self.idempotency,
                "kanban_task_create",
                idempotency_key.as_deref(),
                &self.webid,
                serde_json::json!({ "board_id": board_id, "title": title, "description": description, "criteria": criteria, "advances": advances }),
                async {
                    let bid = parse_board_id(&board_id)?;
                    let mut spec = TaskSpec::new(title);
                    if let Some(d) = description {
                        spec = spec.with_description(d);
                    }
                    if let Some(cs) = criteria {
                        spec = spec.with_criteria(
                            cs.into_iter().map(VerificationCriterion::new).collect(),
                        );
                    }
                    let mut citations = Vec::with_capacity(advances.len());
                    for citation in advances {
                        let goal_id = parse_goal_id(&citation.goal_id)?;
                        citations.push(CriterionCitation {
                            goal_id,
                            criterion_index: citation.criterion_index,
                            criterion_text: citation.criterion_text,
                        });
                    }
                    spec.advances = citations;

                    respond(
                        self.service.task_create(bid, spec, self.webid),
                        |task| TaskCreateResponse {
                            task_id: task.id.to_string(),
                            board_id: task.board_id.to_string(),
                            title: task.title,
                            status: task.status.to_string(),
                            advances_count: task.advances.len(),
                        },
                    )
                },
            ),
        )
        .await
    }

    #[tool(
        description = "Update editable fields on a task (title, description, criteria, priority, labels, goal-criterion citations, operator-reserved marker). Only the task owner can edit."
    )]
    pub async fn kanban_task_update(
        &self,
        Parameters(TaskUpdateRequest {
            task_id,
            title,
            description,
            criteria,
            priority,
            labels,
            advances,
            reserved,
        }): Parameters<TaskUpdateRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "kanban_task_update", async {
            let tid = parse_task_id(&task_id)?;

            // The MCP layer uses single-Option for description and priority:
            // None means "no change," a present value means "set to this."
            // An empty string for description clears the field; an empty
            // string for priority clears the field.
            let description_update = description.map(|d| if d.is_empty() { None } else { Some(d) });
            let priority_update = match priority {
                None => None,
                Some(ref p) if p.is_empty() => Some(None),
                Some(p) => {
                    let parsed = Priority::parse_str(&p).ok_or_else(|| {
                        McpToolError::invalid_argument(format!(
                            "invalid priority: {p} (expected one of {PRIORITIES}, or an empty string to clear)"
                        ))
                    })?;
                    Some(Some(parsed))
                }
            };

            let criteria_update =
                criteria.map(|cs| cs.into_iter().map(VerificationCriterion::new).collect());

            let advances_update = advances
                .map(|citations| {
                    citations
                        .into_iter()
                        .map(|citation| {
                            Ok::<_, McpToolError>(CriterionCitation {
                                goal_id: parse_goal_id(&citation.goal_id)?,
                                criterion_index: citation.criterion_index,
                                criterion_text: citation.criterion_text,
                            })
                        })
                        .collect::<Result<Vec<_>, _>>()
                })
                .transpose()?;

            respond(
                self.service.task_update(
                    tid,
                    self.webid,
                    title,
                    description_update,
                    criteria_update,
                    priority_update,
                    labels,
                    advances_update,
                    reserved,
                ),
                |task| TaskUpdateResponse {
                    task_id: task.id.to_string(),
                    title: task.title,
                    advances_count: task.advances.len(),
                },
            )
        })
        .await
    }

    #[tool(
        description = "List tasks on a kanban board, optionally filtered by status. Default view is compact (token-frugal one-line records; Done capped at 20, operator-reserved tasks skipped, both disclosed by count). Pass view=\"full\" for the complete TaskInfo objects — the panel's shape. Any caller holding the board id may read; task changes are owner- or assignee-gated."
    )]
    pub async fn kanban_task_list(
        &self,
        Parameters(TaskListRequest {
            board_id,
            status,
            view,
        }): Parameters<TaskListRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "kanban_task_list", async {
            let bid = parse_board_id(&board_id)?;
            // P2: closed view vocabulary — an unknown view name is a typed
            // refusal, never a silent full listing. Compact is the default:
            // the full record is one opt-in away.
            let compact = match view
                .as_deref()
                .map(|view| hkask_types::normalize_closed_vocab(view).to_lowercase())
                .as_deref()
            {
                None | Some("compact") => true,
                Some("full") => false,
                Some(other) => {
                    return Err(McpToolError::invalid_argument(format!(
                        "invalid view: {other} (expected {})",
                        TASK_VIEWS.join(" or ")
                    )));
                }
            };
            let status = match status {
                Some(s) => match crate::TaskStatus::parse_str(&s) {
                    Some(status) => Some(status),
                    None => {
                        return Err(McpToolError::invalid_argument(format!(
                            "invalid status: {s} (expected one of {TASK_STATUSES})"
                        )));
                    }
                },
                None => None,
            };
            respond(self.service.task_list(bid, status), |report| {
                if compact {
                    // P2/P4: the token-frugal agent view — Done capped with
                    // the hidden count disclosed, operator-reserved tasks
                    // skipped with their count disclosed. Undecodable rows
                    // carry through: truncation never hides degradation.
                    let mut compact_tasks = Vec::new();
                    let mut done_kept = 0usize;
                    let mut done_hidden = 0usize;
                    let mut reserved_skipped = 0usize;
                    for task in &report.tasks {
                        if task.reserved {
                            reserved_skipped += 1;
                            continue;
                        }
                        if task.status == crate::TaskStatus::Done {
                            if done_kept >= COMPACT_DONE_CAP {
                                done_hidden += 1;
                                continue;
                            }
                            done_kept += 1;
                        }
                        compact_tasks.push(CompactTaskInfo {
                            task_id: task.id.to_string(),
                            title: task.title.clone(),
                            status: task.status.to_string(),
                            assignee: task.assignee.map(|a| a.to_string()),
                            reserved: false,
                        });
                    }
                    return TaskListResponse {
                        tasks: Vec::new(),
                        undecodable_tasks: report
                            .undecodable
                            .into_iter()
                            .map(|fault| UndecodableTaskInfo {
                                task_id: fault.task_id,
                                reason: fault.reason,
                            })
                            .collect(),
                        compact_tasks,
                        done_not_shown: (done_hidden > 0).then_some(done_hidden),
                        reserved_not_shown: (reserved_skipped > 0).then_some(reserved_skipped),
                    };
                }
                TaskListResponse {
                    tasks: report.tasks.iter().map(task_info).collect(),
                    undecodable_tasks: report
                        .undecodable
                        .into_iter()
                        .map(|fault| UndecodableTaskInfo {
                            task_id: fault.task_id,
                            reason: fault.reason,
                        })
                        .collect(),
                    compact_tasks: Vec::new(),
                    done_not_shown: None,
                    reserved_not_shown: None,
                }
            })
        })
        .await
    }

    #[tool(
        description = "Move a task to an adjacent column (status transition; statuses: backlog, ready, in_progress, review, done). On boards whose Done column is verification-gated (e.g. the Gemba walk board), use kanban_task_verify in Review to reach Done; moving to Done directly is refused. The response carries pko_execution_status: pko:InProgress or pko:Completed, and null for backlog, ready and review, for which PKO publishes no status."
    )]
    pub async fn kanban_task_move(
        &self,
        Parameters(TaskMoveRequest {
            task_id,
            target_status,
        }): Parameters<TaskMoveRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "kanban_task_move", async {
            let tid = parse_task_id(&task_id)?;
            let previous_status = match self.service.task_get(tid) {
                Ok(Some(t)) => t.status.to_string(),
                Ok(None) => {
                    return Err(McpToolError::not_found(format!(
                        "task not found: {task_id}"
                    )));
                }
                Err(e) => return Err(map_kanban_error(e)),
            };
            let target = match crate::TaskStatus::parse_str(&target_status) {
                Some(s) => s,
                None => {
                    return Err(McpToolError::invalid_argument(format!(
                        "invalid target_status: {target_status} (expected one of {TASK_STATUSES})"
                    )));
                }
            };
            respond(self.service.task_move(tid, target, self.webid), |task| {
                TaskMoveResponse {
                    task_id: task.id.to_string(),
                    previous_status,
                    new_status: task.status.to_string(),
                    // Execution axis: the new status as a PKO execution
                    // status (the shared vocabulary mapper — not a local
                    // re-implementation, so it cannot drift from the
                    // bridge contract).
                    pko_execution_status:
                        hkask_bridge_ontology::pko::kanban_status_to_pko_execution(
                            &task.status.to_string(),
                        )
                        .map(|s| s.to_string()),
                }
            })
        })
        .await
    }

    #[tool(description = "Claim an unassigned task as the authenticated caller")]
    pub async fn kanban_task_assign(
        &self,
        Parameters(TaskAssignRequest { task_id }): Parameters<TaskAssignRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "kanban_task_assign", async {
            let tid = parse_task_id(&task_id)?;
            respond(self.service.task_claim(tid, self.webid), |task| {
                TaskAssignResponse {
                    task_id: task.id.to_string(),
                    assignee: task.assignee.map(|a| a.to_string()).unwrap_or_default(),
                }
            })
        })
        .await
    }

    #[tool(
        description = "Pull the next claimable task: assigns the caller and moves the oldest unassigned Ready task to In Progress in one transaction (skips operator-reserved tasks, honoring the In Progress WIP limit). Returns the claimed task, or a message when nothing is claimable."
    )]
    pub async fn kanban_task_claim_next(
        &self,
        Parameters(ClaimNextRequest {
            board_id,
            idempotency_key,
        }): Parameters<ClaimNextRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(
            self,
            "kanban_task_claim_next",
            with_idempotency(
                &self.idempotency,
                "kanban_task_claim_next",
                idempotency_key.as_deref(),
                &self.webid,
                serde_json::json!({ "board_id": board_id }),
                async {
                    let bid = parse_board_id(&board_id)?;
                    let (claimed, reserved) = self
                        .service
                        .claim_next(bid, self.webid)
                        .map_err(map_kanban_error)?;
                    let task = claimed.as_ref().map(task_info);
                    let message = match (&claimed, reserved) {
                        (Some(task), _) => format!(
                            "Claimed {} \"{}\" — in_progress, assigned to you.",
                            task.id, task.title
                        ),
                        (None, 0) => {
                            format!("No claimable Ready tasks on board {board_id}.")
                        }
                        (None, skipped) => format!(
                            "No claimable Ready tasks on board {board_id} \
                             ({skipped} reserved task{} skipped — reserved tasks \
                             are the operator's own work).",
                            if skipped == 1 { "" } else { "s" }
                        ),
                    };
                    serde_json::to_value(ClaimNextResponse {
                        board_id,
                        task,
                        message,
                    })
                    .map_err(|e| McpToolError::internal(e.to_string()))
                },
            ),
        )
        .await
    }

    #[tool(description = "Delete a task and its board index entry (task owner only).")]
    pub async fn kanban_task_delete(
        &self,
        Parameters(TaskDeleteRequest { task_id }): Parameters<TaskDeleteRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "kanban_task_delete", async {
            let tid = parse_task_id(&task_id)?;
            self.service
                .task_delete(tid, self.webid)
                .map_err(map_kanban_error)?;
            serde_json::to_value(TaskDeleteResponse {
                task_id: tid.to_string(),
            })
            .map_err(|e| McpToolError::internal(e.to_string()))
        })
        .await
    }

    #[tool(
        description = "Unassign a task — remove the current assignee. Only the task owner can unassign."
    )]
    pub async fn kanban_task_unassign(
        &self,
        Parameters(TaskUnassignRequest { task_id }): Parameters<TaskUnassignRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "kanban_task_unassign", async {
            let tid = parse_task_id(&task_id)?;
            respond(self.service.task_unassign(tid, self.webid), |task| {
                TaskUnassignResponse {
                    task_id: task.id.to_string(),
                }
            })
        })
        .await
    }

    #[tool(
        description = "Record task-owner verification evidence on a task in Review and move it to Done (task owner only). Evidence is caller-supplied, not a native human acceptance; any non-empty evidence passes. The task's criteria are echoed for the reader and do not gate the result."
    )]
    pub async fn kanban_task_verify(
        &self,
        Parameters(TaskVerifyRequest { task_id, evidence }): Parameters<TaskVerifyRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "kanban_task_verify", async {
            let tid = parse_task_id(&task_id)?;
            if evidence.trim().is_empty() {
                return Err(McpToolError::invalid_argument("evidence must not be empty"));
            }
            respond(
                self.service.task_verify(tid, &evidence, self.webid),
                |(task, verification)| TaskVerifyResponse {
                    task_id: task.id.to_string(),
                    passed: verification.passed,
                    reasoning: verification.reasoning,
                    new_status: task.status.to_string(),
                },
            )
        })
        .await
    }

    #[tool(
        description = "Add a comment to a task (feedback thread for subagent↔agent communication)"
    )]
    pub async fn kanban_task_comment(
        &self,
        Parameters(TaskCommentRequest { task_id, body }): Parameters<TaskCommentRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "kanban_task_comment", async {
            let tid = parse_task_id(&task_id)?;
            if body.trim().is_empty() {
                return Err(McpToolError::invalid_argument(
                    "comment body must not be empty",
                ));
            }
            respond(
                self.service.task_comment(tid, self.webid, &body),
                |comment| TaskCommentResponse {
                    comment_id: comment.id.to_string(),
                    task_id: comment.task_id.to_string(),
                    author: comment.author.to_string(),
                    body: comment.body,
                    created_at: comment.created_at.to_rfc3339(),
                },
            )
        })
        .await
    }

    #[tool(
        description = "Fetch task comments starting from an index (for incremental memory ingestion)"
    )]
    pub async fn kanban_task_comments_since(
        &self,
        Parameters(TaskCommentsSinceRequest {
            task_id,
            since_index,
        }): Parameters<TaskCommentsSinceRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "kanban_task_comments_since", async {
            let tid = parse_task_id(&task_id)?;
            respond(
                self.service.task_comments_since(tid, since_index),
                |(comments, total)| {
                    let mapped: Vec<TaskCommentResponse> = comments
                        .into_iter()
                        .map(|c| TaskCommentResponse {
                            comment_id: c.id.to_string(),
                            task_id: c.task_id.to_string(),
                            author: c.author.to_string(),
                            body: c.body,
                            created_at: c.created_at.to_rfc3339(),
                        })
                        .collect();
                    TaskCommentsSinceResponse {
                        task_id: tid.to_string(),
                        comments: mapped,
                        total_count: total,
                    }
                },
            )
        })
        .await
    }

    #[tool(description = "Attach a deliverable (file path or URL) to a task as work output")]
    pub async fn kanban_task_add_deliverable(
        &self,
        Parameters(TaskAddDeliverableRequest { task_id, path }): Parameters<
            TaskAddDeliverableRequest,
        >,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "kanban_task_add_deliverable", async {
            let tid = parse_task_id(&task_id)?;
            if path.trim().is_empty() {
                return Err(McpToolError::invalid_argument("path must not be empty"));
            }
            respond(
                self.service.task_add_deliverable(tid, &path, self.webid),
                |task| TaskAddDeliverableResponse {
                    task_id: task.id.to_string(),
                    deliverable_count: task.deliverables.len(),
                },
            )
        })
        .await
    }

    #[tool(description = "Reopen a completed task (Done → InProgress)")]
    pub async fn kanban_task_reopen(
        &self,
        Parameters(TaskReopenRequest { task_id }): Parameters<TaskReopenRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "kanban_task_reopen", async {
            let tid = parse_task_id(&task_id)?;
            self.service
                .task_reopen(tid, self.webid)
                .map_err(map_kanban_error)?;
            // Re-read to get final state
            let task = self
                .service
                .task_get(tid)
                .map_err(map_kanban_error)?
                .ok_or_else(|| McpToolError::not_found(format!("task {task_id}")))?;
            serde_json::to_value(TaskReopenResponse {
                task_id: task.id.to_string(),
                new_status: task.status.to_string(),
            })
            .map_err(|e| McpToolError::internal(e.to_string()))
        })
        .await
    }

    // ── Kata tools — scientific-thinking prompts scoped to a task ──────────

    #[tool(
        description = "Return a task's current state (status, criteria, recorded kata state, deliverables, last three comments) framed for one kata stage, with a pointer to the kata-improvement skill that holds the method. stage: 'coaching', 'improvement', or 'practice' (requires sub_problem). Read-only."
    )]
    pub async fn kanban_task_kata_prompt(
        &self,
        Parameters(TaskKataPromptRequest {
            task_id,
            stage,
            sub_problem,
        }): Parameters<TaskKataPromptRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "kanban_task_kata_prompt", async {
            let tid = parse_task_id(&task_id)?;
            let prompt = match hkask_types::normalize_closed_vocab(&stage)
                .to_lowercase()
                .as_str()
            {
                "coaching" => self
                    .service
                    .task_coaching_prompt(tid)
                    .map_err(map_kanban_error)?,
                "improvement" => self
                    .service
                    .task_improvement_prompt(tid)
                    .map_err(map_kanban_error)?,
                "practice" => {
                    let Some(sub_problem) = sub_problem else {
                        return Err(McpToolError::invalid_argument(
                            "sub_problem is required for stage 'practice'",
                        ));
                    };
                    self.service
                        .task_practice_prompt(tid, &sub_problem)
                        .map_err(map_kanban_error)?
                }
                other => {
                    return Err(McpToolError::invalid_argument(format!(
                        "invalid stage: {other} (expected one of {})",
                        KATA_STAGES.join(", ")
                    )));
                }
            };
            serde_json::to_value(TaskKataResponse {
                task_id: tid.to_string(),
                prompt,
            })
            .map_err(|e| McpToolError::internal(e.to_string()))
        })
        .await
    }

    /// Record durable Improvement Kata state on a task: the target
    /// condition, the one focus obstacle, and the last PDCA experiment
    /// (next step, prediction, observed outcome). The kata prompts read
    /// this state back, so a new session continues the routine instead of
    /// restarting from zero. At least one field is required; recording on
    /// a task with no kata state requires `target_condition` first.
    /// Convergent — the same input re-applies the same state, so like
    /// `task_update` it needs no idempotency key.
    ///
    /// contract: P3-svc-kanban-027
    /// expect: "I can record my kata state on a task and a later session's prompt reflects it" \[P3\]
    /// pre:  task_id is a valid task id; the caller is the task owner or assignee
    /// post: the task's kata state is updated and echoed back
    #[tool(
        description = "Record durable Improvement Kata state on a task (target_condition, the one focus_obstacle, last_experiment with next_step/prediction/outcome). kanban_task_kata_prompt reads this state back, so a new session continues the routine instead of restarting from zero. At least one field required; a first record requires a non-empty target_condition. focus_obstacle: omit to keep, null to clear, a string to set."
    )]
    pub async fn kanban_task_kata_record(
        &self,
        Parameters(TaskKataRecordRequest {
            task_id,
            target_condition,
            focus_obstacle,
            last_experiment,
        }): Parameters<TaskKataRecordRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "kanban_task_kata_record", async {
            let tid = parse_task_id(&task_id)?;
            let update = KataStateUpdate {
                target_condition,
                focus_obstacle,
                last_experiment: last_experiment.map(|experiment| KataExperimentRecord {
                    next_step: experiment.next_step,
                    prediction: experiment.prediction,
                    outcome: experiment.outcome,
                }),
            };
            respond(
                self.service.task_kata_record(tid, self.webid, update),
                |task| {
                    // task_kata_record guarantees Some on success; map
                    // without panicking so a contract break degrades
                    // honestly instead of crashing the call.
                    let (target_condition, focus_obstacle, last_experiment) =
                        match &task.kata_state {
                            Some(state) => (
                                state.target_condition.clone(),
                                state.focus_obstacle.clone(),
                                state.last_experiment.as_ref().map(|experiment| {
                                    KataExperimentInfo {
                                        next_step: experiment.next_step.clone(),
                                        prediction: experiment.prediction.clone(),
                                        outcome: experiment.outcome.clone(),
                                    }
                                }),
                            ),
                            None => (String::new(), None, None),
                        };
                    TaskKataRecordResponse {
                        task_id: tid.to_string(),
                        target_condition,
                        focus_obstacle,
                        last_experiment,
                    }
                },
            )
        })
        .await
    }

    // ── Spawn — activate a subagent pod for task execution ─────────────────

    /// Spawn a subagent for task execution. Tries worktree-isolated spawn
    /// via the parent-authorized `WorktreeSpawnPort`. The spawned sibling runs
    /// with native built-in tools only — this server passes an empty MCP
    /// narrowing to the parent grant. A missing grant or uncertain outcome is
    /// surfaced without fallback execution.
    #[tool(
        description = "Queue a worktree-isolated subagent thread for a task (task owner only; needs the editor's IPC bridge and the host/create_worktree_thread grant for this server under kask.mcp.delegated_tools, refused permission_denied without it). delegated_skills are named in the child's prompt. The task gets a comment only once the thread is queued. With idempotency_key, a retry after an uncertain failure is refused instead of spawning twice."
    )]
    pub async fn kanban_task_spawn(
        &self,
        Parameters(TaskSpawnRequest {
            task_id,
            idempotency_key,
            delegated_skills,
        }): Parameters<TaskSpawnRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(
            self,
            "kanban_task_spawn",
            with_idempotency(
                &self.idempotency,
                "kanban_task_spawn",
                idempotency_key.as_deref(),
                &self.webid,
                serde_json::json!({ "task_id": task_id, "delegated_skills": delegated_skills }),
                async {
                    let tid = parse_task_id(&task_id)?;
                    // Owner-gated, and nothing is written before the port
                    // accepts: a refused or failed spawn used to leave a
                    // "Spawn configured" comment behind, one per retry
                    // (mcp-tool-review KK-18).
                    let task = self
                        .service
                        .task_for_spawn(tid, self.webid)
                        .map_err(map_kanban_error)?;

                    // Fail closed: a refusal or lost reply never authorizes another
                    // executor. The spawned sibling runs with native built-in tools
                    // only — this server passes an empty MCP narrowing to the grant.
                    let response = self
                        .spawn_via_worktree(tid, &task, &delegated_skills, &[])
                        .await?;
                    serde_json::to_value(response)
                        .map_err(|e| McpToolError::internal(e.to_string()))
                },
            ),
        )
        .await
    }

    async fn spawn_via_worktree(
        &self,
        tid: hkask_types::TaskId,
        task: &Task,
        skills_for_agent: &[String],
        allowed_tools: &[String],
    ) -> Result<TaskSpawnResponse, McpToolError> {
        let task_text = match task.description.as_deref() {
            Some(desc) if !desc.trim().is_empty() => format!("{}: {}", task.title, desc),
            _ => task.title.clone(),
        };
        // One line both the child's prompt and the task's record carry.
        let skills_line = if skills_for_agent.is_empty() {
            String::new()
        } else {
            format!("Delegated skills: {}\n", skills_for_agent.join(", "))
        };
        let spawn_prompt = format!(
            "You are working on kanban task '{}' (id: {}).\n\
             Task description: {}\n\
             {skills_line}\
             Execute the task using your available tools and return your final summary and evidence directly in your response.",
            task.title, tid, task_text,
        );
        let spawn_title = format!("Kanban: {}", task.title);
        match self
            .worktree_spawn_port
            .create_worktree_thread(&spawn_prompt, &spawn_title, None, None, allowed_tools)
            .await
        {
            Ok(message) => {
                let result_note = format!(
                    "Worktree thread queued for task '{}' ({}). \
                     Native session establishment and auto-submit are asynchronous; execution is not yet confirmed.\n{skills_line}{}",
                    task.title, tid, message
                );
                // Post-spawn bookkeeping: the agent thread already exists, so
                // a comment failure must NOT fail the call — an Err here would
                // release the replay-protection claim and a same-key retry
                // would spawn a SECOND agent. Fold the failure into the
                // response instead. Session startup remains asynchronous, so
                // queuing alone does not advance the task to InProgress.
                let result_note_error =
                    match self.service.task_comment(tid, self.webid, &result_note) {
                        Ok(_) => None,
                        Err(error) => {
                            tracing::warn!(
                                target: "hkask.mcp.kata_kanban",
                                task_id = %tid,
                                %error,
                                "could not record the worktree spawn note — the spawn \
                                 itself succeeded; surfacing the partial outcome"
                            );
                            Some(error.to_string())
                        }
                    };
                Ok(TaskSpawnResponse {
                    task_id: tid.to_string(),
                    message: format!(
                        "Queued worktree thread for task '{}' ({}). \
                         Session establishment and auto-submit are pending; task status is unchanged.",
                        task.title, tid
                    ),
                    result_note_error,
                })
            }
            // The editor refused (no grant, or the grant was revoked before
            // the queued request ran), so no thread exists and the caller may
            // retry under the same key once the grant is in place.
            Err(hkask_types::InferenceError::Auth(message)) => {
                Err(McpToolError::permission_denied(format!(
                    "{message}. No thread was started. The grant is host/create_worktree_thread, \
                     listed for kata-kanban under kask.mcp.delegated_tools."
                )))
            }
            Err(error) => Err(McpToolError::unavailable(format!(
                "Worktree spawn did not return success: {error}. No fallback was started; reconcile before retrying because effects may have occurred."
            ))),
        }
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
            let board = self
                .service
                .board_get(bid)
                .map_err(map_kanban_error)?
                .ok_or_else(|| McpToolError::not_found(format!("board {bid} not found")))?;
            if board.owner != self.webid {
                return Err(McpToolError::permission_denied(format!(
                    "board {bid} is not owned by caller — cannot export"
                )));
            }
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
                    let trimmed_name = kanban::KanbanService::validate_board_name(&name)
                        .map_err(map_kanban_error)?;
                    let is_reserved_gemba_walk =
                        hkask_ipc_wire::kanban_wire::is_gemba_walk_board_name(trimmed_name);
                    if is_reserved_gemba_walk
                        && (done_requires_verification == Some(false)
                            || (done_requires_verification.is_none()
                                && parsed_done_gate == Some(false)))
                    {
                        return Err(McpToolError::invalid_argument(
                            "reserved board 'Gemba walk' always requires Done verification",
                        ));
                    }
                    let effective_done_gate = is_reserved_gemba_walk
                        || done_requires_verification
                            .or(parsed_done_gate)
                            .unwrap_or(false);
                    if effective_done_gate
                        && parsed.columns.iter().any(|col| {
                            col.status == kanban::TaskStatus::Done && !col.tasks.is_empty()
                        })
                    {
                        return Err(McpToolError::invalid_argument(
                            "cannot import pre-completed Done tasks onto a verification-gated board: \
                             Mermaid markdown carries no verification evidence receipt; import tasks \
                             in Review or earlier and complete them via kanban_task_verify",
                        ));
                    }
                    // The document's declared policy is the effective policy: the
                    // domain builds the board with it in the same atomic
                    // batch as its tasks, so no post-import patch exists.
                    parsed.done_requires_verification = Some(effective_done_gate);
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
            let mut board = self
                .service
                .board_get(bid)
                .map_err(map_kanban_error)?
                .ok_or_else(|| McpToolError::not_found(format!("board {bid} not found")))?;
            if board.owner != self.webid {
                return Err(McpToolError::permission_denied(format!(
                    "board {bid} is not owned by caller — cannot export"
                )));
            }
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
