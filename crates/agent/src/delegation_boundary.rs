//! Runtime enforcement for approved durable delegations.
//!
//! The native approval prompt is a display of the approved envelope, not the
//! enforcement point. This module is the host-side policy used at the actual
//! tool and turn boundaries: a durable child may only invoke tools whose
//! inputs can be completely classified, every path is resolved through the
//! filesystem (including symlinks) against the approved roots, and network
//! access is limited to the approved host allowlist. Tools whose inputs or
//! side effects cannot be introspected are refused in a durable contract
//! rather than becoming display-only metadata.

use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};

use hkask_kata_kanban::{
    ApprovedDelegation, CheckpointTrigger, DelegationCheckpoint, DelegationContract,
    DelegationToolIdentity, NetworkPolicy, RequiredApprover, ResourceLimits,
};
use http_proxy::HostPattern;

use crate::delegation_ledger::{DelegationExecution, DelegationExecutionState};

/// Built-in tools whose complete input surface can be enforced at dispatch.
///
/// `terminal`, MCP tools, glob search, LSP/code-action tools, and interactive
/// or otherwise non-introspectable tools are deliberately absent. A contract
/// that names one of those is refused before a child is created.
pub(crate) const ENFORCEABLE_BUILTIN_TOOLS: &[&str] = &[
    "read_file",
    "write_file",
    "edit_file",
    "list_directory",
    "create_directory",
    "delete_path",
    "move_path",
    "copy_path",
    "fetch",
    "ask_user",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DelegationProjectRoot {
    pub(crate) name: String,
    pub(crate) path: PathBuf,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PathAccess {
    Read,
    Write,
}

impl PathAccess {
    fn label(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Write => "write",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PathRequirement {
    pub(crate) access: PathAccess,
    pub(crate) path: String,
}

/// The complete authority-relevant surface of one tool invocation.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct ToolBoundaryRequest {
    pub(crate) paths: Vec<PathRequirement>,
    pub(crate) network_url: Option<String>,
}

impl ToolBoundaryRequest {
    /// Classify a built-in tool's raw input. Unknown/non-introspectable tools
    /// fail closed; an unrecognized field shape is a denial, never a pass.
    pub(crate) fn for_builtin_tool(
        tool_name: &str,
        input: &serde_json::Value,
    ) -> Result<Self, String> {
        let string_field = |field: &str| -> Result<String, String> {
            input
                .get(field)
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned)
                .ok_or_else(|| {
                    format!(
                        "durable delegation cannot classify `{tool_name}` input: missing string field `{field}`"
                    )
                })
        };
        let read = |field: &str| -> Result<PathRequirement, String> {
            Ok(PathRequirement {
                access: PathAccess::Read,
                path: string_field(field)?,
            })
        };
        let write = |field: &str| -> Result<PathRequirement, String> {
            Ok(PathRequirement {
                access: PathAccess::Write,
                path: string_field(field)?,
            })
        };

        let request = match tool_name {
            "read_file" | "list_directory" => Self {
                paths: vec![read("path")?],
                network_url: None,
            },
            "write_file" | "create_directory" | "delete_path" => Self {
                paths: vec![write("path")?],
                network_url: None,
            },
            "edit_file" => Self {
                paths: vec![read("path")?, write("path")?],
                network_url: None,
            },
            "move_path" => Self {
                paths: vec![write("source_path")?, write("destination_path")?],
                network_url: None,
            },
            "copy_path" => Self {
                paths: vec![read("source_path")?, write("destination_path")?],
                network_url: None,
            },
            "fetch" => Self {
                paths: Vec::new(),
                network_url: Some(string_field("url")?),
            },
            "ask_user" => Self::default(),
            _ => {
                return Err(format!(
                    "tool `{tool_name}` has no runtime-enforceable durable boundary"
                ));
            }
        };
        Ok(request)
    }
}

/// The enforceable subset of a contract's authority.
#[derive(Debug, Clone)]
pub(crate) struct DelegationBoundaryPolicy {
    pub(crate) read_paths: Vec<String>,
    pub(crate) write_paths: Vec<String>,
    pub(crate) network: NetworkPolicy,
    pub(crate) network_allowlist: Vec<HostPattern>,
}

impl DelegationBoundaryPolicy {
    pub(crate) fn from_contract(contract: &DelegationContract) -> Result<Self, String> {
        let mut network_allowlist = Vec::with_capacity(contract.authority.network_allowlist.len());
        for host in &contract.authority.network_allowlist {
            network_allowlist
                .push(HostPattern::parse(host).map_err(|error| {
                    format!("invalid network allowlist host `{host}`: {error}")
                })?);
        }
        if contract.authority.network == NetworkPolicy::Allowlisted && network_allowlist.is_empty()
        {
            return Err(
                "network-allowlisted delegation requires at least one allowed host".to_string(),
            );
        }
        Ok(Self {
            read_paths: contract.authority.read_paths.clone(),
            write_paths: contract.authority.write_paths.clone(),
            network: contract.authority.network,
            network_allowlist,
        })
    }

    pub(crate) fn check_tool(
        &self,
        request: &ToolBoundaryRequest,
        roots: &[DelegationProjectRoot],
    ) -> Result<(), String> {
        for path in &request.paths {
            self.check_path(path, roots)?;
        }
        if let Some(url) = &request.network_url {
            self.check_url(url)?;
        }
        Ok(())
    }

    fn check_path(
        &self,
        requirement: &PathRequirement,
        roots: &[DelegationProjectRoot],
    ) -> Result<(), String> {
        let configured_roots = match requirement.access {
            PathAccess::Read => &self.read_paths,
            PathAccess::Write => &self.write_paths,
        };
        if configured_roots.is_empty() {
            return Err(format!(
                "durable delegation has no approved {} paths",
                requirement.access.label()
            ));
        }

        let mut allowed_roots = Vec::new();
        for raw_root in configured_roots {
            for candidate in resolve_candidates(raw_root, roots)? {
                if let Ok(canonical) = canonicalize_for_access(&candidate, PathAccess::Read) {
                    allowed_roots.push(canonical);
                }
            }
        }
        if allowed_roots.is_empty() {
            return Err(format!(
                "durable delegation has no accessible {} roots",
                requirement.access.label()
            ));
        }

        let candidates = resolve_candidates(&requirement.path, roots)?;
        if candidates.is_empty() {
            return Err("durable delegation path has no project root".to_string());
        }
        for candidate in candidates {
            let canonical = canonicalize_for_access(&candidate, requirement.access)
                .map_err(|error| format!("{}: {error}", requirement.path))?;
            if !allowed_roots.iter().any(|root| canonical.starts_with(root)) {
                return Err(format!(
                    "path `{}` resolves outside the approved {} roots",
                    requirement.path,
                    requirement.access.label()
                ));
            }
        }
        Ok(())
    }

    pub(crate) fn check_url(&self, url: &str) -> Result<(), String> {
        if self.network == NetworkPolicy::Disabled {
            return Err("durable delegation network access is disabled".to_string());
        }
        let normalized = normalize_http_url(url);
        let parsed = url::Url::parse(&normalized)
            .map_err(|error| format!("invalid durable-delegation URL `{url}`: {error}"))?;
        if !matches!(parsed.scheme(), "http" | "https") {
            return Err(format!(
                "durable delegation only permits HTTP(S) URLs, got `{}`",
                parsed.scheme()
            ));
        }
        let host = parsed
            .host_str()
            .ok_or_else(|| format!("durable-delegation URL `{url}` has no host"))?;
        let host_pattern = HostPattern::parse(host)
            .map_err(|error| format!("durable-delegation host `{host}` is invalid: {error}"))?;
        if !self
            .network_allowlist
            .iter()
            .any(|allowed| allowed.covers(&host_pattern))
        {
            return Err(format!(
                "host `{host}` is outside the approved delegation network allowlist"
            ));
        }
        Ok(())
    }

    /// Enforce a sandbox network request at the actual per-hop seam. The
    /// normal permission flow remains in force for allowlisted hosts; this is
    /// the contract ceiling it can never widen.
    pub(crate) fn check_sandbox_network(
        &self,
        request: &crate::sandboxing::NetworkRequest,
    ) -> Result<(), String> {
        use crate::sandboxing::NetworkRequest;
        match request {
            NetworkRequest::None => Ok(()),
            NetworkRequest::AnyHost => {
                Err("durable delegation forbids arbitrary network access".to_string())
            }
            NetworkRequest::Hosts(hosts) => {
                if self.network == NetworkPolicy::Disabled {
                    return Err("durable delegation network access is disabled".to_string());
                }
                for host in hosts {
                    if !self
                        .network_allowlist
                        .iter()
                        .any(|allowed| allowed.covers(host))
                    {
                        return Err(format!(
                            "host `{host}` is outside the approved delegation network allowlist"
                        ));
                    }
                }
                Ok(())
            }
        }
    }
}

/// Runtime state for one durable execution. It is derived from the persisted
/// execution row and the approved contract; it never trusts model input.
#[derive(Debug, Clone)]
pub struct DelegationRuntime {
    pub(crate) execution: DelegationExecution,
    pub(crate) approved: ApprovedDelegation,
    pub(crate) policy: DelegationBoundaryPolicy,
}

impl DelegationRuntime {
    pub(crate) fn new(
        execution: DelegationExecution,
        approved: ApprovedDelegation,
    ) -> Result<Self, String> {
        if execution.contract_digest != approved.contract.digest().map_err(|e| e.to_string())? {
            return Err("durable runtime contract digest mismatch".to_string());
        }
        let policy = DelegationBoundaryPolicy::from_contract(&approved.contract)?;
        Ok(Self {
            execution,
            approved,
            policy,
        })
    }

    pub(crate) fn limits(&self) -> &ResourceLimits {
        &self.approved.contract.resources
    }

    pub(crate) fn is_tool_execution_allowed(&self) -> Result<(), String> {
        match self.execution.state {
            DelegationExecutionState::Executing => Ok(()),
            DelegationExecutionState::CheckpointWait => Err(
                "durable delegation is waiting for a checkpoint decision; no tool was run"
                    .to_string(),
            ),
            DelegationExecutionState::Suspended => Err(
                "durable delegation is suspended; resume it through the durable delegation tool"
                    .to_string(),
            ),
            state => Err(format!(
                "durable delegation is {}; no tool was run",
                state.as_str()
            )),
        }
    }

    pub(crate) fn record_cumulative_output_tokens(&mut self, cumulative: u64) {
        self.execution.output_tokens = self.execution.output_tokens.max(cumulative);
        if self.execution.output_tokens > self.limits().max_output_tokens {
            self.mark_terminal(
                DelegationExecutionState::BudgetExhausted,
                format!(
                    "output-token budget exhausted ({} of {})",
                    self.execution.output_tokens,
                    self.limits().max_output_tokens
                ),
            );
        }
    }

    pub(crate) fn mark_terminal(
        &mut self,
        state: DelegationExecutionState,
        reason: impl Into<String>,
    ) {
        self.execution.state = state;
        self.execution.terminal_receipt_json = Some(reason.into());
        self.execution.updated_at = chrono::Utc::now();
    }

    pub(crate) fn wall_clock_remaining_ms(
        &self,
        now: chrono::DateTime<chrono::Utc>,
    ) -> Option<u64> {
        if self.execution.state != DelegationExecutionState::Executing {
            return None;
        }
        let started = self.execution.run_started_at?;
        let elapsed = now.signed_duration_since(started).num_milliseconds();
        let elapsed = u64::try_from(elapsed.max(0)).unwrap_or(u64::MAX);
        Some(self.limits().max_wall_clock_ms.saturating_sub(elapsed))
    }
}

/// Validate that every authority and checkpoint in a durable contract has a
/// real runtime enforcement path. This runs before native approval so an
/// unexecutable contract cannot create a child.
pub(crate) fn validate_runtime_contract(contract: &DelegationContract) -> Result<(), String> {
    for tool in &contract.authority.tools {
        match tool {
            DelegationToolIdentity::Builtin { name } => {
                if !ENFORCEABLE_BUILTIN_TOOLS.contains(&name.as_str()) {
                    return Err(format!(
                        "durable delegation tool `{name}` has no runtime-enforceable boundary; no child was created"
                    ));
                }
            }
            DelegationToolIdentity::Mcp { server, tool } => {
                return Err(format!(
                    "durable delegation MCP tool `{server}/{tool}` cannot be enforced at the native boundary; no child was created"
                ));
            }
        }
    }

    DelegationBoundaryPolicy::from_contract(contract)?;

    for checkpoint in &contract.checkpoints {
        validate_checkpoint(checkpoint, contract)?;
    }
    Ok(())
}

fn validate_checkpoint(
    checkpoint: &DelegationCheckpoint,
    contract: &DelegationContract,
) -> Result<(), String> {
    if checkpoint.required_approver != RequiredApprover::Human {
        return Err(format!(
            "checkpoint `{}` requires an approver the native runtime cannot authenticate; no child was created",
            checkpoint.checkpoint_id
        ));
    }
    match &checkpoint.trigger {
        CheckpointTrigger::Manual => {
            if contract.authority.tools.iter().any(|tool| {
                matches!(tool, DelegationToolIdentity::Builtin { name } if name == "ask_user")
            }) {
                Ok(())
            } else {
                Err(format!(
                    "manual checkpoint `{}` requires the `ask_user` tool so the child can request it",
                    checkpoint.checkpoint_id
                ))
            }
        }
        CheckpointTrigger::BeforeCompletion => Ok(()),
        CheckpointTrigger::BeforeTool { tool, .. } => match tool {
            DelegationToolIdentity::Builtin { name }
                if ENFORCEABLE_BUILTIN_TOOLS.contains(&name.as_str()) =>
            {
                if !contract.authority.tools.contains(tool) {
                    return Err(format!(
                        "before-tool checkpoint `{}` names `{name}` outside the approved tool set",
                        checkpoint.checkpoint_id
                    ));
                }
                Ok(())
            }
            _ => Err(format!(
                "before-tool checkpoint `{}` names a tool without a runtime-enforceable boundary",
                checkpoint.checkpoint_id
            )),
        },
    }
}

fn normalize_http_url(url: &str) -> String {
    if url.starts_with("https://") || url.starts_with("http://") {
        url.to_string()
    } else {
        format!("https://{url}")
    }
}

/// Resolve a caller path to candidate host paths. A path beginning with a
/// project root name is unambiguous; otherwise every visible root is a
/// candidate and all candidates must pass the policy (fail closed).
fn resolve_candidates(raw: &str, roots: &[DelegationProjectRoot]) -> Result<Vec<PathBuf>, String> {
    if raw.trim().is_empty() {
        return Err("durable delegation path is empty".to_string());
    }
    if raw.starts_with("kask://") || raw.contains("://") {
        return Err(format!(
            "durable delegation path `{raw}` is a URI, not an approved filesystem path"
        ));
    }
    let path = normalize_lexical(Path::new(raw));
    if path.is_absolute() {
        return Ok(vec![path]);
    }

    let mut rooted = Vec::new();
    if let Some(Component::Normal(first)) = path.components().next() {
        for root in roots {
            if first == std::ffi::OsStr::new(&root.name) {
                let rest = path.strip_prefix(&root.name).map_err(|_| {
                    format!("durable delegation path `{raw}` has an invalid root prefix")
                })?;
                rooted.push(root.path.join(rest));
            }
        }
    }
    if !rooted.is_empty() {
        return Ok(rooted);
    }
    Ok(roots.iter().map(|root| root.path.join(&path)).collect())
}

fn normalize_lexical(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if !normalized.pop() {
                    normalized.push("..");
                }
            }
            other => normalized.push(other.as_os_str()),
        }
    }
    normalized
}

fn canonicalize_for_access(path: &Path, access: PathAccess) -> Result<PathBuf, String> {
    if let Ok(canonical) = std::fs::canonicalize(path) {
        return Ok(canonical);
    }
    if access == PathAccess::Read {
        return Err(format!(
            "path `{}` cannot be resolved for reading",
            path.display()
        ));
    }

    // Creation tools may address a path that does not exist yet. Resolve the
    // nearest existing ancestor (which resolves symlinks) and append the
    // remaining normal components, so a symlinked parent cannot escape.
    let mut ancestor = path.to_path_buf();
    let mut suffix: Vec<OsString> = Vec::new();
    while !ancestor.exists() {
        let Some(name) = ancestor.file_name().map(OsString::from) else {
            return Err(format!(
                "path `{}` cannot be resolved for writing",
                path.display()
            ));
        };
        suffix.push(name);
        if !ancestor.pop() {
            return Err(format!(
                "path `{}` cannot be resolved for writing",
                path.display()
            ));
        }
    }
    let mut canonical = std::fs::canonicalize(&ancestor)
        .map_err(|error| format!("path `{}` cannot be resolved: {error}", path.display()))?;
    for component in suffix.iter().rev() {
        canonical.push(component);
    }
    Ok(canonical)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_roots() -> (tempfile::TempDir, Vec<DelegationProjectRoot>) {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(dir.path().join("root/sub")).unwrap();
        std::fs::write(dir.path().join("root/sub/file.txt"), "x").unwrap();
        std::fs::create_dir_all(dir.path().join("root/other")).unwrap();
        std::fs::write(dir.path().join("root/other/secret.txt"), "s").unwrap();
        let roots = vec![DelegationProjectRoot {
            name: "root".to_string(),
            path: dir.path().join("root"),
        }];
        (dir, roots)
    }

    fn policy(read: &[&str], write: &[&str]) -> DelegationBoundaryPolicy {
        DelegationBoundaryPolicy {
            read_paths: read.iter().map(|s| s.to_string()).collect(),
            write_paths: write.iter().map(|s| s.to_string()).collect(),
            network: NetworkPolicy::Disabled,
            network_allowlist: Vec::new(),
        }
    }

    #[test]
    fn tool_classification_covers_only_introspectable_builtins() {
        let read = ToolBoundaryRequest::for_builtin_tool(
            "read_file",
            &serde_json::json!({"path": "root/sub/file.txt"}),
        )
        .unwrap();
        assert_eq!(read.paths[0].access, PathAccess::Read);
        assert!(ToolBoundaryRequest::for_builtin_tool("terminal", &serde_json::json!({})).is_err());
        assert!(ToolBoundaryRequest::for_builtin_tool("grep", &serde_json::json!({})).is_err());
        assert!(
            ToolBoundaryRequest::for_builtin_tool("ask_user", &serde_json::json!({}))
                .unwrap()
                .paths
                .is_empty()
        );
        assert!(
            ToolBoundaryRequest::for_builtin_tool("fetch", &serde_json::json!({"url": "x"}))
                .unwrap()
                .network_url
                .is_some()
        );
    }

    #[test]
    fn paths_are_rooted_and_write_is_separate_from_read() {
        let (_dir, roots) = temp_roots();
        let read_only = policy(&["root/sub"], &[]);
        let request = ToolBoundaryRequest {
            paths: vec![PathRequirement {
                access: PathAccess::Read,
                path: "root/sub/file.txt".into(),
            }],
            network_url: None,
        };
        read_only.check_tool(&request, &roots).unwrap();

        let write = ToolBoundaryRequest {
            paths: vec![PathRequirement {
                access: PathAccess::Write,
                path: "root/sub/file.txt".into(),
            }],
            network_url: None,
        };
        assert!(read_only.check_tool(&write, &roots).is_err());

        let outside = ToolBoundaryRequest {
            paths: vec![PathRequirement {
                access: PathAccess::Read,
                path: "root/other/secret.txt".into(),
            }],
            network_url: None,
        };
        assert!(read_only.check_tool(&outside, &roots).is_err());
    }

    #[test]
    fn traversal_and_symlink_escape_are_denied() {
        let (dir, roots) = temp_roots();
        let read_only = policy(&["root/sub"], &[]);
        let traversal = ToolBoundaryRequest {
            paths: vec![PathRequirement {
                access: PathAccess::Read,
                path: "root/sub/../../root/other/secret.txt".into(),
            }],
            network_url: None,
        };
        assert!(read_only.check_tool(&traversal, &roots).is_err());

        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(
                dir.path().join("root/other"),
                dir.path().join("root/sub/link"),
            )
            .unwrap();
            let symlink = ToolBoundaryRequest {
                paths: vec![PathRequirement {
                    access: PathAccess::Read,
                    path: "root/sub/link/secret.txt".into(),
                }],
                network_url: None,
            };
            assert!(read_only.check_tool(&symlink, &roots).is_err());
        }
    }

    #[test]
    fn new_write_targets_resolve_existing_parents() {
        let (_dir, roots) = temp_roots();
        let write = policy(&[], &["root/sub"]);
        let request = ToolBoundaryRequest {
            paths: vec![PathRequirement {
                access: PathAccess::Write,
                path: "root/sub/new.txt".into(),
            }],
            network_url: None,
        };
        write.check_tool(&request, &roots).unwrap();
    }

    #[test]
    fn network_policy_is_a_ceiling_not_a_prompt_hint() {
        let mut policy = policy(&[], &[]);
        let url = "https://api.example.com/v1";
        assert!(policy.check_url(url).is_err());

        policy.network = NetworkPolicy::Allowlisted;
        policy.network_allowlist = vec![HostPattern::parse("*.example.com").unwrap()];
        policy.check_url(url).unwrap();
        assert!(policy.check_url("https://example.com").is_err());
        assert!(policy.check_url("https://evil.test").is_err());
    }

    #[test]
    fn resource_counters_stop_at_the_contract_ceiling() {
        let contract: DelegationContract = serde_json::from_str(include_str!(
            "../../../kask/registry/evals/kanban-task-management/delegation/stage-a/base/contract.co-managed.json"
        ))
        .unwrap();
        let execution = DelegationExecution::new(
            "execution".into(),
            contract.contract_id.clone(),
            contract.digest().unwrap(),
            contract.revision,
            "parent".into(),
            contract.task.reference_id.clone(),
            None,
            "{}".into(),
            chrono::Utc::now(),
        );
        let approved = ApprovedDelegation {
            contract,
            approvals: Vec::new(),
            native_bindings: Vec::new(),
        };
        let mut runtime = DelegationRuntime::new(execution, approved).unwrap();
        runtime.execution.state = DelegationExecutionState::Executing;
        runtime.record_cumulative_output_tokens(99);
        assert_eq!(
            runtime
                .limits()
                .max_output_tokens
                .saturating_sub(runtime.execution.output_tokens),
            1
        );
        runtime.record_cumulative_output_tokens(100);
        assert_eq!(runtime.execution.state, DelegationExecutionState::Executing);
        assert_eq!(
            runtime
                .limits()
                .max_output_tokens
                .saturating_sub(runtime.execution.output_tokens),
            0
        );
        runtime.record_cumulative_output_tokens(101);
        assert_eq!(
            runtime.execution.state,
            DelegationExecutionState::BudgetExhausted
        );
    }

    #[test]
    fn manual_checkpoints_require_a_requestable_tool() {
        let mut contract: DelegationContract = serde_json::from_str(include_str!(
            "../../../kask/registry/evals/kanban-task-management/delegation/stage-a/base/contract.co-managed.json"
        ))
        .unwrap();
        contract.checkpoints = serde_json::from_value(serde_json::json!([{
            "checkpoint_id": "cp-manual",
            "description": "manual gate",
            "consequential": true,
            "required_approver": "human",
            "evidence_required": [],
            "on_timeout": "suspend"
        }]))
        .unwrap();
        contract.authority.tools = vec![DelegationToolIdentity::Builtin {
            name: "read_file".into(),
        }];
        assert!(validate_runtime_contract(&contract).is_err());
        contract
            .authority
            .tools
            .push(DelegationToolIdentity::Builtin {
                name: "ask_user".into(),
            });
        validate_runtime_contract(&contract).unwrap();
    }

    #[test]
    fn runtime_contract_rejects_unenforceable_tools_and_mcp() {
        let mut contract: DelegationContract = serde_json::from_str(include_str!(
            "../../../kask/registry/evals/kanban-task-management/delegation/stage-a/base/contract.co-managed.json"
        ))
        .unwrap();
        contract.authority.tools = vec![DelegationToolIdentity::Builtin {
            name: "read_file".into(),
        }];
        validate_runtime_contract(&contract).unwrap();

        contract.authority.tools = vec![DelegationToolIdentity::Builtin {
            name: "terminal".into(),
        }];
        assert!(validate_runtime_contract(&contract).is_err());

        contract.authority.tools = vec![DelegationToolIdentity::Mcp {
            server: "server".into(),
            tool: "tool".into(),
        }];
        assert!(validate_runtime_contract(&contract).is_err());
    }
}
