use super::*;

#[test]
fn security_ifc_defaults_off_and_round_trips_the_setting() {
    let defaults = KaskSecuritySettings::default();
    assert!(!defaults.ifc_enabled);
    assert!(!defaults.ifc_provenance_prototype);
    let from_empty = KaskSettings::from(KaskSettingsContent::default()).security;
    assert!(!from_empty.ifc_enabled);
    assert!(!from_empty.ifc_provenance_prototype);

    let enabled = KaskSettings::from(KaskSettingsContent {
        security: Some(KaskSecuritySettingsContent {
            ifc_enabled: Some(true),
            ..Default::default()
        }),
        ..Default::default()
    });
    assert!(enabled.security.ifc_enabled);
    assert!(!enabled.security.ifc_provenance_prototype);

    let prototype = KaskSettings::from(KaskSettingsContent {
        security: Some(KaskSecuritySettingsContent {
            ifc_enabled: Some(true),
            ifc_provenance_prototype: Some(true),
            ..Default::default()
        }),
        ..Default::default()
    });
    assert!(prototype.security.ifc_provenance_prototype);

    let explicitly_off = KaskSettings::from(KaskSettingsContent {
        security: Some(KaskSecuritySettingsContent {
            ifc_enabled: Some(false),
            ..Default::default()
        }),
        ..Default::default()
    });
    assert!(!explicitly_off.security.ifc_enabled);
}

#[test]
fn security_ifc_sink_rollout_defaults_observe_and_ignores_invalid_entries() {
    use hkask_types::ifc::{SensitiveSink, SinkRolloutMode};

    let defaults = KaskSecuritySettings::default();
    for sink in SensitiveSink::RATIFIED {
        assert_eq!(
            defaults.ifc_sink_rollout.mode_for(sink),
            SinkRolloutMode::Observe
        );
    }

    let mut raw = HashMap::default();
    raw.insert(
        "file_write_outside_roots".to_string(),
        "enforce".to_string(),
    );
    raw.insert("network_egress".to_string(), "off".to_string());
    raw.insert("unknown_sink".to_string(), "enforce".to_string());
    raw.insert("terminal_or_subprocess".to_string(), "bogus".to_string());

    let parsed = KaskSettings::from(KaskSettingsContent {
        security: Some(KaskSecuritySettingsContent {
            ifc_sink_rollout: Some(raw),
            ..Default::default()
        }),
        ..Default::default()
    })
    .security
    .ifc_sink_rollout;

    assert_eq!(
        parsed.mode_for(SensitiveSink::FileWriteOutsideRoots),
        SinkRolloutMode::Enforce
    );
    assert_eq!(
        parsed.mode_for(SensitiveSink::NetworkEgress),
        SinkRolloutMode::Off
    );
    // Invalid mode falls back to default Observe without panicking.
    assert_eq!(
        parsed.mode_for(SensitiveSink::TerminalOrSubprocess),
        SinkRolloutMode::Observe
    );
}

#[test]
fn auto_zap_settings_clamp_to_the_shared_hard_ceilings() {
    let settings = KaskNostrSettings::from(KaskNostrSettingsContent {
        auto_zap_max_sats: Some(5_000),
        auto_zap_daily_cap_sats: Some(50_000),
        ..Default::default()
    });
    assert_eq!(
        settings.auto_zap_max_sats,
        hkask_nostr_core::zaps::AUTO_ZAP_HARD_MAX_SATS
    );
    assert_eq!(
        settings.auto_zap_daily_cap_sats,
        hkask_nostr_core::zaps::AUTO_ZAP_HARD_DAILY_CAP_SATS
    );

    let defaults = KaskNostrSettings::default();
    assert!(defaults.auto_zap_max_sats <= hkask_nostr_core::zaps::AUTO_ZAP_HARD_MAX_SATS);
    assert!(
        defaults.auto_zap_daily_cap_sats <= hkask_nostr_core::zaps::AUTO_ZAP_HARD_DAILY_CAP_SATS
    );
}

#[test]
fn circuit_open_secs_out_of_range_falls_back_to_default() {
    let defaults = KaskGeneralSettings::default();
    let oversized = KaskGeneralSettings::from(KaskGeneralSettingsContent {
        inference_circuit_open_secs: Some(u64::MAX),
        ..Default::default()
    });
    assert_eq!(
        oversized.inference_circuit_open_secs,
        defaults.inference_circuit_open_secs
    );

    let zero = KaskGeneralSettings::from(KaskGeneralSettingsContent {
        inference_circuit_open_secs: Some(0),
        ..Default::default()
    });
    assert_eq!(
        zero.inference_circuit_open_secs,
        defaults.inference_circuit_open_secs
    );

    let valid = KaskGeneralSettings::from(KaskGeneralSettingsContent {
        inference_circuit_open_secs: Some(3_600),
        ..Default::default()
    });
    assert_eq!(valid.inference_circuit_open_secs, 3_600);
}

#[test]
fn media_stream_height_uses_the_shared_default_and_persists() {
    assert_eq!(
        KaskMediaSettings::default().stream_max_height,
        hkask_media::media_limits::DEFAULT_STREAM_MAX_HEIGHT
    );
    let custom = KaskMediaSettings::from(KaskMediaSettingsContent {
        stream_max_height: Some(1080),
        ..Default::default()
    });
    assert_eq!(custom.stream_max_height, 1080);
}

#[test]
fn wallet_defaults_use_the_shared_cap_constants() {
    let settings = KaskWalletSettings::default();
    assert_eq!(
        settings.per_tx_cap_sats,
        hkask_wallet_core::DEFAULT_PER_TX_CAP_SATS
    );
    assert_eq!(
        settings.daily_cap_sats,
        hkask_wallet_core::DEFAULT_DAILY_CAP_SATS
    );
    assert_eq!(
        settings.max_fee_sats,
        hkask_wallet_core::DEFAULT_MAX_FEE_SATS
    );
}

#[test]
fn host_classifier_uses_saved_setting_and_normalizes_whitespace() {
    let models = KaskModelsSettings {
        classifier_model: "  openrouter/openai/gpt-6-sol  ".to_string(),
        ..Default::default()
    };

    assert_eq!(
        models.classifier_model_for_host().as_deref(),
        Some("openrouter/openai/gpt-6-sol")
    );
}

#[test]
fn saved_classifier_reaches_host_and_mcp_children_without_fallback() {
    let settings = KaskSettings::from(KaskSettingsContent {
        models: Some(KaskModelsSettingsContent {
            classifier_model: Some("  openrouter/openai/gpt-6-sol  ".to_string()),
            ..Default::default()
        }),
        ..Default::default()
    });

    assert_eq!(
        settings.models.classifier_model_for_host().as_deref(),
        Some("openrouter/openai/gpt-6-sol")
    );
    assert_eq!(
        settings
            .mcp_env()
            .get("HKASK_CLASSIFIER_MODEL")
            .map(String::as_str),
        Some("openrouter/openai/gpt-6-sol")
    );
}

#[test]
fn host_classifier_treats_blank_setting_as_unconfigured() {
    let models = KaskModelsSettings {
        classifier_model: "   \n\t".to_string(),
        ..Default::default()
    };

    assert_eq!(models.classifier_model_for_host(), None);
}

// The media server has no in-server model fallback — the settings
// default is the only thing that feeds HKASK_MEDIA_* into the server
// child. Before 2026-09-04 both fields defaulted to empty and the
// transcribe + gallery-analysis pipelines shipped dead (NotConfigured
// on every call). This test pins the wiring: every media model field —
// STT, vision, and the two role models (sound annotation, grounded
// tagging; operator ruling 2026-10-30) — carries its model_constants
// default, and the struct exposes exactly those four fields (defaults
// live in `Default` impls only, never serde(default) or From<Content>
// literals).
/// The OCR default is the shared constant (the RunPod endpoint, D29),
/// so an absent `kask.models.ocr_model` and a directly launched corpus
/// server resolve the same model (operator correction 2026-11-13: each
/// layer used to carry its own pre-RunPod `glm-ocr` literal).
#[test]
fn models_default_ocr_is_the_shared_runpod_constant() {
    let resolved = KaskModelsSettings::from(KaskModelsSettingsContent::default());
    assert_eq!(
        resolved.ocr_model,
        hkask_inference::model_constants::DEFAULT_OCR_MODEL
    );
    assert_eq!(resolved.ocr_model, "RunPod/kask-ocr");
}

#[test]
fn compact_profile_models_default_empty_and_survive_conversion() {
    let defaults = KaskModelsSettings::from(KaskModelsSettingsContent::default());
    assert!(defaults.compact_profile_models.is_empty());

    let settings = KaskSettings::from(KaskSettingsContent {
        models: Some(KaskModelsSettingsContent {
            compact_profile_models: Some(vec!["ollama/qwen3.8:latest".to_string()]),
            ..Default::default()
        }),
        ..Default::default()
    });
    assert_eq!(
        settings.models.compact_profile_models,
        vec!["ollama/qwen3.8:latest".to_string()]
    );
}

#[test]
fn media_settings_default_carries_stt_vision_and_role_models() {
    let default = KaskMediaSettings::default();
    assert_eq!(
        default.stt_model,
        hkask_inference::model_constants::DEFAULT_MEDIA_STT_MODEL,
        "default stt_model must carry the settings-layer constant"
    );
    assert_eq!(
        default.vision_model,
        hkask_inference::model_constants::DEFAULT_MEDIA_VISION_MODEL,
        "default vision_model must carry the settings-layer constant"
    );
    assert_eq!(
        default.sound_annotation_model,
        hkask_inference::model_constants::DEFAULT_MEDIA_SOUND_ANNOTATION_MODEL,
        "default sound_annotation_model must carry the settings-layer constant"
    );
    assert_eq!(
        default.cross_check_stt_models,
        hkask_inference::model_constants::DEFAULT_MEDIA_CROSS_CHECK_STT_MODELS
            .iter()
            .map(|model| model.to_string())
            .collect::<Vec<_>>(),
        "default cross_check_stt_models must carry the settings-layer fleet"
    );
    let serialized = serde_json::to_value(default).expect("serialize research media settings");
    let fields = serialized.as_object().expect("media settings object");
    assert_eq!(fields.len(), 7);
    assert!(fields.contains_key("stt_model"));
    assert!(fields.contains_key("cross_check_stt_models"));
    assert!(fields.contains_key("vision_model"));
    assert!(fields.contains_key("sound_annotation_model"));
    assert!(fields.contains_key("allowed_gallery_roots"));
    assert!(fields.contains_key("stream_max_height"));
    assert!(fields.contains_key("cache_days"));
}

#[test]
fn media_cache_days_defaults_to_30_and_honors_settings() {
    let default = KaskMediaSettings::default();
    assert_eq!(
        default.cache_days,
        hkask_media::media_limits::DEFAULT_CACHE_DAYS
    );
    let content = KaskMediaSettingsContent {
        cache_days: Some(7),
        ..Default::default()
    };
    let settings = KaskMediaSettings::from(content);
    assert_eq!(settings.cache_days, 7);
    let disabled = KaskMediaSettings::from(KaskMediaSettingsContent {
        cache_days: Some(0),
        ..Default::default()
    });
    assert_eq!(disabled.cache_days, 0, "0 disables age eviction");
}

#[test]
fn nostr_relay_cache_days_defaults_to_30_and_honors_settings() {
    let default = KaskNostrRelaySettings::default();
    assert_eq!(
        default.cache_days,
        hkask_ipc_wire::nostr_wire::DEFAULT_RELAY_CACHE_DAYS
    );
    let settings = KaskNostrRelaySettings::from(KaskNostrRelaySettingsContent {
        cache_days: Some(7),
        ..Default::default()
    });
    assert_eq!(settings.cache_days, 7);
    let disabled = KaskNostrRelaySettings::from(KaskNostrRelaySettingsContent {
        cache_days: Some(0),
        ..Default::default()
    });
    assert_eq!(disabled.cache_days, 0, "0 disables age eviction");
}

// Regression test for the silent `embedding_dim == 0` bug. A user
// setting `embedding_dim: 0` in their settings file would construct a
// zero-dimensional EmbeddingStore that rejects every vector with
// `DimensionMismatch { expected: 0, actual: N }`, silently disabling
// embedding-based recall. The `unwrap_or(1024)` default only fires for
// `None`, not for `Some(0)`. This test pins the fix: 0 is treated as
// "use default".
#[test]
fn corpus_settings_treats_zero_embedding_dim_as_default() {
    let content = KaskSettingsContent {
        corpus: Some(KaskCorpusSettingsContent {
            embedding_dim: Some(0),
            embedding_model: None,
            template_root: None,
        }),
        ..Default::default()
    };
    let settings = KaskSettings::from(content);
    assert_eq!(
        settings.corpus.embedding_dim, 1024,
        "embedding_dim: 0 should fall back to the default (1024), \
         not construct a zero-dimensional store"
    );
}

#[test]
fn corpus_settings_preserves_explicit_nonzero_embedding_dim() {
    let content = KaskSettingsContent {
        corpus: Some(KaskCorpusSettingsContent {
            embedding_dim: Some(2560),
            embedding_model: None,
            template_root: None,
        }),
        ..Default::default()
    };
    let settings = KaskSettings::from(content);
    assert_eq!(settings.corpus.embedding_dim, 2560);
}

#[test]
fn corpus_settings_defaults_embedding_dim_when_absent() {
    let content = KaskSettingsContent {
        corpus: Some(KaskCorpusSettingsContent {
            embedding_dim: None,
            embedding_model: None,
            template_root: None,
        }),
        ..Default::default()
    };
    let settings = KaskSettings::from(content);
    assert_eq!(settings.corpus.embedding_dim, 1024);
}

// Regression test for the Default-path crash (2026-07-28).
// KaskCorpusSettings derived Default, but u32::default() == 0, not 1024.
// The #[serde(default)] attribute only fires during deserialization, NOT
// for Default::default(). When the user had no `kask.corpus` section,
// from_settings fell back to KaskSettings::default() →
// KaskCorpusSettings::default() → embedding_dim: 0, which panicked in
// EmbeddingStore::from_driver (assert dim > 0). The manual Default impl
// above returns 1024, matching the serde default.
#[test]
fn corpus_settings_default_embedding_dim_is_not_zero() {
    let default_corpus = KaskCorpusSettings::default();
    assert_eq!(
        default_corpus.embedding_dim, 1024,
        "KaskCorpusSettings::default() must return embedding_dim: 1024, not 0 — \
         a zero-dimensional store panics in EmbeddingStore::from_driver"
    );
}

// KaskSettings::default() (used when there is no kask section at all) must
// also produce a non-zero embedding_dim, since it delegates to
// KaskCorpusSettings::default() for the corpus field.
#[test]
fn kask_settings_default_corpus_embedding_dim_is_not_zero() {
    let settings = KaskSettings::default();
    assert_eq!(settings.corpus.embedding_dim, 1024);
}

#[test]
fn resolved_data_and_artifacts_dirs_honor_explicit_settings_overrides() {
    let settings = KaskSettings {
        data_dir: "/custom/kask-data".to_string(),
        artifacts_dir: "/custom/zk-artifacts".to_string(),
        ..Default::default()
    };
    assert_eq!(
        settings.resolved_data_dir(),
        std::path::PathBuf::from("/custom/kask-data")
    );
    assert_eq!(
        settings.resolved_artifacts_dir(),
        std::path::PathBuf::from("/custom/zk-artifacts")
    );

    let defaults = KaskSettings::default();
    assert_eq!(
        defaults.resolved_data_dir(),
        std::path::PathBuf::from(defaults.mcp_env().get("HKASK_DATA_DIR").unwrap())
    );
    assert_eq!(
        defaults.resolved_artifacts_dir(),
        std::path::PathBuf::from(defaults.mcp_env().get("HKASK_ARTIFACTS_DIR").unwrap())
    );
}

// Regression test for the silent MCP-server-registration bug (2026-07-28).
// KaskMcpSettings derived Default, but bool::default() == false, not true.
// The #[serde(default = "default_true")] attribute only fires during
// deserialization, NOT for Default::default(). When the user had a `kask`
// section but no `kask.mcp` subsection, From<KaskSettingsContent> fell back
// to KaskMcpSettings::default() → load_default: false, and sync_kask_mcp_servers
// treated all built-in servers as disabled, registering nothing. The manual Default
// impl above returns true, matching the serde default.
#[test]
fn mcp_settings_default_load_default_is_true() {
    let default_mcp = KaskMcpSettings::default();
    assert!(
        default_mcp.load_default,
        "KaskMcpSettings::default() must return load_default: true, not false — \
         a false default silently disables all kask MCP server registration"
    );
}

// The bug manifests when a user has a `kask` section but no `kask.mcp`
// subsection: From<KaskSettingsContent> hits the `.unwrap_or_default()` path.
// This test pins that path to load_default: true.
#[test]
fn kask_settings_from_content_without_mcp_section_loads_defaults() {
    let content = KaskSettingsContent {
        mcp: None,
        ..Default::default()
    };
    let settings = KaskSettings::from(content);
    assert!(
        settings.mcp.load_default,
        "a kask section with no mcp subsection must default to load_default: true"
    );
}

// ── Drift-class regression tests ─────────────────────────────────────────
//
// The triple-default drift class: a struct with `#[serde(default =
// "default_true")]` on a bool field AND `#[derive(Default)]` would get
// `Default::default() → false`, disagreeing with the serde spec (`true`).
// When the user omitted that subsection, `From` hit `.unwrap_or_default()` and
// silently used the wrong default. These tests pin every drifting subsection's
// `Default` to match the intended (serde) default, so the drift can't recur.

#[test]
fn curator_settings_default_always_on_is_true() {
    assert!(
        KaskCuratorSettings::default().always_on,
        "KaskCuratorSettings::default() must return always_on: true"
    );
}

#[test]
fn memory_settings_default_auto_inject_is_true() {
    assert!(
        KaskMemorySettings::default().auto_inject,
        "KaskMemorySettings::default() must return auto_inject: true"
    );
}

#[test]
fn condenser_settings_default_auto_compress_is_false() {
    assert!(
        !KaskCondenserSettings::default().auto_compress_tool_results,
        "KaskCondenserSettings::default() must return auto_compress_tool_results: false"
    );
}

// The absent-subsection path: when a user has a `kask` section but omits a
// subsection, `From` hits `.unwrap_or_default()`. This test verifies ALL
// subsections produce their intended defaults through that path.
#[test]
fn kask_settings_from_empty_content_uses_all_defaults() {
    let settings = KaskSettings::from(KaskSettingsContent::default());
    assert!(settings.mcp.load_default);
    assert!(settings.curator.always_on);
    assert_eq!(settings.curator.algedonic_threshold, 0.8);
    assert_eq!(
        settings.curator.interaction_mode,
        CuratorInteractionMode::Collaboration
    );
    assert!(settings.memory.auto_inject);
    assert_eq!(settings.memory.consolidation_cadence_secs, 300);
    assert!(!settings.memory.federated_auto_inject);
    assert!(settings.memory.federated_source_ids.is_empty());
    assert_eq!(settings.memory.distillation_cadence_secs, 600);
    assert_eq!(settings.memory.distillation_idle_secs, 300);
    assert!(!settings.condenser.auto_compress_tool_results);
    assert_eq!(settings.condenser.profile, "normal");
    assert_eq!(settings.corpus.embedding_dim, 1024);
    // Both storage roots default to empty (runtime resolves the platform
    // default) — the artifacts root is a first-class setting, not a
    // hard-coded path.
    assert_eq!(settings.data_dir, "");
    assert_eq!(settings.artifacts_dir, "");
}

#[test]
fn private_inference_from_absent_content_fields_uses_defaults() {
    let effective: KaskPrivateInferenceSettings =
        KaskPrivateInferenceSettingsContent::default().into();
    assert_eq!(
        effective.private_thread_disabled_servers,
        settings_content::DEFAULT_PRIVATE_THREAD_DISABLED_SERVERS
            .iter()
            .map(|id| id.to_string())
            .collect::<Vec<_>>(),
        "absent perimeter content uses the single-home default set"
    );
    assert_eq!(
        effective.classifier_model,
        hkask_inference::model_constants::DEFAULT_PRIVATE_CLASSIFIER_MODEL,
        "absent classifier content uses the single-home default (the operator's named local pick)"
    );
    assert_eq!(
        effective.rerank_model,
        hkask_inference::model_constants::DEFAULT_PRIVATE_RERANK_MODEL,
        "absent rerank content uses the single-home default (the local ollama reranker)"
    );
    // A present section with every field set overrides each one.
    let content = KaskPrivateInferenceSettingsContent {
        private_thread_disabled_servers: Some(vec!["media".into()]),
        embedding_model: Some("ollama/custom-embed".into()),
        classifier_model: Some("ollama/custom-classifier".into()),
        rerank_model: Some("ollama/custom-rerank".into()),
    };
    let effective: KaskPrivateInferenceSettings = content.into();
    assert_eq!(
        effective.private_thread_disabled_servers,
        vec!["media".to_string()]
    );
    assert_eq!(effective.embedding_model, "ollama/custom-embed");
    assert_eq!(effective.classifier_model, "ollama/custom-classifier");
    assert_eq!(effective.rerank_model, "ollama/custom-rerank");
}

// D100 item 3 (operator 2026-11-05) — the private leg's local embedding
// model: absent content uses the single-home default (the model_constants
// constant, never a second literal), a present value overrides it, and an
// EXPLICITLY EMPTY string is the operator's opt-out (distinct from absent
// — the keyword-only degrade persists instead of the default local model).
#[test]
fn private_embedding_model_defaults_overrides_and_opts_out() {
    let default = KaskPrivateInferenceSettings::default();
    assert_eq!(
        default.embedding_model,
        hkask_inference::model_constants::DEFAULT_PRIVATE_EMBEDDING_MODEL
    );
    let absent: KaskPrivateInferenceSettings =
        KaskPrivateInferenceSettingsContent::default().into();
    assert_eq!(
        absent.embedding_model,
        hkask_inference::model_constants::DEFAULT_PRIVATE_EMBEDDING_MODEL,
        "an absent field uses the default local model"
    );
    // The classifier sibling (D100 classifier lift, 2026-11-06): the
    // same absent-default / explicit-empty contract.
    let classifier_default: KaskPrivateInferenceSettings =
        KaskPrivateInferenceSettingsContent::default().into();
    assert_eq!(
        classifier_default.classifier_model,
        hkask_inference::model_constants::DEFAULT_PRIVATE_CLASSIFIER_MODEL,
        "an absent field uses the operator's named local pick"
    );
    let classifier_opted_out: KaskPrivateInferenceSettings = KaskPrivateInferenceSettingsContent {
        classifier_model: Some(String::new()),
        ..Default::default()
    }
    .into();
    assert_eq!(
        classifier_opted_out.classifier_model, "",
        "an explicitly empty string is the structural-only opt-out"
    );
    let opted_out: KaskPrivateInferenceSettings = KaskPrivateInferenceSettingsContent {
        embedding_model: Some(String::new()),
        ..Default::default()
    }
    .into();
    assert_eq!(
        opted_out.embedding_model, "",
        "an explicitly empty string is the operator's opt-out, not the default"
    );
}

// The artifacts root must flow through mcp_env() with the same priority
// chain as the data dir (settings field wins). Without this, an operator
// `artifacts_dir` override is silently dropped and every `{server}-mcp/`
// artifact route resolves under the Documents default instead.
#[test]
fn mcp_env_honors_artifacts_dir_setting() {
    let settings = KaskSettings {
        artifacts_dir: "/custom/artifacts-root".to_string(),
        ..Default::default()
    };
    let env = settings.mcp_env();
    assert_eq!(
        env.get("HKASK_ARTIFACTS_DIR").map(String::as_str),
        Some("/custom/artifacts-root"),
        "artifacts_dir setting must be emitted as HKASK_ARTIFACTS_DIR"
    );
}

// The present-but-null-field path: when a subsection is present but a field
// is `None`, `From` hits `.unwrap_or(default.field)`. This test verifies the
// field-level defaults also come from `Default`, not inlined literals.
#[test]
fn curator_interaction_mode_is_read_from_the_user_setting() {
    let content: KaskCuratorSettingsContent =
        serde_json::from_str(r#"{"interaction_mode": "learning_collaboration"}"#)
            .expect("interaction_mode must deserialize from its snake_case name");
    let curator = KaskCuratorSettings::from(content);
    assert_eq!(
        curator.interaction_mode,
        CuratorInteractionMode::LearningCollaboration
    );
    let control: KaskCuratorSettingsContent =
        serde_json::from_str(r#"{"interaction_mode": "control"}"#)
            .expect("control must deserialize");
    assert_eq!(
        KaskCuratorSettings::from(control).interaction_mode,
        CuratorInteractionMode::Control
    );
}

#[test]
fn kask_settings_from_present_subsection_with_null_fields_uses_defaults() {
    let content = KaskSettingsContent {
        mcp: Some(KaskMcpSettingsContent {
            load_default: None,
            overrides: HashMap::default(),
            delegated_tools: None,
        }),
        curator: Some(KaskCuratorSettingsContent {
            always_on: None,
            algedonic_threshold: None,
            interaction_mode: None,
        }),
        memory: Some(KaskMemorySettingsContent {
            consolidation_cadence_secs: None,
            confidence_floor: None,
            recall_limit: None,
            recall_min_confidence: None,
            auto_inject: None,
            federated_auto_inject: None,
            federated_source_ids: None,
            memory_life_days: None,
            distillation_cadence_secs: None,
            distillation_idle_secs: None,
            forgetting_days: None,
            recall_exclude_curator_authored: None,
        }),
        ..Default::default()
    };
    let settings = KaskSettings::from(content);
    assert!(settings.mcp.load_default);
    assert!(settings.curator.always_on);
    assert_eq!(settings.curator.algedonic_threshold, 0.8);
    assert!(settings.memory.auto_inject);
    assert_eq!(settings.memory.consolidation_cadence_secs, 300);
    assert!(!settings.memory.federated_auto_inject);
    assert!(settings.memory.federated_source_ids.is_empty());
}

#[test]
fn federated_settings_content_preserves_multiple_selected_ids() {
    let content = KaskSettingsContent {
        memory: Some(KaskMemorySettingsContent {
            federated_auto_inject: Some(true),
            federated_source_ids: Some(vec!["alpha".into(), "beta".into()]),
            ..Default::default()
        }),
        ..Default::default()
    };
    let settings = KaskSettings::from(content);
    assert!(settings.memory.federated_auto_inject);
    assert_eq!(settings.memory.federated_source_ids, ["alpha", "beta"]);
}

#[test]
fn federated_sources_require_valid_manifest_in_configured_data_dir() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let settings = KaskSettings {
        data_dir: dir.path().to_string_lossy().into_owned(),
        ..Default::default()
    };
    assert!(settings.federated_sources().is_err());
    let manifest_path = dir
        .path()
        .join(hkask_types::agent_paths::agent_dir("curator"))
        .join("federated-sources.json");
    std::fs::create_dir_all(
        manifest_path
            .parent()
            .ok_or_else(|| anyhow::anyhow!("no parent"))?,
    )?;
    std::fs::write(&manifest_path, "not json")?;
    assert!(settings.federated_sources().is_err());
    std::fs::write(
        &manifest_path,
        r#"{"schema_version":1,"sources":[{"id":"alpha","display_name":"Alpha corpus","database_path":"a.db","run_identity_path":"a.json","representations_manifest_path":"r.json","index_name":"main"},{"id":"beta","display_name":"Beta corpus","database_path":"b.db","run_identity_path":"b.json","representations_manifest_path":"s.json","index_name":"main"}]}"#,
    )?;
    assert_eq!(
        settings.federated_sources()?,
        vec![
            ("alpha".to_string(), "Alpha corpus".to_string()),
            ("beta".to_string(), "Beta corpus".to_string()),
        ]
    );
    Ok(())
}

// When `models.embedding_model` is empty, the effective value falls back
// to the corpus setting — whose `Default` carries the code default
// (operator ruling 2026-09-04). Lives in `settings.rs` (not
// `mcp_env.rs`) because it pins `effective_embedding_model`, a method on
// `KaskSettings` defined here.
#[test]
fn effective_embedding_model_uses_models_default_and_deprecated_corpus_fallback() {
    let mut settings = KaskSettings::default();
    // Nothing configured → the models-layer code default.
    assert_eq!(
        settings.effective_embedding_model(),
        "OpenRouter/qwen/qwen3-embedding-8b"
    );
    // Deprecated corpus fallback only applies when models.embedding_model is explicitly empty.
    settings.models.embedding_model.clear();
    settings.corpus.embedding_model = "OpenAI/text-embedding-3-large".to_string();
    assert_eq!(
        settings.effective_embedding_model(),
        "OpenAI/text-embedding-3-large"
    );
    // The canonical models setting takes precedence over the deprecated corpus field.
    settings.models.embedding_model = "voyage/voyage-3".to_string();
    assert_eq!(settings.effective_embedding_model(), "voyage/voyage-3");
}

#[test]
fn listening_posts_settings_convert_and_default() {
    let defaults = KaskSettings::default();
    assert_eq!(defaults.listening_posts.version, 1);
    assert!(defaults.listening_posts.posts.is_empty());

    let content = KaskSettingsContent {
        listening_posts: Some(KaskListeningPostsSettingsContent {
            version: Some(1),
            posts: vec![KaskListeningPostContent {
                id: "newsletter-inbox".into(),
                label: "Newsletter inbox".into(),
                kind: KaskListeningPostKind::NewsletterEmail,
                domain: "Subscribed newsletters".into(),
                trust_scope: KaskListeningTrustScopeContent {
                    topics: vec!["technology".into()],
                    level: KaskListeningTrustLevel::Evidence,
                    note: None,
                },
                enabled: true,
                rotation: KaskListeningRotationContent {
                    cadence: KaskListeningCadence::Daily,
                    weight: 0.2,
                },
                auth: KaskListeningAuthContent {
                    mode: KaskListeningAuthMode::MailboxOauth,
                    credential_ref: Some("kask://credentials/listening_mailbox".into()),
                },
                config: KaskListeningPostConfigContent {
                    provider: Some("gmail".into()),
                    label: Some("Newsletters".into()),
                    ..Default::default()
                },
            }],
        }),
        ..Default::default()
    };
    let settings = KaskSettings::from(content);
    assert_eq!(settings.listening_posts.version, 1);
    assert_eq!(settings.listening_posts.posts.len(), 1);
    let post = &settings.listening_posts.posts[0];
    assert_eq!(post.id, "newsletter-inbox");
    assert_eq!(post.kind, KaskListeningPostKind::NewsletterEmail);
    assert_eq!(post.trust_scope.level, KaskListeningTrustLevel::Evidence);
    assert_eq!(post.rotation.cadence, KaskListeningCadence::Daily);
    assert_eq!(post.auth.mode, KaskListeningAuthMode::MailboxOauth);
    assert_eq!(
        post.auth.credential_ref.as_deref(),
        Some("kask://credentials/listening_mailbox")
    );
    assert_eq!(post.config.provider.as_deref(), Some("gmail"));
}
