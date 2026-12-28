//! Structured POSIX `shlex` command prefix policy rules (`dpv:Policy` /
//! `cso:authorization`, Study 4 / C3).
//!
//! Reference model: `openinterpreter/openinterpreter` `codex-rs/execpolicy`
//! (`PrefixPattern` / `PrefixRule`), implemented in pure Rust over
//! `shell_command_parser::extract_command_argvs` so compound shell commands
//! (`&&`, `;`, `|`) and quoted arguments cannot bypass prefix or destructive-`rm`
//! policies.

use crate::tool_permissions::normalize_path;
use shell_command_parser::extract_command_argvs;
use std::path::Path;
use util::shell::ShellKind;

/// Policy decision returned by a matching [`PrefixRule`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PolicyDecision {
    Allow,
    Confirm,
    Deny,
}

/// One token slot in a [`PrefixPattern`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PatternToken {
    /// Matches one exact token (case-sensitive).
    Single(String),
    /// Matches any token in the closed alternative set (case-sensitive).
    Alts(Vec<String>),
}

impl PatternToken {
    pub fn single(token: impl Into<String>) -> Self {
        Self::Single(token.into())
    }

    pub fn alts(tokens: impl IntoIterator<Item = impl Into<String>>) -> Self {
        Self::Alts(tokens.into_iter().map(Into::into).collect())
    }

    pub fn matches(&self, token: &str) -> bool {
        match self {
            Self::Single(expected) => token == expected,
            Self::Alts(options) => options.iter().any(|opt| opt == token),
        }
    }
}

/// A tokenized command prefix pattern (e.g. `["git", Alts(["status", "diff", "log"])]`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrefixPattern {
    pub tokens: Vec<PatternToken>,
}

impl PrefixPattern {
    pub fn new(tokens: Vec<PatternToken>) -> Self {
        Self { tokens }
    }

    /// Returns `true` when `argv` starts with every token in this prefix pattern.
    /// An empty pattern never matches (fail-closed).
    pub fn matches_tokens(&self, argv: &[String]) -> bool {
        if self.tokens.is_empty() || argv.len() < self.tokens.len() {
            return false;
        }
        self.tokens
            .iter()
            .zip(argv.iter())
            .all(|(pat, actual)| pat.matches(actual))
    }
}

/// A single structured command-prefix policy rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrefixRule {
    pub pattern: PrefixPattern,
    pub decision: PolicyDecision,
    pub justification: Option<String>,
}

impl PrefixRule {
    pub fn new(
        pattern: PrefixPattern,
        decision: PolicyDecision,
        justification: Option<String>,
    ) -> Self {
        Self {
            pattern,
            decision,
            justification,
        }
    }
}

/// Ordered collection of [`PrefixRule`] entries evaluated over parsed sub-commands.
#[derive(Debug, Default, Clone)]
pub struct CommandPolicy {
    rules: Vec<PrefixRule>,
}

impl CommandPolicy {
    pub fn new(rules: Vec<PrefixRule>) -> Self {
        Self { rules }
    }

    /// Evaluates a raw terminal command against all prefix rules.
    ///
    /// Precedence across every extracted sub-command:
    /// 1. `Deny` if ANY sub-command matches a `Deny` rule.
    /// 2. `Confirm` if ANY sub-command matches a `Confirm` rule, or if POSIX
    ///    sub-command extraction / word tokenization fails closed.
    /// 3. `Allow` ONLY if ALL sub-commands match at least one `Allow` rule and
    ///    zero parse/tokenization failures occurred.
    /// 4. `None` when no rule decided the command (caller falls back to default).
    pub fn evaluate(&self, raw_command: &str, shell_kind: ShellKind) -> Option<PolicyDecision> {
        let (argvs, allow_enabled): (Vec<Option<Vec<String>>>, bool) =
            if shell_kind.supports_posix_chaining() {
                match extract_command_argvs(raw_command) {
                    Some(cmds) if !cmds.is_empty() => (cmds.into_iter().map(Some).collect(), true),
                    _ => (vec![tokenize_posix_command(raw_command)], false),
                }
            } else {
                (vec![tokenize_posix_command(raw_command)], false)
            };

        let mut any_confirm = false;
        let mut all_allow = allow_enabled;

        for maybe_argv in argvs {
            let Some(argv) = maybe_argv else {
                // Unclosed quote or malformed escape: fail closed (never auto-allow).
                all_allow = false;
                any_confirm = true;
                continue;
            };
            if argv.is_empty() {
                all_allow = false;
                continue;
            }

            let mut matched_allow = false;
            for rule in &self.rules {
                if rule.pattern.matches_tokens(&argv) {
                    match rule.decision {
                        PolicyDecision::Deny => return Some(PolicyDecision::Deny),
                        PolicyDecision::Confirm => any_confirm = true,
                        PolicyDecision::Allow => matched_allow = true,
                    }
                }
            }
            if !matched_allow {
                all_allow = false;
            }
        }

        if any_confirm {
            return Some(PolicyDecision::Confirm);
        }
        if all_allow {
            return Some(PolicyDecision::Allow);
        }
        None
    }
}

/// Pure-Rust POSIX `shlex` word tokenizer.
///
/// Handles single quotes, double quotes (with `\"`, `\\`, `\$`, `` \` ``),
/// unquoted backslash escapes, and whitespace boundaries. Returns `None`
/// (fail-closed) on unclosed quotes or dangling escapes.
pub fn tokenize_posix_command(input: &str) -> Option<Vec<String>> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut in_token = false;
    let mut chars = input.chars().peekable();

    while let Some(ch) = chars.next() {
        match ch {
            c if c.is_whitespace() => {
                if in_token {
                    tokens.push(std::mem::take(&mut current));
                    in_token = false;
                }
            }
            '\'' => {
                in_token = true;
                let mut closed = false;
                for c in chars.by_ref() {
                    if c == '\'' {
                        closed = true;
                        break;
                    }
                    current.push(c);
                }
                if !closed {
                    return None;
                }
            }
            '"' => {
                in_token = true;
                let mut closed = false;
                while let Some(c) = chars.next() {
                    match c {
                        '"' => {
                            closed = true;
                            break;
                        }
                        '\\' => {
                            let next = chars.next()?;
                            if matches!(next, '"' | '\\' | '$' | '`' | '\n') {
                                current.push(next);
                            } else {
                                current.push('\\');
                                current.push(next);
                            }
                        }
                        other => current.push(other),
                    }
                }
                if !closed {
                    return None;
                }
            }
            '\\' => {
                in_token = true;
                let next = chars.next()?;
                current.push(next);
            }
            other => {
                in_token = true;
                current.push(other);
            }
        }
    }

    if in_token {
        tokens.push(current);
    }
    Some(tokens)
}

/// Returns `true` when a single shell command invokes `rm` against a
/// catastrophic filesystem target (`/`, `/*`, `~`, `~/`, `~/*`, `$HOME`,
/// `${HOME}`, `.`, `./`, `./*`, `..`, `../`, `../*`), including quoted paths,
/// traversal paths (`/tmp/../../`), full executable paths (`/bin/rm`), and
/// common wrappers (`sudo`, `env`, `command`).
pub fn is_hardcoded_destructive_rm(command: &str) -> bool {
    let tokens = match tokenize_posix_command(command) {
        Some(tokens) => tokens,
        // Fall back to whitespace splitting if quoting is malformed so an
        // unclosed quote cannot mask an obvious `rm -rf /`.
        None => command
            .split_whitespace()
            .map(|s| s.trim_matches(|c| c == '"' || c == '\'').to_string())
            .collect(),
    };
    is_hardcoded_destructive_rm_tokens(&tokens)
}

/// Token-level destructive-`rm` check that preserves exact argument boundaries
/// (e.g. a quoted filename `"my / file"` stays one token rather than splitting
/// into `["my", "/", "file"]`, GI-159).
pub fn is_hardcoded_destructive_rm_tokens(tokens: &[String]) -> bool {
    is_hardcoded_destructive_rm_tokens_depth(tokens, 0)
}

const MAX_WRAPPER_DEPTH: usize = 4;

fn is_hardcoded_destructive_rm_script_depth(script: &str, depth: usize) -> bool {
    if depth > MAX_WRAPPER_DEPTH {
        return true;
    }
    // Check each compound segment (`;`, `&&`, `||`, newline) so scripts like
    // `sh -c "echo ok && rm -rf /"` are inspected thoroughly.
    for segment in split_script_segments(script) {
        let segment = segment.trim();
        if segment.is_empty() {
            continue;
        }
        let Some(inner_tokens) = tokenize_posix_command(segment) else {
            return true;
        };
        if is_hardcoded_destructive_rm_tokens_depth(&inner_tokens, depth + 1) {
            return true;
        }
    }
    false
}

fn split_script_segments(script: &str) -> Vec<String> {
    let mut segments = Vec::new();
    let mut current = String::new();
    let mut chars = script.chars().peekable();
    let mut in_single = false;
    let mut in_double = false;
    while let Some(c) = chars.next() {
        if in_single {
            if c == '\'' {
                in_single = false;
            }
            current.push(c);
            continue;
        }
        if in_double {
            if c == '\\' {
                current.push(c);
                if let Some(next) = chars.next() {
                    current.push(next);
                }
                continue;
            }
            if c == '"' {
                in_double = false;
            }
            current.push(c);
            continue;
        }
        match c {
            '\'' => {
                in_single = true;
                current.push(c);
            }
            '"' => {
                in_double = true;
                current.push(c);
            }
            '\\' => {
                current.push(c);
                if let Some(next) = chars.next() {
                    current.push(next);
                }
            }
            ';' | '\n' => {
                segments.push(std::mem::take(&mut current));
            }
            '&' | '|' => {
                if chars.peek() == Some(&c) {
                    chars.next();
                }
                segments.push(std::mem::take(&mut current));
            }
            _ => current.push(c),
        }
    }
    if !current.is_empty() {
        segments.push(current);
    }
    segments
}

fn is_hardcoded_destructive_rm_tokens_depth(tokens: &[String], depth: usize) -> bool {
    if depth > MAX_WRAPPER_DEPTH {
        return false;
    }
    let Some(rm_ix) = find_rm_command_index(tokens, depth) else {
        return false;
    };
    if rm_ix == usize::MAX {
        // Recursive inner-payload check (`env -S` or `sh -c`) already matched.
        return true;
    }

    let mut past_double_dash = false;
    for arg in &tokens[rm_ix + 1..] {
        if !past_double_dash && arg == "--" {
            past_double_dash = true;
            continue;
        }
        if !past_double_dash && arg.starts_with('-') && arg != "-" {
            continue;
        }
        if is_catastrophic_rm_target(arg) {
            return true;
        }
    }
    false
}

fn find_rm_command_index(tokens: &[String], depth: usize) -> Option<usize> {
    let mut ix = 0;
    while ix < tokens.len() {
        let tok = &tokens[ix];
        // Skip leading shell env assignments (`FOO=bar rm -rf /`).
        if tok.contains('=') && !tok.starts_with('-') && !tok.starts_with('/') {
            ix += 1;
            continue;
        }
        let base = Path::new(tok)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(tok.as_str());
        if base.eq_ignore_ascii_case("rm") {
            return Some(ix);
        }
        let lower = base.to_ascii_lowercase();

        // Inspect POSIX shell `-c` payloads (`sh -c "rm -rf /"`, `bash -lc ...`).
        if matches!(lower.as_str(), "sh" | "bash" | "zsh" | "dash" | "ksh") {
            ix += 1;
            while ix < tokens.len() {
                let flag = &tokens[ix];
                if flag == "--" {
                    break;
                }
                if !flag.starts_with('-') || flag == "-" {
                    break;
                }
                if flag == "-c"
                    || (flag.starts_with('-') && !flag.starts_with("--") && flag[1..].contains('c'))
                {
                    if let Some(script) = tokens.get(ix + 1) {
                        if is_hardcoded_destructive_rm_script_depth(script, depth) {
                            return Some(usize::MAX);
                        }
                    }
                    return None;
                }
                ix += 1;
            }
            return None;
        }

        // Step past transparent command wrappers (`sudo`, `env`, `command`,
        // `exec`, `nohup`, `nice`, `doas`, `time`, `timeout`, `busybox`),
        // their flags, and any separate flag arguments.
        if matches!(
            lower.as_str(),
            "sudo"
                | "env"
                | "command"
                | "exec"
                | "nohup"
                | "nice"
                | "doas"
                | "time"
                | "timeout"
                | "busybox"
        ) {
            ix += 1;
            while ix < tokens.len() {
                let flag = &tokens[ix];
                if flag == "--" {
                    ix += 1;
                    break;
                }
                if !flag.starts_with('-') || flag == "-" {
                    break;
                }
                if lower == "env" {
                    if let Some(payload) = flag.strip_prefix("--split-string=") {
                        if is_hardcoded_destructive_rm_script_depth(payload, depth) {
                            return Some(usize::MAX);
                        }
                        ix += 1;
                        continue;
                    }
                    if flag == "--split-string" || short_cluster_ends_with(flag, 'S') {
                        if let Some(payload) = tokens.get(ix + 1) {
                            if is_hardcoded_destructive_rm_script_depth(payload, depth) {
                                return Some(usize::MAX);
                            }
                        }
                        ix += 2;
                        continue;
                    }
                    if let Some(attached) = short_cluster_attached_arg(flag, 'S') {
                        if is_hardcoded_destructive_rm_script_depth(attached, depth) {
                            return Some(usize::MAX);
                        }
                        ix += 1;
                        continue;
                    }
                }
                let takes_arg = wrapper_flag_takes_separate_arg(lower.as_str(), flag);
                ix += 1;
                if takes_arg && ix < tokens.len() {
                    ix += 1;
                }
            }
            // `timeout [OPTION] DURATION COMMAND [ARG]...` takes a positional duration.
            if lower == "timeout" && ix < tokens.len() {
                ix += 1;
            }
            continue;
        }
        return None;
    }
    None
}

fn short_cluster_ends_with(flag: &str, target: char) -> bool {
    let Some(short) = flag.strip_prefix('-') else {
        return false;
    };
    if short.starts_with('-') {
        return false;
    }
    short_cluster_takes_separate_arg(flag, |c| c == target)
}

fn short_cluster_attached_arg(flag: &str, target: char) -> Option<&str> {
    let short = flag.strip_prefix('-')?;
    if short.starts_with('-') {
        return None;
    }
    let idx = short.find(target)?;
    let rest = &short[idx + target.len_utf8()..];
    if rest.is_empty() { None } else { Some(rest) }
}

fn wrapper_flag_takes_separate_arg(wrapper: &str, flag: &str) -> bool {
    if flag.contains('=') {
        return false;
    }
    match wrapper {
        "sudo" => {
            if let Some(long) = flag.strip_prefix("--") {
                matches!(
                    long,
                    "user"
                        | "group"
                        | "host"
                        | "prompt"
                        | "role"
                        | "type"
                        | "command-timeout"
                        | "close-from"
                        | "chdir"
                        | "chroot"
                        | "other-user"
                        | "login-class"
                )
            } else {
                short_cluster_takes_separate_arg(flag, |c| {
                    matches!(
                        c,
                        'u' | 'g' | 'h' | 'p' | 'r' | 't' | 'T' | 'C' | 'D' | 'R' | 'U' | 'c'
                    )
                })
            }
        }
        "env" => {
            if let Some(long) = flag.strip_prefix("--") {
                matches!(long, "unset" | "chdir" | "split-string")
            } else {
                short_cluster_takes_separate_arg(flag, |c| matches!(c, 'u' | 'C' | 'S' | 'P'))
            }
        }
        "nice" => {
            if let Some(long) = flag.strip_prefix("--") {
                long == "adjustment"
            } else {
                short_cluster_takes_separate_arg(flag, |c| c == 'n')
            }
        }
        "doas" => short_cluster_takes_separate_arg(flag, |c| matches!(c, 'u' | 'C')),
        "timeout" => {
            if let Some(long) = flag.strip_prefix("--") {
                matches!(long, "kill-after" | "signal")
            } else {
                short_cluster_takes_separate_arg(flag, |c| matches!(c, 'k' | 's'))
            }
        }
        "exec" => short_cluster_takes_separate_arg(flag, |c| c == 'a'),
        _ => false,
    }
}

/// POSIX `getopt` short-option cluster scan: left-to-right, the first option
/// that takes an argument consumes either the remainder of the same token
/// (e.g. `-uroot` → does NOT consume the next token) or the next token (only
/// when it is the final character of the cluster, e.g. `-nu root`).
fn short_cluster_takes_separate_arg(flag: &str, takes_arg: impl Fn(char) -> bool) -> bool {
    let Some(short) = flag.strip_prefix('-') else {
        return false;
    };
    let mut chars = short.chars();
    while let Some(c) = chars.next() {
        if takes_arg(c) {
            return chars.next().is_none();
        }
    }
    false
}

fn is_catastrophic_rm_target(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return false;
    }

    // Strip a single trailing wildcard (`/*`, `~/*`, `./*`, `../*`, `$HOME/*`).
    let without_glob = trimmed.strip_suffix('*').unwrap_or(trimmed);

    // Home-directory forms: `~`, `~/`, `~/*`, `$HOME`, `$HOME/`, `${HOME}`, `${HOME}/`.
    if matches!(
        without_glob,
        "~" | "~/" | "$HOME" | "$HOME/" | "${HOME}" | "${HOME}/"
    ) {
        return true;
    }
    for prefix in ["~", "$HOME", "${HOME}"] {
        if let Some(rest) = without_glob.strip_prefix(prefix) {
            if rest.starts_with('/') && normalize_path(rest) == "/" {
                return true;
            }
        }
    }

    // Root, current dir, and parent dir (after collapsing `.` / `..` traversals).
    let mut normalized = normalize_path(without_glob);
    if normalized.is_empty() && !Path::new(without_glob).has_root() {
        normalized = ".".to_string();
    }
    matches!(normalized.as_str(), "/" | "." | "..")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokenize_posix_command_handles_quotes_escapes_and_fails_closed() {
        assert_eq!(
            tokenize_posix_command(r#"git commit -m "hello world" 'a b' foo\ bar"#),
            Some(vec![
                "git".into(),
                "commit".into(),
                "-m".into(),
                "hello world".into(),
                "a b".into(),
                "foo bar".into(),
            ])
        );
        assert_eq!(
            tokenize_posix_command("rm -rf \"/\""),
            Some(vec!["rm".into(), "-rf".into(), "/".into()])
        );
        assert_eq!(tokenize_posix_command("echo 'unclosed"), None);
        assert_eq!(tokenize_posix_command("echo \"unclosed"), None);
        assert_eq!(tokenize_posix_command("echo trailing\\"), None);
    }

    #[test]
    fn command_policy_rejects_shell_chaining_bypass_and_enforces_precedence() {
        let policy = CommandPolicy::new(vec![
            PrefixRule::new(
                PrefixPattern::new(vec![
                    PatternToken::single("cargo"),
                    PatternToken::alts(["test", "check"]),
                ]),
                PolicyDecision::Allow,
                None,
            ),
            PrefixRule::new(
                PrefixPattern::new(vec![
                    PatternToken::single("git"),
                    PatternToken::alts(["status", "diff", "log"]),
                ]),
                PolicyDecision::Allow,
                None,
            ),
            PrefixRule::new(
                PrefixPattern::new(vec![
                    PatternToken::single("git"),
                    PatternToken::single("push"),
                ]),
                PolicyDecision::Confirm,
                Some("remote mutation".into()),
            ),
            PrefixRule::new(
                PrefixPattern::new(vec![PatternToken::single("rm")]),
                PolicyDecision::Deny,
                Some("destructive".into()),
            ),
        ]);

        // Valid single and chained allowed commands.
        assert_eq!(
            policy.evaluate("cargo test -p agent", ShellKind::Posix),
            Some(PolicyDecision::Allow)
        );
        assert_eq!(
            policy.evaluate("cargo check && git status", ShellKind::Posix),
            Some(PolicyDecision::Allow)
        );

        // Falsifier: shell-chaining bypass (`cargo test && rm -rf /tmp/foo`) must be Denied.
        assert_eq!(
            policy.evaluate("cargo test && rm -rf /tmp/foo", ShellKind::Posix),
            Some(PolicyDecision::Deny)
        );
        // Mixed Allow + Confirm resolves to Confirm.
        assert_eq!(
            policy.evaluate("cargo test && git push origin main", ShellKind::Posix),
            Some(PolicyDecision::Confirm)
        );
        // Mixed Allow + unmatched command must NOT auto-allow.
        assert_eq!(
            policy.evaluate("cargo test && curl https://example.com", ShellKind::Posix),
            None
        );
        // Quoted command token still matches cleanly.
        assert_eq!(
            policy.evaluate("'cargo' \"test\" --lib", ShellKind::Posix),
            Some(PolicyDecision::Allow)
        );
    }

    #[test]
    fn hardcoded_destructive_rm_blocks_quoted_path_and_wrapper_bypasses() {
        for dangerous in [
            "rm -rf /",
            "rm -rf \"/\"",
            "rm -rf '/'",
            "rm -rf /*",
            "rm / -rf",
            "rm -rf /tmp/../../",
            "rm -rf \"/tmp/../../\"",
            "'/bin/rm' -rf /",
            "sudo rm -rf ~/*",
            "sudo -u root rm -rf /",
            "sudo -uroot rm -rf /",
            "sudo -nuroot rm -rf /",
            "sudo --user root rm -rf /",
            "sudo -nu root -- rm -rf /",
            "env FOO=1 /usr/bin/rm -rf \"$HOME\"",
            "env -C /tmp rm -rf /",
            "env -C/tmp rm -rf /",
            "env -u HOME rm -rf /",
            "env -iC /tmp rm -rf /",
            "env --chdir /tmp FOO=1 rm -rf /",
            "env -S \"rm -rf /\"",
            "env --split-string=\"rm -rf /\"",
            "env --split-string \"rm -rf /\"",
            "sh -c 'rm -rf /'",
            "bash -lc 'echo ok && rm -rf /'",
            "exec rm -rf /",
            "nohup rm -rf /",
            "nice -n 10 rm -rf /",
            "doas -u root rm -rf /",
            "timeout 5 rm -rf /",
            "busybox rm -rf /",
            "command -p -- rm -rf /",
            "rm -rf ${HOME}/foo/..",
            "rm -rf .",
            "rm -rf \"./*\"",
            "rm -rf ..",
            "rm -rf /tmp /",
        ] {
            assert!(
                is_hardcoded_destructive_rm(dangerous),
                "expected catastrophic rm to be blocked: {dangerous}"
            );
        }

        for safe in [
            "rm -rf /tmp/foo",
            "rm -rf ~/subdir",
            "rm -rf ./target",
            "rm -rf $HOME/cache",
            "echo rm -rf /",
            "git rm foo.txt",
            "sh -c 'rm -rf /tmp/foo'",
            "env -S \"echo hello\"",
            "timeout 5 ls",
        ] {
            assert!(
                !is_hardcoded_destructive_rm(safe),
                "expected non-catastrophic command not to be blocked: {safe}"
            );
        }
    }

    #[test]
    fn command_policy_matches_redirect_prefix_rules() {
        let policy = CommandPolicy::new(vec![
            PrefixRule::new(
                PrefixPattern::new(vec![PatternToken::single("echo")]),
                PolicyDecision::Allow,
                None,
            ),
            PrefixRule::new(
                PrefixPattern::new(vec![
                    PatternToken::alts([">", ">>", "&>"]),
                    PatternToken::single("/etc/passwd"),
                ]),
                PolicyDecision::Deny,
                None,
            ),
        ]);
        assert_eq!(
            policy.evaluate("echo hi > /etc/passwd", ShellKind::Posix),
            Some(PolicyDecision::Deny)
        );
        assert_eq!(
            policy.evaluate("echo hi >> '/etc/passwd'", ShellKind::Posix),
            Some(PolicyDecision::Deny)
        );
        assert_eq!(
            policy.evaluate("echo hi &> /etc/passwd", ShellKind::Posix),
            Some(PolicyDecision::Deny)
        );
        assert_eq!(
            policy.evaluate("echo hi > /dev/null", ShellKind::Posix),
            Some(PolicyDecision::Allow)
        );
    }
}
