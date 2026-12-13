use super::*;
use crate::model::{EventNodeView, EventTreeView};
use workspace::item::SerializableItem;

#[derive(Clone)]
struct FakeInvoker {
    calls: Arc<std::sync::Mutex<Vec<(String, String, serde_json::Value)>>>,
    response: Arc<std::sync::Mutex<Result<String, hkask_tool_invoker::InvokeError>>>,
    fail_followups: bool,
}

impl FakeInvoker {
    fn new(response: Result<String, hkask_tool_invoker::InvokeError>) -> Self {
        Self {
            calls: Arc::new(std::sync::Mutex::new(Vec::new())),
            response: Arc::new(std::sync::Mutex::new(response)),
            fail_followups: false,
        }
    }

    fn success() -> Self {
        Self::new(Ok(serde_json::json!({"content": {}}).to_string()))
    }

    fn success_with_failed_followups() -> Self {
        Self {
            fail_followups: true,
            ..Self::success()
        }
    }
}

impl hkask_tool_invoker::ToolInvoker for FakeInvoker {
    fn invoke_tool(
        &self,
        server: &str,
        tool: &str,
        args: serde_json::Value,
    ) -> Task<Result<String, hkask_tool_invoker::InvokeError>> {
        self.calls
            .lock()
            .expect("calls")
            .push((server.to_string(), tool.to_string(), args));
        if self.fail_followups && (tool == PROJECT_LIST_TOOL || tool == PROJECT_GET_TOOL) {
            return Task::ready(Ok(serde_json::json!({
                "error": "follow-up refresh disabled in closure test",
                "kind": "unavailable"
            })
            .to_string()));
        }
        Task::ready(self.response.lock().expect("response").clone())
    }
}

struct QueuedInvoker {
    responses: Arc<
        std::sync::Mutex<
            std::collections::VecDeque<Result<String, hkask_tool_invoker::InvokeError>>,
        >,
    >,
}

impl hkask_tool_invoker::ToolInvoker for QueuedInvoker {
    fn invoke_tool(
        &self,
        _server: &str,
        _tool: &str,
        _args: serde_json::Value,
    ) -> Task<Result<String, hkask_tool_invoker::InvokeError>> {
        let response = self
            .responses
            .lock()
            .expect("responses")
            .pop_front()
            .expect("one queued response per invocation");
        Task::ready(response)
    }
}

/// An invoker that returns pre-built tasks, so a test decides exactly when
/// each response lands — including an older request landing after a newer one.
struct QueuedTaskInvoker {
    tasks: Arc<
        std::sync::Mutex<
            std::collections::VecDeque<Task<Result<String, hkask_tool_invoker::InvokeError>>>,
        >,
    >,
}

impl QueuedTaskInvoker {
    fn new(tasks: Vec<Task<Result<String, hkask_tool_invoker::InvokeError>>>) -> Self {
        Self {
            tasks: Arc::new(std::sync::Mutex::new(tasks.into())),
        }
    }
}

impl hkask_tool_invoker::ToolInvoker for QueuedTaskInvoker {
    fn invoke_tool(
        &self,
        _server: &str,
        _tool: &str,
        _args: serde_json::Value,
    ) -> Task<Result<String, hkask_tool_invoker::InvokeError>> {
        self.tasks
            .lock()
            .expect("tasks")
            .pop_front()
            .expect("one queued task per invocation")
    }
}

fn project_list_response(projects: &[(&str, &str)], changes: u64) -> String {
    let projects: Vec<_> = projects
        .iter()
        .map(|(id, subject)| serde_json::json!({ "project_id": id, "subject": subject }))
        .collect();
    serde_json::json!({
        "content": { "projects": projects, "changes": changes, "store_errors": [] }
    })
    .to_string()
}

fn tool_error(message: &str) -> String {
    serde_json::json!({ "error": message, "kind": "unavailable" }).to_string()
}

fn test_panel(cx: &mut Context<ScenariosPanel>) -> ScenariosPanel {
    let weak = cx.weak_entity();
    let thread_picker = hkask_steer::steering_thread_picker(&weak, cx);
    ScenariosPanel {
        projects: Vec::new(),
        selected_project_id: None,
        selection_generation: hkask_panel_ui::RequestGeneration::new(),
        project_list_generation: hkask_panel_ui::RequestGeneration::new(),
        mutation_generation: hkask_panel_ui::RequestGeneration::new(),
        evidence_generation: hkask_panel_ui::RequestGeneration::new(),
        detail: None,
        linked_tasks: Vec::new(),
        drifts: Vec::new(),
        last_changes: None,
        store_errors: Vec::new(),
        fetch_error: None,
        mutation_error: None,
        status_notice: None,
        active_view: ScenarioViewKind::EventTree,
        selected_event_id: None,
        graph_widget: None,
        last_tree_fingerprint: None,
        active_form: None,
        submitting: false,
        charter_expanded: true,
        project_picker_handle: PopoverMenuHandle::default(),
        steer: SteerSurface::new(),
        thread_picker,
        split: hkask_steer::VerticalSplitState::default(),
        project: None,
        fs: None,
        workspace_handle: None,
        focus_handle: cx.focus_handle(),
        _refresh_task: Task::ready(()),
    }
}

fn add_test_panel(
    cx: &mut gpui::TestAppContext,
) -> (Entity<ScenariosPanel>, &mut gpui::VisualTestContext) {
    init_test_globals(cx);
    let window = cx.add_window(|_, _| gpui::EmptyView);
    let cx = gpui::VisualTestContext::from_window(*window, cx).into_mut();
    let panel = cx.new(|cx| test_panel(cx));
    (panel, cx)
}

fn install_invoker(
    invoker: impl hkask_tool_invoker::ToolInvoker + 'static,
) -> hkask_tool_invoker::ScopedToolInvoker {
    hkask_tool_invoker::ScopedToolInvoker::install(Some(Arc::new(invoker)))
}

fn init_test_globals(cx: &mut gpui::TestAppContext) {
    cx.update(|cx| {
        if !cx.has_global::<settings::SettingsStore>() {
            settings::init(cx);
        }
        cx.set_global(db::AppDatabase::test_new());
        if !cx.has_global::<theme::GlobalTheme>() {
            theme_settings::init(theme::LoadThemes::JustBase, cx);
        }
        editor::init(cx);
    });
}

fn sample_indicator() -> IndicatorView {
    IndicatorView {
        id: "indicator-1".into(),
        label: "Signpost".into(),
        target_event_id: None,
        status: "watching".into(),
        note: None,
    }
}

fn sample_detail() -> ProjectDetail {
    ProjectDetail {
        project_id: "P1".into(),
        subject: "Subject".into(),
        framing_document: None,
        last_tree: Some(EventTreeView {
            subject: "Subject".into(),
            time_horizon: "strategic".into(),
            scenario_type: "strategic_decision".into(),
            event_count: 1,
            joint_probability: 0.5,
            root_ids: vec!["e1".into()],
            topo_order: vec!["e1".into()],
            approximation_note: None,
            nodes: vec![EventNodeView {
                id: "e1".into(),
                name: "Event".into(),
                question: "Question?".into(),
                deadline: "2027-01-01".into(),
                time_horizon: "strategic".into(),
                scenario_type: "strategic_decision".into(),
                subject: "Subject".into(),
                probability: 0.5,
                marginal_probability: 0.5,
                certainty_distance: 0.0,
                certainty_tier: "proximate".into(),
                basis: None,
                depends_on: Vec::new(),
                sub_questions: Vec::new(),
                base_rate: None,
                reference_class: None,
                update_count: 0,
            }],
        }),
        last_tree_at: None,
        linked_board_id: None,
        linked_goal_id: None,
        indicators: vec![sample_indicator()],
        update_history: Vec::new(),
        forecasts: Vec::new(),
        calibration: None,
        created_at: String::new(),
        updated_at: String::new(),
        changes: 0,
    }
}

#[test]
fn serializable_item_registration_is_pinned() {
    assert_eq!(
        ScenariosPanel::serialized_item_kind(),
        "ScenariosPanel",
        "the serialized kind string is the dock persistence identity"
    );
    let source = include_str!("scenarios_panel.rs");
    assert!(
        source.contains("register_serializable_item::<ScenariosPanel>(cx)"),
        "scenarios_panel::init must register the serializable item — dock persistence depends on it"
    );
}

#[test]
fn active_project_clause_is_byte_identical() {
    assert_eq!(active_project_clause(None, None), "");
    assert_eq!(active_project_clause(None, Some("ignored")), "");
    assert_eq!(
        active_project_clause(Some("ACME"), None),
        "\nThe active scenario project is `ACME`."
    );
    assert_eq!(
        active_project_clause(Some("ACME"), Some("   ")),
        "\nThe active scenario project is `ACME`."
    );
    assert_eq!(
        active_project_clause(Some("ACME"), Some("Will ACME ship v2?")),
        "\nThe active scenario project is `ACME` — focal question: \"Will ACME ship v2?\"."
    );
}

#[test]
fn steer_prompt_advertises_only_known_scenario_tools() {
    // verify_tool_advertisement panics in debug builds on any unknown tool name.
    let prompt = steer_system_prompt(Some("ACME"), Some("Will ACME ship v2?"));
    assert!(prompt.contains("scenario_project_list"));
    assert!(prompt.contains("scenario_project_get"));
    assert!(prompt.contains("scenario_declare"));
    assert!(prompt.contains("scenario_score"));
    assert!(prompt.contains("ACME"));
    // The name promises containment, not mere presence: every tool the
    // prompt advertises under the advertised prefixes must exist in the
    // server's TOOL_NAMES (same check the kanban/nostr panels run).
    const PREFIXES: &[&str] = &["scenario_", "forecast_", "market_", "mcda_"];
    let advertised = hkask_steer::advertised_tool_names(&prompt, PREFIXES);
    assert!(
        !advertised.is_empty(),
        "the prompt must advertise tools for this check to mean anything"
    );
    for name in advertised {
        assert!(
            hkask_ipc_wire::scenarios_wire::SCENARIOS_TOOL_NAMES.contains(&name.as_str()),
            "the prompt advertises `{name}`, which is not in the server's TOOL_NAMES"
        );
    }
}

/// The compact panel context must not claim the full MCP tool surface.
#[test]
fn steer_compact_prompt_omits_the_full_tool_surface_claim() {
    let compact = steer_compact_prompt(Some("ACME"), Some("Will ACME ship v2?"));
    assert!(compact.contains("compact profile exposes"));
    assert!(compact.contains("ACME"));
    assert!(!compact.contains("full MCP"));
    assert!(
        hkask_steer::advertised_tool_names(
            &compact,
            &["scenario_", "forecast_", "market_", "mcda_"],
        )
        .is_empty(),
        "the compact panel context must not advertise scenario tools"
    );
}

/// F012: detail and linked-board responses are applicable only when the
/// selection generation (and, for linked tasks, the linked board) still
/// matches the request.
#[test]
fn async_response_guards_reject_stale_selection_and_board() {
    assert!(hkask_panel_ui::response_is_current("P1", 2, Some("P1"), 2));
    assert!(!hkask_panel_ui::response_is_current("P1", 2, Some("P2"), 2));
    assert!(!hkask_panel_ui::response_is_current("P1", 2, Some("P1"), 3));
    assert!(!hkask_panel_ui::response_is_current("P1", 2, None, 2));

    assert!(hkask_panel_ui::response_is_current("b1", 2, Some("b1"), 2));
    assert!(!hkask_panel_ui::response_is_current("b1", 2, Some("b1"), 3));
    assert!(!hkask_panel_ui::response_is_current("b1", 2, Some("b2"), 2));
    assert!(!hkask_panel_ui::response_is_current("b1", 2, None, 2));
}

#[gpui::test]
async fn edit_charter_preserves_unedited_framing_fields(cx: &mut gpui::TestAppContext) {
    let fake = FakeInvoker::success();
    let calls = Arc::clone(&fake.calls);
    let _guard = install_invoker(fake);
    let (panel, cx) = add_test_panel(cx);
    panel.update(cx, |panel, _cx| {
        let mut detail = sample_detail();
        detail.framing_document = Some(crate::model::FramingDocumentView {
            focal_question: "Original question".into(),
            decision_at_stake: "Original decision".into(),
            time_horizon: "strategic".into(),
            action_deadline: Some("2027-01-01".into()),
            in_scope: vec!["product demand".into()],
            out_of_scope: vec!["acquisitions".into()],
            stakeholders: vec![crate::model::FramingStakeholderView {
                role: "operator".into(),
                primary_concern: "reliable delivery".into(),
                likely_blind_spots: vec!["supply constraints".into()],
                include_as_persona: true,
            }],
            use_case: "contingency_planning".into(),
            success_criteria: vec!["A decision can be made".into()],
            constraints: vec!["No new spend".into()],
            surfaced_assumptions: vec!["Demand persists".into()],
            exploration_prompts: vec!["What changes the decision?".into()],
        });
        panel.detail = Some(detail);
    });
    cx.update(|window, cx| {
        panel.update(cx, |panel, cx| {
            panel.open_edit_charter_form(window, cx);
            panel.submit_edit_charter_form(window, cx);
        });
    });
    cx.run_until_parked();

    let calls = calls.lock().expect("calls");
    let frame_call = calls
        .iter()
        .find(|(_, tool, _)| tool == FRAME_DOCUMENT_TOOL)
        .expect("charter mutation");
    let answers = &frame_call.2["answers"];
    assert_eq!(answers["in_scope"], serde_json::json!(["product demand"]));
    assert_eq!(answers["out_of_scope"], serde_json::json!(["acquisitions"]));
    assert_eq!(answers["stakeholders"][0]["role"], "operator");
    assert_eq!(
        answers["stakeholders"][0]["primary_concern"],
        "reliable delivery"
    );
    assert_eq!(
        answers["stakeholders"][0]["likely_blind_spots"],
        serde_json::json!(["supply constraints"])
    );
    assert_eq!(answers["stakeholders"][0]["include_as_persona"], true);
    assert_eq!(answers["use_case"], "contingency_planning");
    assert_eq!(
        answers["success_criteria"],
        serde_json::json!(["A decision can be made"])
    );
    assert_eq!(answers["constraints"], serde_json::json!(["No new spend"]));
    assert_eq!(
        answers["surfaced_assumptions"],
        serde_json::json!(["Demand persists"])
    );
    assert_eq!(
        answers["exploration_prompts"],
        serde_json::json!(["What changes the decision?"])
    );
}

#[gpui::test]
async fn create_project_notice_uses_server_operation(cx: &mut gpui::TestAppContext) {
    let fake = FakeInvoker::new(Ok(serde_json::json!({
        "content": { "operation": "updated", "project_id": "P1" }
    })
    .to_string()));
    let _guard = install_invoker(fake);
    let (panel, cx) = add_test_panel(cx);
    cx.update(|window, cx| {
        panel.update(cx, |panel, cx| {
            panel.active_form = Some(ActiveScenarioForm::CreateProject {
                subject_editor: single_line_editor("subject", Some("P1"), window, cx),
                focal_question_editor: single_line_editor(
                    "question",
                    Some("Will it ship?"),
                    window,
                    cx,
                ),
                decision_editor: single_line_editor("decision", Some("Fund it"), window, cx),
                horizon_editor: single_line_editor("horizon", Some("strategic"), window, cx),
                action_deadline_editor: single_line_editor("deadline", None, window, cx),
            });
            panel.submit_create_project_form(window, cx);
        });
    });
    cx.run_until_parked();

    panel.read_with(cx, |panel, _| {
        assert_eq!(
            panel.status_notice.as_deref(),
            Some("Updated scenario project 'P1'.")
        );
    });
}

#[test]
fn mutation_dispatch_invalidates_steer_on_success() {
    let source = include_str!("scenarios_panel.rs");
    let dispatch = source
        .split("fn dispatch_mutation_with_response")
        .nth(1)
        .expect("response-aware mutation dispatcher");
    let success = dispatch
        .split("on_success(panel, cx, &raw);")
        .next()
        .expect("success callback");
    assert!(
        success.contains("panel.steer.invalidate();"),
        "a successful mutation must drop the cached Steer context before feedback"
    );
}

#[gpui::test]
async fn dispatch_mutation_success_applies_closure_and_clears_submitting(
    cx: &mut gpui::TestAppContext,
) {
    let fake = FakeInvoker::success();
    let calls = Arc::clone(&fake.calls);
    let _guard = install_invoker(fake);
    let (panel, cx) = add_test_panel(cx);
    panel.update(cx, |panel, cx| {
        panel.submitting = true;
        panel.mutation_error = Some("old".into());
        panel.dispatch_mutation(
            cx,
            PROJECT_UPDATE_TOOL,
            serde_json::json!({"project_id": "P1"}),
            "Test failed",
            |panel, _cx| {
                panel.status_notice = Some("done".into());
                panel.active_form = None;
                panel.last_changes = None;
            },
        );
    });
    cx.run_until_parked();

    panel.read_with(cx, |panel, _| {
        assert!(!panel.submitting);
        assert_eq!(panel.mutation_error, None);
        assert_eq!(panel.status_notice.as_deref(), Some("done"));
        assert!(panel.active_form.is_none());
        assert_eq!(panel.last_changes, None);
    });
    let calls = calls.lock().expect("calls");
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].0, SCENARIOS_SERVER);
    assert_eq!(calls[0].1, PROJECT_UPDATE_TOOL);
    assert_eq!(calls[0].2["project_id"], "P1");
}

#[gpui::test]
async fn dispatch_mutation_tool_error_uses_typed_message(cx: &mut gpui::TestAppContext) {
    let fake = FakeInvoker::new(Ok(serde_json::json!({
        "error": "boom",
        "kind": "unavailable"
    })
    .to_string()));
    let _guard = install_invoker(fake);
    let (panel, cx) = add_test_panel(cx);
    panel.update(cx, |panel, cx| {
        panel.submitting = true;
        panel.dispatch_mutation(
            cx,
            PROJECT_UPDATE_TOOL,
            serde_json::json!({}),
            "Test failed",
            |panel, _cx| panel.status_notice = Some("must not run".into()),
        );
    });
    cx.run_until_parked();

    panel.read_with(cx, |panel, _| {
        assert!(!panel.submitting);
        assert_eq!(panel.mutation_error.as_deref(), Some("boom"));
        assert_eq!(panel.status_notice, None);
    });
}

#[gpui::test]
async fn dispatch_mutation_transport_error_uses_prefix(cx: &mut gpui::TestAppContext) {
    let fake = FakeInvoker::new(Err(hkask_tool_invoker::InvokeError::Unavailable(
        "down".into(),
    )));
    let _guard = install_invoker(fake);
    let (panel, cx) = add_test_panel(cx);
    panel.update(cx, |panel, cx| {
        panel.submitting = true;
        panel.dispatch_mutation(
            cx,
            PROJECT_UPDATE_TOOL,
            serde_json::json!({}),
            "Test failed",
            |panel, _cx| panel.status_notice = Some("must not run".into()),
        );
    });
    cx.run_until_parked();

    panel.read_with(cx, |panel, _| {
        assert!(!panel.submitting);
        assert_eq!(panel.mutation_error.as_deref(), Some("Test failed: down"));
        assert_eq!(panel.status_notice, None);
    });
}

#[gpui::test]
async fn dispatch_mutation_ignores_a_stale_error_response(cx: &mut gpui::TestAppContext) {
    let responses = Arc::new(std::sync::Mutex::new(std::collections::VecDeque::from([
        Err(hkask_tool_invoker::InvokeError::Unavailable("down".into())),
        Ok(serde_json::json!({"content": {}}).to_string()),
    ])));
    let _guard = install_invoker(QueuedInvoker { responses });
    let (panel, cx) = add_test_panel(cx);
    panel.update(cx, |panel, cx| {
        panel.dispatch_mutation(
            cx,
            PROJECT_UPDATE_TOOL,
            serde_json::json!({"project_id": "P1"}),
            "First failed",
            |panel, _cx| {
                panel.last_changes = Some(1);
            },
        );
        panel.dispatch_mutation(
            cx,
            PROJECT_UPDATE_TOOL,
            serde_json::json!({"project_id": "P2"}),
            "Second failed",
            |panel, _cx| {
                panel.status_notice = Some("second".into());
            },
        );
    });
    cx.run_until_parked();

    panel.read_with(cx, |panel, _| {
        assert!(!panel.submitting);
        assert_eq!(panel.status_notice.as_deref(), Some("second"));
        assert_eq!(panel.mutation_error, None);
        assert_eq!(panel.last_changes, None);
    });
}

#[gpui::test]
async fn dispatch_mutation_ignores_a_stale_success_response(cx: &mut gpui::TestAppContext) {
    let responses = Arc::new(std::sync::Mutex::new(std::collections::VecDeque::from([
        Ok(serde_json::json!({"content": {}}).to_string()),
        Ok(serde_json::json!({"content": {}}).to_string()),
    ])));
    let _guard = install_invoker(QueuedInvoker { responses });
    let (panel, cx) = add_test_panel(cx);
    panel.update(cx, |panel, cx| {
        panel.dispatch_mutation(
            cx,
            PROJECT_UPDATE_TOOL,
            serde_json::json!({"project_id": "P1"}),
            "First failed",
            |panel, _cx| {
                panel.last_changes = Some(1);
                panel.status_notice = Some("first".into());
            },
        );
        panel.dispatch_mutation(
            cx,
            PROJECT_UPDATE_TOOL,
            serde_json::json!({"project_id": "P2"}),
            "Second failed",
            |panel, _cx| {
                panel.status_notice = Some("second".into());
            },
        );
    });
    cx.run_until_parked();

    panel.read_with(cx, |panel, _| {
        assert!(!panel.submitting);
        assert_eq!(panel.status_notice.as_deref(), Some("second"));
        assert_eq!(panel.mutation_error, None);
        assert_eq!(panel.last_changes, None);
    });
}

#[gpui::test]
async fn dispatch_mutation_without_invoker_is_a_noop(cx: &mut gpui::TestAppContext) {
    let _guard = install_invoker(FakeInvoker::success());
    hkask_tool_invoker::set_tool_invoker(None);
    let (panel, cx) = add_test_panel(cx);
    panel.update(cx, |panel, cx| {
        panel.dispatch_mutation(
            cx,
            PROJECT_UPDATE_TOOL,
            serde_json::json!({}),
            "Test failed",
            |panel, _cx| panel.status_notice = Some("must not run".into()),
        );
    });
    cx.run_until_parked();

    panel.read_with(cx, |panel, _| {
        assert!(!panel.submitting);
        assert_eq!(panel.mutation_error, None);
        assert_eq!(panel.status_notice, None);
    });
}

#[gpui::test]
async fn mutation_success_closures_keep_their_distinct_effects(cx: &mut gpui::TestAppContext) {
    let _guard = install_invoker(FakeInvoker::success_with_failed_followups());
    let (panel, cx) = add_test_panel(cx);

    // delete project: clears last_changes and names the project.
    panel.update(cx, |panel, _cx| {
        panel.last_changes = Some(7);
        panel.active_form = Some(ActiveScenarioForm::ConfirmDeleteProject {
            project_id: "P1".into(),
            subject: "Subject".into(),
            forecast_count: 0,
        });
    });
    cx.update(|window, cx| {
        panel.update(cx, |panel, cx| {
            panel.submit_delete_project(window, cx);
        });
    });
    cx.run_until_parked();
    panel.read_with(cx, |panel, _| {
        assert!(panel.active_form.is_none());
        assert_eq!(panel.last_changes, None);
        assert_eq!(
            panel.status_notice.as_deref(),
            Some("Deleted scenario project 'P1'.")
        );
    });

    // quantify: clears last_changes and uses the supplied notice.
    panel.update(cx, |panel, cx| {
        panel.last_changes = Some(8);
        panel.quantify_events(Vec::new(), "Quantified.".into(), cx);
    });
    cx.run_until_parked();
    panel.read_with(cx, |panel, _| {
        assert_eq!(panel.last_changes, None);
        assert_eq!(panel.status_notice.as_deref(), Some("Quantified."));
    });

    #[gpui::test]
    async fn delete_event_confirmation_refuses_a_different_project(cx: &mut gpui::TestAppContext) {
        let (panel, cx) = add_test_panel(cx);
        cx.update(|window, cx| {
            panel.update(cx, |panel, cx| {
                panel.detail = Some(sample_detail());
                panel.active_form = Some(ActiveScenarioForm::ConfirmDeleteEvent {
                    project_id: "P2".into(),
                    event_id: "e1".into(),
                    event_name: "Event".into(),
                    dependent_children: Vec::new(),
                    is_last_event: true,
                });
                panel.submit_delete_event(window, cx);
            });
        });
        panel.read_with(cx, |panel, _| {
            assert!(panel.active_form.is_none());
            assert!(
                panel
                    .mutation_error
                    .as_deref()
                    .is_some_and(|error| error.contains("project changed")),
                "the refusal must be visible: {:?}",
                panel.mutation_error
            );
        });
    }

    // final-event clear tree: intentionally does not touch last_changes.
    cx.update(|window, cx| {
        panel.update(cx, |panel, cx| {
            panel.detail = Some(sample_detail());
            panel.last_changes = Some(9);
            panel.active_form = Some(ActiveScenarioForm::ConfirmDeleteEvent {
                project_id: "P1".into(),
                event_id: "e1".into(),
                event_name: "Event".into(),
                dependent_children: Vec::new(),
                is_last_event: true,
            });
            panel.submit_delete_event(window, cx);
        });
    });
    cx.run_until_parked();
    panel.read_with(cx, |panel, _| {
        assert!(panel.active_form.is_none());
        assert_eq!(panel.last_changes, Some(9));
        assert_eq!(
            panel.status_notice.as_deref(),
            Some("Deleted final event 'e1'.")
        );
    });

    // indicators: conditional form close and detail refresh.
    panel.update(cx, |panel, cx| {
        panel.active_form = Some(ActiveScenarioForm::ConfirmDeleteProject {
            project_id: "P1".into(),
            subject: "Subject".into(),
            forecast_count: 0,
        });
        panel.persist_indicators("P1".into(), vec![sample_indicator()], true, cx);
    });
    cx.run_until_parked();
    panel.read_with(cx, |panel, _| {
        assert!(panel.active_form.is_none());
        assert_eq!(panel.status_notice.as_deref(), Some("Signposts updated."));
    });

    // link board: exact notice and form close.
    cx.update(|window, cx| {
        panel.update(cx, |panel, cx| {
            panel.selected_project_id = Some("P1".into());
            panel.active_form = Some(ActiveScenarioForm::LinkBoard {
                board_id_editor: single_line_editor("board", Some("B1"), window, cx),
            });
        });
    });
    cx.update(|window, cx| {
        panel.update(cx, |panel, cx| {
            panel.submit_link_board_form(window, cx);
        });
    });
    cx.run_until_parked();
    panel.read_with(cx, |panel, _| {
        assert!(panel.active_form.is_none());
        assert_eq!(
            panel.status_notice.as_deref(),
            Some("Linked Kanban board updated.")
        );
    });

    // unlink board: exact notice.
    cx.update(|window, cx| {
        panel.update(cx, |panel, cx| {
            panel.selected_project_id = Some("P1".into());
            panel.clear_linked_board(window, cx);
        });
    });
    cx.run_until_parked();
    panel.read_with(cx, |panel, _| {
        assert!(panel.active_form.is_none());
        assert_eq!(
            panel.status_notice.as_deref(),
            Some("Kanban board unlinked.")
        );
    });
}

#[test]
fn dispatch_tool_literals_exist_in_wire_tool_lists() {
    // Every tool name this panel can dispatch must exist in the server's
    // published TOOL_NAMES — a server-side rename must fail compilation
    // of this test, not fail silently at runtime.
    const SCENARIO_TOOLS: &[&str] = &[
        PROJECT_LIST_TOOL,
        PROJECT_GET_TOOL,
        PROJECT_UPDATE_TOOL,
        PROJECT_DELETE_TOOL,
        FRAME_DOCUMENT_TOOL,
        QUANTIFY_TOOL,
        RECOMPUTE_POSTERIORS_TOOL,
        DECLARE_TOOL,
        SCORE_TOOL,
    ];
    for tool in SCENARIO_TOOLS {
        assert!(
            hkask_ipc_wire::scenarios_wire::SCENARIOS_TOOL_NAMES.contains(tool),
            "dispatch literal `{tool}` is not in the scenarios server's TOOL_NAMES"
        );
    }
    for tool in [KANBAN_TASK_LIST_TOOL, KANBAN_TASK_CREATE_TOOL] {
        assert!(
            hkask_kata_kanban::wire::TOOL_NAMES.contains(&tool),
            "dispatch literal `{tool}` is not in the kata-kanban server's TOOL_NAMES"
        );
    }
}

/// expect: a slow project-list response cannot overwrite a newer list or
/// move the selection to a project the operator did not choose.
#[gpui::test]
async fn stale_project_list_response_does_not_replace_newer_selection(
    cx: &mut gpui::TestAppContext,
) {
    let (panel, cx) = add_test_panel(cx);
    let executor = cx.background_executor.clone();
    let (tx1, rx1) = futures::channel::oneshot::channel();
    let (tx2, rx2) = futures::channel::oneshot::channel();
    let (tx3, rx3) = futures::channel::oneshot::channel();
    let (tx4, rx4) = futures::channel::oneshot::channel();
    let _guard = install_invoker(QueuedTaskInvoker::new(vec![
        executor.spawn(async move { rx1.await.expect("tx1") }),
        executor.spawn(async move { rx2.await.expect("tx2") }),
        executor.spawn(async move { rx3.await.expect("tx3") }),
        executor.spawn(async move { rx4.await.expect("tx4") }),
    ]));
    panel.update(cx, |panel, _| {
        panel.selected_project_id = Some("P1".into());
        panel.detail = None;
        panel.last_changes = None;
    });

    panel.update(cx, |panel, cx| panel.fetch_projects(cx));
    panel.update(cx, |panel, cx| panel.fetch_projects(cx));
    tx2.send(Ok(project_list_response(&[("P1", "P1"), ("P2", "P2")], 2)))
        .unwrap();
    tx3.send(Ok(tool_error("skip"))).unwrap();
    cx.run_until_parked();
    tx1.send(Ok(project_list_response(&[("P2", "P2")], 1)))
        .unwrap();
    tx4.send(Ok(tool_error("skip"))).unwrap();
    cx.run_until_parked();

    panel.read_with(cx, |panel, _| {
        assert_eq!(panel.selected_project_id.as_deref(), Some("P1"));
        assert_eq!(
            panel
                .projects
                .iter()
                .map(|project| project.project_id.as_str())
                .collect::<Vec<_>>(),
            vec!["P1", "P2"]
        );
        assert_eq!(panel.last_changes, Some(2));
    });
}

/// expect: an older evidence-commit failure cannot overwrite the newer
/// commit's success status.
#[gpui::test]
async fn stale_evidence_commit_does_not_overwrite_newer_status(cx: &mut gpui::TestAppContext) {
    let (panel, cx) = add_test_panel(cx);
    let executor = cx.background_executor.clone();
    let (tx1, rx1) = futures::channel::oneshot::channel();
    let (tx2, rx2) = futures::channel::oneshot::channel();
    let (tx3, rx3) = futures::channel::oneshot::channel();
    let _guard = install_invoker(QueuedTaskInvoker::new(vec![
        executor.spawn(async move { rx1.await.expect("tx1") }),
        executor.spawn(async move { rx2.await.expect("tx2") }),
        executor.spawn(async move { rx3.await.expect("tx3") }),
    ]));
    panel.update(cx, |panel, _| {
        panel.selected_project_id = Some("P1".into());
        panel.detail = Some(sample_detail());
        panel.mutation_error = None;
        panel.status_notice = None;
    });
    let items = vec![EvidenceCommitItem {
        event_id: "e1".into(),
        kind: EvidenceKind::Hard(1.0),
    }];

    panel.update(cx, |panel, cx| {
        panel.commit_graph_evidence("P1", items.clone(), cx)
    });
    panel.update(cx, |panel, cx| panel.commit_graph_evidence("P1", items, cx));
    tx2.send(Ok(serde_json::json!({ "content": {} }).to_string()))
        .unwrap();
    tx3.send(Ok(tool_error("skip"))).unwrap();
    cx.run_until_parked();
    tx1.send(Ok(tool_error("first commit failed"))).unwrap();
    cx.run_until_parked();

    panel.read_with(cx, |panel, _| {
        assert_eq!(panel.mutation_error, None);
        assert_eq!(
            panel.status_notice.as_deref(),
            Some("Evidence update saved.")
        );
    });
}

/// expect: an evidence commit does not invalidate a concurrent
/// dispatch_mutation, whose submitting flag must still clear.
#[gpui::test]
async fn evidence_commit_does_not_strand_a_concurrent_mutation(cx: &mut gpui::TestAppContext) {
    let (panel, cx) = add_test_panel(cx);
    let executor = cx.background_executor.clone();
    let (tx1, rx1) = futures::channel::oneshot::channel();
    let (tx2, rx2) = futures::channel::oneshot::channel();
    let (tx3, rx3) = futures::channel::oneshot::channel();
    let _guard = install_invoker(QueuedTaskInvoker::new(vec![
        executor.spawn(async move { rx1.await.expect("tx1") }),
        executor.spawn(async move { rx2.await.expect("tx2") }),
        executor.spawn(async move { rx3.await.expect("tx3") }),
    ]));
    panel.update(cx, |panel, _| {
        panel.selected_project_id = Some("P1".into());
        panel.detail = Some(sample_detail());
        panel.mutation_error = None;
        panel.status_notice = None;
    });
    let items = vec![EvidenceCommitItem {
        event_id: "e1".into(),
        kind: EvidenceKind::Hard(1.0),
    }];

    panel.update(cx, |panel, cx| {
        panel.dispatch_mutation(
            cx,
            PROJECT_UPDATE_TOOL,
            serde_json::json!({}),
            "test mutation",
            |panel, _cx| {
                panel.status_notice = Some("dispatch done".into());
            },
        );
    });
    panel.update(cx, |panel, cx| panel.commit_graph_evidence("P1", items, cx));
    tx2.send(Ok(serde_json::json!({ "content": {} }).to_string()))
        .unwrap();
    tx3.send(Ok(tool_error("skip"))).unwrap();
    cx.run_until_parked();
    tx1.send(Ok(serde_json::json!({ "content": {} }).to_string()))
        .unwrap();
    cx.run_until_parked();

    panel.read_with(cx, |panel, _| {
        assert!(!panel.submitting);
        assert_eq!(panel.status_notice.as_deref(), Some("dispatch done"));
    });
}

/// expect: linked-task completion feedback belongs to the project that
/// started it, not whichever project is selected when it lands.
#[gpui::test]
async fn linked_task_feedback_does_not_leak_into_a_new_project(cx: &mut gpui::TestAppContext) {
    let (panel, cx) = add_test_panel(cx);
    let executor = cx.background_executor.clone();
    let (tx1, rx1) = futures::channel::oneshot::channel();
    let (tx2, rx2) = futures::channel::oneshot::channel();
    let _guard = install_invoker(QueuedTaskInvoker::new(vec![
        executor.spawn(async move { rx1.await.expect("tx1") }),
        executor.spawn(async move { rx2.await.expect("tx2") }),
    ]));
    panel.update(cx, |panel, _| {
        panel.selected_project_id = Some("P1".into());
        let mut detail = sample_detail();
        detail.linked_board_id = Some("B1".into());
        panel.detail = Some(detail);
        panel.status_notice = None;
        panel.mutation_error = None;
    });

    cx.update(|window, cx| {
        panel.update(cx, |panel, cx| {
            panel.create_linked_kanban_task("e1".into(), "Question?".into(), window, cx)
        });
    });
    panel.update(cx, |panel, cx| panel.select_project("P2".into(), cx));
    panel.update(cx, |panel, _| {
        let mut detail = sample_detail();
        detail.project_id = "P2".into();
        detail.linked_board_id = Some("B2".into());
        panel.detail = Some(detail);
    });
    tx1.send(Ok(
        serde_json::json!({ "content": { "task_id": "t1" } }).to_string()
    ))
    .unwrap();
    cx.run_until_parked();
    tx2.send(Ok(
        serde_json::json!({ "content": { "tasks": [] } }).to_string()
    ))
    .unwrap();
    cx.run_until_parked();

    panel.read_with(cx, |panel, _| {
        assert_eq!(panel.status_notice, None);
        assert_eq!(panel.mutation_error, None);
    });
}
