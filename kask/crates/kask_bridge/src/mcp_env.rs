//! MCP server env-var translators — the config half of `build_mcp_server_env`.
//!
//! Each `emit_*_env` free function translates one `Kask*Settings` subsection
//! into the env vars the corresponding MCP server reads at startup. Only
//! non-empty/non-default values are included — MCP servers have their own
//! fallback defaults for unset env vars.
//!
//! These are called by [`KaskSettings::mcp_env`](crate::settings::KaskSettings::mcp_env),
//! which is the config half of the env map. The full env for a server child
//! process — config + keychain credentials + the inference socket — is
//! assembled by [`build_mcp_server_env`](crate::build_mcp_server_env) in
//! `mcp_servers`, the single canonical path.

use crate::settings::{
    KaskCorpusSettings, KaskExperimentationSettings, KaskGeneralSettings, KaskMediaSettings,
    KaskMemorySettings, KaskModelsSettings, KaskNostrRelaySettings, KaskNostrSettings,
    KaskResearchSettings,
};

// Defaults are read from each subsection's `Default` impl so there's a
// single source of truth — changing `Default` automatically updates the
// comparison here. Do not inline magic numbers; they drift from
// `Default` (the same drift class that silently disabled all 10 kask
// MCP servers when `KaskMcpSettings::default()` disagreed with the
// serde default).

/// Emit general settings that MCP servers consume — the process-wide
/// concurrency ceiling from `KaskGeneralSettings.max_concurrency`.
/// MCP servers use this as the default for their own concurrency limits
/// (e.g. the corpus embedding concurrency) instead of hardcoding magic
/// numbers. Only non-default values are emitted; servers fall back to
/// their own defaults when the env var is absent.
pub(crate) fn emit_general_env(
    general: &KaskGeneralSettings,
    env: &mut std::collections::HashMap<String, String>,
) {
    let default = KaskGeneralSettings::default();
    if general.max_concurrency != default.max_concurrency {
        env.insert(
            "HKASK_MAX_CONCURRENCY".to_string(),
            general.max_concurrency.to_string(),
        );
    }
}

pub(crate) fn emit_curator_webid_env(env: &mut std::collections::HashMap<String, String>) {
    // Map the curator's WebID (stashed in `HKASK_CURATOR_WEBID` by the
    // deferred task) to `HKASK_WEBID` so the curator MCP server picks it
    // up as its identity. The `config_env` allowlist filters this to the
    // curator server only — other servers don't receive `HKASK_WEBID`
    // from this mapping and fall through to their own identity resolution.
    if let Ok(curator_webid) = std::env::var("HKASK_CURATOR_WEBID") {
        env.insert("HKASK_WEBID".to_string(), curator_webid);
    }
}

/// Emit the ALWAYS-mode distillation cadence/idle settings for the curator
/// server. Emitted only when they differ from the defaults (the condenser
/// env pattern) — the curator server's own defaults apply otherwise. The
/// per-server allowlist in `mcp_servers.rs` filters these from every other
/// server.
pub(crate) fn emit_curator_distillation_env(
    memory: &KaskMemorySettings,
    env: &mut std::collections::HashMap<String, String>,
) {
    let default = KaskMemorySettings::default();
    if memory.distillation_cadence_secs != default.distillation_cadence_secs {
        env.insert(
            "HKASK_MEMORY_DISTILLATION_CADENCE_SECS".to_string(),
            memory.distillation_cadence_secs.to_string(),
        );
    }
    if memory.distillation_idle_secs != default.distillation_idle_secs {
        env.insert(
            "HKASK_MEMORY_DISTILLATION_IDLE_SECS".to_string(),
            memory.distillation_idle_secs.to_string(),
        );
    }
    if memory.forgetting_days != default.forgetting_days {
        env.insert(
            "HKASK_MEMORY_FORGETTING_DAYS".to_string(),
            memory.forgetting_days.to_string(),
        );
    }
    if memory.memory_life_days != default.memory_life_days {
        env.insert(
            "HKASK_MEMORY_LIFE_DAYS".to_string(),
            memory.memory_life_days.to_string(),
        );
    }
    // CU-31 (b): the consolidation floor reaches the curator server so its
    // write tools can warn when a row lands at or below it — the
    // deferred-delete disclosure. Emitted on difference from the default
    // (the condenser pattern — the curator's own documented 0.3 default
    // applies otherwise).
    if memory.confidence_floor != default.confidence_floor {
        env.insert(
            "HKASK_MEMORY_CONFIDENCE_FLOOR".to_string(),
            memory.confidence_floor.to_string(),
        );
    }
}

pub(crate) fn emit_research_env(
    research: &KaskResearchSettings,
    env: &mut std::collections::HashMap<String, String>,
) {
    if !research.research_db.is_empty() {
        env.insert(
            "HKASK_RESEARCH_DB".to_string(),
            research.research_db.clone(),
        );
    }
}

pub(crate) fn emit_experimentation_env(
    experimentation: &KaskExperimentationSettings,
    env: &mut std::collections::HashMap<String, String>,
) {
    let default = KaskExperimentationSettings::default();
    if experimentation.reliability.no_headroom_baseline_pass_rate
        != default.reliability.no_headroom_baseline_pass_rate
    {
        env.insert(
            hkask_experimentation::reliability::ReliabilitySettings::ENV_NO_HEADROOM_BASELINE_PASS_RATE
                .to_string(),
            experimentation
                .reliability
                .no_headroom_baseline_pass_rate
                .to_string(),
        );
    }
    if experimentation.reliability.budget_runs_per_variant
        != default.reliability.budget_runs_per_variant
    {
        env.insert(
            hkask_experimentation::reliability::ReliabilitySettings::ENV_BUDGET_RUNS_PER_VARIANT
                .to_string(),
            experimentation
                .reliability
                .budget_runs_per_variant
                .to_string(),
        );
    }
}

pub(crate) fn emit_corpus_embedding_env(
    corpus: &KaskCorpusSettings,
    effective_embedding_model: &str,
    env: &mut std::collections::HashMap<String, String>,
) {
    let corpus_default = KaskCorpusSettings::default();
    if corpus.embedding_dim != corpus_default.embedding_dim {
        env.insert(
            "HKASK_EMBEDDING_DIM".to_string(),
            corpus.embedding_dim.to_string(),
        );
    }
    // ── Embedding model ──
    // Precedence: models.embedding_model → corpus.embedding_model →
    // default. Resolved once by `effective_embedding_model` so the
    // emission cannot drift from the documented precedence. See its
    // doc comment and the `mcp_env_models_embedding_model_overrides_corpus` test.
    //
    // Emitted UNCONDITIONALLY: the former default-equality suppression
    // assumed "MCP servers have their own fallback defaults for unset env
    // vars" — they do not (every consumer of HKASK_EMBEDDING_MODEL fails
    // visibly on unset env), and once the corpus default became a real
    // model (operator ruling 2026-09-04: defaults in code), an explicit
    // setting equal to the default was silently suppressed — the exact
    // live gap observed 2026-09-04. The value is always meaningful; emit
    // it always.
    env.insert(
        "HKASK_EMBEDDING_MODEL".to_string(),
        effective_embedding_model.to_string(),
    );
}

/// Resolve the host-deployed template registry root by the canonical rule
/// shared by every template consumer: the operator's
/// `kask.corpus.template_root` override when set, else
/// `{data_dir}/skills/registry/` — the path `agent_skills::seed_templates`
/// writes at startup. The settings default (`"kask/registry"`,
/// CWD-relative) is treated as unset so production never resolves against
/// the process CWD.
///
/// One rule, two delivery seams: MCP server child processes receive the
/// root via the `HKASK_TEMPLATE_ROOT` env var
/// (`emit_corpus_template_root_env`); in-process consumers (curator memory
/// chunk tagging) read it via `KaskSettings::resolved_template_root` — the
/// env var is never set in the editor process itself.
pub(crate) fn resolve_template_root(corpus: &KaskCorpusSettings, data_dir: &str) -> String {
    let corpus_default = KaskCorpusSettings::default();
    if corpus.template_root != corpus_default.template_root {
        corpus.template_root.clone()
    } else {
        std::path::Path::new(data_dir)
            .join("skills")
            .join("registry")
            .to_string_lossy()
            .to_string()
    }
}

pub(crate) fn emit_corpus_template_root_env(
    corpus: &KaskCorpusSettings,
    data_dir: &str,
    env: &mut std::collections::HashMap<String, String>,
) {
    // Always emit HKASK_TEMPLATE_ROOT so MCP servers (corpus)
    // find templates in production where the CWD-relative default
    // does not exist.
    env.insert(
        "HKASK_TEMPLATE_ROOT".to_string(),
        resolve_template_root(corpus, data_dir),
    );
}

pub(crate) fn emit_scenarios_env(
    data_dir: &str,
    env: &mut std::collections::HashMap<String, String>,
) {
    // D28 — Standardized Artifact Storage. The scenarios data dir is derived
    // from the global `data_dir` as `mcp/scenarios/`. No per-server override —
    // one global data root, each server owns its subfolder.
    let scenarios_data_dir = std::path::Path::new(data_dir)
        .join(hkask_types::agent_paths::mcp_server_subdir("scenarios", ""))
        .to_string_lossy()
        .to_string();
    env.insert("HKASK_SCENARIOS_DATA".to_string(), scenarios_data_dir);
}

/// The local Nostr relay's policy, from `kask.nostr.relay`.
///
/// All six keys are emitted for every settings state, empty or zero
/// included. That makes settings the only source: a value left in the
/// editor's own environment cannot fill in for one the operator cleared,
/// because `emit_operator_override_env` skips settings-backed keys. The
/// relay server reads an empty value as "not set".
pub(crate) fn emit_nostr_relay_env(
    relay: &KaskNostrRelaySettings,
    env: &mut std::collections::HashMap<String, String>,
) {
    env.insert("HKASK_NOSTR_RELAY_PORT".to_string(), relay.port.to_string());
    env.insert(
        "HKASK_NOSTR_RELAY_AUTHORS".to_string(),
        relay.allowed_authors.join(","),
    );
    env.insert(
        "HKASK_NOSTR_RELAY_SYNC_RELAYS".to_string(),
        relay.sync_relays.join(","),
    );
    env.insert(
        "HKASK_NOSTR_RELAY_WON_REQUIRE_FUNDING_PROOF".to_string(),
        relay.won_require_funding_proof.to_string(),
    );
    env.insert(
        "HKASK_NOSTR_RELAY_WON_ESCALATION_LIMIT".to_string(),
        relay.won_escalation_limit_per_author.to_string(),
    );
    env.insert(
        "HKASK_NOSTR_RELAY_CACHE_DAYS".to_string(),
        relay.cache_days.to_string(),
    );
}

/// The Nostr client server's public identity and seed relays, from
/// `kask.nostr.npub` and `kask.nostr.seed_relays`.
///
/// Both keys are emitted for every settings state, empty included, for the
/// same reason as the relay's: settings are the only source, so a value left
/// in the editor's own environment cannot stand in for one the operator
/// cleared. Public data only; no key is ever emitted here.
pub(crate) fn emit_nostr_blossom_env(
    nostr: &KaskNostrSettings,
    env: &mut std::collections::HashMap<String, String>,
) {
    env.insert(
        "HKASK_NOSTR_BLOSSOM_PORT".to_string(),
        nostr.blossom.port.to_string(),
    );
    env.insert(
        "HKASK_NOSTR_BLOSSOM_MAX_BYTES".to_string(),
        nostr.blossom.max_bytes.to_string(),
    );
    env.insert(
        "HKASK_NOSTR_BLOSSOM_PUBLIC_URL".to_string(),
        nostr.blossom.public_base_url.clone(),
    );
    env.insert(
        "HKASK_NOSTR_BLOSSOM_AUTHORS".to_string(),
        nostr.relay.allowed_authors.join(","),
    );
}

/// NC-6: the child env must never carry key material. The settings layer
/// stores the npub text as typed (the client reports an unusable value), but
/// a pasted `nsec`/`ncryptsec` is a secret — validate before emission and
/// send an empty identity instead of the secret.
fn validated_npub_for_child(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if hkask_nostr_core::decode_npub(trimmed).is_ok() {
        return trimmed.to_string();
    }
    tracing::warn!(
        target: "hkask.mcp",
        "kask.nostr.npub is not a valid npub; the child receives an empty identity"
    );
    String::new()
}

pub(crate) fn emit_nostr_client_env(
    nostr: &KaskNostrSettings,
    env: &mut std::collections::HashMap<String, String>,
) {
    env.insert(
        "HKASK_NOSTR_CLIENT_NPUB".to_string(),
        validated_npub_for_child(&nostr.npub),
    );
    env.insert(
        "HKASK_NOSTR_CLIENT_SEED_RELAYS".to_string(),
        nostr.seed_relays.join(","),
    );
    env.insert(
        "HKASK_NOSTR_CLIENT_BLOSSOM_SERVERS".to_string(),
        nostr.blossom_servers.join(","),
    );
    env.insert(
        "HKASK_NOSTR_CLIENT_GIT_PUBLIC_RELAYS".to_string(),
        nostr.git.public_relays.join(","),
    );
    env.insert(
        "HKASK_NOSTR_CLIENT_GIT_PRIVATE_RELAYS".to_string(),
        nostr.git.private_relays.join(","),
    );
}

/// Git-on-Nostr managed-operation policy (`kask.nostr.git`). Public data only:
/// hosting credentials live in Git credential helpers, never in this env.
pub(crate) fn emit_git_nostr_env(
    git: &crate::settings::KaskNostrGitSettings,
    env: &mut std::collections::HashMap<String, String>,
) {
    env.insert(
        "HKASK_GIT_NOSTR_VISIBILITY".to_string(),
        match git.default_visibility {
            crate::settings::NostrGitVisibility::Private => "private",
            crate::settings::NostrGitVisibility::Public => "public",
        }
        .to_string(),
    );
    env.insert(
        "HKASK_GIT_NOSTR_BACKING_HOST".to_string(),
        match git.default_backing_host {
            crate::settings::NostrGitBackingHost::Github => "github",
            crate::settings::NostrGitBackingHost::Gitlab => "gitlab",
            crate::settings::NostrGitBackingHost::Custom => "custom",
        }
        .to_string(),
    );
    env.insert(
        "HKASK_GIT_NOSTR_GITLAB_URL".to_string(),
        git.gitlab_url.clone(),
    );
    env.insert(
        "HKASK_GIT_NOSTR_HOSTING_NAMESPACE".to_string(),
        git.hosting_namespace.clone(),
    );
    env.insert(
        "HKASK_GIT_NOSTR_CUSTOM_CLONE_BASE_URL".to_string(),
        git.custom_clone_base_url.clone(),
    );
    env.insert(
        "HKASK_GIT_NOSTR_CUSTOM_PUSH_BASE_URL".to_string(),
        git.custom_push_base_url.clone(),
    );
    env.insert(
        "HKASK_GIT_NOSTR_CUSTOM_SSH_TARGET".to_string(),
        git.custom_ssh_target.clone(),
    );
    env.insert(
        "HKASK_GIT_NOSTR_CUSTOM_REPO_ROOT".to_string(),
        git.custom_repo_root.clone(),
    );
}

/// Public wallet policy, from `kask.wallet` (D110). Zero secrets: seed,
/// SQLCipher passphrase, and NWC URI never enter launch env.
pub(crate) fn emit_wallet_env(
    wallet: &crate::settings::KaskWalletSettings,
    env: &mut std::collections::HashMap<String, String>,
) {
    env.insert(
        "HKASK_WALLET_NETWORK".to_string(),
        wallet.wallet_network().as_str().to_string(),
    );
    env.insert(
        "HKASK_WALLET_MAINNET_ENABLED".to_string(),
        wallet.mainnet_enabled.to_string(),
    );
    env.insert(
        "HKASK_WALLET_PER_TX_CAP_SATS".to_string(),
        wallet.per_tx_cap_sats.to_string(),
    );
    env.insert(
        "HKASK_WALLET_DAILY_CAP_SATS".to_string(),
        wallet.daily_cap_sats.to_string(),
    );
    env.insert(
        "HKASK_WALLET_MAX_FEE_SATS".to_string(),
        wallet.max_fee_sats.to_string(),
    );
    env.insert(
        "HKASK_WALLET_ALLOWED_MINTS".to_string(),
        wallet.allowed_mints.join(","),
    );
    env.insert(
        "HKASK_WALLET_DEFAULT_MINT".to_string(),
        wallet.default_mint.clone(),
    );
    env.insert(
        "HKASK_WALLET_NWC_LABEL".to_string(),
        wallet.nwc_label.clone(),
    );
}

pub(crate) fn emit_media_env(
    media: &KaskMediaSettings,
    env: &mut std::collections::HashMap<String, String>,
) {
    if !media.stt_model.is_empty() {
        env.insert("HKASK_MEDIA_STT_MODEL".to_string(), media.stt_model.clone());
    }
    if !media.cross_check_stt_models.is_empty() {
        env.insert(
            "HKASK_MEDIA_CROSS_CHECK_STT_MODELS".to_string(),
            media.cross_check_stt_models.join(","),
        );
    }
    if !media.vision_model.is_empty() {
        env.insert(
            "HKASK_MEDIA_VISION_MODEL".to_string(),
            media.vision_model.clone(),
        );
    }
    if !media.sound_annotation_model.is_empty() {
        env.insert(
            "HKASK_MEDIA_SOUND_ANNOTATION_MODEL".to_string(),
            media.sound_annotation_model.clone(),
        );
    }
    let allowed_roots: Vec<String> = media
        .allowed_gallery_roots
        .iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    if !allowed_roots.is_empty()
        && let Ok(encoded) = serde_json::to_string(&allowed_roots)
    {
        env.insert("HKASK_MEDIA_ALLOWED_GALLERY_ROOTS".to_string(), encoded);
    }
    // Always emit the resolved retention: settings is the only source, so an
    // unset policy still overrides any value in the editor's own environment.
    env.insert(
        "HKASK_MEDIA_CACHE_DAYS".to_string(),
        media.cache_days.to_string(),
    );
}

/// Settings-struct-backed `config_env` keys emitted by `KaskSettings::mcp_env`.
///
/// These are governed by `KaskSettings` fields (including deliberate `Default`
/// suppression so unset settings fall back to server defaults). Every OTHER
/// `BuiltinMcpServer::config_env` key is an operator/process env override with
/// no `KaskSettings` field, forwarded from the parent environment by
/// [`emit_operator_override_env`] so it survives `cmd.env_clear()`.
const SETTINGS_BACKED_CONFIG_ENV_VARS: &[&str] = &[
    "HKASK_DATA_DIR",
    "HKASK_ARTIFACTS_DIR",
    "HKASK_MAX_CONCURRENCY",
    "HKASK_WEBID",
    "HKASK_MEMORY_DISTILLATION_CADENCE_SECS",
    "HKASK_MEMORY_DISTILLATION_IDLE_SECS",
    "HKASK_MEMORY_FORGETTING_DAYS",
    "HKASK_MEMORY_LIFE_DAYS",
    "HKASK_MEMORY_CONFIDENCE_FLOOR",
    "HKASK_MCP_SERVER_IDS",
    "HKASK_RESEARCH_DB",
    "HKASK_EMBEDDING_DIM",
    "HKASK_EMBEDDING_MODEL",
    "HKASK_TEMPLATE_ROOT",
    "HKASK_SCENARIOS_DATA",
    "HKASK_NOSTR_RELAY_PORT",
    "HKASK_NOSTR_RELAY_AUTHORS",
    "HKASK_NOSTR_RELAY_SYNC_RELAYS",
    "HKASK_NOSTR_RELAY_WON_REQUIRE_FUNDING_PROOF",
    "HKASK_NOSTR_RELAY_WON_ESCALATION_LIMIT",
    "HKASK_NOSTR_RELAY_CACHE_DAYS",
    "HKASK_NOSTR_BLOSSOM_PORT",
    "HKASK_NOSTR_BLOSSOM_MAX_BYTES",
    "HKASK_NOSTR_BLOSSOM_PUBLIC_URL",
    "HKASK_NOSTR_BLOSSOM_AUTHORS",
    "HKASK_NOSTR_CLIENT_NPUB",
    "HKASK_NOSTR_CLIENT_SEED_RELAYS",
    "HKASK_NOSTR_CLIENT_BLOSSOM_SERVERS",
    "HKASK_NOSTR_CLIENT_GIT_PUBLIC_RELAYS",
    "HKASK_NOSTR_CLIENT_GIT_PRIVATE_RELAYS",
    "HKASK_GIT_NOSTR_VISIBILITY",
    "HKASK_GIT_NOSTR_BACKING_HOST",
    "HKASK_GIT_NOSTR_GITLAB_URL",
    "HKASK_GIT_NOSTR_HOSTING_NAMESPACE",
    "HKASK_GIT_NOSTR_CUSTOM_CLONE_BASE_URL",
    "HKASK_GIT_NOSTR_CUSTOM_PUSH_BASE_URL",
    "HKASK_GIT_NOSTR_CUSTOM_SSH_TARGET",
    "HKASK_GIT_NOSTR_CUSTOM_REPO_ROOT",
    "HKASK_WALLET_NETWORK",
    "HKASK_WALLET_MAINNET_ENABLED",
    "HKASK_WALLET_PER_TX_CAP_SATS",
    "HKASK_WALLET_DAILY_CAP_SATS",
    "HKASK_WALLET_MAX_FEE_SATS",
    "HKASK_WALLET_ALLOWED_MINTS",
    "HKASK_WALLET_DEFAULT_MINT",
    "HKASK_WALLET_NWC_LABEL",
    "HKASK_MEDIA_STT_MODEL",
    "HKASK_MEDIA_CROSS_CHECK_STT_MODELS",
    "HKASK_MEDIA_VISION_MODEL",
    "HKASK_MEDIA_SOUND_ANNOTATION_MODEL",
    "HKASK_MEDIA_ALLOWED_GALLERY_ROOTS",
    "HKASK_MEDIA_CACHE_DAYS",
    "HKASK_DEFAULT_MODEL",
    "HKASK_CLASSIFIER_MODEL",
    hkask_inference::model_constants::DECISION_MODEL_ENV,
    hkask_inference::model_constants::QA_GENERATION_MODEL_ENV,
    hkask_inference::model_constants::PRIVATE_EMBEDDING_MODEL_ENV,
    hkask_inference::model_constants::PRIVATE_RERANK_MODEL_ENV,
    hkask_inference::model_constants::PRIVATE_CLASSIFIER_MODEL_ENV,
    "HKASK_OCR_MODEL",
    "HKASK_RERANK_MODEL",
    // Owned exclusively by `build_mcp_server_env_with_sweep`'s explicit
    // `ardia_data_dir` parameter so a missing/non-UTF-8 embedded profile path
    // fails closed instead of inheriting an unvalidated shell override.
    "ARDIA_DATA_DIR",
];

/// Pass through operator/process overrides for server `config_env` knobs that
/// have no `KaskSettings` field. Derived directly from
/// [`crate::BUILT_IN_MCP_SERVERS`] so every allowlisted `config_env` key has a
/// real delivery source across `cmd.env_clear()` without a parallel static list.
pub(crate) fn emit_operator_override_env(env: &mut std::collections::HashMap<String, String>) {
    for server in crate::BUILT_IN_MCP_SERVERS {
        for &name in server.config_env {
            if SETTINGS_BACKED_CONFIG_ENV_VARS.contains(&name) || env.contains_key(name) {
                continue;
            }
            if let Ok(value) = std::env::var(name)
                && !value.trim().is_empty()
            {
                env.insert(name.to_string(), value);
            }
        }
    }
}

pub(crate) fn emit_models_env(
    models: &KaskModelsSettings,
    env: &mut std::collections::HashMap<String, String>,
) {
    // ── Kask-wide model overrides ──
    // These take precedence over the per-server model settings above.
    if !models.default_model.is_empty() {
        env.insert(
            "HKASK_DEFAULT_MODEL".to_string(),
            models.default_model.clone(),
        );
    }
    // Embedding model already emitted above via `effective_embedding_model`,
    // which encodes the `models`-over-`corpus` precedence. Do not emit it
    // again here — a second insert would be a silent duplicate.
    let classifier_model = models.classifier_model.trim();
    if !classifier_model.is_empty() {
        env.insert(
            "HKASK_CLASSIFIER_MODEL".to_string(),
            classifier_model.to_string(),
        );
    }
    if !models.qa_generation_model.is_empty() {
        env.insert(
            hkask_inference::model_constants::QA_GENERATION_MODEL_ENV.to_string(),
            models.qa_generation_model.clone(),
        );
    }
    if !models.ocr_model.is_empty() {
        env.insert("HKASK_OCR_MODEL".to_string(), models.ocr_model.clone());
    }
    if !models.rerank_model.is_empty() {
        env.insert(
            "HKASK_RERANK_MODEL".to_string(),
            models.rerank_model.clone(),
        );
    }
    if !models.decision_model.is_empty() {
        env.insert(
            "HKASK_DECISION_MODEL".to_string(),
            models.decision_model.clone(),
        );
    }
}

#[cfg(test)]
mod tests {
    use crate::settings::KaskSettings;

    // `mcp_env()` must not emit env vars for settings that match `Default`.
    // Previously `mcp_env()` compared against inlined magic numbers (1024, 4,
    // 0.05, 0.15, 0.10, "registry", 5) that duplicated `Default` values. If
    // `Default` changed, the comparison would drift and emit env vars for the
    // default case. Now `mcp_env()` reads from `Default::default()`, so changing
    // `Default` automatically updates the comparison. This test pins that: a
    // `KaskSettings::default()` (all defaults) does not emit per-server config
    // vars. The always-emitted vars (`HKASK_DATA_DIR`, `HKASK_ARTIFACTS_DIR`,
    // `HKASK_TEMPLATE_ROOT`,
    // `HKASK_SCENARIOS_DATA`, `HKASK_PREDICTION_MARKETS_DATA`) are kask-wide
    // critical paths resolved from `data_dir` / the artifacts dir per the
    // Standardized Artifact Storage layout — they are NOT suppressed for
    // default settings. Model defaults (`HKASK_EMBEDDING_MODEL`,
    // `HKASK_MEDIA_STT_MODEL`, `HKASK_MEDIA_VISION_MODEL`) are also always
    // emitted: their consuming servers have no fallback for unset env, so
    // suppressing a default-equal value starves the pipeline. See the
    // `mcp_env_always_emits_*` tests for those.
    /// The decay constant reaches the curator server only through this
    /// emission (allowlisted there, read by `memory_life_days_from_env`).
    /// Emitted exactly when it differs from the default — the same pattern
    /// as the distillation/forgetting knobs.
    #[test]
    fn mcp_env_emits_memory_life_days_only_when_configured() {
        let settings = KaskSettings::default();
        let env = settings.mcp_env();
        assert!(
            !env.contains_key("HKASK_MEMORY_LIFE_DAYS"),
            "the default decay constant must not be emitted — the curator \
             server's own default is the same value"
        );

        let mut settings = KaskSettings::default();
        settings.memory.memory_life_days = 30.0;
        let env = settings.mcp_env();
        assert_eq!(
            env.get("HKASK_MEMORY_LIFE_DAYS").map(String::as_str),
            Some("30"),
            "a configured decay constant must reach the curator server"
        );
    }

    #[test]
    fn mcp_env_emits_nothing_for_default_settings() {
        let settings = KaskSettings::default();
        let env = settings.mcp_env();
        // The only env vars that could appear for default settings are the
        // corpus/condenser numeric defaults — all should be suppressed because
        // they match `Default`.
        assert!(
            !env.contains_key("HKASK_EMBEDDING_DIM"),
            "default embedding_dim must not be emitted"
        );
        // HKASK_TEMPLATE_ROOT is now always emitted (resolved from data_dir),
        // so it's no longer suppressed for default settings — see
        // `mcp_env_always_emits_template_root`.
        //
        // HKASK_EMBEDDING_MODEL is also always emitted: servers have no
        // fallback for unset env (they fail visibly), so suppressing a
        // default-equal value starved them (live gap 2026-09-04). The
        // default itself is a real model — emit it.
        assert!(
            env.contains_key("HKASK_EMBEDDING_MODEL"),
            "the embedding model must always be emitted — servers have no fallback for unset env"
        );
        assert_eq!(
            env.get("HKASK_EMBEDDING_MODEL").map(String::as_str),
            Some("OpenRouter/qwen/qwen3-embedding-8b"),
            "default settings emit the code-default embedding model"
        );
        // Media model defaults are emitted for the same reason as the
        // embedding model: the media server has no fallback for unset env,
        // and suppressing a default-equal value starved the STT and vision
        // pipelines (live gap 2026-09-04 — transcription and gallery
        // analysis both failed NotConfigured on every call).
        assert!(
            env.contains_key("HKASK_MEDIA_STT_MODEL"),
            "default stt_model must be emitted — the media server has no fallback"
        );
        assert_eq!(
            env.get("HKASK_MEDIA_STT_MODEL").map(String::as_str),
            Some(hkask_inference::model_constants::DEFAULT_MEDIA_STT_MODEL),
            "default settings emit the code-default STT model"
        );
        let default_fleet =
            hkask_inference::model_constants::DEFAULT_MEDIA_CROSS_CHECK_STT_MODELS.join(",");
        assert_eq!(
            env.get("HKASK_MEDIA_CROSS_CHECK_STT_MODELS")
                .map(String::as_str),
            Some(default_fleet.as_str()),
            "default settings emit the cross-check STT fleet"
        );
        assert!(
            env.contains_key("HKASK_MEDIA_VISION_MODEL"),
            "default vision_model must be emitted — the media server has no fallback"
        );
        assert_eq!(
            env.get("HKASK_MEDIA_VISION_MODEL").map(String::as_str),
            Some(hkask_inference::model_constants::DEFAULT_MEDIA_VISION_MODEL),
            "default settings emit the code-default vision model"
        );
        // The media role models (settings > kask > models, operator ruling
        // 2026-10-30) are emitted for the same reason: the audio pass and the
        // grounded tagging pass resolve them with no other fallback.
        assert!(
            env.contains_key("HKASK_MEDIA_SOUND_ANNOTATION_MODEL"),
            "default sound_annotation_model must be emitted — the audio pass has no fallback"
        );
        assert_eq!(
            env.get("HKASK_MEDIA_SOUND_ANNOTATION_MODEL")
                .map(String::as_str),
            Some(hkask_inference::model_constants::DEFAULT_MEDIA_SOUND_ANNOTATION_MODEL),
            "default settings emit the code-default sound-annotation model"
        );
        // The per-server data-dir env vars are now always emitted (resolved
        // from `data_dir` per the Standardized Artifact Storage layout), so
        // they are NOT suppressed for default settings. See
        // `mcp_env_always_emits_per_server_data_dirs`.
        assert!(
            env.contains_key("HKASK_SCENARIOS_DATA"),
            "HKASK_SCENARIOS_DATA must always be emitted — the scenarios server resolves its persistence dir from it"
        );
        assert!(
            !env.contains_key("HKASK_PREDICTION_MARKETS_DATA"),
            "HKASK_PREDICTION_MARKETS_DATA was retired with hkask-mcp-prediction-markets"
        );
    }

    /// Restore the process environment after a test that mutates it. The two
    /// keys under test are settings-backed, so once the fix is in place no
    /// other test observes these inherited values.
    struct EnvRestore(Vec<(&'static str, Option<std::ffi::OsString>)>);

    impl EnvRestore {
        fn capture(keys: &[&'static str]) -> Self {
            Self(
                keys.iter()
                    .map(|key| (*key, std::env::var_os(key)))
                    .collect(),
            )
        }

        fn set(key: &str, value: &str) {
            // SAFETY: this test is the only writer of these two keys, and it
            // restores them on drop. Both keys are settings-backed, so other
            // tests' `mcp_env()` calls skip the inherited values.
            unsafe { std::env::set_var(key, value) };
        }
    }

    impl Drop for EnvRestore {
        fn drop(&mut self) {
            for (key, value) in self.0.drain(..) {
                // SAFETY: see `EnvRestore::set`.
                unsafe {
                    match value {
                        Some(value) => std::env::set_var(key, value),
                        None => std::env::remove_var(key),
                    }
                }
            }
        }
    }

    /// `HKASK_MEDIA_CROSS_CHECK_STT_MODELS` and `HKASK_DECISION_MODEL` are
    /// governed by settings. Clearing the setting must not let an inherited
    /// shell value reach the child through `emit_operator_override_env`, and
    /// setting it must deliver the settings value.
    #[test]
    fn cleared_model_settings_do_not_resurrect_inherited_env() {
        const CROSS_CHECK: &str = "HKASK_MEDIA_CROSS_CHECK_STT_MODELS";
        const DECISION: &str = "HKASK_DECISION_MODEL";
        let _restore = EnvRestore::capture(&[CROSS_CHECK, DECISION]);
        EnvRestore::set(CROSS_CHECK, "inherited/whisper");
        EnvRestore::set(DECISION, "inherited/decision");

        let mut settings = KaskSettings::default();
        settings.media.cross_check_stt_models.clear();
        settings.models.decision_model.clear();
        let env = settings.mcp_env();
        assert!(
            !env.contains_key(CROSS_CHECK),
            "a cleared cross-check fleet must not inherit the editor environment"
        );
        assert!(
            !env.contains_key(DECISION),
            "a cleared decision model must not inherit the editor environment"
        );

        settings.media.cross_check_stt_models = vec!["openai/whisper-large-v3".to_string()];
        settings.models.decision_model = "typesafe/jev-1.14".to_string();
        let env = settings.mcp_env();
        assert_eq!(
            env.get(CROSS_CHECK).map(String::as_str),
            Some("openai/whisper-large-v3"),
            "the settings fleet must be delivered to the child"
        );
        assert_eq!(
            env.get(DECISION).map(String::as_str),
            Some("typesafe/jev-1.14"),
            "the settings decision model must be delivered to the child"
        );
    }

    // The per-server data-dir env var (`HKASK_SCENARIOS_DATA`) must ALWAYS be
    // emitted by `mcp_env()`. It resolves from `data_dir` per the Standardized
    // Artifact Storage layout.
    #[test]
    fn mcp_env_always_emits_per_server_data_dirs() {
        let settings = KaskSettings::default();
        let env = settings.mcp_env();
        let data_dir = env
            .get("HKASK_DATA_DIR")
            .expect("HKASK_DATA_DIR must be emitted");
        // Scenarios data dir resolves under the scenarios server's subtree.
        let expected_scenarios = std::path::Path::new(data_dir)
            .join("mcp")
            .join("scenarios")
            .to_string_lossy()
            .to_string();
        assert_eq!(
            env.get("HKASK_SCENARIOS_DATA").map(String::as_str),
            Some(expected_scenarios.as_str()),
            "default scenarios_data must resolve to `{{data_dir}}/mcp/scenarios`"
        );
    }

    // `HKASK_DATA_DIR` is a kask-wide critical path — it must ALWAYS be
    // injected by `mcp_env()` so every MCP server can resolve databases
    // consistently, even when the operator never set the env var or the
    // settings field. The resolved default comes from
    // `hkask_types::agent_paths::resolve_data_dir()`.
    #[test]
    fn mcp_env_always_emits_data_dir() {
        let settings = KaskSettings::default();
        let env = settings.mcp_env();
        assert!(
            env.contains_key("HKASK_DATA_DIR"),
            "HKASK_DATA_DIR must always be emitted — without it, MCP servers \
             cannot resolve database paths consistently"
        );
        let dir = env
            .get("HKASK_DATA_DIR")
            .expect("HKASK_DATA_DIR checked above");
        assert!(
            !dir.is_empty(),
            "HKASK_DATA_DIR must resolve to a non-empty path even for default settings"
        );
    }

    // When the operator sets `data_dir` in settings, `mcp_env()` must use
    // that value instead of the env var or resolved default.
    #[test]
    fn mcp_env_data_dir_setting_overrides_env() {
        let mut settings = KaskSettings::default();
        settings.data_dir = "/custom/kask/data".to_string();
        let env = settings.mcp_env();
        assert_eq!(
            env.get("HKASK_DATA_DIR").map(String::as_str),
            Some("/custom/kask/data")
        );
    }

    // `HKASK_TEMPLATE_ROOT` must ALWAYS be emitted so MCP servers (corpus)
    // find templates in production where the CWD-relative default
    // ("kask/registry") does not exist. For default settings, the value is
    // resolved from `data_dir` as `{data_dir}/skills/registry/` — the path
    // where `seed_templates` writes at startup.
    #[test]
    fn mcp_env_always_emits_template_root() {
        let settings = KaskSettings::default();
        let env = settings.mcp_env();
        let template_root = env.get("HKASK_TEMPLATE_ROOT");
        assert!(
            template_root.is_some(),
            "HKASK_TEMPLATE_ROOT must always be emitted — without it, MCP servers \
             fall back to a CWD-relative path that does not exist in production"
        );
        let data_dir = env.get("HKASK_DATA_DIR").expect("data_dir must be emitted");
        let expected = std::path::Path::new(data_dir)
            .join("skills")
            .join("registry")
            .to_string_lossy()
            .to_string();
        assert_eq!(
            template_root.map(String::as_str),
            Some(expected.as_str()),
            "default template_root must resolve to `{{data_dir}}/skills/registry`"
        );
    }

    // When the operator overrides `corpus.template_root`, `mcp_env()` must use
    // that value instead of the data-dir-resolved default.
    #[test]
    fn mcp_env_template_root_override_emits_user_value() {
        let mut settings = KaskSettings::default();
        settings.corpus.template_root = "/custom/templates".to_string();
        let env = settings.mcp_env();
        assert_eq!(
            env.get("HKASK_TEMPLATE_ROOT").map(String::as_str),
            Some("/custom/templates")
        );
    }

    // When the operator sets `data_dir` in settings, the template_root must
    // resolve from the custom data_dir, not the platform default.
    #[test]
    fn mcp_env_template_root_follows_data_dir_override() {
        let mut settings = KaskSettings::default();
        settings.data_dir = "/custom/kask/data".to_string();
        let env = settings.mcp_env();
        assert_eq!(
            env.get("HKASK_TEMPLATE_ROOT").map(String::as_str),
            Some("/custom/kask/data/skills/registry")
        );
    }

    // The in-process accessor must resolve identically to the env emission —
    // one rule, two delivery seams. A divergence means curator memory
    // tagging renders from a different registry than the MCP servers.
    #[test]
    fn resolved_template_root_method_matches_env_emission_rule() {
        let mut settings = KaskSettings::default();
        settings.data_dir = "/custom/kask/data".to_string();
        assert_eq!(
            settings.resolved_template_root(),
            std::path::PathBuf::from("/custom/kask/data/skills/registry")
        );
        settings.corpus.template_root = "/custom/templates".to_string();
        assert_eq!(
            settings.resolved_template_root(),
            std::path::PathBuf::from("/custom/templates")
        );
    }
    // This pins the other direction: the `Default`-based comparison still
    // detects non-default values.
    #[test]
    fn mcp_env_emits_for_non_default_settings() {
        let mut settings = KaskSettings::default();
        settings.corpus.embedding_dim = 2048;
        let env = settings.mcp_env();
        assert_eq!(
            env.get("HKASK_EMBEDDING_DIM").map(String::as_str),
            Some("2048")
        );
    }

    // `models.embedding_model` defaults empty (the embedding default lives
    // in the corpus layer so it cannot shadow corpus overrides), so a
    // non-default `corpus.embedding_model` must be emitted.
    #[test]
    fn mcp_env_emits_embedding_model_when_overridden() {
        let mut settings = KaskSettings::default();
        settings.models.embedding_model = "OpenAI/text-embedding-3-large".to_string();
        let env = settings.mcp_env();
        assert_eq!(
            env.get("HKASK_EMBEDDING_MODEL").map(String::as_str),
            Some("OpenAI/text-embedding-3-large")
        );
    }

    // Precedence pin: when BOTH `corpus.embedding_model` and
    // `models.embedding_model` are set, the kask-wide `models` override must
    // win. Previously this precedence existed only as statement order in
    // `mcp_env()` (the `models` block overwrote the `corpus` block). It is now
    // explicit in `effective_embedding_model`; this test locks the contract so a
    // reorder cannot silently flip which setting wins.
    #[test]
    fn mcp_env_models_embedding_model_overrides_corpus() {
        let mut settings = KaskSettings::default();
        settings.corpus.embedding_model = "OpenAI/text-embedding-3-large".to_string();
        settings.models.embedding_model = "voyage/voyage-3".to_string();
        let env = settings.mcp_env();
        assert_eq!(
            env.get("HKASK_EMBEDDING_MODEL").map(String::as_str),
            Some("voyage/voyage-3")
        );
    }

    /// zed-kask: D100 §8.1 routed shape (operator ruling 2026-11-06) — the
    /// private leg's LOCAL rerank model reaches the research child through
    /// `HKASK_PRIVATE_RERANK_MODEL`, carrying the operator's explicit
    /// opt-out (an EMPTY value is emitted as empty — the child's reader
    /// maps empty/unset to the surfaced heuristic skip, never the
    /// configured cloud reranker).
    #[test]
    fn mcp_env_emits_the_private_rerank_model() {
        let mut settings = KaskSettings::default();
        settings.private_inference.rerank_model = "ollama/qwen3-reranker-4b:latest".to_string();
        let env = settings.mcp_env();
        assert_eq!(
            env.get("HKASK_PRIVATE_RERANK_MODEL").map(String::as_str),
            Some("ollama/qwen3-reranker-4b:latest")
        );

        // The explicit opt-out: an empty setting emits empty — the child
        // reads the surfaced skip, never a hidden default.
        settings.private_inference.rerank_model = String::new();
        let env = settings.mcp_env();
        assert_eq!(
            env.get("HKASK_PRIVATE_RERANK_MODEL").map(String::as_str),
            Some("")
        );
    }

    /// zed-kask: CU-19 (b) — the private leg's LOCAL classifier model reaches
    /// the curator child through `HKASK_PRIVATE_CLASSIFIER_MODEL`, for the
    /// distillation pass's private-batch routing: a batch holding
    /// private-marked turns generates through this model only; the empty
    /// opt-out carries (the child skips such batches surfaced, never the
    /// configured cloud classifier).
    #[test]
    fn mcp_env_emits_the_private_classifier_model() {
        let mut settings = KaskSettings::default();
        settings.private_inference.classifier_model = "ollama/qwen3.5:4b".to_string();
        let env = settings.mcp_env();
        assert_eq!(
            env.get("HKASK_PRIVATE_CLASSIFIER_MODEL")
                .map(String::as_str),
            Some("ollama/qwen3.5:4b")
        );

        // The explicit opt-out: an empty setting emits empty — the child
        // reads the surfaced skip, never the cloud classifier.
        settings.private_inference.classifier_model = String::new();
        let env = settings.mcp_env();
        assert_eq!(
            env.get("HKASK_PRIVATE_CLASSIFIER_MODEL")
                .map(String::as_str),
            Some("")
        );
    }

    /// zed-kask: D100's named follow-up (operator-approved 2026-11-06) — the
    /// private leg's LOCAL embedding model reaches the kask MCP children
    /// through `HKASK_PRIVATE_EMBEDDING_MODEL`, carrying the operator's
    /// explicit opt-out (an EMPTY value is emitted as empty — the child's
    /// reader maps empty/unset to the surfaced degrade, never a cloud
    /// fallback). The per-server admission is the curator server's
    /// `config_env` allowlist entry.
    #[test]
    fn mcp_env_emits_the_private_embedding_model() {
        let mut settings = KaskSettings::default();
        settings.private_inference.embedding_model = "ollama/qwen3-embedding:0.6b".to_string();
        let env = settings.mcp_env();
        assert_eq!(
            env.get("HKASK_PRIVATE_EMBEDDING_MODEL").map(String::as_str),
            Some("ollama/qwen3-embedding:0.6b")
        );

        // The explicit opt-out: an empty setting emits empty — the child
        // reads the degrade, never a hidden default.
        settings.private_inference.embedding_model = String::new();
        let env = settings.mcp_env();
        assert_eq!(
            env.get("HKASK_PRIVATE_EMBEDDING_MODEL").map(String::as_str),
            Some("")
        );
    }

    /// INF-1/INF-2: a private-leg model that is not local must never reach
    /// the child. Cloud-prefixed, unprefixed, and ollama cloud-proxied
    /// values all collapse to the explicit opt-out (empty), so the child
    /// degrades instead of routing private content to a public provider.
    #[test]
    fn mcp_env_refuses_non_local_private_models() {
        let mut settings = KaskSettings::default();
        settings.private_inference.embedding_model = "OpenRouter/qwen/qwen3-embedding".to_string();
        settings.private_inference.rerank_model = "OpenRouter/qwen/qwen3-reranker-8b".to_string();
        settings.private_inference.classifier_model = "ollama/glm-5.3:cloud".to_string();
        let env = settings.mcp_env();
        assert_eq!(
            env.get("HKASK_PRIVATE_EMBEDDING_MODEL").map(String::as_str),
            Some(""),
            "a cloud-prefixed private embedding model must not reach the child"
        );
        assert_eq!(
            env.get("HKASK_PRIVATE_RERANK_MODEL").map(String::as_str),
            Some(""),
            "a cloud-prefixed private rerank model must not reach the child"
        );
        assert_eq!(
            env.get("HKASK_PRIVATE_CLASSIFIER_MODEL")
                .map(String::as_str),
            Some(""),
            "an ollama cloud-proxied private classifier must not reach the child"
        );

        // Unprefixed values are not provider-qualified local models.
        settings.private_inference.embedding_model = "qwen3-embedding:0.6b".to_string();
        let env = settings.mcp_env();
        assert_eq!(
            env.get("HKASK_PRIVATE_EMBEDDING_MODEL").map(String::as_str),
            Some("")
        );
    }

    /// The local arm still passes: both private providers, including a
    /// llama.cpp id, reach the child unchanged.
    #[test]
    fn mcp_env_admits_local_private_models() {
        let mut settings = KaskSettings::default();
        settings.private_inference.embedding_model = "llama.cpp/qwen36-35b-a3b".to_string();
        settings.private_inference.rerank_model = "ollama/qwen3-reranker-4b:latest".to_string();
        settings.private_inference.classifier_model = "ollama/qwen3.5:4b".to_string();
        let env = settings.mcp_env();
        assert_eq!(
            env.get("HKASK_PRIVATE_EMBEDDING_MODEL").map(String::as_str),
            Some("llama.cpp/qwen36-35b-a3b")
        );
        assert_eq!(
            env.get("HKASK_PRIVATE_RERANK_MODEL").map(String::as_str),
            Some("ollama/qwen3-reranker-4b:latest")
        );
        assert_eq!(
            env.get("HKASK_PRIVATE_CLASSIFIER_MODEL")
                .map(String::as_str),
            Some("ollama/qwen3.5:4b")
        );
    }

    /// The reading-image retention policy is settings-backed: default
    /// settings still emit it, so the editor's own environment cannot
    /// substitute a different cache lifetime.
    #[test]
    fn mcp_env_emits_media_cache_days_even_when_unset() {
        let env = KaskSettings::default().mcp_env();
        assert_eq!(
            env.get("HKASK_MEDIA_CACHE_DAYS").map(String::as_str),
            Some("30")
        );
        assert!(
            super::SETTINGS_BACKED_CONFIG_ENV_VARS.contains(&"HKASK_MEDIA_CACHE_DAYS"),
            "cache retention must be settings-backed"
        );

        let mut settings = KaskSettings::default();
        settings.media.cache_days = 0;
        let env = settings.mcp_env();
        assert_eq!(
            env.get("HKASK_MEDIA_CACHE_DAYS").map(String::as_str),
            Some("0"),
            "an explicit zero disables eviction in the child"
        );
    }

    const NOSTR_RELAY_KEYS: [&str; 6] = [
        "HKASK_NOSTR_RELAY_PORT",
        "HKASK_NOSTR_RELAY_AUTHORS",
        "HKASK_NOSTR_RELAY_SYNC_RELAYS",
        "HKASK_NOSTR_RELAY_WON_REQUIRE_FUNDING_PROOF",
        "HKASK_NOSTR_RELAY_WON_ESCALATION_LIMIT",
        "HKASK_NOSTR_RELAY_CACHE_DAYS",
    ];

    /// `kask.nostr.relay` is the relay's policy, and settings are its only
    /// source. Default settings therefore still emit all six keys (port 0,
    /// two empty lists, WoN policy off/unlimited, 30 cache days): a key left
    /// out here would be filled from the editor's own environment by
    /// `emit_operator_override_env`, and the operator clearing the allowlist
    /// in settings would not clear it.
    #[test]
    fn mcp_env_emits_the_nostr_relay_policy_even_when_unset() {
        let env = KaskSettings::default().mcp_env();
        assert_eq!(
            env.get("HKASK_NOSTR_RELAY_PORT").map(String::as_str),
            Some("0")
        );
        assert_eq!(
            env.get("HKASK_NOSTR_RELAY_AUTHORS").map(String::as_str),
            Some("")
        );
        assert_eq!(
            env.get("HKASK_NOSTR_RELAY_SYNC_RELAYS").map(String::as_str),
            Some("")
        );
        assert_eq!(
            env.get("HKASK_NOSTR_RELAY_WON_REQUIRE_FUNDING_PROOF")
                .map(String::as_str),
            Some("false")
        );
        assert_eq!(
            env.get("HKASK_NOSTR_RELAY_WON_ESCALATION_LIMIT")
                .map(String::as_str),
            Some("0")
        );
        assert_eq!(
            env.get("HKASK_NOSTR_RELAY_CACHE_DAYS").map(String::as_str),
            Some("30")
        );
        for key in NOSTR_RELAY_KEYS {
            assert!(
                super::SETTINGS_BACKED_CONFIG_ENV_VARS.contains(&key),
                "{key} must be settings-backed, so the editor's environment cannot supply it"
            );
        }
    }

    /// What the operator writes in `kask.nostr.relay` is what the relay
    /// server receives, joined with commas (the server splits on commas and
    /// whitespace), and only the relay server receives it.
    #[test]
    fn mcp_env_delivers_the_nostr_relay_policy_only_to_the_relay_server() {
        let mut settings = KaskSettings::default();
        settings.nostr.relay.port = 7447;
        settings.nostr.relay.allowed_authors = vec!["npub1aaa".to_string(), "abcd".to_string()];
        settings.nostr.relay.sync_relays = vec![
            "wss://nos.lol".to_string(),
            "wss://relay.example".to_string(),
        ];
        settings.nostr.relay.won_require_funding_proof = true;
        settings.nostr.relay.won_escalation_limit_per_author = 3;
        let env = settings.mcp_env();
        assert_eq!(
            env.get("HKASK_NOSTR_RELAY_PORT").map(String::as_str),
            Some("7447")
        );
        assert_eq!(
            env.get("HKASK_NOSTR_RELAY_AUTHORS").map(String::as_str),
            Some("npub1aaa,abcd")
        );
        assert_eq!(
            env.get("HKASK_NOSTR_RELAY_SYNC_RELAYS").map(String::as_str),
            Some("wss://nos.lol,wss://relay.example")
        );
        assert_eq!(
            env.get("HKASK_NOSTR_RELAY_WON_REQUIRE_FUNDING_PROOF")
                .map(String::as_str),
            Some("true")
        );
        assert_eq!(
            env.get("HKASK_NOSTR_RELAY_WON_ESCALATION_LIMIT")
                .map(String::as_str),
            Some("3")
        );

        for server in crate::BUILT_IN_MCP_SERVERS {
            let filtered = crate::mcp_servers::filter_config_env_for_server(server.id, &env);
            for key in NOSTR_RELAY_KEYS {
                assert_eq!(
                    filtered.contains_key(key),
                    server.id == "nostr-relay",
                    "{key} for server {}",
                    server.id
                );
            }
        }
    }

    /// Settings content becomes policy with entries trimmed and empties and
    /// repeats dropped. Nothing is validated here: the relay server decides
    /// what is usable and reports what it refused.
    #[test]
    fn nostr_relay_settings_content_is_cleaned_not_validated() {
        use settings_content::{KaskNostrRelaySettingsContent, KaskNostrSettingsContent};
        let content = KaskNostrSettingsContent {
            relay: Some(KaskNostrRelaySettingsContent {
                port: Some(7447),
                allowed_authors: Some(vec![
                    " npub1aaa ".to_string(),
                    String::new(),
                    "npub1aaa".to_string(),
                    "not-a-key".to_string(),
                ]),
                sync_relays: None,
                ..Default::default()
            }),
            ..Default::default()
        };
        let nostr: crate::settings::KaskNostrSettings = content.into();
        assert_eq!(nostr.relay.port, 7447);
        assert_eq!(nostr.relay.allowed_authors, ["npub1aaa", "not-a-key"]);
        assert!(nostr.relay.sync_relays.is_empty());

        let absent: crate::settings::KaskNostrSettings = KaskNostrSettingsContent::default().into();
        assert_eq!(absent, crate::settings::KaskNostrSettings::default());
    }

    /// The key names an operator writes under `"kask"` in settings.json are
    /// the contract. This pins them end to end: JSON to the three variables.
    #[test]
    fn nostr_relay_settings_json_reaches_the_relay_env() {
        let content: settings_content::KaskSettingsContent = serde_json::from_str(
            r#"{ "nostr": { "relay": {
                "port": 7447,
                "allowed_authors": ["npub1aaa"],
                "sync_relays": ["wss://nos.lol"],
                "cache_days": 14
            } } }"#,
        )
        .expect("kask.nostr.relay parses");
        let settings: KaskSettings = content.into();
        let env = settings.mcp_env();
        assert_eq!(
            env.get("HKASK_NOSTR_RELAY_PORT").map(String::as_str),
            Some("7447")
        );
        assert_eq!(
            env.get("HKASK_NOSTR_RELAY_AUTHORS").map(String::as_str),
            Some("npub1aaa")
        );
        assert_eq!(
            env.get("HKASK_NOSTR_RELAY_SYNC_RELAYS").map(String::as_str),
            Some("wss://nos.lol")
        );
        assert_eq!(
            env.get("HKASK_NOSTR_RELAY_CACHE_DAYS").map(String::as_str),
            Some("14")
        );
    }

    const NOSTR_CLIENT_KEYS: [&str; 5] = [
        "HKASK_NOSTR_CLIENT_NPUB",
        "HKASK_NOSTR_CLIENT_SEED_RELAYS",
        "HKASK_NOSTR_CLIENT_BLOSSOM_SERVERS",
        "HKASK_NOSTR_CLIENT_GIT_PUBLIC_RELAYS",
        "HKASK_NOSTR_CLIENT_GIT_PRIVATE_RELAYS",
    ];

    /// A valid public identity for the env-emission tests.
    const VALID_NPUB: &str = "npub10elfcs4fr0l0r8af98jlmgdh9c8tcxjvz9qkw038js35mp4dma8qzvjptg";

    fn nostr_identity_settings() -> KaskSettings {
        let content: settings_content::KaskSettingsContent =
            serde_json::from_value(serde_json::json!({
                "nostr": {
                    "npub": format!("  {VALID_NPUB} "),
                    "seed_relays": [" wss://relay.example.com", "", "wss://other.example.com",
                                    "wss://relay.example.com"],
                    "blossom_servers": [" https://blossom.example.com ", "https://blossom.example.com"],
                    "git": {
                        "public_relays": [" wss://relay.ngit.dev ", "wss://relay.ngit.dev", "wss://git.example.com"],
                        "private_relays": [" wss://private.tailnet.ts.net ", "wss://private.tailnet.ts.net"]
                    }
                }
            }))
            .expect("kask.nostr parses");
        content.into()
    }

    /// The key names an operator writes under `"kask": { "nostr": … }` are
    /// the contract: JSON to the variables the client server reads. The
    /// npub is trimmed; the relays and Blossom servers are trimmed,
    /// de-duplicated and joined with commas. Nothing is validated here: the
    /// server reports a value it cannot use.
    #[test]
    fn nostr_settings_json_reaches_the_client_env() {
        let env = nostr_identity_settings().mcp_env();
        assert_eq!(
            env.get("HKASK_NOSTR_CLIENT_NPUB").map(String::as_str),
            Some(VALID_NPUB)
        );
        assert_eq!(
            env.get("HKASK_NOSTR_CLIENT_SEED_RELAYS")
                .map(String::as_str),
            Some("wss://relay.example.com,wss://other.example.com")
        );
        assert_eq!(
            env.get("HKASK_NOSTR_CLIENT_BLOSSOM_SERVERS")
                .map(String::as_str),
            Some("https://blossom.example.com")
        );
        assert_eq!(
            env.get("HKASK_NOSTR_CLIENT_GIT_PUBLIC_RELAYS")
                .map(String::as_str),
            Some("wss://relay.ngit.dev,wss://git.example.com")
        );
        assert_eq!(
            env.get("HKASK_NOSTR_CLIENT_GIT_PRIVATE_RELAYS")
                .map(String::as_str),
            Some("wss://private.tailnet.ts.net")
        );
    }

    /// The audited nostr-client stack runs in two servers: the standalone
    /// `nostr-client` and `git-nostr`, which embeds an in-process
    /// NostrClientServer for NIP-34 resolution/publication and therefore
    /// needs the same identity and Git relay scope. Blossom is media, not
    /// Git, so it stays client-only; every other server, the relay included,
    /// is filtered clear.
    #[test]
    fn nostr_settings_identity_reaches_only_the_nostr_consumers() {
        let env = nostr_identity_settings().mcp_env();
        for key in NOSTR_CLIENT_KEYS {
            assert!(env.contains_key(key), "the control: {key} is emitted");
        }
        for server in crate::BUILT_IN_MCP_SERVERS {
            let filtered = crate::mcp_servers::filter_config_env_for_server(server.id, &env);
            for key in NOSTR_CLIENT_KEYS {
                let expected = server.id == "nostr-client"
                    || (server.id == "git-nostr" && key != "HKASK_NOSTR_CLIENT_BLOSSOM_SERVERS");
                assert_eq!(
                    filtered.contains_key(key),
                    expected,
                    "{key} for server {}",
                    server.id
                );
            }
        }
    }

    /// expect: autopublish (operator ruling 2026-11-13: "unselected by
    /// default") resolves to off when the section does not mention it, and
    /// to on only when written `true`.
    /// pre: a `kask.nostr` section without the key, and one with it on.
    /// post: `false`, then `true`.
    #[test]
    fn nostr_autopublish_resolves_off_unless_written_on() {
        assert!(!KaskSettings::default().nostr.autopublish);
        assert!(!nostr_identity_settings().nostr.autopublish);
        let content: settings_content::KaskSettingsContent =
            serde_json::from_value(serde_json::json!({ "nostr": { "autopublish": true } }))
                .expect("kask.nostr parses");
        let settings: KaskSettings = content.into();
        assert!(settings.nostr.autopublish);
    }

    /// expect: autopublish is enforced where the signature is made, in the
    /// editor, so it is delivered to no MCP server. A copy in the client
    /// server's environment would be a second place to read the switch, and
    /// a check there would not be an approval.
    /// pre: autopublish on.
    /// post: no emitted variable carries it, in any server's filtered env.
    #[test]
    fn nostr_autopublish_reaches_no_mcp_server() {
        let content: settings_content::KaskSettingsContent =
            serde_json::from_value(serde_json::json!({ "nostr": { "autopublish": true } }))
                .expect("kask.nostr parses");
        let settings: KaskSettings = content.into();
        let env = settings.mcp_env();
        for (key, value) in &env {
            assert!(
                !key.to_ascii_lowercase().contains("autopublish"),
                "{key} names the switch"
            );
            if key.starts_with("HKASK_NOSTR_") {
                assert!(!value.contains("autopublish"), "{key} carries the switch");
            }
        }
    }

    /// Settings are the only source of the identity. Default settings still
    /// emit both keys, empty: a key left out would be filled from the
    /// editor's own environment by `emit_operator_override_env`, and the
    /// operator clearing the npub in settings would not clear it.
    /// NC-6: a secret key pasted into the npub field must not reach the
    /// child env. The settings layer keeps the text; the child gets an
    /// empty identity.
    #[test]
    fn nostr_client_env_refuses_a_secret_key_in_the_npub_field() {
        let mut settings = KaskSettings::default();
        settings.nostr.npub = "nsec1secretkeymaterial".to_string();
        let env = settings.mcp_env();
        assert_eq!(
            env.get("HKASK_NOSTR_CLIENT_NPUB").map(String::as_str),
            Some(""),
            "a non-npub value must never be emitted to the child"
        );
    }

    #[test]
    fn nostr_settings_identity_is_emitted_even_when_unset() {
        let env = KaskSettings::default().mcp_env();
        for key in NOSTR_CLIENT_KEYS {
            assert_eq!(env.get(key).map(String::as_str), Some(""), "{key}");
            assert!(
                super::SETTINGS_BACKED_CONFIG_ENV_VARS.contains(&key),
                "{key} must be settings-backed, so the editor's environment cannot supply it"
            );
        }
    }
}
