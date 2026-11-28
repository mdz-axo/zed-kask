//! Loopback Git Smart-HTTP server (`127.0.0.1:<port>`) for `hkask-mcp-nostr-grasp`.
//!
//! Enforces:
//! - `Origin` header refusal (`403 Forbidden`)
//! - `Host` header check (loopback or configured `public_host`)
//! - Allowlisted `<npub>` author check + safe `<repo>.git` path validation
//! - Two-tier push gate: loopback pushes permitted for allowlisted authors;
//!   non-loopback (`public_host`) `git-receive-pack` refused (`403 Forbidden`)
//! - Disk quota check (`max_bytes` -> `507 Insufficient Storage`)

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::process::Stdio;
use std::sync::Arc;

use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::body::Incoming;
use hyper::header::{CONTENT_TYPE, HOST, ORIGIN};
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use tokio::io::AsyncWriteExt;
use tokio::net::TcpListener;
use tokio::process::Command;

use crate::server::GraspState;

const MAX_SMART_HTTP_BODY_BYTES: usize = 64 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HostClass {
    Loopback,
    Public,
    Foreign,
}

impl HostClass {
    fn as_str(self) -> &'static str {
        match self {
            Self::Loopback => "loopback",
            Self::Public => "public",
            Self::Foreign => "foreign",
        }
    }
}

pub async fn bind(port: u16) -> std::io::Result<(TcpListener, SocketAddr)> {
    let addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port);
    let listener = TcpListener::bind(addr).await?;
    let local = listener.local_addr()?;
    Ok((listener, local))
}

pub async fn serve(listener: TcpListener, state: Arc<GraspState>, bound_port: u16) {
    loop {
        let Ok((stream, _peer)) = listener.accept().await else {
            continue;
        };
        let state = Arc::clone(&state);
        tokio::spawn(async move {
            let io = TokioIo::new(stream);
            let service =
                service_fn(move |req| handle_request(req, Arc::clone(&state), bound_port));
            if let Err(err) = http1::Builder::new().serve_connection(io, service).await {
                tracing::debug!(%err, "grasp HTTP connection closed");
            }
        });
    }
}

fn classify_host(
    host_header: Option<&str>,
    bound_port: u16,
    public_host: Option<&str>,
) -> HostClass {
    let Some(raw) = host_header else {
        return HostClass::Foreign;
    };
    let lower = raw.trim().to_ascii_lowercase();
    if lower == format!("127.0.0.1:{bound_port}")
        || lower == "127.0.0.1"
        || lower == format!("localhost:{bound_port}")
        || lower == "localhost"
        || lower == format!("[::1]:{bound_port}")
        || lower == "[::1]"
    {
        return HostClass::Loopback;
    }
    if let Some(pub_host) = public_host
        && lower == pub_host
    {
        return HostClass::Public;
    }
    HostClass::Foreign
}

fn text_response(status: StatusCode, body: impl Into<String>) -> Response<Full<Bytes>> {
    Response::builder()
        .status(status)
        .header(CONTENT_TYPE, "text/plain; charset=utf-8")
        .body(Full::new(Bytes::from(body.into())))
        .expect("valid text response")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GitService {
    UploadPack,
    ReceivePack,
}

impl GitService {
    fn as_git_subcommand(self) -> &'static str {
        match self {
            Self::UploadPack => "upload-pack",
            Self::ReceivePack => "receive-pack",
        }
    }

    fn service_name(self) -> &'static str {
        match self {
            Self::UploadPack => "git-upload-pack",
            Self::ReceivePack => "git-receive-pack",
        }
    }
}

async fn handle_request(
    req: Request<Incoming>,
    state: Arc<GraspState>,
    bound_port: u16,
) -> Result<Response<Full<Bytes>>, hyper::Error> {
    let method = req.method().clone();
    let path = req.uri().path().to_string();
    let query = req.uri().query().unwrap_or("").to_string();

    if req.headers().contains_key(ORIGIN) {
        state.record_decision(
            method.as_str(),
            &path,
            "origin",
            StatusCode::FORBIDDEN.as_u16(),
            "refused: Origin header not permitted",
        );
        return Ok(text_response(
            StatusCode::FORBIDDEN,
            "Origin header is not permitted on this Grasp server",
        ));
    }

    let host_header = req.headers().get(HOST).and_then(|v| v.to_str().ok());
    let host_class = classify_host(host_header, bound_port, state.config.public_host.as_deref());
    if host_class == HostClass::Foreign {
        state.record_decision(
            method.as_str(),
            &path,
            host_class.as_str(),
            StatusCode::FORBIDDEN.as_u16(),
            "refused: foreign Host header",
        );
        return Ok(text_response(
            StatusCode::FORBIDDEN,
            "Foreign Host header refused",
        ));
    }

    let Some((owner_npub, repo_id, tail)) = parse_git_path(&path) else {
        state.record_decision(
            method.as_str(),
            &path,
            host_class.as_str(),
            StatusCode::NOT_FOUND.as_u16(),
            "not_found: invalid repository path",
        );
        return Ok(text_response(StatusCode::NOT_FOUND, "Not found"));
    };

    let Ok((owner_pubkey, repo_path)) = state.store.resolve_bare_repo_path(owner_npub, repo_id)
    else {
        state.record_decision(
            method.as_str(),
            &path,
            host_class.as_str(),
            StatusCode::BAD_REQUEST.as_u16(),
            "refused: invalid owner npub or repo name",
        );
        return Ok(text_response(
            StatusCode::BAD_REQUEST,
            "Invalid owner npub or repository name",
        ));
    };

    match (&method, tail) {
        (&Method::GET, "info/refs") => {
            let service = match parse_service_query(&query) {
                Some(svc) => svc,
                None => {
                    state.record_decision(
                        "GET",
                        &path,
                        host_class.as_str(),
                        StatusCode::FORBIDDEN.as_u16(),
                        "refused: dumb HTTP or unknown git service",
                    );
                    return Ok(text_response(
                        StatusCode::FORBIDDEN,
                        "Smart HTTP service parameter required",
                    ));
                }
            };

            if service == GitService::ReceivePack {
                if let Some(resp) = check_push_gate(&state, host_class, owner_pubkey, &path, "GET")
                {
                    return Ok(resp);
                }
                if let Err(err) = state.store.ensure_bare_repo(owner_npub, repo_id).await {
                    state.record_decision(
                        "GET",
                        &path,
                        host_class.as_str(),
                        StatusCode::INTERNAL_SERVER_ERROR.as_u16(),
                        format!("repo init failed: {err}"),
                    );
                    return Ok(text_response(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "Failed to initialize bare repository",
                    ));
                }
            } else if !repo_path.join("HEAD").exists() {
                state.record_decision(
                    "GET",
                    &path,
                    host_class.as_str(),
                    StatusCode::NOT_FOUND.as_u16(),
                    "not_found: repository does not exist",
                );
                return Ok(text_response(StatusCode::NOT_FOUND, "Repository not found"));
            }

            match run_git_advertise_refs(&repo_path, service).await {
                Ok(body) => {
                    state.record_decision(
                        "GET",
                        &path,
                        host_class.as_str(),
                        StatusCode::OK.as_u16(),
                        format!("admitted: advertise {}", service.service_name()),
                    );
                    let content_type =
                        format!("application/x-{}-advertisement", service.service_name());
                    Ok(Response::builder()
                        .status(StatusCode::OK)
                        .header(CONTENT_TYPE, content_type)
                        .body(Full::new(Bytes::from(body)))
                        .expect("valid smart-http response"))
                }
                Err(err) => {
                    state.record_decision(
                        "GET",
                        &path,
                        host_class.as_str(),
                        StatusCode::INTERNAL_SERVER_ERROR.as_u16(),
                        format!("git error: {err}"),
                    );
                    Ok(text_response(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        err.to_string(),
                    ))
                }
            }
        }
        (&Method::POST, "git-upload-pack") => {
            if !repo_path.join("HEAD").exists() {
                state.record_decision(
                    "POST",
                    &path,
                    host_class.as_str(),
                    StatusCode::NOT_FOUND.as_u16(),
                    "not_found: repository does not exist",
                );
                return Ok(text_response(StatusCode::NOT_FOUND, "Repository not found"));
            }
            let body = match collect_bounded_body(req).await {
                Ok(b) => b,
                Err(status) => {
                    state.record_decision(
                        "POST",
                        &path,
                        host_class.as_str(),
                        status.as_u16(),
                        "refused: body too large or unreadable",
                    );
                    return Ok(text_response(status, "Request body rejected"));
                }
            };
            match run_git_rpc(&repo_path, GitService::UploadPack, &body).await {
                Ok(out) => {
                    state.record_decision(
                        "POST",
                        &path,
                        host_class.as_str(),
                        StatusCode::OK.as_u16(),
                        "admitted: git-upload-pack",
                    );
                    Ok(Response::builder()
                        .status(StatusCode::OK)
                        .header(CONTENT_TYPE, "application/x-git-upload-pack-result")
                        .body(Full::new(Bytes::from(out)))
                        .expect("valid upload-pack response"))
                }
                Err(err) => {
                    state.record_decision(
                        "POST",
                        &path,
                        host_class.as_str(),
                        StatusCode::INTERNAL_SERVER_ERROR.as_u16(),
                        format!("git-upload-pack error: {err}"),
                    );
                    Ok(text_response(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        err.to_string(),
                    ))
                }
            }
        }
        (&Method::POST, "git-receive-pack") => {
            if let Some(resp) = check_push_gate(&state, host_class, owner_pubkey, &path, "POST") {
                return Ok(resp);
            }
            if let Err(err) = state.store.ensure_bare_repo(owner_npub, repo_id).await {
                state.record_decision(
                    "POST",
                    &path,
                    host_class.as_str(),
                    StatusCode::INTERNAL_SERVER_ERROR.as_u16(),
                    format!("repo init failed: {err}"),
                );
                return Ok(text_response(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "Failed to initialize bare repository",
                ));
            }
            let body = match collect_bounded_body(req).await {
                Ok(b) => b,
                Err(status) => {
                    state.record_decision(
                        "POST",
                        &path,
                        host_class.as_str(),
                        status.as_u16(),
                        "refused: push body too large or unreadable",
                    );
                    return Ok(text_response(status, "Push body rejected"));
                }
            };
            match run_git_rpc(&repo_path, GitService::ReceivePack, &body).await {
                Ok(out) => {
                    state.record_decision(
                        "POST",
                        &path,
                        host_class.as_str(),
                        StatusCode::OK.as_u16(),
                        "admitted: git-receive-pack",
                    );
                    Ok(Response::builder()
                        .status(StatusCode::OK)
                        .header(CONTENT_TYPE, "application/x-git-receive-pack-result")
                        .body(Full::new(Bytes::from(out)))
                        .expect("valid receive-pack response"))
                }
                Err(err) => {
                    state.record_decision(
                        "POST",
                        &path,
                        host_class.as_str(),
                        StatusCode::INTERNAL_SERVER_ERROR.as_u16(),
                        format!("git-receive-pack error: {err}"),
                    );
                    Ok(text_response(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        err.to_string(),
                    ))
                }
            }
        }
        _ => {
            state.record_decision(
                method.as_str(),
                &path,
                host_class.as_str(),
                StatusCode::METHOD_NOT_ALLOWED.as_u16(),
                "refused: unsupported method or endpoint",
            );
            Ok(text_response(
                StatusCode::METHOD_NOT_ALLOWED,
                "Method not allowed",
            ))
        }
    }
}

fn check_push_gate(
    state: &GraspState,
    host_class: HostClass,
    owner_pubkey: [u8; 32],
    path: &str,
    method: &str,
) -> Option<Response<Full<Bytes>>> {
    if host_class != HostClass::Loopback {
        state.record_decision(
            method,
            path,
            host_class.as_str(),
            StatusCode::FORBIDDEN.as_u16(),
            "refused: public-host git-receive-pack disabled without verified NIP-34 authorization",
        );
        return Some(text_response(
            StatusCode::FORBIDDEN,
            "Public-host push is refused on this local Grasp sidecar",
        ));
    }
    if !state.config.allowed_authors.contains(&owner_pubkey) {
        state.record_decision(
            method,
            path,
            host_class.as_str(),
            StatusCode::FORBIDDEN.as_u16(),
            "refused: repository owner is not on allowed_authors",
        );
        return Some(text_response(
            StatusCode::FORBIDDEN,
            "Owner is not on this Grasp server's allowlist",
        ));
    }
    if state.config.max_bytes > 0 && state.store.total_bytes() >= state.config.max_bytes {
        state.record_decision(
            method,
            path,
            host_class.as_str(),
            StatusCode::INSUFFICIENT_STORAGE.as_u16(),
            "refused: disk quota exceeded",
        );
        return Some(text_response(
            StatusCode::INSUFFICIENT_STORAGE,
            "Local Grasp storage quota exceeded",
        ));
    }
    None
}

fn parse_git_path(path: &str) -> Option<(&str, &str, &str)> {
    let trimmed = path.strip_prefix('/')?;
    let mut parts = trimmed.splitn(3, '/');
    let owner = parts.next()?;
    let repo_dot_git = parts.next()?;
    let tail = parts.next()?;
    let repo_id = repo_dot_git.strip_suffix(".git")?;
    if owner.is_empty() || repo_id.is_empty() || tail.is_empty() {
        return None;
    }
    Some((owner, repo_id, tail))
}

fn parse_service_query(query: &str) -> Option<GitService> {
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=')
            && k == "service"
        {
            return match v {
                "git-upload-pack" => Some(GitService::UploadPack),
                "git-receive-pack" => Some(GitService::ReceivePack),
                _ => None,
            };
        }
    }
    None
}

async fn collect_bounded_body(req: Request<Incoming>) -> Result<Vec<u8>, StatusCode> {
    let collected = req
        .into_body()
        .collect()
        .await
        .map_err(|_| StatusCode::BAD_REQUEST)?;
    let bytes = collected.to_bytes();
    if bytes.len() > MAX_SMART_HTTP_BODY_BYTES {
        return Err(StatusCode::PAYLOAD_TOO_LARGE);
    }
    Ok(bytes.to_vec())
}

#[derive(Debug, thiserror::Error)]
enum GitRpcError {
    #[error("failed to spawn git: {0}")]
    Spawn(#[source] std::io::Error),
    #[error("failed writing git stdin: {0}")]
    WriteStdin(#[source] std::io::Error),
    #[error("failed awaiting git: {0}")]
    Wait(#[source] std::io::Error),
    #[error("{0}")]
    Failed(String),
}

async fn run_git_advertise_refs(
    repo_path: &std::path::Path,
    service: GitService,
) -> Result<Vec<u8>, GitRpcError> {
    let output = Command::new("git")
        .arg(service.as_git_subcommand())
        .arg("--stateless-rpc")
        .arg("--advertise-refs")
        .arg(repo_path)
        .output()
        .await
        .map_err(GitRpcError::Spawn)?;
    if !output.status.success() {
        return Err(GitRpcError::Failed(
            String::from_utf8_lossy(&output.stderr).trim().to_string(),
        ));
    }
    let header_line = format!("# service={}\n", service.service_name());
    let pkt_len = header_line.len() + 4;
    let mut response = format!("{pkt_len:04x}{header_line}0000").into_bytes();
    response.extend_from_slice(&output.stdout);
    Ok(response)
}

async fn run_git_rpc(
    repo_path: &std::path::Path,
    service: GitService,
    input: &[u8],
) -> Result<Vec<u8>, GitRpcError> {
    let mut child = Command::new("git")
        .arg(service.as_git_subcommand())
        .arg("--stateless-rpc")
        .arg(repo_path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(GitRpcError::Spawn)?;

    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(input)
            .await
            .map_err(GitRpcError::WriteStdin)?;
    }
    let output = child.wait_with_output().await.map_err(GitRpcError::Wait)?;
    if !output.status.success() {
        return Err(GitRpcError::Failed(
            String::from_utf8_lossy(&output.stderr).trim().to_string(),
        ));
    }
    Ok(output.stdout)
}
