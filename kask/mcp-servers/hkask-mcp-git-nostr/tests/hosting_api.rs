//! Hosting API verification against a loopback fake REST server.
//!
//! The GitHub and GitLab provisioning paths were code-complete but never
//! executed: GitHub's API base was hardcoded and GitLab's configurable URL
//! had no coverage. These tests drive login, plan, and provision for both
//! providers through a local fake that records method, path, headers, and
//! body, so URL construction, auth headers, namespace resolution, form
//! encoding, and error mapping are verified without external calls.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

use hkask_mcp_git_nostr::git::Git;
use hkask_mcp_git_nostr::hosting::{HostingProvider, HostingSettings};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

#[derive(Debug, Clone)]
struct RecordedRequest {
    method: String,
    path: String,
    headers: BTreeMap<String, String>,
    body: String,
}

struct FakeApi {
    base_url: String,
    requests: Arc<Mutex<Vec<RecordedRequest>>>,
}

impl FakeApi {
    async fn start(
        responder: impl Fn(&RecordedRequest) -> (u16, String) + Send + Sync + 'static,
    ) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind fake api");
        let addr = listener.local_addr().expect("fake api addr");
        let requests = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&requests);
        let responder = Arc::new(responder);
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let log = Arc::clone(&log);
                let responder = Arc::clone(&responder);
                tokio::spawn(async move {
                    let Some(request) = read_request(&mut socket).await else {
                        return;
                    };
                    let (status, body) = responder(&request);
                    log.lock().expect("request log").push(request);
                    let reason = match status {
                        200 => "OK",
                        201 => "Created",
                        400 => "Bad Request",
                        401 => "Unauthorized",
                        403 => "Forbidden",
                        404 => "Not Found",
                        422 => "Unprocessable Entity",
                        _ => "Status",
                    };
                    let response = format!(
                        "HTTP/1.1 {status} {reason}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = socket.write_all(response.as_bytes()).await;
                    let _ = socket.shutdown().await;
                });
            }
        });
        Self {
            base_url: format!("http://{addr}"),
            requests,
        }
    }

    fn requests(&self) -> Vec<RecordedRequest> {
        self.requests.lock().expect("request log").clone()
    }
}

async fn read_request(socket: &mut TcpStream) -> Option<RecordedRequest> {
    let mut buf = Vec::new();
    let mut chunk = [0_u8; 4096];
    let header_end = loop {
        let n = socket.read(&mut chunk).await.ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(position) = buf.windows(4).position(|window| window == b"\r\n\r\n") {
            break position + 4;
        }
        if buf.len() > 64 * 1024 {
            return None;
        }
    };
    let head = String::from_utf8_lossy(&buf[..header_end]).to_string();
    let content_length = head
        .lines()
        .find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.trim()
                .eq_ignore_ascii_case("content-length")
                .then(|| value.trim().parse::<usize>().ok())
                .flatten()
        })
        .unwrap_or(0);
    while buf.len() < header_end + content_length {
        let n = socket.read(&mut chunk).await.ok()?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
    }
    let mut lines = head.lines();
    let mut request_line = lines.next().unwrap_or_default().split_whitespace();
    let method = request_line.next().unwrap_or_default().to_string();
    let path = request_line.next().unwrap_or_default().to_string();
    let mut headers = BTreeMap::new();
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_string());
        }
    }
    let body_end = (header_end + content_length).min(buf.len());
    let body = String::from_utf8_lossy(&buf[header_end..body_end]).to_string();
    Some(RecordedRequest {
        method,
        path,
        headers,
        body,
    })
}

fn isolated_git(dir: &Path) -> Git {
    let home = dir.join("home");
    std::fs::create_dir_all(&home).expect("home dir");
    Git::new(dir)
        .with_env("HOME", home.to_string_lossy().to_string())
        .with_env("GIT_CONFIG_NOSYSTEM", "1")
}

async fn git_with_credential_store(dir: &Path) -> Git {
    let git = isolated_git(dir);
    git.init().await.expect("git init");
    let store = dir.join("git-credentials");
    git.config_set(
        "credential.helper",
        &format!("store --file {}", store.display()),
    )
    .await
    .expect("credential store helper");
    git
}

async fn git_with_token(dir: &Path, token: &str) -> Git {
    let git = isolated_git(dir);
    git.init().await.expect("git init");
    git.config_set(
        "credential.helper",
        &format!("!f() {{ echo username=tester; echo password={token}; }}; f"),
    )
    .await
    .expect("credential helper");
    git
}

fn settings_with_github_api(base: &str) -> HostingSettings {
    HostingSettings {
        github_api_url: base.to_string(),
        allow_loopback_for_tests: true,
        ..HostingSettings::default()
    }
}

fn settings_with_gitlab(base: &str) -> HostingSettings {
    HostingSettings {
        gitlab_url: base.to_string(),
        allow_loopback_for_tests: true,
        ..HostingSettings::default()
    }
}

#[tokio::test]
async fn github_login_verifies_token_and_sends_expected_headers() {
    let api = FakeApi::start(
        |request| match (request.method.as_str(), request.path.as_str()) {
            ("GET", "/user") => (200, r#"{"login":"octocat"}"#.to_string()),
            _ => (404, r#"{"message":"unexpected"}"#.to_string()),
        },
    )
    .await;
    let dir = tempfile::tempdir().expect("temp dir");
    let git = git_with_credential_store(dir.path()).await;
    let settings = settings_with_github_api(&api.base_url);

    let username = HostingProvider::GitHub
        .login(&settings, "ghp_test123", None, &git)
        .await
        .expect("github login");
    assert_eq!(username, "octocat");

    let requests = api.requests();
    assert_eq!(requests.len(), 1);
    let request = &requests[0];
    assert_eq!(request.method, "GET");
    assert_eq!(request.path, "/user");
    assert_eq!(
        request.headers.get("authorization").map(String::as_str),
        Some("Bearer ghp_test123")
    );
    assert_eq!(
        request.headers.get("accept").map(String::as_str),
        Some("application/vnd.github+json")
    );
    assert_eq!(
        request.headers.get("user-agent").map(String::as_str),
        Some("zed-kask-git-nostr")
    );
}

#[tokio::test]
async fn github_plan_uses_authenticated_owner_and_constructs_urls() {
    let api = FakeApi::start(
        |request| match (request.method.as_str(), request.path.as_str()) {
            ("GET", "/user") => (200, r#"{"login":"octocat"}"#.to_string()),
            _ => (404, r#"{"message":"unexpected"}"#.to_string()),
        },
    )
    .await;
    let dir = tempfile::tempdir().expect("temp dir");
    let git = git_with_token(dir.path(), "ghp_test123").await;
    let settings = settings_with_github_api(&api.base_url);

    let plan = HostingProvider::GitHub
        .plan(&settings, "my-repo", &git)
        .await
        .expect("github plan");
    assert_eq!(plan.provider, "github");
    assert_eq!(plan.owner, "octocat");
    assert_eq!(plan.clone_url, "https://github.com/octocat/my-repo.git");
    assert_eq!(plan.push_url, "ssh://git@github.com/octocat/my-repo.git");
}

#[tokio::test]
async fn github_plan_with_namespace_skips_user_lookup() {
    let api = FakeApi::start(|_| (500, r#"{"message":"must not be called"}"#.to_string())).await;
    let dir = tempfile::tempdir().expect("temp dir");
    let git = git_with_token(dir.path(), "ghp_test123").await;
    let settings = HostingSettings {
        namespace: "acme".to_string(),
        ..settings_with_github_api(&api.base_url)
    };

    let plan = HostingProvider::GitHub
        .plan(&settings, "my-repo", &git)
        .await
        .expect("github plan");
    assert_eq!(plan.owner, "acme");
    assert_eq!(plan.clone_url, "https://github.com/acme/my-repo.git");
    assert!(
        api.requests().is_empty(),
        "namespace plan must not call the API"
    );
}

#[tokio::test]
async fn github_plan_without_login_reports_missing_credential() {
    let api = FakeApi::start(|_| (500, "{}".to_string())).await;
    let dir = tempfile::tempdir().expect("temp dir");
    let git = isolated_git(dir.path());
    git.init().await.expect("git init");
    let settings = settings_with_github_api(&api.base_url);

    let error = HostingProvider::GitHub
        .plan(&settings, "my-repo", &git)
        .await
        .expect_err("plan must fail without login");
    assert!(error.contains("no GitHub login"), "{error}");
    assert!(api.requests().is_empty());
}

#[tokio::test]
async fn github_provision_creates_user_and_org_repositories() {
    let api = FakeApi::start(
        |request| match (request.method.as_str(), request.path.as_str()) {
            ("POST", "/user/repos") | ("POST", "/orgs/acme/repos") => {
                (201, r#"{"name":"my-repo"}"#.to_string())
            }
            _ => (404, r#"{"message":"unexpected"}"#.to_string()),
        },
    )
    .await;
    let dir = tempfile::tempdir().expect("temp dir");
    let git = git_with_token(dir.path(), "ghp_test123").await;

    let settings = settings_with_github_api(&api.base_url);
    HostingProvider::GitHub
        .provision(&settings, "my-repo", &git)
        .await
        .expect("user provision");

    let settings = HostingSettings {
        namespace: "acme".to_string(),
        ..settings_with_github_api(&api.base_url)
    };
    HostingProvider::GitHub
        .provision(&settings, "my-repo", &git)
        .await
        .expect("org provision");

    let requests = api.requests();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0].path, "/user/repos");
    assert_eq!(requests[1].path, "/orgs/acme/repos");
    for request in &requests {
        assert_eq!(
            request.headers.get("authorization").map(String::as_str),
            Some("Bearer ghp_test123")
        );
        let body: serde_json::Value = serde_json::from_str(&request.body).expect("json body");
        assert_eq!(
            body,
            serde_json::json!({"name": "my-repo", "private": true})
        );
    }
}

#[tokio::test]
async fn github_provision_surfaces_api_error_message() {
    let api = FakeApi::start(|_| {
        (
            422,
            r#"{"message":"name already exists on this account"}"#.to_string(),
        )
    })
    .await;
    let dir = tempfile::tempdir().expect("temp dir");
    let git = git_with_token(dir.path(), "ghp_test123").await;
    let settings = settings_with_github_api(&api.base_url);

    let error = HostingProvider::GitHub
        .provision(&settings, "my-repo", &git)
        .await
        .expect_err("provision must fail");
    assert!(error.contains("HTTP 422"), "{error}");
    assert!(
        error.contains("name already exists on this account"),
        "{error}"
    );
}

#[tokio::test]
async fn gitlab_login_verifies_token_with_private_token_header() {
    let api = FakeApi::start(
        |request| match (request.method.as_str(), request.path.as_str()) {
            ("GET", "/api/v4/user") => (200, r#"{"username":"root"}"#.to_string()),
            _ => (404, r#"{"message":"unexpected"}"#.to_string()),
        },
    )
    .await;
    let dir = tempfile::tempdir().expect("temp dir");
    let git = git_with_credential_store(dir.path()).await;
    let settings = settings_with_gitlab(&api.base_url);

    let username = HostingProvider::GitLab
        .login(&settings, "glpat_test", None, &git)
        .await
        .expect("gitlab login");
    assert_eq!(username, "root");

    let requests = api.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].path, "/api/v4/user");
    assert_eq!(
        requests[0].headers.get("private-token").map(String::as_str),
        Some("glpat_test")
    );
}

#[tokio::test]
async fn gitlab_plan_derives_clone_and_ssh_urls_from_instance() {
    let api = FakeApi::start(
        |request| match (request.method.as_str(), request.path.as_str()) {
            ("GET", "/api/v4/user") => (200, r#"{"username":"root"}"#.to_string()),
            _ => (404, r#"{"message":"unexpected"}"#.to_string()),
        },
    )
    .await;
    let dir = tempfile::tempdir().expect("temp dir");
    let git = git_with_token(dir.path(), "glpat_test").await;
    let settings = settings_with_gitlab(&api.base_url);

    let plan = HostingProvider::GitLab
        .plan(&settings, "my-repo", &git)
        .await
        .expect("gitlab plan");
    assert_eq!(plan.provider, "gitlab");
    assert_eq!(plan.owner, "root");
    assert_eq!(plan.clone_url, format!("{}/root/my-repo.git", api.base_url));
    assert_eq!(plan.push_url, "ssh://git@127.0.0.1/root/my-repo.git");
}

#[tokio::test]
async fn gitlab_provision_resolves_namespace_and_posts_form() {
    let api = FakeApi::start(|request| {
        if request.method == "GET" && request.path.starts_with("/api/v4/namespaces") {
            return (200, r#"[{"id":7,"full_path":"platform"}]"#.to_string());
        }
        if request.method == "POST" && request.path == "/api/v4/projects" {
            return (201, r#"{"id":1}"#.to_string());
        }
        (404, r#"{"message":"unexpected"}"#.to_string())
    })
    .await;
    let dir = tempfile::tempdir().expect("temp dir");
    let git = git_with_token(dir.path(), "glpat_test").await;
    let settings = HostingSettings {
        namespace: "platform".to_string(),
        ..settings_with_gitlab(&api.base_url)
    };

    HostingProvider::GitLab
        .provision(&settings, "my-repo", &git)
        .await
        .expect("gitlab provision");

    let requests = api.requests();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0].method, "GET");
    assert!(requests[0].path.starts_with("/api/v4/namespaces"));
    assert!(
        requests[0].path.contains("search=platform"),
        "{}",
        requests[0].path
    );
    assert_eq!(
        requests[0].headers.get("private-token").map(String::as_str),
        Some("glpat_test")
    );
    assert_eq!(requests[1].method, "POST");
    assert_eq!(requests[1].path, "/api/v4/projects");
    assert_eq!(
        requests[1].headers.get("content-type").map(String::as_str),
        Some("application/x-www-form-urlencoded")
    );
    for field in [
        "name=my-repo",
        "path=my-repo",
        "visibility=private",
        "namespace_id=7",
    ] {
        assert!(
            requests[1].body.contains(field),
            "missing {field} in {}",
            requests[1].body
        );
    }
}

#[tokio::test]
async fn gitlab_provision_surfaces_api_error_message() {
    let api = FakeApi::start(|request| {
        if request.method == "POST" && request.path == "/api/v4/projects" {
            return (400, r#"{"message":"has already been taken"}"#.to_string());
        }
        (404, r#"{"message":"unexpected"}"#.to_string())
    })
    .await;
    let dir = tempfile::tempdir().expect("temp dir");
    let git = git_with_token(dir.path(), "glpat_test").await;
    let settings = settings_with_gitlab(&api.base_url);

    let error = HostingProvider::GitLab
        .provision(&settings, "my-repo", &git)
        .await
        .expect_err("provision must fail");
    assert!(error.contains("HTTP 400"), "{error}");
    assert!(error.contains("has already been taken"), "{error}");
}
