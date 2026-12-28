//! Model-id name handling shared across the kask families.
//!
//! [`strip_provider_prefix`] is the one implementation of provider-prefix
//! stripping for model ids. It was previously duplicated between
//! hkask-inference's IPC client and hkask-mcp-media's model discovery with
//! identical semantics but independent copies — a drift class the inference
//! copy's own test history documents (`split('/').nth(1)` once truncated
//! `OpenRouter/z-ai/glm-5.2` to `z-ai`); a second copy could re-grow that
//! bug on its own. Unified by the 2026-11-16 kask audit.

/// Strip the provider prefix (the first `/`-segment) from a model id.
///
/// `"OpenRouter/z-ai/glm-5.2"` → `"z-ai/glm-5.2"`;
/// `"OpenRouter/qwen/qwen3-embedding-8b"` → `"qwen/qwen3-embedding-8b"`;
/// `"no-slash"` → `"no-slash"`. Used by `list_models`
/// to produce the `ModelEntry.model` ("raw model name without prefix") from
/// the bridge's `ModelListEntry.name` ("full name with provider prefix").
///
/// Strips only the first segment: a model id may itself contain a slash
/// (OpenRouter's `vendor/model` convention), so `split_once` is correct where
/// the prior `split('/').nth(1)` truncated `OpenRouter/z-ai/glm-5.2` to `z-ai`.
#[must_use]
pub fn strip_provider_prefix(name: &str) -> &str {
    match name.split_once('/') {
        Some((_, rest)) => rest,
        None => name,
    }
}

/// Provider routing prefixes that may qualify an embedding model ID without
/// changing the underlying model identity.
pub const EMBEDDING_PROVIDER_PREFIXES: &[&str] = &["openrouter", "deepinfra", "runpod", "ollama"];

/// Canonical embedding model identity for compatibility and equality checks.
///
/// Strips a recognized provider routing prefix case-insensitively and
/// lowercases the remaining model ID, so `"OpenRouter/qwen/qwen3-embedding-8b"`,
/// `"openrouter/qwen/qwen3-embedding-8b"`, and `"Qwen/Qwen3-Embedding-8B"` all
/// resolve to `"qwen/qwen3-embedding-8b"`, while an unrecognized prefix or a
/// different model remains distinct.
#[must_use]
pub fn canonical_embedding_model_identity(model: &str) -> String {
    let trimmed = model.trim();
    let bare = trimmed
        .split_once('/')
        .and_then(|(prefix, rest)| {
            EMBEDDING_PROVIDER_PREFIXES
                .iter()
                .any(|provider| prefix.eq_ignore_ascii_case(provider))
                .then_some(rest)
        })
        .unwrap_or(trimmed);
    bare.to_ascii_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_first_segment_only() {
        // The bug at the old inline `split('/').nth(1)`: this returned "z-ai".
        assert_eq!(
            strip_provider_prefix("OpenRouter/z-ai/glm-5.2"),
            "z-ai/glm-5.2"
        );
        assert_eq!(
            strip_provider_prefix("OpenRouter/qwen/qwen3-embedding-8b"),
            "qwen/qwen3-embedding-8b"
        );
        assert_eq!(
            strip_provider_prefix("Provider/family/model"),
            "family/model"
        );
    }

    #[test]
    fn no_slash_and_edge_slashes() {
        assert_eq!(strip_provider_prefix("no-slash"), "no-slash");
        assert_eq!(strip_provider_prefix("/leading-slash"), "leading-slash");
        assert_eq!(strip_provider_prefix("trailing-slash/"), "");
    }

    #[test]
    fn canonical_embedding_identity_normalizes_known_providers_and_case() {
        let expected = "qwen/qwen3-embedding-8b";
        for variant in [
            "OpenRouter/qwen/qwen3-embedding-8b",
            "openrouter/qwen/qwen3-embedding-8b",
            "  DeepInfra/Qwen/Qwen3-Embedding-8B  ",
            "Qwen/Qwen3-Embedding-8B",
        ] {
            assert_eq!(canonical_embedding_model_identity(variant), expected);
        }
        assert_eq!(
            canonical_embedding_model_identity("ollama/qwen3-embedding:0.6b"),
            "qwen3-embedding:0.6b"
        );
        assert_eq!(
            canonical_embedding_model_identity("custom-provider/qwen/qwen3-embedding-8b"),
            "custom-provider/qwen/qwen3-embedding-8b"
        );
    }
}
