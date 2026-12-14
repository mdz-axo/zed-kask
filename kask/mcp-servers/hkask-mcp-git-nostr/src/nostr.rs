//! Thin wrapper over the existing `nostr-client` library. Relay I/O, verified
//! repository reduction, private/public routing, and editor-gated signing stay
//! in the audited client path; this module only shapes requests and receipts.

use std::sync::Arc;

use hkask_mcp_nostr_client::config::Identity;
use hkask_mcp_nostr_client::server::{
    FetchEventsRequest, NostrClientServer, PublishGitAnnouncementRequest, PublishGitPatchRequest,
    PublishGitPullRequestRequest, PublishGitPullRequestUpdateRequest, PublishGitStateRequest,
    ResolveGitRepositoryRequest,
};
use rmcp::handler::server::wrapper::Parameters;
use serde_json::Value;

#[derive(Clone)]
pub struct Nostr {
    client: Arc<NostrClientServer>,
}

#[derive(Debug, Clone)]
pub struct ResolvedRepo {
    pub coordinate: String,
    pub identifier: String,
    pub owner_pubkey: String,
    pub clone_urls: Vec<String>,
    pub relays: Vec<String>,
    pub event_id: String,
    pub earliest_unique_commit: Option<String>,
    pub upstream: Option<String>,
}

#[derive(Debug, Clone)]
pub struct PublishOutcome {
    pub event_id: String,
    pub event: Value,
    pub relays: Vec<Value>,
    pub read_back: Value,
    pub accepted: usize,
}

impl PublishOutcome {
    fn from_value(value: Value) -> Result<Self, String> {
        let event = value
            .get("published")
            .cloned()
            .ok_or_else(|| "publish response carried no signed event".to_string())?;
        let event_id = event
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| "signed event carried no id".to_string())?
            .to_string();
        let relays = value
            .get("relays")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let accepted = relays
            .iter()
            .filter(|relay| relay.get("state").and_then(Value::as_str) == Some("accepted"))
            .count();
        Ok(Self {
            event_id,
            event,
            relays,
            read_back: value.get("read_back").cloned().unwrap_or(Value::Null),
            accepted,
        })
    }

    pub fn accepted_relays(&self) -> Vec<String> {
        self.relays
            .iter()
            .filter(|relay| relay.get("state").and_then(Value::as_str) == Some("accepted"))
            .filter_map(|relay| {
                relay
                    .get("address")
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
            .collect()
    }
}

impl Nostr {
    pub fn new(client: Arc<NostrClientServer>) -> Self {
        Self { client }
    }

    pub fn configured_pubkey(&self) -> Option<String> {
        match &self.client.config.identity {
            Identity::Configured { public_key, .. } => Some(hex::encode(public_key)),
            _ => None,
        }
    }

    pub fn configured_npub(&self) -> Option<String> {
        match &self.client.config.identity {
            Identity::Configured { npub, .. } => Some(npub.clone()),
            _ => None,
        }
    }

    pub async fn resolve(&self, repository: &str) -> Result<ResolvedRepo, String> {
        let response = self
            .client
            .nostr_resolve_git_repository(Parameters(ResolveGitRepositoryRequest {
                repository: repository.to_string(),
            }))
            .await
            .map_err(|error| error.to_string())?;
        let value = parse_envelope(&response, "repository resolution")?;
        let coordinate = value
            .get("coordinate")
            .and_then(Value::as_str)
            .ok_or_else(|| "resolved repository carried no coordinate".to_string())?
            .to_string();
        let announcement = value
            .get("announcement")
            .ok_or_else(|| "resolved repository carried no announcement".to_string())?;
        Ok(ResolvedRepo {
            coordinate,
            identifier: announcement
                .get("identifier")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            owner_pubkey: value
                .get("owner_pubkey")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            clone_urls: string_array(announcement.get("clone_urls")),
            relays: string_array(announcement.get("relays")),
            event_id: announcement
                .get("event_id")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            earliest_unique_commit: announcement
                .get("earliest_unique_commit")
                .and_then(Value::as_str)
                .map(str::to_string),
            upstream: announcement
                .get("upstream")
                .and_then(Value::as_str)
                .map(str::to_string),
        })
    }

    pub async fn fetch_events(&self, request: FetchEventsRequest) -> Result<Vec<Value>, String> {
        let response = self
            .client
            .nostr_fetch_events(Parameters(request))
            .await
            .map_err(|error| error.to_string())?;
        let value = parse_envelope(&response, "event query")?;
        Ok(value
            .get("events")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default())
    }

    pub async fn publish_announcement(
        &self,
        request: PublishGitAnnouncementRequest,
    ) -> Result<PublishOutcome, String> {
        let response = self
            .client
            .nostr_publish_git_announcement(Parameters(request))
            .await
            .map_err(|error| error.to_string())?;
        parse_publish(&response, "announcement")
    }

    pub async fn publish_state(
        &self,
        repo_id: String,
        visibility: String,
        refs: Vec<(String, String)>,
        head_branch: Option<String>,
    ) -> Result<PublishOutcome, String> {
        let request = PublishGitStateRequest {
            repo_id,
            visibility: Some(visibility),
            refs: refs.into_iter().map(|(name, sha)| [name, sha]).collect(),
            head_branch,
            visibility_escalation: false,
        };
        let response = self
            .client
            .nostr_publish_git_state(Parameters(request))
            .await
            .map_err(|error| error.to_string())?;
        parse_publish(&response, "state")
    }

    pub async fn publish_pr(
        &self,
        request: PublishGitPullRequestRequest,
    ) -> Result<PublishOutcome, String> {
        let response = self
            .client
            .nostr_publish_git_pull_request(Parameters(request))
            .await
            .map_err(|error| error.to_string())?;
        parse_publish(&response, "pull request")
    }

    pub async fn publish_pr_update(
        &self,
        request: PublishGitPullRequestUpdateRequest,
    ) -> Result<PublishOutcome, String> {
        let response = self
            .client
            .nostr_publish_git_pull_request_update(Parameters(request))
            .await
            .map_err(|error| error.to_string())?;
        parse_publish(&response, "pull request update")
    }

    pub async fn publish_patch(
        &self,
        request: PublishGitPatchRequest,
    ) -> Result<PublishOutcome, String> {
        let response = self
            .client
            .nostr_publish_git_patch(Parameters(request))
            .await
            .map_err(|error| error.to_string())?;
        parse_publish(&response, "patch")
    }
}

fn parse_publish(response: &str, label: &str) -> Result<PublishOutcome, String> {
    let value = parse_envelope(response, label)?;
    if let Some(error) = value.get("error").and_then(Value::as_str) {
        return Err(format!("{label}: {error}"));
    }
    PublishOutcome::from_value(value)
}

/// `execute_tool` wraps successful payloads as `{content: ...}` and failures
/// as `{error, kind}`. Unwrap the success envelope before reading fields.
fn parse_envelope(response: &str, label: &str) -> Result<Value, String> {
    let value: Value = serde_json::from_str(response)
        .map_err(|error| format!("{label} response was not JSON: {error}"))?;
    Ok(value.get("content").cloned().unwrap_or(value))
}

fn string_array(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|entry| !entry.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}
