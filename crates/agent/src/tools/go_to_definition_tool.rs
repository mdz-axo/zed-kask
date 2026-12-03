use std::fmt::Write;
use std::sync::Arc;

use super::symbol_locator::{
    LocationDisplay, SymbolLocator, SymbolResolution, resolve_symbol_input,
};
use crate::{AgentTool, ToolCallEventStream, ToolInput};
use agent_client_protocol::v2::schema as acp;
use gpui::{App, Entity, SharedString, Task};
use project::Project;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Jumps to the definition of a symbol using the language server.
///
/// Returns the file path and line number of the symbol's definition, along with a snippet of the source code at that location.
///
/// Supply `symbol` for an exact file/line locator, or `symbol_name` (optionally
/// scoped by `file_path`) to resolve a name through the language server's
/// workspace-symbol index.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct GoToDefinitionToolInput {
    /// The exact symbol location. Use this when the file and line are known.
    #[serde(default)]
    pub symbol: Option<SymbolLocator>,
    /// The symbol name to resolve when the file and line are not known.
    #[serde(default)]
    pub symbol_name: Option<String>,
    /// Optional project-relative path suffix to scope name resolution.
    #[serde(default)]
    pub file_path: Option<String>,
}

pub struct GoToDefinitionTool {
    project: Entity<Project>,
}

impl GoToDefinitionTool {
    pub fn new(project: Entity<Project>) -> Self {
        Self { project }
    }
}

impl AgentTool for GoToDefinitionTool {
    type Input = GoToDefinitionToolInput;
    type Output = String;

    const NAME: &'static str = "go_to_definition";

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
            format!("Go to definition of `{symbol_name}`").into()
        } else {
            "Go to definition".into()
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

            let definitions_task = project.update(cx, |project, cx| {
                project.definitions(&resolved.buffer, resolved.position, cx)
            });

            let definitions = match definitions_task.await {
                Ok(Some(definitions)) => definitions,
                Ok(None) => {
                    let any_server_running = project.read_with(cx, |project, cx| {
                        project.language_server_statuses(cx).next().is_some()
                    });
                    return Ok(crate::tools::lsp_unavailable_message(
                        &resolved.symbol_name,
                        "definitions",
                        any_server_running,
                    ));
                }
                Err(error) => return Err(format!("Go to definition failed: {error}")),
            };

            if definitions.is_empty() {
                return Ok(format!(
                    "No definition found for '{}'.",
                    resolved.symbol_name
                ));
            }

            let mut output = String::new();

            if definitions.len() == 1 {
                write!(output, "Definition of `{}`:\n", resolved.symbol_name).ok();
            } else {
                write!(
                    output,
                    "Found {} definitions of `{}`:\n",
                    definitions.len(),
                    resolved.symbol_name
                )
                .ok();
            }

            for link in &definitions {
                let display = link
                    .target
                    .buffer
                    .read_with(cx, |_, cx| LocationDisplay::from_location(&link.target, cx));
                write!(output, "\n## {display}\n").ok();
            }

            Ok(output)
        })
    }
}
