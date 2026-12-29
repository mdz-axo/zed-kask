//! The serving route — the DME probe leg's ONE route.
//!
//! The harness launches nothing. The operator runs a llama.cpp server
//! (`llama-server -m <gguf> -c <n_ctx>`) and the probe connects to it:
//! `GET /props` yields the receipts (the server's build, the model it
//! loaded, the slot context), `/apply-template` renders the GGUF's own
//! chat template with `chat_template_kwargs` (`enable_thinking` — the
//! DME-0 mechanism), and `/completion` runs the pinned sampling contract.
//!
//! Artifact binding: the rows carry the sha256 of the GGUF named on the
//! command line, so the connect step refuses a server whose loaded
//! `model_path` is a different file. A router-mode server (no single
//! loaded model) is refused for the same reason.
//!
//! Sampling parity: every knob — temperature, top_p, top_k, min_p,
//! presence_penalty, repeat_penalty, seed, n_predict, repeat_last_n — is
//! verified PER ROW against the server's `generation_settings` echo. A
//! missing or mismatched knob is a typed failure naming it, never an
//! approximation.

use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::receipt::{AppliedMode, ModeEvidence};

/// The environment variable carrying the server's API key, when the
/// server was started with one (llama-server's own variable name). The
/// key reaches the harness from the environment, never argv.
pub const API_KEY_ENV: &str = "LLAMA_API_KEY";

/// Per-request deadline for the route client. Long DME probes can run for
/// many minutes against a local server; the bound only catches a wedged
/// connection, so it is deliberately generous.
pub const ROUTE_REQUEST_TIMEOUT: Duration = Duration::from_secs(5400);

/// A connected llama.cpp server and the receipts read from its `/props`.
pub struct Serving {
    /// The server's model alias.
    pub model_id: String,
    /// The server's base URL.
    pub endpoint: String,
    /// The server's `build_info` — the engine receipt on every row.
    pub engine_version: String,
    /// The per-slot context length the server runs.
    pub n_ctx: u32,
    token: Option<String>,
    client: reqwest::blocking::Client,
}

/// One per-request LoRA selection. The server applies
/// `request_scale * B(Ax) * adapter_alpha / rank`; scale 0 is the sham.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct LoraAdapterRef {
    pub id: u32,
    pub scale: f32,
}

/// One adapter as reported by `GET /lora-adapters`.
#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct LoraAdapterInfo {
    pub id: u32,
    pub path: String,
    pub scale: f32,
}

/// The pinned sampling contract for one completion (the field names are
/// the server's own).
#[derive(Debug, Clone, Serialize)]
pub struct CompletionRequest {
    pub prompt: String,
    pub n_predict: u32,
    pub temperature: f64,
    pub top_p: f64,
    pub top_k: u32,
    pub min_p: f64,
    pub presence_penalty: f64,
    pub repeat_penalty: f64,
    pub seed: u32,
    /// The presence-penalty window, pinned to the whole context (the
    /// card semantics — `penalty_last_n = n_ctx`).
    pub repeat_last_n: i32,
    /// Per-request LoRA selection. Omitted when no adapter is used, so the
    /// request body is identical to the pre-adapter route.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lora: Option<Vec<LoraAdapterRef>>,
}

/// One completion's outcome: the generated text, the token counts, and
/// the server's `generation_settings` echo (the parity receipt).
#[derive(Debug, Clone)]
pub struct CompletionResponse {
    pub content: String,
    pub tokens_predicted: u64,
    pub tokens_evaluated: u64,
    pub generation_settings: Value,
}

/// One rendered prompt with the server-side A/B evidence for the applied
/// thinking mode.
#[derive(Debug, Clone)]
pub struct ObservedPrompt {
    pub prompt: String,
    pub applied: AppliedMode,
    pub evidence: ModeEvidence,
}

/// The mode decision from an A/B render pair. This is the only place an
/// applied mode is derived, and it is deliberately not a function of the
/// requested configuration alone.
pub fn resolve_applied_mode(
    requested: bool,
    requested_prompt: &str,
    alternate_prompt: &str,
) -> (AppliedMode, ModeEvidence) {
    let evidence = ModeEvidence {
        method: "llama-server /apply-template A/B render with enable_thinking true/false".into(),
        requested_prompt_sha256: hkask_types::hashing::sha256_bytes(requested_prompt.as_bytes()),
        alternate_prompt_sha256: hkask_types::hashing::sha256_bytes(alternate_prompt.as_bytes()),
        template_sensitive: requested_prompt != alternate_prompt,
    };
    let applied = if evidence.template_sensitive {
        AppliedMode::known(requested)
    } else {
        AppliedMode::unresolved()
    };
    (applied, evidence)
}

/// The receipts a `/props` body must carry.
#[derive(Debug, PartialEq)]
struct ServerProps {
    build_info: String,
    model_alias: String,
    model_path: String,
    n_ctx: u32,
}

/// Read the receipts out of a `/props` body. Every field is required: a
/// server that does not report one cannot be bound to a receipt.
fn parse_props(props: &Value) -> Result<ServerProps> {
    let text = |key: &str| -> Result<String> {
        props[key]
            .as_str()
            .map(str::to_string)
            .with_context(|| format!("the /props response carries `{key}`"))
    };
    let n_ctx = props["default_generation_settings"]["n_ctx"]
        .as_u64()
        .context("the /props response carries default_generation_settings.n_ctx")?;
    Ok(ServerProps {
        build_info: text("build_info")?,
        model_alias: text("model_alias")?,
        model_path: text("model_path")?,
        n_ctx: u32::try_from(n_ctx).context("the server's n_ctx fits in u32")?,
    })
}

/// Refuse a server whose loaded model is not the artifact the rows will
/// hash. Paths compare canonicalized, so a symlinked or relative spelling
/// of the same file passes.
fn verify_served_artifact(served: &str, artifact: &Path) -> Result<()> {
    if served.is_empty() || served == "none" {
        bail!(
            "the server reports no single loaded model (router mode) — start \
             it with `-m {}` so the rows' sha256 names the model that answered",
            artifact.display()
        );
    }
    let canonical = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    if canonical(Path::new(served)) != canonical(artifact) {
        bail!(
            "the server loaded `{served}` but the probe was given `{}` — the \
             rows would hash a model that did not answer",
            artifact.display()
        );
    }
    Ok(())
}

impl Serving {
    /// Connect to a running llama.cpp server and bind it to `artifact`,
    /// the GGUF the rows' sha256 is taken from.
    pub fn connect(endpoint: &str, artifact: &Path) -> Result<Self> {
        let endpoint = endpoint.trim_end_matches('/').to_string();
        let client = reqwest::blocking::Client::builder()
            .connect_timeout(Duration::from_secs(15))
            .timeout(ROUTE_REQUEST_TIMEOUT)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .context("build the route client")?;
        let token = std::env::var(API_KEY_ENV).ok().filter(|t| !t.is_empty());
        let url = format!("{endpoint}/props");
        let mut request = client.get(&url);
        if let Some(token) = &token {
            request = request.bearer_auth(token);
        }
        let resp = request
            .send()
            .with_context(|| format!("GET {url} — is a llama.cpp server running at {endpoint}?"))?;
        let body = read_json_response("GET", &url, resp)?;
        let props = parse_props(&body)?;
        verify_served_artifact(&props.model_path, artifact)?;
        Ok(Self {
            model_id: props.model_alias,
            endpoint,
            engine_version: props.build_info,
            n_ctx: props.n_ctx,
            token,
            client,
        })
    }

    fn post(&self, path: &str, body: &Value) -> Result<Value> {
        let url = format!("{}{path}", self.endpoint);
        let mut request = self.client.post(&url).json(body);
        if let Some(token) = &self.token {
            request = request.bearer_auth(token);
        }
        let resp = request.send().with_context(|| format!("POST {url}"))?;
        read_json_response("POST", &url, resp)
    }

    /// Tokenize through the server's own tokenizer. The probe records these
    /// ids so a capture can decode the exact same token sequence even when
    /// its linked llama.cpp build tokenizes special tokens differently.
    pub fn tokenize(&self, content: &str, add_special: bool) -> Result<Vec<i32>> {
        let body = json!({ "content": content, "add_special": add_special });
        let out = self.post("/tokenize", &body)?;
        let tokens = out["tokens"]
            .as_array()
            .context("the /tokenize response carries tokens")?;
        tokens
            .iter()
            .map(|token| {
                let id = token.as_i64().context("a token id is an integer")?;
                i32::try_from(id).context("a token id fits in i32")
            })
            .collect()
    }

    /// Render the chat prompt under a config's thinking mode — the
    /// GGUF's own template through the server's `/apply-template`
    /// (the DME-0 mechanism: `enable_thinking` in
    /// `chat_template_kwargs`).
    pub fn render_prompt(&self, user_content: &str, enable_thinking: bool) -> Result<String> {
        let body = json!({
            "messages": [{ "role": "user", "content": user_content }],
            "chat_template_kwargs": { "enable_thinking": enable_thinking }
        });
        let out = self.post("/apply-template", &body)?;
        out["prompt"]
            .as_str()
            .map(str::to_string)
            .context("the apply-template response carries the rendered prompt")
    }

    /// Render the prompt and establish the applied mode from server-side
    /// evidence: the same message is rendered with `enable_thinking` and its
    /// negation. A template-sensitive render shows the output depends on the
    /// flag; the applied value then follows the template's documented
    /// contract. An identical render is an explicit `unresolved` mode,
    /// never a copy of the requested configuration.
    pub fn render_prompt_observed(
        &self,
        user_content: &str,
        enable_thinking: bool,
    ) -> Result<ObservedPrompt> {
        let prompt = self.render_prompt(user_content, enable_thinking)?;
        let alternate = self.render_prompt(user_content, !enable_thinking)?;
        let (applied, evidence) = resolve_applied_mode(enable_thinking, &prompt, &alternate);
        Ok(ObservedPrompt {
            prompt,
            applied,
            evidence,
        })
    }

    /// The adapters the server has loaded (`GET /lora-adapters`).
    pub fn lora_adapters(&self) -> Result<Vec<LoraAdapterInfo>> {
        let url = format!("{}/lora-adapters", self.endpoint);
        let mut request = self.client.get(&url);
        if let Some(token) = &self.token {
            request = request.bearer_auth(token);
        }
        let resp = request.send().with_context(|| format!("GET {url}"))?;
        let body = read_json_response("GET", &url, resp)?;
        serde_json::from_value(body).context("parse the /lora-adapters response")
    }

    /// Resolve a loaded adapter's server id by its file path. The server
    /// assigns ids in load order, so the probe binds the path it was given
    /// to the id the server reports rather than guessing.
    pub fn lora_adapter_id(&self, path: &Path) -> Result<u32> {
        let canonical = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
        let want = canonical(path);
        let adapters = self.lora_adapters()?;
        adapters
            .iter()
            .find(|adapter| canonical(Path::new(&adapter.path)) == want)
            .map(|adapter| adapter.id)
            .with_context(|| {
                let loaded = adapters
                    .iter()
                    .map(|adapter| adapter.path.as_str())
                    .collect::<Vec<_>>()
                    .join(", ");
                format!(
                    "the server has no LoRA adapter loaded from {} (loaded: {loaded})",
                    path.display()
                )
            })
    }

    /// One completion under the pinned sampling contract; the echo is
    /// verified before the outcome returns.
    pub fn complete(&self, req: &CompletionRequest) -> Result<CompletionResponse> {
        let body = serde_json::to_value(req)?;
        let out = self.post("/completion", &body)?;
        let content = out["content"]
            .as_str()
            .map(str::to_string)
            .context("the completion response carries content")?;
        let tokens_predicted = out["tokens_predicted"]
            .as_u64()
            .context("the completion response carries integer tokens_predicted")?;
        let tokens_evaluated = out["tokens_evaluated"]
            .as_u64()
            .context("the completion response carries integer tokens_evaluated")?;
        let response = CompletionResponse {
            content,
            tokens_predicted,
            tokens_evaluated,
            generation_settings: out["generation_settings"].clone(),
        };
        verify_sampling_parity(req, &response.generation_settings)?;
        verify_lora_echo(req, &response.generation_settings)?;
        Ok(response)
    }
}

/// Read an HTTP response, surfacing the HTTP status and raw body text on
/// non-2xx responses before attempting JSON deserialization.
fn read_json_response(method: &str, url: &str, resp: reqwest::blocking::Response) -> Result<Value> {
    let status = resp.status();
    let raw = resp
        .text()
        .with_context(|| format!("read the {url} body (HTTP {status})"))?;
    if !status.is_success() {
        bail!("{method} {url} -> HTTP {status}: {raw}");
    }
    serde_json::from_str(&raw).with_context(|| format!("parse JSON from {method} {url}"))
}

/// Verify the per-request LoRA selection against the server's
/// `generation_settings` echo. Rejects missing requested adapters, mismatched
/// scales, and any unexpected active (non-zero scale) adapter — including when
/// no adapter was requested (scale-0 sham probes).
pub fn verify_lora_echo(req: &CompletionRequest, echo: &Value) -> Result<()> {
    let Some(requested) = &req.lora else {
        if let Some(echoed) = echo.get("lora").and_then(|value| value.as_array()) {
            for entry in echoed {
                let scale = entry.get("scale").and_then(|v| v.as_f64()).unwrap_or(0.0);
                if scale.abs() >= 1e-6 {
                    let id = entry
                        .get("id")
                        .and_then(|v| v.as_u64())
                        .map(|v| v.to_string())
                        .unwrap_or_else(|| "unknown".to_string());
                    bail!(
                        "lora parity FAILED — no adapter was requested, but server echoed active adapter id {id} at scale {scale}"
                    );
                }
            }
        }
        return Ok(());
    };
    let echoed = echo
        .get("lora")
        .and_then(|value| value.as_array())
        .context("the server's generation_settings echo carries the lora selection")?;
    for want in requested {
        let found = echoed
            .iter()
            .find(|entry| {
                entry.get("id").and_then(|value| value.as_u64()) == Some(u64::from(want.id))
            })
            .with_context(|| format!("the server's lora echo is missing adapter id {}", want.id))?;
        let scale = found
            .get("scale")
            .and_then(|value| value.as_f64())
            .with_context(|| {
                format!("the server's lora echo for id {} carries a scale", want.id)
            })?;
        if !want.scale.is_finite()
            || !scale.is_finite()
            || (scale - f64::from(want.scale)).abs() >= 1e-6
        {
            bail!(
                "lora parity FAILED — adapter id {} requested scale {}, echoed {scale}",
                want.id,
                want.scale
            );
        }
    }
    for entry in echoed {
        let scale = entry.get("scale").and_then(|v| v.as_f64()).unwrap_or(0.0);
        if scale.abs() < 1e-6 {
            continue;
        }
        let id = entry
            .get("id")
            .and_then(|v| v.as_u64())
            .context("the server's lora echo entry carries an adapter id")?;
        if !requested.iter().any(|want| u64::from(want.id) == id) {
            bail!(
                "lora parity FAILED — server echoed unrequested active adapter id {id} at scale {scale}"
            );
        }
    }
    Ok(())
}

/// Verify every sampling knob against the server's echo, per row. A
/// missing knob is named as missing; a mismatched knob is named with
/// both values. Never an approximation.
pub fn verify_sampling_parity(req: &CompletionRequest, echo: &Value) -> Result<()> {
    let knobs: [(&str, Value); 9] = [
        ("temperature", json!(req.temperature)),
        ("top_p", json!(req.top_p)),
        ("top_k", json!(req.top_k)),
        ("min_p", json!(req.min_p)),
        ("presence_penalty", json!(req.presence_penalty)),
        ("repeat_penalty", json!(req.repeat_penalty)),
        ("seed", json!(req.seed)),
        ("n_predict", json!(req.n_predict)),
        ("repeat_last_n", json!(req.repeat_last_n)),
    ];
    let mut missing = Vec::new();
    let mut mismatched = Vec::new();
    for (name, expected) in knobs {
        let Some(actual) = echo.get(name) else {
            missing.push(name);
            continue;
        };
        let matches = match (expected.as_f64(), actual.as_f64()) {
            (Some(a), Some(b)) => (a - b).abs() < 1e-9,
            _ => expected == *actual,
        };
        if !matches {
            mismatched.push(format!("{name}: requested {expected}, echoed {actual}"));
        }
    }
    if !missing.is_empty() {
        bail!(
            "sampling parity FAILED — the server's generation_settings echo \
             is missing knobs the route requires: {} (an in-repo route fix, \
             never an approximation)",
            missing.join(", ")
        );
    }
    if !mismatched.is_empty() {
        bail!(
            "sampling parity FAILED — the echo diverges from the pinned \
             request: {}",
            mismatched.join("; ")
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::TempDir;

    fn request() -> CompletionRequest {
        CompletionRequest {
            prompt: "p".into(),
            n_predict: 64,
            temperature: 0.6,
            top_p: 0.95,
            top_k: 20,
            min_p: 0.0,
            presence_penalty: 1.5,
            repeat_penalty: 1.0,
            seed: 7,
            repeat_last_n: 8192,
            lora: None,
        }
    }

    fn echo() -> Value {
        json!({
            "temperature": 0.6, "top_p": 0.95, "top_k": 20, "min_p": 0.0,
            "presence_penalty": 1.5, "repeat_penalty": 1.0, "seed": 7,
            "n_predict": 64, "repeat_last_n": 8192
        })
    }

    #[test]
    fn applied_mode_is_derived_from_template_evidence_not_configuration() {
        let (applied, evidence) =
            resolve_applied_mode(true, "<think>on</think>", "<think></think>");
        assert_eq!(applied, AppliedMode::known(true));
        assert!(evidence.template_sensitive);
        assert_ne!(
            evidence.requested_prompt_sha256,
            evidence.alternate_prompt_sha256
        );

        let (applied, _) = resolve_applied_mode(false, "<think></think>", "<think>on</think>");
        assert_eq!(applied, AppliedMode::known(false));

        // A template that ignores the flag cannot expose the applied mode.
        let (applied, evidence) = resolve_applied_mode(true, "same", "same");
        assert_eq!(applied, AppliedMode::unresolved());
        assert!(applied.is_unresolved());
        assert!(!evidence.template_sensitive);
        assert_eq!(
            serde_json::to_value(applied).unwrap(),
            serde_json::json!("unresolved")
        );
        assert_eq!(
            serde_json::to_value(AppliedMode::known(false)).unwrap(),
            serde_json::json!(false)
        );
    }

    #[test]
    fn parity_passes_on_a_matching_echo_and_names_each_failure() {
        verify_sampling_parity(&request(), &echo()).expect("a matching echo passes");

        let mut diverged = echo();
        diverged["top_k"] = json!(40);
        let err = verify_sampling_parity(&request(), &diverged)
            .expect_err("a diverged knob fails")
            .to_string();
        assert!(err.contains("top_k: requested 20, echoed 40"), "{err}");

        let mut dropped = echo();
        dropped.as_object_mut().unwrap().remove("min_p");
        let err = verify_sampling_parity(&request(), &dropped)
            .expect_err("a missing knob fails")
            .to_string();
        assert!(
            err.contains("missing knobs") && err.contains("min_p"),
            "{err}"
        );
    }

    #[test]
    fn lora_request_is_omitted_when_absent_and_verified_when_present() {
        let plain = serde_json::to_value(request()).expect("serialize");
        assert!(plain.get("lora").is_none(), "no adapter means no lora key");

        let mut with_adapter = request();
        with_adapter.lora = Some(vec![LoraAdapterRef { id: 2, scale: 0.5 }]);
        let body = serde_json::to_value(&with_adapter).expect("serialize");
        assert_eq!(body["lora"], json!([{"id": 2, "scale": 0.5}]));

        let mut echoed = echo();
        echoed["lora"] = json!([{"id": 2, "scale": 0.5}]);
        verify_lora_echo(&with_adapter, &echoed).expect("a matching lora echo passes");

        let mut wrong_scale = echoed.clone();
        wrong_scale["lora"] = json!([{"id": 2, "scale": 1.0}]);
        let err = verify_lora_echo(&with_adapter, &wrong_scale)
            .expect_err("a diverged scale fails")
            .to_string();
        assert!(err.contains("requested scale 0.5"), "{err}");

        let mut missing_id = echoed;
        missing_id["lora"] = json!([]);
        let err = verify_lora_echo(&with_adapter, &missing_id)
            .expect_err("a missing adapter id fails")
            .to_string();
        assert!(err.contains("missing adapter id 2"), "{err}");
    }

    #[test]
    fn props_parse_requires_every_receipt() {
        let full = json!({
            "build_info": "b1-9e2a04a",
            "model_alias": "qwen35",
            "model_path": "/m/q.gguf",
            "default_generation_settings": { "n_ctx": 8192 }
        });
        assert_eq!(
            parse_props(&full).expect("a full body parses"),
            ServerProps {
                build_info: "b1-9e2a04a".into(),
                model_alias: "qwen35".into(),
                model_path: "/m/q.gguf".into(),
                n_ctx: 8192,
            }
        );
        for key in ["build_info", "model_alias", "model_path"] {
            let mut body = full.clone();
            body.as_object_mut().unwrap().remove(key);
            let err = parse_props(&body).expect_err("a missing receipt fails");
            assert!(err.to_string().contains(key), "{err}");
        }
        let mut body = full;
        body["default_generation_settings"] = json!({});
        assert!(parse_props(&body).is_err(), "a missing n_ctx fails");
    }

    #[test]
    fn a_server_serving_another_file_is_refused() {
        let dir = TempDir::new("served-artifact");
        let given = dir.path().join("given.gguf");
        let other = dir.path().join("other.gguf");
        std::fs::write(&given, b"a").unwrap();
        std::fs::write(&other, b"b").unwrap();

        verify_served_artifact(&given.display().to_string(), &given).expect("the same file passes");
        // A different spelling of the same file passes (canonicalized).
        let dotted = dir.path().join(".").join("given.gguf");
        verify_served_artifact(&dotted.display().to_string(), &given)
            .expect("an equivalent path passes");

        let err = verify_served_artifact(&other.display().to_string(), &given)
            .expect_err("another file is refused")
            .to_string();
        assert!(
            err.contains("other.gguf") && err.contains("given.gguf"),
            "{err}"
        );

        for router in ["none", ""] {
            let err = verify_served_artifact(router, &given)
                .expect_err("router mode is refused")
                .to_string();
            assert!(err.contains("router mode"), "{err}");
        }
    }
}
