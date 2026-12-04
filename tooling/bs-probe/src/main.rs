//! bs-probe — run one BugStalker DAP probe and record evidence.
//!
//! The bug-hunt skill's dynamic leg needs runtime observations, but the
//! BugStalker TUI is interactive. This driver speaks DAP to
//! `bs --dap-local --dap-oneshot`, captures stops/stacks/scopes/variables,
//! and writes a transcript plus a `runtime_probe` summary the report can
//! consume.

use anyhow::{Context as _, Result, bail};
use clap::Parser;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, VecDeque};
use std::fs::File;
use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

#[derive(Parser, Debug)]
#[command(
    name = "bs-probe",
    about = "Run one BugStalker DAP probe and record evidence"
)]
struct Args {
    /// Debug executable to launch (a cargo test binary or the zed binary).
    #[arg(long)]
    binary: PathBuf,
    /// BugStalker oracle to enable.
    #[arg(long, default_value = "tokio")]
    oracle: String,
    /// Source breakpoint as file:line (repeatable).
    #[arg(long = "breakpoint")]
    breakpoints: Vec<String>,
    /// Function breakpoint by name (repeatable).
    #[arg(long = "function-breakpoint")]
    function_breakpoints: Vec<String>,
    /// Argument passed to the debuggee (repeatable).
    #[arg(long = "arg", allow_hyphen_values = true)]
    debuggee_args: Vec<String>,
    /// Directory for transcript.jsonl, runtime_probe.json, bs-stderr.log.
    #[arg(long)]
    out: PathBuf,
    /// Overall probe timeout.
    #[arg(long, default_value_t = 120)]
    timeout_secs: u64,
    /// Stop after this many breakpoint stops.
    #[arg(long, default_value_t = 5)]
    max_stops: usize,
    /// The expectation the probe tests (recorded, not judged here).
    #[arg(long)]
    expectation: Option<String>,
}

struct Dap {
    child: Child,
    writer: ChildStdin,
    rx: Receiver<Value>,
    seq: i64,
    transcript: Vec<Value>,
    pending: VecDeque<Value>,
}

impl Dap {
    #[allow(
        clippy::disallowed_methods,
        reason = "standalone DAP driver: std::process is sufficient; no async runtime"
    )]
    fn spawn(args: &Args, stderr_path: &Path) -> Result<Self> {
        let mut child = Command::new("bs")
            .arg("--dap-local")
            .arg("--dap-oneshot")
            .arg("--oracle")
            .arg(&args.oracle)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .context("spawn `bs` (is BugStalker installed?)")?;
        let writer = child.stdin.take().context("bs stdin")?;
        let stdout = child.stdout.take().context("bs stdout")?;
        let mut stderr = child.stderr.take().context("bs stderr")?;
        let stderr_path = stderr_path.to_path_buf();
        std::thread::spawn(move || {
            if let Ok(mut file) = File::create(stderr_path) {
                let _ = std::io::copy(&mut stderr, &mut file);
            }
        });
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || read_messages(stdout, tx));
        Ok(Self {
            child,
            writer,
            rx,
            seq: 0,
            transcript: Vec::new(),
            pending: VecDeque::new(),
        })
    }

    fn send(&mut self, command: &str, arguments: Value) -> Result<i64> {
        self.seq += 1;
        let message = json!({
            "seq": self.seq,
            "type": "request",
            "command": command,
            "arguments": arguments,
        });
        let payload = serde_json::to_vec(&message)?;
        write!(self.writer, "Content-Length: {}\r\n\r\n", payload.len())?;
        self.writer.write_all(&payload)?;
        self.writer.flush()?;
        self.transcript.push(message);
        Ok(self.seq)
    }

    fn recv(&mut self, timeout: Duration) -> Result<Option<Value>> {
        match self.rx.recv_timeout(timeout) {
            Ok(message) => {
                self.transcript.push(message.clone());
                Ok(Some(message))
            }
            Err(RecvTimeoutError::Timeout) => Ok(None),
            Err(RecvTimeoutError::Disconnected) => Ok(None),
        }
    }

    fn wait_response(&mut self, request_seq: i64, timeout: Duration) -> Result<Value> {
        let deadline = Instant::now() + timeout;
        loop {
            let now = Instant::now();
            if now >= deadline {
                bail!("timed out waiting for response to request {request_seq}");
            }
            let Some(message) = self.recv(deadline - now)? else {
                continue;
            };
            let is_response = message.get("type").and_then(Value::as_str) == Some("response");
            if is_response
                && message.get("request_seq").and_then(Value::as_i64) == Some(request_seq)
            {
                if message.get("success").and_then(Value::as_bool) != Some(true) {
                    bail!("request {request_seq} failed: {message}");
                }
                return Ok(message);
            }
            self.pending.push_back(message);
        }
    }

    fn next_event(&mut self, timeout: Duration) -> Result<Option<Value>> {
        if let Some(message) = self.pending.pop_front() {
            return Ok(Some(message));
        }
        self.recv(timeout)
    }
}

fn read_messages(stdout: ChildStdout, tx: mpsc::Sender<Value>) {
    let mut reader = BufReader::new(stdout);
    loop {
        let mut content_length = None;
        loop {
            let mut line = String::new();
            match reader.read_line(&mut line) {
                Ok(0) | Err(_) => return,
                Ok(_) => {}
            }
            if line == "\r\n" || line == "\n" {
                break;
            }
            if let Some(value) = line.strip_prefix("Content-Length:") {
                content_length = value.trim().parse::<usize>().ok();
            }
        }
        let Some(length) = content_length else {
            return;
        };
        let mut payload = vec![0u8; length];
        if reader.read_exact(&mut payload).is_err() {
            return;
        }
        match serde_json::from_slice::<Value>(&payload) {
            Ok(message) => {
                if tx.send(message).is_err() {
                    return;
                }
            }
            Err(_) => return,
        }
    }
}

fn sha256(path: &Path) -> Result<String> {
    let mut file = File::open(path).with_context(|| format!("open {}", path.display()))?;
    let mut hasher = Sha256::new();
    std::io::copy(&mut file, &mut hasher)?;
    Ok(hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

fn parse_breakpoint(raw: &str) -> Result<(String, i64)> {
    let (file, line) = raw
        .rsplit_once(':')
        .with_context(|| format!("breakpoint must be file:line, got {raw}"))?;
    Ok((file.to_string(), line.parse()?))
}

/// Group breakpoints by source path. DAP `setBreakpoints` replaces every
/// breakpoint for a source on each request, so all lines for one file must be
/// sent in a single request; one request per line silently drops all but the
/// last line (and BugStalker only removes the first address of the previous
/// line, leaving orphaned int3 breakpoints behind).
fn group_breakpoints(raw: &[String]) -> Result<BTreeMap<String, Vec<i64>>> {
    let mut grouped: BTreeMap<String, Vec<i64>> = BTreeMap::new();
    for item in raw {
        let (file, line) = parse_breakpoint(item)?;
        grouped.entry(file).or_default().push(line);
    }
    Ok(grouped)
}

fn main() -> Result<()> {
    let args = Args::parse();
    std::fs::create_dir_all(&args.out)?;
    let binary = args
        .binary
        .canonicalize()
        .with_context(|| format!("debuggee not found: {}", args.binary.display()))?;
    let binary_sha256 = sha256(&binary)?;
    let timeout = Duration::from_secs(args.timeout_secs);

    let mut dap = Dap::spawn(&args, &args.out.join("bs-stderr.log"))?;

    let initialize = dap.send(
        "initialize",
        json!({
            "clientID": "bs-probe",
            "adapterID": "bugstalker",
            "pathFormat": "path",
            "linesStartAt1": true,
            "columnsStartAt1": true,
            "supportsVariableType": true,
        }),
    )?;
    dap.wait_response(initialize, timeout)?;

    let launch = dap.send(
        "launch",
        json!({
            "program": binary,
            "args": args.debuggee_args,
            "cwd": std::env::current_dir()?,
        }),
    )?;
    dap.wait_response(launch, timeout)?;

    for (file, lines) in group_breakpoints(&args.breakpoints)? {
        let breakpoints: Vec<Value> = lines.iter().map(|line| json!({ "line": line })).collect();
        let request = dap.send(
            "setBreakpoints",
            json!({
                "source": { "path": file },
                "breakpoints": breakpoints,
                "lines": lines,
            }),
        )?;
        dap.wait_response(request, timeout)?;
    }
    if !args.function_breakpoints.is_empty() {
        let breakpoints: Vec<Value> = args
            .function_breakpoints
            .iter()
            .map(|name| json!({ "name": name }))
            .collect();
        let request = dap.send(
            "setFunctionBreakpoints",
            json!({ "breakpoints": breakpoints }),
        )?;
        dap.wait_response(request, timeout)?;
    }

    let configured = dap.send("configurationDone", json!({}))?;
    dap.wait_response(configured, timeout)?;

    let mut observations = Vec::new();
    let mut exit_code = None;
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline && observations.len() < args.max_stops {
        let Some(event) = dap.next_event(deadline.saturating_duration_since(Instant::now()))?
        else {
            break;
        };
        match event.get("event").and_then(Value::as_str) {
            Some("stopped") => {
                let reason = event["body"]["reason"].as_str().unwrap_or("").to_string();
                let thread_id = event["body"]["threadId"].as_i64();
                let mut observation = json!({
                    "event": "stopped",
                    "reason": reason,
                    "thread_id": thread_id,
                });
                let request = dap.send("threads", json!({}))?;
                let threads = dap.wait_response(request, timeout)?;
                observation["threads"] = threads["body"]["threads"].clone();
                if let Some(thread_id) = thread_id {
                    let request =
                        dap.send("stackTrace", json!({ "threadId": thread_id, "levels": 10 }))?;
                    let stack = dap.wait_response(request, timeout)?;
                    observation["stack"] = stack["body"]["stackFrames"].clone();
                    if let Some(frame_id) = stack["body"]["stackFrames"][0]["id"].as_i64() {
                        let request = dap.send("scopes", json!({ "frameId": frame_id }))?;
                        let scopes = dap.wait_response(request, timeout)?;
                        observation["scopes"] = scopes["body"]["scopes"].clone();
                        if let Some(reference) =
                            scopes["body"]["scopes"][0]["variablesReference"].as_i64()
                        {
                            let request =
                                dap.send("variables", json!({ "variablesReference": reference }))?;
                            let variables = dap.wait_response(request, timeout)?;
                            observation["variables"] = variables["body"]["variables"].clone();
                        }
                    }
                    let request = dap.send("continue", json!({ "threadId": thread_id }))?;
                    let _ = dap.wait_response(request, timeout)?;
                }
                observations.push(observation);
            }
            Some("exited") => {
                exit_code = event["body"]["exitCode"].as_i64();
            }
            Some("terminated") => break,
            _ => {}
        }
    }

    if let Ok(request) = dap.send("disconnect", json!({ "terminateDebuggee": true })) {
        let _ = dap.wait_response(request, Duration::from_secs(5));
    }
    let _ = dap.child.kill();
    let _ = dap.child.wait();

    let transcript_path = args.out.join("transcript.jsonl");
    let mut transcript = File::create(&transcript_path)?;
    for message in &dap.transcript {
        serde_json::to_writer(&mut transcript, message)?;
        transcript.write_all(b"\n")?;
    }

    let breakpoint_stops = observations
        .iter()
        .filter(|observation| observation["reason"] == "breakpoint")
        .count();
    let exception_stops = observations
        .iter()
        .filter(|observation| observation["reason"] == "exception")
        .count();
    let summary = json!({
        "binary": binary,
        "binary_sha256": binary_sha256,
        "oracle": args.oracle,
        "breakpoints": args.breakpoints,
        "function_breakpoints": args.function_breakpoints,
        "debuggee_args": args.debuggee_args,
        "observations": observations,
        "breakpoint_stops": breakpoint_stops,
        "exception_stops": exception_stops,
        "expectation": args.expectation,
        "expectation_match": Value::Null,
        "exit_code": exit_code,
        "unavailable_reason": Value::Null,
        "transcript": "transcript.jsonl",
    });
    std::fs::write(
        args.out.join("runtime_probe.json"),
        serde_json::to_vec_pretty(&summary)?,
    )?;
    println!(
        "bs-probe: {} observation(s) ({} breakpoint, {} exception) -> {}",
        summary["observations"].as_array().map_or(0, Vec::len),
        summary["breakpoint_stops"].as_u64().unwrap_or(0),
        summary["exception_stops"].as_u64().unwrap_or(0),
        args.out.display()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_breakpoints_by_source_preserving_order() {
        let raw = vec![
            "a.rs:10".to_string(),
            "b.rs:20".to_string(),
            "a.rs:30".to_string(),
        ];
        let grouped = group_breakpoints(&raw).expect("valid breakpoints");
        assert_eq!(grouped.get("a.rs"), Some(&vec![10, 30]));
        assert_eq!(grouped.get("b.rs"), Some(&vec![20]));
    }

    #[test]
    fn rejects_malformed_breakpoint() {
        assert!(group_breakpoints(&["no-line".to_string()]).is_err());
    }
}
