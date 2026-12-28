//! Project-lifecycle, status, and forecast-listing MCP tools for
//! `hkask-mcp-scenarios` (`scenario_status`, `scenario_project_{list,get,update,delete}`,
//! `scenario_forecast_list`).

use super::*;

#[tool_router(router = project_tools_router, vis = "pub")]
impl ScenariosServer {
    /// Return the current state snapshot for TUI display.
    #[tool(
        description = "Return current scenario server state: forecast counts, the calibration summary, the 20 most recently declared forecasts, and the most recently quantified or propagated event tree (read from the project store, so it survives a restart). store_errors names any store file that did not load; while it is non-empty the counts are incomplete."
    )]
    pub async fn scenario_status(
        &self,
        _parameters: Parameters<StatusRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "scenario_status", async {
            // Snapshot the forecast store under its own lock, then release it
            // before touching the project store. `scenario_project_list`
            // takes the two locks in the opposite order, so holding both
            // here would deadlock concurrent status/list calls.
            let (
                total,
                resolved_count,
                pending_count,
                eligible_resolved_count,
                overall_brier,
                calibration,
                recent,
                forecast_changes,
                forecast_error,
            ) = {
                let store = self.lock_forecasts();
                let total = store.len();
                let resolved_count = store.resolved().len();
                let pending_count = total - resolved_count;

                let curve = match superforecast::compute_calibration_curve(&store) {
                    Ok(curve) => Some(curve),
                    Err(ScenarioError::NoForecastData) => None,
                    Err(error) => return Err(map_scenario_error(error)),
                };
                let overall_brier = curve.as_ref().map(|c| c.overall_brier);
                let eligible_resolved_count = store.eligible_resolved().len();
                let calibration = curve.map(|c| serde_json::json!({
                "total_forecasts": c.total_forecasts,
                "resolved_forecasts": c.resolved_forecasts,
                "unscored_resolved_forecasts": c.unscored_resolved_forecasts,
                "overall_brier": c.overall_brier,
                "signed_probability_error": c.signed_probability_error,
                "signed_probability_error_sample_count": c.signed_probability_error_sample_count,
                "signed_probability_error_qualifying_bins": c.signed_probability_error_qualifying_bins,
                "signed_probability_error_bin_min_count": types::SIGNED_PROBABILITY_ERROR_MIN_BIN_COUNT,
                "evidence_status": if c.signed_probability_error.is_some() { "descriptive_only" } else { "insufficient" },
                "score_convention": "binary_mean_squared_error",
                "baseline": null,
                }));

                // Newest declaration first; undeclared history sorts last.
                let mut by_recency: Vec<_> = store.values().collect();
                by_recency.sort_by(|a, b| {
                    (b.declared_at(), b.created_at)
                        .cmp(&(a.declared_at(), a.created_at))
                        .then_with(|| (&a.forecast_id, &a.event_id).cmp(&(&b.forecast_id, &b.event_id)))
                });
                let recent: Vec<_> = by_recency.into_iter().take(20).map(|r| {
                    let prospective = r.is_prospective();
                    let eligibility_note = if !r.has_declaration() {
                        "legacy record without a declaration"
                    } else if prospective {
                        "precise prospective declaration"
                    } else {
                        "non-prospective declaration"
                    };
                    serde_json::json!({
                        "forecast_id": r.forecast_id,
                        "event_id": r.event_id,
                        "event_name": r.event_name,
                        "subject": r.subject,
                        "probability": r.probability,
                        "created_at": r.created_at.to_string(),
                        "scoring_eligible": prospective,
                        "eligibility_note": eligibility_note,
                        "outcome": r.outcome,
                    })
                }).collect();
                (
                    total,
                    resolved_count,
                    pending_count,
                    eligible_resolved_count,
                    overall_brier,
                    calibration,
                    recent,
                    store.changes(),
                    store.load_error().map(str::to_owned),
                )
            };

            let (last_tree, project_error, project_changes) = {
                let projects = self.lock_projects();
                (
                    projects.last_tree(),
                    projects.load_error().map(str::to_owned),
                    projects.changes(),
                )
            };
            let (equity_error, equity_changes) = {
                let equity = self.lock_equity();
                (equity.load_error().map(str::to_owned), equity.changes())
            };
            let changes = project_changes
                .saturating_add(forecast_changes)
                .saturating_add(equity_changes);
            let store_errors: Vec<String> = [
                forecast_error,
                equity_error,
                project_error,
            ]
            .into_iter()
            .flatten()
            .collect();
            let tree = last_tree.map(|t| serde_json::json!({
                "subject": t.subject,
                "time_horizon": t.time_horizon,
                "event_count": t.nodes.len(),
                "joint_probability": t.joint_probability,
                "root_ids": t.root_ids,
                "nodes": t.nodes.iter().map(|n| serde_json::json!({
                    "id": n.event.id,
                    "name": n.event.name,
                    "question": n.event.question,
                    "probability": n.event.probability,
                    "marginal_probability": n.marginal_probability,
                    "certainty_tier": hkask_forecast::certainty_tier(n.marginal_probability),
                    "basis": n.event.basis,
                    "parent_ids": n.event.depends_on.iter().flat_map(|d| d.parent_event_ids.clone()).collect::<Vec<_>>(),
                    "sub_question_count": n.event.sub_questions.len(),
                    "has_base_rate": n.event.base_rate.is_some(),
                })).collect::<Vec<_>>()
            }));

            Ok(serde_json::json!({
                "pipeline": {
                    "forecast_count": total,
                    "resolved_count": resolved_count,
                    "pending_count": pending_count,
                    "eligible_resolved_count": eligible_resolved_count,
                    "unscored_resolved_count": resolved_count - eligible_resolved_count,
                    "overall_brier": overall_brier,
                    "evidence_status": if eligible_resolved_count == 0 { "insufficient" } else { "descriptive_only" },
                    "recent_forecasts": recent
                },
                "calibration": calibration,
                "event_tree": tree,
                "changes": changes,
                "store_errors": store_errors,
                "provenance": provenance("scenario_status", serde_json::Map::new()),
            }))
        }).await
    }

    /// List all persisted scenario projects with summary counts and a
    /// monotonic change counter for panel delta polling.
    #[tool(
        description = "List all stored scenario projects with summary metadata (focal question, horizon, event count, forecast/overdue counts, linked board/goal ids, indicator count) and a monotonic changes counter for panel polling."
    )]
    pub async fn scenario_project_list(
        &self,
        _parameters: Parameters<ProjectListRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "scenario_project_list", async {
            let now = chrono::Utc::now();
            let projects_guard = self.lock_projects();
            let forecasts_guard = self.lock_forecasts();

            let store_errors: Vec<String> = [
                forecasts_guard.load_error().map(str::to_owned),
                projects_guard.load_error().map(str::to_owned),
            ]
            .into_iter()
            .flatten()
            .collect();

            let mut list: Vec<&types::ScenarioProject> = projects_guard.values().collect();
            list.sort_by(|a, b| {
                (b.updated_at, b.last_tree_at, &a.project_id).cmp(&(
                    a.updated_at,
                    a.last_tree_at,
                    &b.project_id,
                ))
            });

            let projects_json: Vec<ProjectSummaryWire> = list
                .into_iter()
                .map(|p| -> Result<ProjectSummaryWire, McpToolError> {
                    let mut pending = 0usize;
                    let mut overdue = 0usize;
                    let mut resolved = 0usize;
                    for f in forecasts_guard.values().filter(|f| f.subject == p.subject) {
                        if f.outcome.is_some() {
                            resolved += 1;
                        } else {
                            pending += 1;
                            if f.resolution_at().is_some_and(|at| now >= at) {
                                overdue += 1;
                            }
                        }
                    }
                    let time_horizon = match (p.framing_document.as_ref(), p.last_tree.as_ref()) {
                        (Some(f), _) => Some(wire_value(f.time_horizon)?),
                        (None, Some(t)) => Some(wire_value(t.time_horizon)?),
                        (None, None) => None,
                    };
                    let scenario_type = p
                        .last_tree
                        .as_ref()
                        .map(|t| wire_value(t.scenario_type))
                        .transpose()?;
                    Ok(ProjectSummaryWire {
                        project_id: p.project_id.clone(),
                        subject: p.subject.clone(),
                        has_framing: p.framing_document.is_some(),
                        focal_question: p
                            .framing_document
                            .as_ref()
                            .map(|f| f.focal_question.clone()),
                        action_deadline: p
                            .framing_document
                            .as_ref()
                            .and_then(|f| f.action_deadline.clone()),
                        time_horizon,
                        scenario_type,
                        event_count: p.last_tree.as_ref().map(|t| t.nodes.len()).unwrap_or(0),
                        joint_probability: p.last_tree.as_ref().map(|t| t.joint_probability),
                        linked_board_id: p.linked_board_id.clone(),
                        linked_goal_id: p.linked_goal_id.clone(),
                        indicator_count: p.indicators.len(),
                        pending_forecasts: pending,
                        overdue_forecasts: overdue,
                        resolved_forecasts: resolved,
                        created_at: p.created_at.to_string(),
                        updated_at: p.updated_at.to_string(),
                        last_tree_at: p.last_tree_at.map(|t| t.to_rfc3339()),
                    })
                })
                .collect::<Result<Vec<_>, _>>()?;

            let changes = projects_guard
                .changes()
                .saturating_add(forecasts_guard.changes());
            wire_value(ProjectListResponseWire {
                count: projects_json.len(),
                projects: projects_json,
                changes,
                store_errors,
                provenance: provenance("scenario_project_list", serde_json::Map::new()),
            })
        })
        .await
    }

    /// Return one scenario project's full state: framing document, quantified
    /// tree, linked board/goal, early-warning signposts, belief-update
    /// history, project-scoped forecasts, and subject calibration summary.
    #[tool(
        description = "Get one scenario project's complete state: framing document, last quantified event tree (with full events, conditionals, deadlines, and marginals), linked board/goal ids, early-warning signposts, belief-update history, project-scoped forecasts, and subject calibration summary."
    )]
    pub async fn scenario_project_get(
        &self,
        Parameters(req): Parameters<ProjectGetRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "scenario_project_get", async {
            let now = chrono::Utc::now();
            let projects_guard = self.loaded_projects()?;
            let project = projects_guard
                .get(&req.project_id)
                .cloned()
                .ok_or_else(|| {
                    McpToolError::not_found(format!(
                        "scenario project '{}' not found",
                        req.project_id
                    ))
                })?;
            let project_changes = projects_guard.changes();
            drop(projects_guard);

            let forecasts_guard = self.loaded_forecasts()?;
            let mut forecasts: Vec<&types::StoredForecastRecord> = forecasts_guard
                .values()
                .filter(|f| f.subject == project.subject)
                .collect();
            forecasts.sort_by(|a, b| {
                (a.resolution_at(), &a.event_id, &a.forecast_id).cmp(&(
                    b.resolution_at(),
                    &b.event_id,
                    &b.forecast_id,
                ))
            });
            let forecasts_json: Vec<ProjectForecastWire> = forecasts
                .into_iter()
                .map(|r| forecast_entry_wire(r, now))
                .collect();

            let subject_store = forecasts_guard.filtered_by_subject(&project.subject);
            let calibration = match superforecast::compute_calibration_curve(&subject_store) {
                Ok(c) => Some(ProjectCalibrationWire {
                    total_forecasts: c.total_forecasts,
                    resolved_forecasts: c.resolved_forecasts,
                    unscored_resolved_forecasts: c.unscored_resolved_forecasts,
                    overall_brier: c.overall_brier,
                    signed_probability_error: c.signed_probability_error,
                    signed_probability_error_sample_count: c.signed_probability_error_sample_count,
                    signed_probability_error_qualifying_bins: c
                        .signed_probability_error_qualifying_bins,
                    signed_probability_error_bin_min_count:
                        types::SIGNED_PROBABILITY_ERROR_MIN_BIN_COUNT,
                    evidence_status: if c.signed_probability_error.is_some() {
                        "descriptive_only"
                    } else {
                        "insufficient"
                    }
                    .to_string(),
                }),
                Err(ScenarioError::NoForecastData) => None,
                Err(error) => return Err(map_scenario_error(error)),
            };
            let changes = project_changes.saturating_add(forecasts_guard.changes());
            drop(forecasts_guard);

            let approximation_note = project
                .last_tree
                .as_ref()
                .and_then(legacy_approximation_note);
            let tree_json = project
                .last_tree
                .as_ref()
                .map(|tree| tree_wire(tree, approximation_note))
                .transpose()?;
            let framing_document = project
                .framing_document
                .as_ref()
                .map(serde_json::to_value)
                .transpose()
                .map_err(|error| {
                    McpToolError::internal(format!(
                        "framing_document serialization failed: {error}"
                    ))
                })?;
            let indicators = project
                .indicators
                .iter()
                .map(serde_json::to_value)
                .collect::<Result<Vec<_>, _>>()
                .map_err(|error| {
                    McpToolError::internal(format!("indicators serialization failed: {error}"))
                })?;
            let update_history = project
                .update_history
                .iter()
                .map(serde_json::to_value)
                .collect::<Result<Vec<_>, _>>()
                .map_err(|error| {
                    McpToolError::internal(format!("update_history serialization failed: {error}"))
                })?;

            wire_value(ProjectDetailWire {
                project_id: project.project_id,
                subject: project.subject,
                framing_document,
                last_tree: tree_json,
                last_tree_at: project.last_tree_at.map(|t| t.to_rfc3339()),
                linked_board_id: project.linked_board_id,
                linked_goal_id: project.linked_goal_id,
                indicators,
                update_history,
                forecasts: forecasts_json,
                calibration,
                created_at: project.created_at.to_string(),
                updated_at: project.updated_at.to_string(),
                changes,
                provenance: provenance("scenario_project_get", serde_json::Map::new()),
            })
        })
        .await
    }

    /// List stored scenario forecasts with exact resolution cutoffs and overdue
    /// flags, optionally filtered by subject or project_id.
    #[tool(
        description = "List stored scenario forecasts with resolution_at UTC cutoffs, declared_at timestamps, outcomes, and overdue flags. Filter by optional subject or project_id, and optionally exclude already-resolved forecasts."
    )]
    pub async fn scenario_forecast_list(
        &self,
        Parameters(req): Parameters<ScenarioForecastListRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "scenario_forecast_list", async {
            if req.subject.is_some() && req.project_id.is_some() {
                return Err(McpToolError::invalid_argument(
                    "supply at most one of 'subject' or 'project_id', not both",
                ));
            }
            let subject_filter = if let Some(pid) = req.project_id.as_deref() {
                let projects = self.loaded_projects()?;
                let project = projects.get(pid).ok_or_else(|| {
                    McpToolError::not_found(format!("scenario project '{pid}' not found"))
                })?;
                Some(project.subject.clone())
            } else {
                req.subject.clone()
            };
            let include_resolved = req.include_resolved.unwrap_or(true);
            let now = chrono::Utc::now();

            let store = self.loaded_forecasts()?;
            let mut records: Vec<&types::StoredForecastRecord> = store
                .values()
                .filter(|r| {
                    subject_filter
                        .as_deref()
                        .is_none_or(|subject| r.subject == subject)
                })
                .filter(|r| include_resolved || r.outcome.is_none())
                .collect();
            records.sort_by(|a, b| {
                (a.resolution_at(), &a.event_id, &a.forecast_id).cmp(&(
                    b.resolution_at(),
                    &b.event_id,
                    &b.forecast_id,
                ))
            });

            let entries: Vec<ProjectForecastWire> = records
                .into_iter()
                .map(|r| forecast_entry_wire(r, now))
                .collect();

            drop(store);
            Ok(serde_json::json!({
                "forecasts": entries,
                "total": entries.len(),
                "changes": self.change_counter(),
                "provenance": provenance("scenario_forecast_list", serde_json::Map::new()),
            }))
        })
        .await
    }

    /// Update linked board/goal ids and early-warning signposts on an existing
    /// scenario project.
    #[tool(
        description = "Update an existing scenario project's linked kata-kanban board id, linked canonical goal id, and/or early-warning signpost watchlist. Unknown project_id is refused as not_found."
    )]
    pub async fn scenario_project_update(
        &self,
        Parameters(req): Parameters<ProjectUpdateRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "scenario_project_update", async {
            if let Some(indicators) = &req.indicators {
                let mut seen = std::collections::HashSet::new();
                for ind in indicators {
                    if ind.id.trim().is_empty() {
                        return Err(McpToolError::invalid_argument(
                            "indicator id must be non-empty",
                        ));
                    }
                    if ind.label.trim().is_empty() {
                        return Err(McpToolError::invalid_argument(format!(
                            "indicator '{}' label must be non-empty",
                            ind.id
                        )));
                    }
                    if !seen.insert(ind.id.clone()) {
                        return Err(McpToolError::invalid_argument(format!(
                            "duplicate indicator id '{}'",
                            ind.id
                        )));
                    }
                    if let Some(trigger) = &ind.trigger {
                        for (field, value) in [
                            ("measure", trigger.measure.as_str()),
                            ("threshold", trigger.threshold.as_str()),
                            ("review_at", trigger.review_at.as_str()),
                            ("owner", trigger.owner.as_str()),
                            ("action", trigger.action.as_str()),
                        ] {
                            if value.trim().is_empty() {
                                return Err(McpToolError::invalid_argument(format!(
                                    "indicator '{}' trigger {field} must be non-empty",
                                    ind.id
                                )));
                            }
                        }
                        if chrono::DateTime::parse_from_rfc3339(&trigger.review_at).is_err() {
                            return Err(McpToolError::invalid_argument(format!(
                                "indicator '{}' trigger review_at must be RFC 3339",
                                ind.id
                            )));
                        }
                    }
                    if let Some(evidence) = &ind.evidence {
                        for (field, value) in [
                            (
                                "discriminating_observation",
                                evidence.discriminating_observation.as_str(),
                            ),
                            ("residual_risk", evidence.residual_risk.as_str()),
                        ] {
                            if value.trim().is_empty() {
                                return Err(McpToolError::invalid_argument(format!(
                                    "indicator '{}' evidence {field} must be non-empty",
                                    ind.id
                                )));
                            }
                        }
                        if evidence.source_refs.is_empty() {
                            return Err(McpToolError::invalid_argument(format!(
                                "indicator '{}' evidence source_refs must be non-empty",
                                ind.id
                            )));
                        }
                        for source_ref in &evidence.source_refs {
                            if source_ref.trim().is_empty() {
                                return Err(McpToolError::invalid_argument(format!(
                                    "indicator '{}' evidence source_refs must contain only non-empty references",
                                    ind.id
                                )));
                            }
                        }
                    }
                }
            }

            let today = chrono::Utc::now().date_naive();
            let mut store = self.loaded_projects()?;
            let mut project = store.get(&req.project_id).cloned().ok_or_else(|| {
                McpToolError::not_found(format!("scenario project '{}' not found", req.project_id))
            })?;

            if req.clear_linked_board.unwrap_or(false) {
                project.linked_board_id = None;
            } else if let Some(board_id) = req.linked_board_id {
                let trimmed = board_id.trim();
                if trimmed.is_empty() {
                    return Err(McpToolError::invalid_argument(
                        "linked_board_id must be non-empty (use clear_linked_board to clear)",
                    ));
                }
                project.linked_board_id = Some(trimmed.to_owned());
            }

            if req.clear_linked_goal.unwrap_or(false) {
                project.linked_goal_id = None;
            } else if let Some(goal_id) = req.linked_goal_id {
                let trimmed = goal_id.trim();
                if trimmed.is_empty() {
                    return Err(McpToolError::invalid_argument(
                        "linked_goal_id must be non-empty (use clear_linked_goal to clear)",
                    ));
                }
                project.linked_goal_id = Some(trimmed.to_owned());
            }

            if let Some(indicators) = req.indicators {
                project.indicators = indicators;
            }
            if req.clear_tree.unwrap_or(false) {
                project.last_tree = None;
                project.last_tree_at = None;
            }
            project.updated_at = today;

            let response = serde_json::json!({
                "project_id": project.project_id,
                "linked_board_id": project.linked_board_id,
                "linked_goal_id": project.linked_goal_id,
                "indicators": project.indicators,
                "has_tree": project.last_tree.is_some(),
                "updated_at": project.updated_at.to_string(),
                "persisted": true,
            });
            store.upsert(project).map_err(|error| {
                McpToolError::internal(format!("project persistence failed: {error}"))
            })?;
            drop(store);

            let mut out = response;
            if let Some(obj) = out.as_object_mut() {
                obj.insert("changes".into(), self.change_counter().into());
                obj.insert(
                    "provenance".into(),
                    provenance("scenario_project_update", serde_json::Map::new()),
                );
            }
            Ok(out)
        })
        .await
    }

    /// Delete a scenario project from `ProjectStore` while preserving the
    /// append-only `ForecastStore` calibration audit trail.
    #[tool(
        description = "Delete a scenario project from ProjectStore. Unknown project_id is refused as not_found. Append-only ForecastStore records for the project's subject are preserved intact for calibration honesty and their count is reported in retained_forecasts."
    )]
    pub async fn scenario_project_delete(
        &self,
        Parameters(req): Parameters<ProjectDeleteRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "scenario_project_delete", async {
            drop(self.loaded_forecasts()?);
            let mut store = self.loaded_projects()?;
            let removed = store
                .remove(&req.project_id)
                .map_err(|error| {
                    McpToolError::internal(format!("project deletion failed: {error}"))
                })?
                .ok_or_else(|| {
                    McpToolError::not_found(format!(
                        "scenario project '{}' not found",
                        req.project_id
                    ))
                })?;
            let project_changes = store.changes();
            drop(store);

            let forecasts = self.lock_forecasts();
            require_loaded(forecasts.load_error())?;
            let retained_forecasts = forecasts
                .values()
                .filter(|f| f.subject == removed.subject)
                .count();
            let changes = project_changes.saturating_add(forecasts.changes());
            drop(forecasts);

            Ok(serde_json::json!({
                "project_id": removed.project_id,
                "subject": removed.subject,
                "deleted": true,
                "retained_forecasts": retained_forecasts,
                "changes": changes,
                "provenance": provenance("scenario_project_delete", serde_json::Map::new()),
            }))
        })
        .await
    }
}
