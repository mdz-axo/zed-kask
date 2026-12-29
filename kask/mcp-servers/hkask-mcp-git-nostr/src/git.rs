//! Git child-process boundary. Every child is scrubbed of Nostr signing
//! variables after caller environment is applied, non-interactive, and bounded.

use crate::StringResult;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use tokio::io::AsyncWriteExt;
use tokio::process::Command;

pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(120);
pub const NETWORK_TIMEOUT: Duration = Duration::from_secs(300);

/// Hardened base `git` child: non-interactive, no optional locks, no
/// user-selected helper protocols, and scrubbed of Nostr signing variables.
/// Every Git child in this crate starts here so the hardening and scrub
/// invariants cannot drift between call sites.
pub(crate) fn git_command() -> Command {
    let mut command = Command::new("git");
    command.env("GIT_TERMINAL_PROMPT", "0");
    command.env("GIT_OPTIONAL_LOCKS", "0");
    command.env("GIT_PROTOCOL_FROM_USER", "0");
    // Explicit allowlist: network-derived URLs may not invoke `ext::` or
    // other helper protocols, while local-path object stores (used by
    // tests and custom providers) keep the file transport.
    command.env("GIT_ALLOW_PROTOCOL", "https:ssh:git:file");
    command.env("LC_ALL", "C");
    scrub_signing_env(&mut command);
    command
}

/// Remove Nostr signing variables from a Git child. Callers that apply
/// caller-supplied environment must re-scrub afterwards so a hostile
/// `with_env` cannot reintroduce a key.
fn scrub_signing_env(command: &mut Command) {
    for name in ["NOSTR_SECRET_KEY", "NOSTR_CLIENT_KEY"] {
        command.env_remove(name);
    }
}

#[derive(Debug, Clone)]
pub struct GitOutput {
    pub stdout: String,
    pub stderr: String,
    pub success: bool,
    pub code: Option<i32>,
}

impl GitOutput {
    pub fn ensure(&self, action: &str) -> StringResult<()> {
        if self.success {
            return Ok(());
        }
        let detail = if self.stderr.trim().is_empty() {
            self.stdout.trim()
        } else {
            self.stderr.trim()
        };
        Err(format!("{action} failed (exit {:?}): {detail}", self.code))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteSnapshot {
    pub refs: Vec<(String, String)>,
    pub head_branch: Option<String>,
}

#[derive(Debug, Clone)]
pub struct Git {
    repo: PathBuf,
    extra_env: Vec<(String, String)>,
}

impl Git {
    pub fn new(repo: impl Into<PathBuf>) -> Self {
        Self {
            repo: repo.into(),
            extra_env: Vec::new(),
        }
    }

    #[must_use]
    pub fn with_env(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.extra_env.push((key.into(), value.into()));
        self
    }

    pub fn repo(&self) -> &Path {
        &self.repo
    }

    fn command(&self) -> Command {
        let mut command = git_command();
        command.current_dir(&self.repo);
        let ssh = std::env::var("GIT_SSH_COMMAND")
            .ok()
            .filter(|value| !value.trim().is_empty())
            .unwrap_or_else(|| "ssh".to_string());
        if !ssh.contains("BatchMode") {
            command.env("GIT_SSH_COMMAND", format!("{ssh} -o BatchMode=yes"));
        }
        command.envs(self.extra_env.iter().map(|(key, value)| (key, value)));
        // Caller environment is applied after the base scrub, so re-scrub.
        scrub_signing_env(&mut command);
        command
    }

    pub async fn run(
        &self,
        args: &[&str],
        stdin: Option<&str>,
        timeout: Duration,
    ) -> StringResult<GitOutput> {
        let mut command = self.command();
        command
            .args(args)
            .stdin(if stdin.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let mut child = command
            .spawn()
            .map_err(|error| format!("could not run git {}: {error}", args.join(" ")))?;
        let stdin_pipe = stdin
            .map(|input| {
                child
                    .stdin
                    .take()
                    .ok_or_else(|| "git stdin was not piped".to_string())
                    .map(|writer| (writer, input))
            })
            .transpose()?;
        let output = tokio::time::timeout(timeout, async {
            let write_stdin = async {
                if let Some((mut writer, input)) = stdin_pipe {
                    if let Err(error) = writer.write_all(input.as_bytes()).await {
                        if error.kind() != std::io::ErrorKind::BrokenPipe {
                            return Err(format!("write git stdin: {error}"));
                        }
                        return Ok(Some(error));
                    }
                    if let Err(error) = writer.shutdown().await {
                        if error.kind() != std::io::ErrorKind::BrokenPipe {
                            return Err(format!("close git stdin: {error}"));
                        }
                        return Ok(Some(error));
                    }
                    drop(writer);
                }
                Ok(None)
            };
            let (write_result, wait_result) = tokio::join!(write_stdin, child.wait_with_output());
            let output =
                wait_result.map_err(|error| format!("git {} failed: {error}", args.join(" ")))?;
            match write_result? {
                Some(broken_pipe) if output.status.success() => {
                    Err(format!("write git stdin: {broken_pipe}"))
                }
                _ => Ok(output),
            }
        })
        .await
        .map_err(|_| format!("git {} timed out", args.join(" ")))??;
        Ok(GitOutput {
            stdout: String::from_utf8_lossy(&output.stdout).to_string(),
            stderr: String::from_utf8_lossy(&output.stderr).to_string(),
            success: output.status.success(),
            code: output.status.code(),
        })
    }

    pub async fn ok(&self, args: &[&str], timeout: Duration) -> StringResult<String> {
        let output = self.run(args, None, timeout).await?;
        output.ensure(&format!("git {}", args.join(" ")))?;
        Ok(output.stdout)
    }

    pub async fn init(&self) -> StringResult<()> {
        std::fs::create_dir_all(&self.repo)
            .map_err(|error| format!("create {}: {error}", self.repo.display()))?;
        self.ok(&["init", "-b", "main"], DEFAULT_TIMEOUT).await?;
        Ok(())
    }

    pub async fn current_branch(&self) -> StringResult<String> {
        let branch = self
            .ok(&["symbolic-ref", "--short", "-q", "HEAD"], DEFAULT_TIMEOUT)
            .await?;
        let branch = branch.trim();
        if branch.is_empty() {
            return Err("HEAD is detached; check out a branch first".to_string());
        }
        Ok(branch.to_string())
    }

    pub async fn rev_parse(&self, rev: &str) -> StringResult<String> {
        reject_dash_prefixed("git rev-parse revision", rev)?;
        Ok(self
            .ok(
                &["rev-parse", "--verify", "--end-of-options", rev],
                DEFAULT_TIMEOUT,
            )
            .await?
            .trim()
            .to_string())
    }

    pub async fn remotes(&self) -> StringResult<Vec<String>> {
        Ok(self
            .ok(&["remote"], DEFAULT_TIMEOUT)
            .await?
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(str::to_string)
            .collect())
    }

    pub async fn remote_urls(&self, remote: &str, push: bool) -> StringResult<Vec<String>> {
        reject_dash_prefixed("git remote name", remote)?;
        let mut args = vec!["remote", "get-url", "--all"];
        if push {
            args.push("--push");
        }
        args.push("--");
        args.push(remote);
        Ok(self
            .ok(&args, DEFAULT_TIMEOUT)
            .await?
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(str::to_string)
            .collect())
    }

    pub async fn remote_url(&self, remote: &str, push: bool) -> StringResult<String> {
        self.remote_urls(remote, push)
            .await?
            .into_iter()
            .next()
            .ok_or_else(|| format!("remote `{remote}` has no URL"))
    }

    pub async fn add_remote(&self, name: &str, url: &str) -> StringResult<()> {
        reject_dash_prefixed("git remote name", name)?;
        reject_dash_prefixed("git remote url", url)?;
        self.ok(&["remote", "add", "--", name, url], DEFAULT_TIMEOUT)
            .await?;
        Ok(())
    }

    pub async fn rename_remote(&self, old: &str, new: &str) -> StringResult<()> {
        reject_dash_prefixed("git remote old name", old)?;
        reject_dash_prefixed("git remote new name", new)?;
        self.ok(&["remote", "rename", "--", old, new], DEFAULT_TIMEOUT)
            .await?;
        Ok(())
    }

    pub async fn config_get(&self, key: &str) -> StringResult<Option<String>> {
        let output = self
            .run(
                &["config", "--local", "--get", "--", key],
                None,
                DEFAULT_TIMEOUT,
            )
            .await?;
        if !output.success {
            if output.code == Some(1) {
                return Ok(None);
            }
            output.ensure(&format!("git config --get {key}"))?;
        }
        Ok(Some(output.stdout.trim().to_string()).filter(|value| !value.is_empty()))
    }

    pub async fn config_get_all(&self, key: &str) -> StringResult<Vec<String>> {
        let output = self
            .run(
                &["config", "--local", "--null", "--get-all", "--", key],
                None,
                DEFAULT_TIMEOUT,
            )
            .await?;
        if !output.success {
            if output.code == Some(1) {
                return Ok(Vec::new());
            }
            output.ensure(&format!("git config --get-all {key}"))?;
        }
        Ok(output
            .stdout
            .split('\0')
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
            .collect())
    }

    pub async fn config_regexp(&self, pattern: &str) -> StringResult<Vec<(String, String)>> {
        let output = self
            .run(
                &["config", "--local", "--null", "--get-regexp", "--", pattern],
                None,
                DEFAULT_TIMEOUT,
            )
            .await?;
        if !output.success {
            if output.code == Some(1) {
                return Ok(Vec::new());
            }
            output.ensure("git config --get-regexp")?;
        }
        Ok(output
            .stdout
            .split('\0')
            .filter(|entry| !entry.is_empty())
            .filter_map(|entry| {
                entry
                    .split_once('\n')
                    .map(|(key, value)| (key.to_string(), value.to_string()))
            })
            .collect())
    }

    pub async fn config_set(&self, key: &str, value: &str) -> StringResult<()> {
        self.ok(
            &["config", "--local", "--replace-all", "--", key, value],
            DEFAULT_TIMEOUT,
        )
        .await?;
        Ok(())
    }

    pub async fn config_add(&self, key: &str, value: &str) -> StringResult<()> {
        self.ok(
            &["config", "--local", "--add", "--", key, value],
            DEFAULT_TIMEOUT,
        )
        .await?;
        Ok(())
    }

    pub async fn config_unset_all(&self, key: &str) -> StringResult<()> {
        let output = self
            .run(
                &["config", "--local", "--unset-all", "--", key],
                None,
                DEFAULT_TIMEOUT,
            )
            .await?;
        if output.success || output.code == Some(5) {
            return Ok(());
        }
        output.ensure(&format!("git config --unset-all {key}"))
    }

    pub async fn set_push_insteadof(&self, fetch_urls: &[String], push: &str) -> StringResult<()> {
        let key = format!("url.{push}.pushinsteadof");
        let existing = self
            .run(
                &[
                    "config",
                    "--local",
                    "--null",
                    "--get-regexp",
                    "^url\\..*\\.pushinsteadof$",
                ],
                None,
                DEFAULT_TIMEOUT,
            )
            .await?;
        if existing.success {
            for entry in existing
                .stdout
                .split('\0')
                .filter(|entry| !entry.is_empty())
            {
                let Some((name, value)) = entry.split_once('\n') else {
                    continue;
                };
                if name == key || !fetch_urls.iter().any(|url| url == value) {
                    continue;
                }
                let output = self
                    .run(
                        &[
                            "config",
                            "--local",
                            "--fixed-value",
                            "--unset-all",
                            "--",
                            name,
                            value,
                        ],
                        None,
                        DEFAULT_TIMEOUT,
                    )
                    .await?;
                if !output.success && output.code != Some(5) {
                    output.ensure("remove stale pushInsteadOf")?;
                }
            }
        }
        for fetch in fetch_urls {
            self.config_add(&key, fetch).await?;
        }
        Ok(())
    }

    pub async fn ls_remote(&self, target: &str) -> StringResult<RemoteSnapshot> {
        reject_dash_prefixed("git ls-remote target", target)?;
        let output = self
            .run(
                &["ls-remote", "--symref", "--", target],
                None,
                NETWORK_TIMEOUT,
            )
            .await?;
        output.ensure(&format!("git ls-remote {target}"))?;
        Ok(parse_ls_remote(&output.stdout))
    }

    pub async fn advertises_commit(&self, target: &str, commit: &str) -> StringResult<bool> {
        Ok(self
            .ls_remote(target)
            .await?
            .refs
            .iter()
            .any(|(_, advertised)| advertised == commit))
    }

    pub async fn push(&self, target: &str, refspec: &str, force: bool) -> StringResult<GitOutput> {
        reject_dash_prefixed("git push target", target)?;
        reject_dash_prefixed("git push refspec", refspec)?;
        let mut args = vec!["push", "--porcelain"];
        if force {
            args.push("--force-with-lease");
        }
        args.push("--");
        args.push(target);
        args.push(refspec);
        self.run(&args, None, NETWORK_TIMEOUT).await
    }

    pub async fn fetch(&self, remote: &str, refspec: Option<&str>) -> StringResult<GitOutput> {
        reject_dash_prefixed("git fetch remote", remote)?;
        if let Some(refspec) = refspec {
            reject_dash_prefixed("git fetch refspec", refspec)?;
        }
        let mut args = vec!["fetch", "--", remote];
        if let Some(refspec) = refspec {
            args.push(refspec);
        }
        self.run(&args, None, NETWORK_TIMEOUT).await
    }

    pub async fn pull(
        &self,
        remote: &str,
        branch: Option<&str>,
        rebase: bool,
    ) -> StringResult<GitOutput> {
        reject_dash_prefixed("git pull remote", remote)?;
        if let Some(branch) = branch {
            reject_dash_prefixed("git pull branch", branch)?;
        }
        let mut args = vec!["pull"];
        if rebase {
            args.push("--rebase");
        }
        args.push("--");
        args.push(remote);
        if let Some(branch) = branch {
            args.push(branch);
        }
        self.run(&args, None, NETWORK_TIMEOUT).await
    }

    pub async fn clone_repository(
        source: &str,
        directory: &Path,
        timeout: Duration,
    ) -> StringResult<GitOutput> {
        Self::clone_repository_with_env(source, directory, timeout, false).await
    }

    pub async fn clone_repository_skip_lfs_smudge(
        source: &str,
        directory: &Path,
        timeout: Duration,
    ) -> StringResult<GitOutput> {
        Self::clone_repository_with_env(source, directory, timeout, true).await
    }

    async fn clone_repository_with_env(
        source: &str,
        directory: &Path,
        timeout: Duration,
        skip_lfs_smudge: bool,
    ) -> StringResult<GitOutput> {
        let mut command = git_command();
        if skip_lfs_smudge {
            command.env("GIT_LFS_SKIP_SMUDGE", "1");
        }
        command
            .arg("clone")
            .arg("--progress")
            .arg("--")
            .arg(source)
            .arg(directory)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let child = command
            .spawn()
            .map_err(|error| format!("could not run git clone: {error}"))?;
        let output = tokio::time::timeout(timeout, child.wait_with_output())
            .await
            .map_err(|_| "git clone timed out".to_string())?
            .map_err(|error| format!("git clone failed: {error}"))?;
        Ok(GitOutput {
            stdout: String::from_utf8_lossy(&output.stdout).to_string(),
            stderr: String::from_utf8_lossy(&output.stderr).to_string(),
            success: output.status.success(),
            code: output.status.code(),
        })
    }

    pub async fn fetch_url_commit(&self, url: &str, commit: &str) -> StringResult<()> {
        let output = self
            .run(
                &["fetch", "--no-tags", "--", url, commit],
                None,
                NETWORK_TIMEOUT,
            )
            .await?;
        output.ensure(&format!("fetch {commit} from object store"))
    }

    pub async fn has_commit(&self, commit: &str) -> bool {
        self.run(
            &["cat-file", "-e", &format!("{commit}^{{commit}}")],
            None,
            DEFAULT_TIMEOUT,
        )
        .await
        .is_ok_and(|output| output.success)
    }

    pub async fn is_ancestor(&self, ancestor: &str, commit: &str) -> StringResult<bool> {
        let output = self
            .run(
                &["merge-base", "--is-ancestor", ancestor, commit],
                None,
                DEFAULT_TIMEOUT,
            )
            .await?;
        match output.code {
            Some(0) => Ok(true),
            Some(1) => Ok(false),
            _ => output.ensure("git merge-base --is-ancestor").map(|_| false),
        }
    }

    pub async fn merge_base(&self, a: &str, b: &str) -> StringResult<Option<String>> {
        let output = self
            .run(&["merge-base", a, b], None, DEFAULT_TIMEOUT)
            .await?;
        if !output.success {
            return Ok(None);
        }
        Ok(Some(output.stdout.trim().to_string()))
    }

    pub async fn checkout_new_branch(&self, branch: &str, commit: &str) -> StringResult<()> {
        self.ok(&["checkout", "-b", branch, commit], DEFAULT_TIMEOUT)
            .await?;
        Ok(())
    }

    pub async fn log_subject(&self, rev: &str) -> StringResult<String> {
        Ok(self
            .ok(&["log", "-1", "--pretty=%s", rev], DEFAULT_TIMEOUT)
            .await?
            .trim()
            .to_string())
    }

    pub async fn log_body(&self, rev: &str) -> StringResult<String> {
        Ok(self
            .ok(&["log", "-1", "--pretty=%b", rev], DEFAULT_TIMEOUT)
            .await?
            .trim()
            .to_string())
    }

    pub async fn format_patches(&self, range: &str) -> StringResult<Vec<String>> {
        let output = self
            .run(
                &["format-patch", "--stdout", "--no-signature", range],
                None,
                DEFAULT_TIMEOUT,
            )
            .await?;
        output.ensure("git format-patch")?;
        Ok(split_format_patches(&output.stdout))
    }

    pub async fn am(&self, patches: &str) -> StringResult<GitOutput> {
        self.run(&["am", "--3way", "-"], Some(patches), NETWORK_TIMEOUT)
            .await
    }

    pub async fn mirror_clone(source: &str, destination: &Path) -> StringResult<()> {
        let mut command = git_command();
        command
            .arg("clone")
            .arg("--mirror")
            .arg(source)
            .arg(destination)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let output = tokio::time::timeout(NETWORK_TIMEOUT, command.output())
            .await
            .map_err(|_| "git clone --mirror timed out".to_string())?
            .map_err(|error| format!("git clone --mirror failed: {error}"))?;
        if !output.status.success() {
            return Err(format!(
                "git clone --mirror failed: {}",
                String::from_utf8_lossy(&output.stderr)
            ));
        }
        Ok(())
    }

    pub async fn fsck_full(&self) -> StringResult<String> {
        let output = self
            .run(&["fsck", "--full", "--no-dangling"], None, NETWORK_TIMEOUT)
            .await?;
        output.ensure("git fsck --full")?;
        Ok(output.stdout)
    }

    pub async fn show_ref(&self) -> StringResult<BTreeMap<String, String>> {
        let output = self.run(&["show-ref"], None, DEFAULT_TIMEOUT).await?;
        if !output.success && output.code != Some(1) {
            output.ensure("git show-ref")?;
        }
        let mut refs = BTreeMap::new();
        for line in output.stdout.lines() {
            if let Some((sha, name)) = line.split_once(' ') {
                refs.insert(name.trim().to_string(), sha.trim().to_string());
            }
        }
        Ok(refs)
    }

    pub async fn head_branch(&self) -> StringResult<Option<String>> {
        let output = self
            .run(&["symbolic-ref", "-q", "HEAD"], None, DEFAULT_TIMEOUT)
            .await?;
        if !output.success {
            return Ok(None);
        }
        Ok(Some(output.stdout.trim().to_string()))
    }

    pub async fn lfs_available(&self) -> bool {
        self.run(&["lfs", "version"], None, DEFAULT_TIMEOUT)
            .await
            .is_ok_and(|output| output.success)
    }

    pub async fn uses_lfs(&self) -> bool {
        if self
            .run(&["lfs", "ls-files", "--all"], None, DEFAULT_TIMEOUT)
            .await
            .is_ok_and(|output| output.success && !output.stdout.trim().is_empty())
        {
            return true;
        }
        // Fallback when `git-lfs` is not installed or LFS pointers live on
        // non-checked-out branches (GI-212): check `.git/lfs/objects` or
        // `filter=lfs` in `.gitattributes`.
        if self.lfs_objects_dir().is_dir() {
            return true;
        }
        self.run(
            &[
                "grep",
                "-q",
                "filter=lfs",
                "HEAD",
                "--",
                ":(glob)**/.gitattributes",
            ],
            None,
            DEFAULT_TIMEOUT,
        )
        .await
        .is_ok_and(|output| output.success)
    }

    pub async fn lfs_fetch_all(&self) -> StringResult<()> {
        let output = self
            .run(&["lfs", "fetch", "--all"], None, NETWORK_TIMEOUT)
            .await?;
        output.ensure("git lfs fetch --all")
    }

    pub async fn lfs_checkout(&self) -> StringResult<()> {
        let output = self
            .run(&["lfs", "checkout"], None, NETWORK_TIMEOUT)
            .await?;
        output.ensure("git lfs checkout")
    }

    pub fn lfs_objects_dir(&self) -> PathBuf {
        self.repo.join(".git").join("lfs").join("objects")
    }

    pub async fn submodule_entries(&self) -> StringResult<Vec<(String, String)>> {
        if !self.repo.join(".gitmodules").exists() {
            return Ok(Vec::new());
        }
        let output = self
            .run(
                &[
                    "config",
                    "-f",
                    ".gitmodules",
                    "--get-regexp",
                    "^submodule\\..*\\.(path|url)$",
                ],
                None,
                DEFAULT_TIMEOUT,
            )
            .await?;
        if !output.success {
            return Ok(Vec::new());
        }
        let mut paths = BTreeMap::new();
        let mut urls = BTreeMap::new();
        for line in output.stdout.lines() {
            let Some((key, value)) = line.split_once(' ') else {
                continue;
            };
            let parts: Vec<_> = key.split('.').collect();
            if parts.len() < 3 {
                continue;
            }
            let name = parts[1..parts.len() - 1].join(".");
            match parts.last().copied() {
                Some("path") => {
                    paths.insert(name, value.trim().to_string());
                }
                Some("url") => {
                    urls.insert(name, value.trim().to_string());
                }
                _ => {}
            }
        }
        Ok(paths
            .into_iter()
            .map(|(name, path)| {
                let url = urls.get(&name).cloned().unwrap_or_default();
                (path, url)
            })
            .collect())
    }
}

pub fn parse_ls_remote(stdout: &str) -> RemoteSnapshot {
    let mut refs = Vec::new();
    let mut head_branch = None;
    for line in stdout.lines() {
        if let Some(symref) = line.strip_prefix("ref: ") {
            let mut parts = symref.split_whitespace();
            if let (Some(ref_name), Some("HEAD")) = (parts.next(), parts.next()) {
                head_branch = Some(ref_name.to_string());
            }
            continue;
        }
        let mut parts = line.split_whitespace();
        let Some(sha) = parts.next().map(str::trim).filter(|s| !s.is_empty()) else {
            continue;
        };
        let Some(ref_name) = parts.next().map(str::trim).filter(|s| !s.is_empty()) else {
            continue;
        };
        if ref_name == "HEAD"
            || ref_name.ends_with("^{}")
            || !(ref_name.starts_with("refs/heads/") || ref_name.starts_with("refs/tags/"))
        {
            continue;
        }
        refs.push((ref_name.to_string(), sha.to_string()));
    }
    RemoteSnapshot { refs, head_branch }
}

pub fn split_format_patches(raw: &str) -> Vec<String> {
    let mut patches = Vec::new();
    let mut current = String::new();
    for line in raw.split_inclusive('\n') {
        let is_boundary = line.starts_with("From ")
            && line
                .split_whitespace()
                .nth(1)
                .is_some_and(|token| token.len() == 40 || token.len() == 64)
            && line.contains(" Mon Sep 17 ");
        if is_boundary && !current.is_empty() {
            patches.push(std::mem::take(&mut current));
        }
        current.push_str(line);
    }
    if !current.trim().is_empty() {
        patches.push(current);
    }
    patches
}

pub(crate) fn reject_dash_prefixed(label: &str, value: &str) -> StringResult<()> {
    if value.trim().is_empty() {
        return Err(format!("{label} must not be empty"));
    }
    if value.starts_with('-') {
        return Err(format!(
            "{label} must not start with '-' (refusing option-like argument)"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_symref_and_skips_peeled_tags() {
        let raw = "ref: refs/heads/main\tHEAD\n\
                   aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\tHEAD\n\
                   aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\trefs/heads/main\n\
                   bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb\trefs/tags/v1\n\
                   cccccccccccccccccccccccccccccccccccccccc\trefs/tags/v1^{}\n";
        let snapshot = parse_ls_remote(raw);
        assert_eq!(snapshot.head_branch.as_deref(), Some("refs/heads/main"));
        assert_eq!(snapshot.refs.len(), 2);
    }

    #[test]
    fn splits_patch_series() {
        let raw = "From aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa Mon Sep 17 00:00:00 2001\nSubject: one\n\nbody\nFrom bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb Mon Sep 17 00:00:00 2001\nSubject: two\n\nbody\n";
        assert_eq!(split_format_patches(raw).len(), 2);
    }

    #[tokio::test]
    async fn git_children_do_not_inherit_nostr_signing_secrets() {
        let dir = tempfile::tempdir().expect("temp dir");
        let repo = dir.path().join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        let git = Git::new(&repo)
            .with_env("NOSTR_SECRET_KEY", "secret")
            .with_env("NOSTR_CLIENT_KEY", "client");
        git.init().await.expect("git init");
        let hooks = repo.join(".git").join("hooks");
        std::fs::create_dir_all(&hooks).unwrap();
        let hook = hooks.join("post-index-change");
        std::fs::write(
            &hook,
            "#!/bin/sh\nprintf '%s' \"${NOSTR_SECRET_KEY:-}${NOSTR_CLIENT_KEY:-}\" > \"$HOOK_LOG\"\n",
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let log = dir.path().join("hook.log");
        let git = git.with_env("HOOK_LOG", log.display().to_string());
        std::fs::write(repo.join("file"), "content").unwrap();
        git.ok(&["add", "file"], DEFAULT_TIMEOUT)
            .await
            .expect("git add");
        assert_eq!(std::fs::read_to_string(&log).unwrap_or_default(), "");
    }

    #[tokio::test]
    async fn rejects_dash_prefixed_arguments_in_ls_remote_push_and_pull() {
        let dir = tempfile::tempdir().expect("temp dir");
        let git = Git::new(dir.path());

        let ls_err = git
            .ls_remote("--upload-pack=touch /tmp/should-not-run")
            .await
            .expect_err("dash-prefixed ls_remote target must be rejected");
        assert!(ls_err.contains("must not start with '-'"), "{ls_err}");

        let push_target_err = git
            .push("--receive-pack=evil", "refs/heads/main", false)
            .await
            .expect_err("dash-prefixed push target must be rejected");
        assert!(
            push_target_err.contains("must not start with '-'"),
            "{push_target_err}"
        );

        let push_ref_err = git
            .push("origin", "--exec=evil", false)
            .await
            .expect_err("dash-prefixed push refspec must be rejected");
        assert!(
            push_ref_err.contains("must not start with '-'"),
            "{push_ref_err}"
        );

        let pull_remote_err = git
            .pull("--upload-pack=evil", Some("main"), false)
            .await
            .expect_err("dash-prefixed pull remote must be rejected");
        assert!(
            pull_remote_err.contains("must not start with '-'"),
            "{pull_remote_err}"
        );

        let pull_branch_err = git
            .pull("origin", Some("--upload-pack=evil"), false)
            .await
            .expect_err("dash-prefixed pull branch must be rejected");
        assert!(
            pull_branch_err.contains("must not start with '-'"),
            "{pull_branch_err}"
        );
    }

    #[tokio::test]
    async fn benign_local_ls_remote_push_and_pull_succeed_with_end_of_options() {
        let dir = tempfile::tempdir().expect("temp dir");
        let bare = dir.path().join("remote.git");
        let work = dir.path().join("work");
        std::fs::create_dir_all(&bare).unwrap();
        std::fs::create_dir_all(&work).unwrap();

        let bare_git = Git::new(&bare);
        bare_git
            .ok(&["init", "--bare", "-b", "main"], DEFAULT_TIMEOUT)
            .await
            .expect("bare init");

        let work_git = Git::new(&work);
        work_git.init().await.expect("work init");
        work_git
            .ok(&["config", "user.name", "Test"], DEFAULT_TIMEOUT)
            .await
            .expect("user.name");
        work_git
            .ok(
                &["config", "user.email", "test@example.com"],
                DEFAULT_TIMEOUT,
            )
            .await
            .expect("user.email");
        std::fs::write(work.join("README.md"), "hello\n").unwrap();
        work_git
            .ok(&["add", "README.md"], DEFAULT_TIMEOUT)
            .await
            .expect("add");
        work_git
            .ok(&["commit", "-m", "initial"], DEFAULT_TIMEOUT)
            .await
            .expect("commit");
        let bare_str = bare.to_string_lossy().to_string();
        work_git
            .add_remote("origin", &bare_str)
            .await
            .expect("add remote");

        let push_out = work_git
            .push("origin", "refs/heads/main:refs/heads/main", false)
            .await
            .expect("push");
        push_out.ensure("push").expect("push ok");

        let head = work_git.rev_parse("HEAD").await.expect("rev_parse");
        assert_eq!(head.lines().count(), 1, "one resolved object id: {head:?}");
        assert_eq!(head.len(), 40, "a full object id: {head:?}");
        assert!(!head.contains("--end-of-options"), "{head:?}");

        let snapshot = work_git.ls_remote("origin").await.expect("ls_remote");
        assert!(
            snapshot
                .refs
                .iter()
                .any(|(name, _)| name == "refs/heads/main"),
            "expected main ref in {:?}",
            snapshot.refs
        );

        let pull_out = work_git
            .pull("origin", Some("main"), false)
            .await
            .expect("pull");
        pull_out.ensure("pull").expect("pull ok");
    }

    #[tokio::test]
    async fn run_times_out_when_stdin_write_stalls() {
        let dir = tempfile::tempdir().expect("temp dir");
        let git = Git::new(dir.path());
        // 2 MiB exceeds the Linux pipe buffer so write_all blocks when the
        // child never reads stdin; timeout must bound stdin write + wait.
        let payload = "x".repeat(2 * 1024 * 1024);
        let started = std::time::Instant::now();
        let error = git
            .run(
                &[
                    "-c",
                    "alias.stall=!p=$PPID; i=0; while [ $i -lt 100 ] && kill -0 \"$p\" 2>/dev/null; do sleep 0.05; i=$((i+1)); done",
                    "stall",
                ],
                Some(&payload),
                Duration::from_millis(200),
            )
            .await
            .expect_err("stalled stdin write must time out");
        assert!(error.contains("timed out"), "unexpected error: {error}");
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "timeout took too long: {:?}",
            started.elapsed()
        );
    }
}
