use std::fmt::Write;
use std::sync::Arc;

use super::symbol_locator::{
    LocationDisplay, SymbolLocator, SymbolResolution, resolve_symbol_input,
};
use crate::{AgentTool, ToolCallEventStream, ToolInput};
use agent_client_protocol::v2::schema as acp;
use gpui::{App, AsyncApp, Entity, SharedString, Task};
use language::Location;
use project::{CallHierarchyItem, Project};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ReferencesDirection {
    #[default]
    References,
    IncomingCalls,
    OutgoingCalls,
}

/// Finds all references to a symbol across the project using the language server.
///
/// Returns a list of locations where the symbol is referenced, including file paths, line numbers, and code snippets for each reference.
///
/// Supply `symbol` for an exact file/line locator, or `symbol_name` (optionally
/// scoped by `file_path`) to resolve a name through the language server's
/// workspace-symbol index. `direction` selects references (default), incoming
/// calls, or outgoing calls.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct FindReferencesToolInput {
    /// The exact symbol location. Use this when the file and line are known.
    #[serde(default)]
    pub symbol: Option<SymbolLocator>,
    /// The symbol name to resolve when the file and line are not known.
    #[serde(default)]
    pub symbol_name: Option<String>,
    /// Optional project-relative path suffix to scope name resolution.
    #[serde(default)]
    pub file_path: Option<String>,
    /// references (default), incoming_calls, or outgoing_calls.
    #[serde(default)]
    pub direction: ReferencesDirection,
}

pub struct FindReferencesTool {
    project: Entity<Project>,
}

impl FindReferencesTool {
    pub fn new(project: Entity<Project>) -> Self {
        Self { project }
    }
}

impl AgentTool for FindReferencesTool {
    type Input = FindReferencesToolInput;
    type Output = String;

    const NAME: &'static str = "find_references";

    fn kind() -> acp::ToolKind {
        acp::ToolKind::Search
    }

    fn initial_title(
        &self,
        input: Result<Self::Input, serde_json::Value>,
        _cx: &mut App,
    ) -> SharedString {
        if let Ok(input) = input {
            let symbol_name = input
                .symbol
                .as_ref()
                .map(|symbol| symbol.symbol_name.clone())
                .or(input.symbol_name.clone())
                .unwrap_or_else(|| "symbol".to_string());
            match input.direction {
                ReferencesDirection::References => {
                    format!("Find references to `{symbol_name}`").into()
                }
                ReferencesDirection::IncomingCalls => {
                    format!("Find callers of `{symbol_name}`").into()
                }
                ReferencesDirection::OutgoingCalls => {
                    format!("Find callees of `{symbol_name}`").into()
                }
            }
        } else {
            "Find references".into()
        }
    }

    fn run(
        self: Arc<Self>,
        input: ToolInput<Self::Input>,
        _event_stream: ToolCallEventStream,
        cx: &mut App,
    ) -> Task<Result<String, String>> {
        let project = self.project.clone();
        cx.spawn(async move |cx| {
            let input = input
                .recv()
                .await
                .map_err(|e| format!("Failed to receive tool input: {e}"))?;

            let resolved = match resolve_symbol_input(
                &project,
                input.symbol.clone(),
                input.symbol_name.clone(),
                input.file_path.clone(),
                cx,
            )
            .await?
            {
                SymbolResolution::Resolved(resolved) => resolved,
                SymbolResolution::Candidates(message) => return Ok(message),
            };

            match input.direction {
                ReferencesDirection::References => find_references(&project, &resolved, cx).await,
                ReferencesDirection::IncomingCalls => {
                    find_calls(&project, &resolved, true, cx).await
                }
                ReferencesDirection::OutgoingCalls => {
                    find_calls(&project, &resolved, false, cx).await
                }
            }
        })
    }
}

async fn find_references(
    project: &Entity<Project>,
    resolved: &super::symbol_locator::ResolvedSymbol,
    cx: &mut AsyncApp,
) -> Result<String, String> {
    let references_task = project.update(cx, |project, cx| {
        project.references(&resolved.buffer, resolved.position, cx)
    });

    let references = match references_task.await {
        Ok(Some(references)) => references,
        Ok(None) => {
            let any_server_running = project.read_with(cx, |project, cx| {
                project.language_server_statuses(cx).next().is_some()
            });
            return Ok(crate::tools::lsp_unavailable_message(
                &resolved.symbol_name,
                "references",
                any_server_running,
            ));
        }
        Err(error) => return Err(format!("Find references failed: {error}")),
    };

    if references.is_empty() {
        return Ok(format!(
            "No references found for '{}'.",
            resolved.symbol_name
        ));
    }

    let mut output = format!(
        "Found {} references to `{}`:\n",
        references.len(),
        resolved.symbol_name
    );

    for location in &references {
        let display = location
            .buffer
            .read_with(cx, |_, cx| LocationDisplay::from_location(location, cx));
        write!(output, "\n## {display}\n").ok();
    }

    Ok(output)
}

async fn find_calls(
    project: &Entity<Project>,
    resolved: &super::symbol_locator::ResolvedSymbol,
    incoming: bool,
    cx: &mut AsyncApp,
) -> Result<String, String> {
    let items = project
        .update(cx, |project, cx| {
            project.prepare_call_hierarchy(&resolved.buffer, resolved.position, cx)
        })
        .await
        .map_err(|error| format!("Call hierarchy failed: {error}"))?;

    let Some(items) = items else {
        let any_server_running = project.read_with(cx, |project, cx| {
            project.language_server_statuses(cx).next().is_some()
        });
        return Ok(crate::tools::lsp_unavailable_message(
            &resolved.symbol_name,
            "call hierarchy",
            any_server_running,
        ));
    };
    if items.is_empty() {
        return Ok(format!(
            "No call hierarchy item found for '{}'.",
            resolved.symbol_name
        ));
    }
    if items.len() > 1 {
        let mut message = format!(
            "Multiple call hierarchy items match '{}':\n",
            resolved.symbol_name
        );
        for item in &items {
            message.push_str(&format!("- {}\n", call_hierarchy_item_label(item, cx)));
        }
        message.push_str("Specify file_path and line to choose one.");
        return Ok(message);
    }

    let item = items.into_iter().next().expect("one call hierarchy item");
    if incoming {
        let calls = project
            .update(cx, |project, cx| project.incoming_calls(item, cx))
            .await
            .map_err(|error| format!("Call hierarchy failed: {error}"))?
            .unwrap_or_default();
        if calls.is_empty() {
            return Ok(format!("No callers found for '{}'.", resolved.symbol_name));
        }
        let mut output = format!(
            "Found {} callers of `{}`:\n",
            calls.len(),
            resolved.symbol_name
        );
        for call in &calls {
            let location = Location {
                buffer: call.from.buffer.clone(),
                range: call.from.selection_range.clone(),
            };
            let display = location
                .buffer
                .read_with(cx, |_, cx| LocationDisplay::from_location(&location, cx));
            write!(output, "\n## {display}\n").ok();
        }
        Ok(output)
    } else {
        let calls = project
            .update(cx, |project, cx| project.outgoing_calls(item, cx))
            .await
            .map_err(|error| format!("Call hierarchy failed: {error}"))?
            .unwrap_or_default();
        if calls.is_empty() {
            return Ok(format!("No callees found for '{}'.", resolved.symbol_name));
        }
        let mut output = format!(
            "Found {} callees of `{}`:\n",
            calls.len(),
            resolved.symbol_name
        );
        for call in &calls {
            let location = Location {
                buffer: call.to.buffer.clone(),
                range: call.to.selection_range.clone(),
            };
            let display = location
                .buffer
                .read_with(cx, |_, cx| LocationDisplay::from_location(&location, cx));
            write!(output, "\n## {display}\n").ok();
        }
        Ok(output)
    }
}

fn call_hierarchy_item_label(item: &CallHierarchyItem, cx: &mut AsyncApp) -> String {
    let location = Location {
        buffer: item.buffer.clone(),
        range: item.selection_range.clone(),
    };
    let display = location
        .buffer
        .read_with(cx, |_, cx| LocationDisplay::from_location(&location, cx));
    format!("{display}")
}
