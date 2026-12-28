//! Backing Git object-store providers. Hosting credentials live in Git's
//! credential helpers and are never Nostr signing keys.

use crate::StringResult;
use std::path::PathBuf;
use std::time::Duration;

use serde::Deserialize;
use serde_json::json;
use tokio::process::Command;

use crate::git::Git;

pub const GITHUB_CREDENTIAL_URL: &str = "https://zed-kask.invalid/git-nostr/github";
pub const GITLAB_CREDENTIAL_URL: &str = "https://zed-kask.invalid/git-nostr/gitlab";
pub const CUSTOM_CREDENTIAL_URL: &str = "https://zed-kask.invalid/git-nostr/custom";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostingSettings {
    pub default_provider: String,
    /// GitHub REST API base. Defaults to github.com; an operator override
    /// (`HKASK_GIT_NOSTR_GITHUB_API_URL`) points the same code path at a
    /// GitHub Enterprise or verification fake without a settings field.
    pub github_api_url: String,
    pub gitlab_url: String,
    pub namespace: String,
    pub custom_clone_base_url: String,
    pub custom_push_base_url: String,
    pub custom_ssh_target: String,
    pub custom_repo_root: String,
    /// Test-only loopback opt-in for local fake GitHub/GitLab API fixtures.
    /// Always `false` in `Default::default()` and `HostingSettings::from_env()`.
    #[doc(hidden)]
    pub allow_loopback_for_tests: bool,
}

impl Default for HostingSettings {
    fn default() -> Self {
        Self {
            default_provider: "github".to_string(),
            github_api_url: "https://api.github.com".to_string(),
            gitlab_url: "https://gitlab.com".to_string(),
            namespace: String::new(),
            custom_clone_base_url: String::new(),
            custom_push_base_url: String::new(),
            custom_ssh_target: String::new(),
            custom_repo_root: String::new(),
            allow_loopback_for_tests: false,
        }
    }
}

impl HostingSettings {
    pub fn from_env() -> Self {
        fn value(name: &str) -> String {
            std::env::var(name).unwrap_or_default().trim().to_string()
        }
        let defaults = Self::default();
        let provider = value("HKASK_GIT_NOSTR_BACKING_HOST");
        Self {
            default_provider: if provider.is_empty() {
                defaults.default_provider
            } else {
                provider
            },
            github_api_url: non_empty(value("HKASK_GIT_NOSTR_GITHUB_API_URL"))
                .unwrap_or(defaults.github_api_url),
            gitlab_url: non_empty(value("HKASK_GIT_NOSTR_GITLAB_URL"))
                .unwrap_or(defaults.gitlab_url),
            namespace: value("HKASK_GIT_NOSTR_HOSTING_NAMESPACE"),
            custom_clone_base_url: value("HKASK_GIT_NOSTR_CUSTOM_CLONE_BASE_URL"),
            custom_push_base_url: value("HKASK_GIT_NOSTR_CUSTOM_PUSH_BASE_URL"),
            custom_ssh_target: value("HKASK_GIT_NOSTR_CUSTOM_SSH_TARGET"),
            custom_repo_root: value("HKASK_GIT_NOSTR_CUSTOM_REPO_ROOT"),
            allow_loopback_for_tests: false,
        }
    }

    pub fn provider_name(&self, requested: Option<&str>) -> StringResult<String> {
        let name = requested
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .unwrap_or(&self.default_provider)
            .to_ascii_lowercase();
        match name.as_str() {
            "github" | "gitlab" | "custom" => Ok(name),
            other => Err(format!(
                "unsupported hosting provider `{other}`; use github, gitlab, or custom"
            )),
        }
    }
}

fn non_empty(value: String) -> Option<String> {
    (!value.is_empty()).then_some(value)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepositoryPlan {
    pub provider: String,
    pub owner: String,
    pub clone_url: String,
    pub push_url: String,
}

#[derive(Debug, Clone)]
pub enum HostingProvider {
    GitHub,
    GitLab,
    Custom,
}

impl HostingProvider {
    pub fn parse(name: &str) -> StringResult<Self> {
        match name {
            "github" => Ok(Self::GitHub),
            "gitlab" => Ok(Self::GitLab),
            "custom" => Ok(Self::Custom),
            other => Err(format!("unsupported hosting provider `{other}`")),
        }
    }

    pub fn name(&self) -> &'static str {
        match self {
            Self::GitHub => "github",
            Self::GitLab => "gitlab",
            Self::Custom => "custom",
        }
    }

    pub fn credential_url(&self) -> &'static str {
        match self {
            Self::GitHub => GITHUB_CREDENTIAL_URL,
            Self::GitLab => GITLAB_CREDENTIAL_URL,
            Self::Custom => CUSTOM_CREDENTIAL_URL,
        }
    }

    pub async fn login(
        &self,
        settings: &HostingSettings,
        token: &str,
        username_hint: Option<&str>,
        git: &Git,
    ) -> StringResult<String> {
        let token = token.trim();
        if token.is_empty() {
            return Err("a hosting access token is required".to_string());
        }
        if hkask_nostr_core::is_secret_key_like(token) {
            return Err("a Nostr secret key is not a hosting access token".to_string());
        }
        let username = match self {
            Self::GitHub => {
                let base = settings.github_api_url.trim_end_matches('/');
                github_get::<GitHubUser>(
                    token,
                    &format!("{base}/user"),
                    settings.allow_loopback_for_tests,
                )
                .await?
                .login
            }
            Self::GitLab => {
                let base = settings.gitlab_url.trim_end_matches('/');
                gitlab_get::<GitLabUser>(
                    token,
                    &format!("{base}/api/v4/user"),
                    settings.allow_loopback_for_tests,
                )
                .await?
                .username
            }
            Self::Custom => username_hint
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .unwrap_or("git")
                .to_string(),
        };
        credential_approve(git, self.credential_url(), &username, token).await?;
        let verified = credential_fill(git, self.credential_url()).await?;
        if verified.is_none() {
            return Err(
                "git credential approve succeeded but git credential fill returned no stored \
                 credential — configure a Git credential helper (e.g. `git config credential.helper`) \
                 before logging in"
                    .to_string(),
            );
        }
        Ok(username)
    }

    pub async fn plan(
        &self,
        settings: &HostingSettings,
        repo_id: &str,
        git: &Git,
    ) -> StringResult<RepositoryPlan> {
        validate_repo_id(repo_id)?;
        match self {
            Self::GitHub => {
                let token = github_token(git)
                    .await?
                    .ok_or_else(|| "no GitHub login; run Git Nostr login first".to_string())?;
                let owner = if settings.namespace.is_empty() {
                    let base = settings.github_api_url.trim_end_matches('/');
                    github_get::<GitHubUser>(
                        &token,
                        &format!("{base}/user"),
                        settings.allow_loopback_for_tests,
                    )
                    .await?
                    .login
                } else {
                    settings.namespace.clone()
                };
                Ok(RepositoryPlan {
                    provider: self.name().to_string(),
                    clone_url: format!("https://github.com/{owner}/{repo_id}.git"),
                    push_url: format!("ssh://git@github.com/{owner}/{repo_id}.git"),
                    owner,
                })
            }
            Self::GitLab => {
                let token = gitlab_token(git)
                    .await?
                    .ok_or_else(|| "no GitLab login; run Git Nostr login first".to_string())?;
                let base = settings.gitlab_url.trim_end_matches('/').to_string();
                let owner = if settings.namespace.is_empty() {
                    gitlab_get::<GitLabUser>(
                        &token,
                        &format!("{base}/api/v4/user"),
                        settings.allow_loopback_for_tests,
                    )
                    .await?
                    .username
                } else {
                    settings.namespace.clone()
                };
                let host = url::Url::parse(&base)
                    .ok()
                    .and_then(|url| url.host_str().map(str::to_string))
                    .ok_or_else(|| format!("invalid GitLab URL `{base}`"))?;
                Ok(RepositoryPlan {
                    provider: self.name().to_string(),
                    clone_url: format!("{base}/{owner}/{repo_id}.git"),
                    push_url: format!("ssh://git@{host}/{owner}/{repo_id}.git"),
                    owner,
                })
            }
            Self::Custom => {
                if settings.custom_clone_base_url.is_empty() {
                    return Err(
                        "custom hosting requires kask.nostr.git.custom_clone_base_url".to_string(),
                    );
                }
                let owner = if settings.namespace.is_empty() {
                    "git".to_string()
                } else {
                    settings.namespace.clone()
                };
                let clone_url = join_url(&settings.custom_clone_base_url, repo_id);
                let push_url = if settings.custom_push_base_url.is_empty() {
                    clone_url.clone()
                } else {
                    join_url(&settings.custom_push_base_url, repo_id)
                };
                Ok(RepositoryPlan {
                    provider: self.name().to_string(),
                    owner,
                    clone_url,
                    push_url,
                })
            }
        }
    }

    pub async fn provision(
        &self,
        settings: &HostingSettings,
        repo_id: &str,
        git: &Git,
    ) -> StringResult<()> {
        validate_repo_id(repo_id)?;
        match self {
            Self::GitHub => {
                let token = github_token(git)
                    .await?
                    .ok_or_else(|| "no GitHub login; run Git Nostr login first".to_string())?;
                let base = settings.github_api_url.trim_end_matches('/');
                let create_url = if settings.namespace.is_empty() {
                    format!("{base}/user/repos")
                } else {
                    format!("{base}/orgs/{}/repos", settings.namespace)
                };
                validate_hosting_api_url(&create_url, settings.allow_loopback_for_tests)?;
                let response = http_client(settings.allow_loopback_for_tests)?
                    .post(create_url)
                    .bearer_auth(&token)
                    .header("Accept", "application/vnd.github+json")
                    .header("User-Agent", "zed-kask-git-nostr")
                    .json(&json!({ "name": repo_id, "private": true }))
                    .send()
                    .await
                    .map_err(|error| format!("create GitHub repository: {error}"))?;
                if response.status() != reqwest::StatusCode::CREATED {
                    return Err(github_error("create GitHub repository", response).await);
                }
                Ok(())
            }
            Self::GitLab => {
                let token = gitlab_token(git)
                    .await?
                    .ok_or_else(|| "no GitLab login; run Git Nostr login first".to_string())?;
                let base = settings.gitlab_url.trim_end_matches('/');
                validate_hosting_api_url(base, settings.allow_loopback_for_tests)?;
                let client = http_client(settings.allow_loopback_for_tests)?;
                let mut form = vec![
                    ("name", repo_id.to_string()),
                    ("path", repo_id.to_string()),
                    ("visibility", "private".to_string()),
                ];
                if !settings.namespace.is_empty() {
                    let namespace_id =
                        gitlab_namespace_id(client, &token, base, &settings.namespace).await?;
                    form.push(("namespace_id", namespace_id.to_string()));
                }
                let response = client
                    .post(format!("{base}/api/v4/projects"))
                    .header("PRIVATE-TOKEN", &token)
                    .form(&form)
                    .send()
                    .await
                    .map_err(|error| format!("create GitLab project: {error}"))?;
                if response.status() != reqwest::StatusCode::CREATED {
                    return Err(gitlab_error("create GitLab project", response).await);
                }
                Ok(())
            }
            Self::Custom => {
                if settings.custom_repo_root.is_empty() {
                    return Err(
                        "custom hosting requires kask.nostr.git.custom_repo_root".to_string()
                    );
                }
                validate_remote_path(&settings.custom_repo_root)?;
                let repo_path = format!(
                    "{}/{}.git",
                    settings.custom_repo_root.trim_end_matches('/'),
                    repo_id
                );
                if settings.custom_ssh_target.is_empty() {
                    if PathBuf::from(&repo_path).exists() {
                        return Err(format!("custom repository already exists: {repo_path}"));
                    }
                    crate::git::reject_dash_prefixed("custom bare repository path", &repo_path)?;
                    let mut init_cmd = crate::git::git_command();
                    init_cmd
                        .args(["init", "--bare", "-b", "main", "--", &repo_path])
                        .kill_on_drop(true);
                    let output = match tokio::time::timeout(
                        Duration::from_secs(30),
                        init_cmd.output(),
                    )
                    .await
                    {
                        Ok(Ok(output)) => output,
                        Ok(Err(error)) => {
                            let _ = tokio::fs::remove_dir_all(&repo_path).await;
                            return Err(format!("initialize custom bare repository: {error}"));
                        }
                        Err(_) => {
                            let _ = tokio::fs::remove_dir_all(&repo_path).await;
                            return Err(
                                "initialize custom bare repository timed out after 30s".to_string()
                            );
                        }
                    };
                    if !output.status.success() {
                        let _ = tokio::fs::remove_dir_all(&repo_path).await;
                        return Err(format!(
                            "initialize custom bare repository: {}",
                            String::from_utf8_lossy(&output.stderr)
                        ));
                    }
                    return Ok(());
                }
                validate_ssh_target(&settings.custom_ssh_target)?;
                let mut command = Command::new("ssh");
                command
                    .arg("-o")
                    .arg("BatchMode=yes")
                    .arg(&settings.custom_ssh_target)
                    .arg("git")
                    .arg("init")
                    .arg("--bare")
                    .arg("-b")
                    .arg("main")
                    .arg(&repo_path)
                    .env("GIT_TERMINAL_PROMPT", "0")
                    .kill_on_drop(true);
                let output = tokio::time::timeout(Duration::from_secs(60), command.output())
                    .await
                    .map_err(|_| "custom SSH provisioning timed out".to_string())?
                    .map_err(|error| format!("custom SSH provisioning: {error}"))?;
                if !output.status.success() {
                    return Err(format!(
                        "custom SSH provisioning failed: {}",
                        String::from_utf8_lossy(&output.stderr)
                    ));
                }
                Ok(())
            }
        }
    }
}

const MAX_HOSTING_RESPONSE_BYTES: usize = 4 * 1024 * 1024;
static HOSTING_HTTP_CLIENT: std::sync::OnceLock<reqwest::Client> = std::sync::OnceLock::new();
static HOSTING_LOOPBACK_HTTP_CLIENT: std::sync::OnceLock<reqwest::Client> =
    std::sync::OnceLock::new();

/// SA-03: validate hosting API URLs before dispatch (https + public host in
/// production; loopback permitted only for explicit test fixtures).
fn validate_hosting_api_url(url: &str, allow_loopback: bool) -> StringResult<()> {
    let parsed =
        url::Url::parse(url).map_err(|error| format!("invalid hosting API URL: {error}"))?;
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("hosting API URL must not contain embedded credentials".to_string());
    }
    let host = parsed
        .host()
        .ok_or_else(|| "hosting API URL is missing a host".to_string())?;
    let is_loopback_host = match host {
        url::Host::Ipv4(ip) => hkask_types::net_guard::is_loopback_ip(std::net::IpAddr::V4(ip)),
        url::Host::Ipv6(ip) => hkask_types::net_guard::is_loopback_ip(std::net::IpAddr::V6(ip)),
        url::Host::Domain(domain) => hkask_types::net_guard::is_loopback_hostname(domain),
    };
    match parsed.scheme() {
        "https" => {}
        "http" if allow_loopback && is_loopback_host => {}
        scheme => {
            return Err(format!(
                "hosting API URL must use https:// (got {scheme}://)"
            ));
        }
    }
    let allowed =
        (allow_loopback && is_loopback_host) || hkask_types::net_guard::is_public_host(host);
    if !allowed {
        return Err("hosting API URL host is not a public routable address".to_string());
    }
    Ok(())
}

/// SA-03: build the hosting HTTP client through the shared SSRF-safe builder
/// (`.no_proxy()`, `Policy::none()`, connect-time `ValidatingDnsResolver`,
/// explicit connect & total timeouts).
fn http_client(allow_loopback: bool) -> StringResult<&'static reqwest::Client> {
    let slot = if allow_loopback {
        &HOSTING_LOOPBACK_HTTP_CLIENT
    } else {
        &HOSTING_HTTP_CLIENT
    };
    if let Some(client) = slot.get() {
        return Ok(client);
    }
    let client = hkask_mcp_server::http_guard::build_ssrf_safe_client(
        Duration::from_secs(30),
        allow_loopback,
    )
    .map_err(|error| format!("HTTP client: {error}"))?;
    Ok(slot.get_or_init(|| client))
}

async fn read_hosting_json_bounded<T: serde::de::DeserializeOwned>(
    response: reqwest::Response,
    label: &str,
) -> StringResult<T> {
    let bytes = hkask_mcp_server::http_guard::read_response_bytes_bounded(
        response,
        MAX_HOSTING_RESPONSE_BYTES,
    )
    .await
    .map_err(|error| format!("{label} response body read failed: {error}"))?;
    serde_json::from_slice(&bytes)
        .map_err(|error| format!("{label} response was not valid JSON: {error}"))
}

#[derive(Debug, Deserialize)]
struct GitHubUser {
    login: String,
}

#[derive(Debug, Deserialize)]
struct GitLabUser {
    username: String,
}

async fn github_get<T: serde::de::DeserializeOwned>(
    token: &str,
    url: &str,
    allow_loopback: bool,
) -> StringResult<T> {
    validate_hosting_api_url(url, allow_loopback)?;
    let response = http_client(allow_loopback)?
        .get(url)
        .bearer_auth(token)
        .header("Accept", "application/vnd.github+json")
        .header("User-Agent", "zed-kask-git-nostr")
        .send()
        .await
        .map_err(|error| format!("GitHub request failed: {error}"))?;
    if response.status() != reqwest::StatusCode::OK {
        return Err(github_error("GitHub request", response).await);
    }
    read_hosting_json_bounded(response, "GitHub").await
}

async fn github_error(action: &str, response: reqwest::Response) -> String {
    let status = response.status();
    let message = read_hosting_json_bounded::<serde_json::Value>(response, "GitHub error")
        .await
        .ok()
        .and_then(|body| {
            body.get("message")
                .and_then(|m| m.as_str())
                .map(str::to_string)
        });
    match message {
        Some(message) => format!("{action}: GitHub returned HTTP {status}: {message}"),
        None => format!("{action}: GitHub returned HTTP {status}"),
    }
}

async fn gitlab_get<T: serde::de::DeserializeOwned>(
    token: &str,
    url: &str,
    allow_loopback: bool,
) -> StringResult<T> {
    validate_hosting_api_url(url, allow_loopback)?;
    let response = http_client(allow_loopback)?
        .get(url)
        .header("PRIVATE-TOKEN", token)
        .send()
        .await
        .map_err(|error| format!("GitLab request failed: {error}"))?;
    if response.status() != reqwest::StatusCode::OK {
        return Err(gitlab_error("GitLab request", response).await);
    }
    read_hosting_json_bounded(response, "GitLab").await
}

async fn gitlab_namespace_id(
    client: &reqwest::Client,
    token: &str,
    base: &str,
    namespace: &str,
) -> StringResult<u64> {
    let response = client
        .get(format!("{base}/api/v4/namespaces"))
        .header("PRIVATE-TOKEN", token)
        .query(&[("search", namespace)])
        .send()
        .await
        .map_err(|error| format!("GitLab namespace lookup: {error}"))?;
    if response.status() != reqwest::StatusCode::OK {
        return Err(gitlab_error("GitLab namespace lookup", response).await);
    }
    let namespaces: Vec<serde_json::Value> =
        read_hosting_json_bounded(response, "GitLab namespace").await?;
    namespaces
        .iter()
        .find(|entry| entry.get("full_path").and_then(|v| v.as_str()) == Some(namespace))
        .or_else(|| namespaces.first())
        .and_then(|entry| entry.get("id").and_then(|v| v.as_u64()))
        .ok_or_else(|| format!("GitLab namespace `{namespace}` was not found"))
}

async fn gitlab_error(action: &str, response: reqwest::Response) -> String {
    let status = response.status();
    let message = read_hosting_json_bounded::<serde_json::Value>(response, "GitLab error")
        .await
        .ok()
        .and_then(|body| {
            body.get("message")
                .or_else(|| body.get("error"))
                .and_then(|m| m.as_str())
                .map(str::to_string)
        });
    match message {
        Some(message) => format!("{action}: GitLab returned HTTP {status}: {message}"),
        None => format!("{action}: GitLab returned HTTP {status}"),
    }
}

async fn github_token(git: &Git) -> StringResult<Option<String>> {
    Ok(credential_fill(git, GITHUB_CREDENTIAL_URL)
        .await?
        .map(|(_, token)| token))
}

async fn gitlab_token(git: &Git) -> StringResult<Option<String>> {
    Ok(credential_fill(git, GITLAB_CREDENTIAL_URL)
        .await?
        .map(|(_, token)| token))
}

async fn credential_fill(
    git: &Git,
    credential_url: &str,
) -> StringResult<Option<(String, String)>> {
    let input = format!("url={credential_url}\n\n");
    let output = git
        .run(
            &["-c", "credential.interactive=false", "credential", "fill"],
            Some(&input),
            Duration::from_secs(30),
        )
        .await?;
    if !output.success {
        return Ok(None);
    }
    let mut username = None;
    let mut password = None;
    for line in output.stdout.lines() {
        if let Some(value) = line.strip_prefix("username=") {
            username = Some(value.to_string());
        } else if let Some(value) = line.strip_prefix("password=") {
            password = Some(value.to_string());
        }
    }
    match (username, password) {
        (Some(username), Some(password)) if !password.is_empty() => Ok(Some((username, password))),
        _ => Ok(None),
    }
}

async fn credential_approve(
    git: &Git,
    credential_url: &str,
    username: &str,
    password: &str,
) -> StringResult<()> {
    let input = format!("url={credential_url}\nusername={username}\npassword={password}\n\n");
    let output = git
        .run(
            &["credential", "approve"],
            Some(&input),
            Duration::from_secs(30),
        )
        .await?;
    output.ensure("git credential approve")
}

fn validate_repo_id(repo_id: &str) -> StringResult<()> {
    if repo_id.is_empty()
        || repo_id.len() > 100
        || !repo_id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
    {
        return Err(format!(
            "repository id `{repo_id}` must be 1-100 ASCII letters, digits, '-', '_' or '.'"
        ));
    }
    Ok(())
}

fn validate_remote_path(path: &str) -> StringResult<()> {
    if path.is_empty()
        || !path.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'/' | b'_' | b'-' | b'.' | b'~')
        })
    {
        return Err("custom_repo_root contains characters that are unsafe for SSH".to_string());
    }
    Ok(())
}

fn validate_ssh_target(target: &str) -> StringResult<()> {
    if target.is_empty()
        || target.starts_with('-')
        || !target
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'@' | b'.' | b'_' | b'-'))
    {
        return Err("custom_ssh_target must be a plain user@host".to_string());
    }
    Ok(())
}

fn join_url(base: &str, repo_id: &str) -> String {
    format!("{}/{}.git", base.trim_end_matches('/'), repo_id)
}

pub fn copy_dir_recursive(
    source: &std::path::Path,
    target: &std::path::Path,
) -> StringResult<usize> {
    std::fs::create_dir_all(target)
        .map_err(|error| format!("create {}: {error}", target.display()))?;
    let mut copied = 0;
    for entry in
        std::fs::read_dir(source).map_err(|error| format!("read {}: {error}", source.display()))?
    {
        let entry = entry.map_err(|error| format!("read directory entry: {error}"))?;
        let file_type = entry
            .file_type()
            .map_err(|error| format!("read file type: {error}"))?;
        let destination = target.join(entry.file_name());
        if file_type.is_dir() {
            copied += copy_dir_recursive(&entry.path(), &destination)?;
        } else if file_type.is_file() {
            std::fs::copy(entry.path(), &destination)
                .map_err(|error| format!("copy {}: {error}", entry.path().display()))?;
            copied += 1;
        }
    }
    Ok(copied)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_names_and_unsafe_inputs_are_checked() {
        let settings = HostingSettings::default();
        assert_eq!(settings.provider_name(None).unwrap(), "github");
        assert_eq!(settings.provider_name(Some("gitlab")).unwrap(), "gitlab");
        assert_eq!(settings.provider_name(Some("custom")).unwrap(), "custom");
        assert!(settings.provider_name(Some("sourcehut")).is_err());
        assert!(validate_ssh_target("-oProxyCommand=evil").is_err());
        assert!(validate_ssh_target("git@example.com").is_ok());
        assert!(validate_remote_path("/srv/git; rm -rf /").is_err());
        assert!(validate_repo_id("../escape").is_err());
    }

    #[test]
    fn custom_urls_join_cleanly() {
        assert_eq!(
            join_url("ssh://git@example.com/srv/git/", "repo"),
            "ssh://git@example.com/srv/git/repo.git"
        );
    }

    #[test]
    fn hosting_http_guard_refuses_private_and_loopback_urls_in_production() {
        assert!(validate_hosting_api_url("https://api.github.com/user", false).is_ok());
        assert!(validate_hosting_api_url("https://gitlab.com/api/v4/user", false).is_ok());
        assert!(validate_hosting_api_url("http://api.github.com/user", false).is_err());
        assert!(validate_hosting_api_url("https://127.0.0.1:8080/user", false).is_err());
        assert!(validate_hosting_api_url("https://169.254.169.254/latest", false).is_err());
        assert!(validate_hosting_api_url("https://user:pass@api.github.com/user", false).is_err());
        assert!(validate_hosting_api_url("http://api.github.com/user", true).is_err());
        assert!(validate_hosting_api_url("http://127.0.0.1:8080/user", true).is_ok());
    }

    #[tokio::test]
    async fn custom_provider_provisions_a_real_local_bare_repository() {
        let dir = tempfile::tempdir().expect("temp dir");
        let root = dir.path().join("repos");
        std::fs::create_dir_all(&root).unwrap();
        let settings = HostingSettings {
            custom_clone_base_url: format!("file://{}", root.display()),
            custom_repo_root: root.to_string_lossy().to_string(),
            ..HostingSettings::default()
        };
        let git = Git::new(dir.path());
        let provider = HostingProvider::Custom;
        let plan = provider
            .plan(&settings, "demo", &git)
            .await
            .expect("custom plan");
        assert_eq!(
            plan.clone_url,
            format!("file://{}/demo.git", root.display())
        );
        provider
            .provision(&settings, "demo", &git)
            .await
            .expect("custom provision");
        assert!(root.join("demo.git").is_dir());
        let clone = dir.path().join("clone");
        let output =
            crate::git::Git::clone_repository(&plan.clone_url, &clone, crate::git::NETWORK_TIMEOUT)
                .await
                .expect("clone runs");
        output.ensure("clone custom bare repository").unwrap();
    }
}
