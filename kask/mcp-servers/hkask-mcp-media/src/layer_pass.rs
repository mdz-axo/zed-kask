//! Media layer model resolution — the shared model chain the
//! source-linked processing tools (`video_caption`) resolve through.
//!
//! The bounded layer-pass execution core that once lived here was deleted
//! with the retired `layers_*` pass tools (2026-12-03). What remains is the
//! model-resolution chain and its typed error, which the live tools use.
//!
//! Model resolution follows the shared pass chain: an explicit per-call
//! override, then `HKASK_MEDIA_PASS_MODEL`, then the configured analysis
//! model (`HKASK_MEDIA_VISION_MODEL`) — never a hidden code constant.

/// Named layer-pass failures — per-variant, never blanket.
#[derive(Debug, thiserror::Error)]
pub enum LayerPassError {
    #[error(
        "no {kind} model configured — set {env} or pass an explicit model; \
             kask never falls back to a hidden code constant"
    )]
    NotConfigured {
        kind: &'static str,
        env: &'static str,
    },
}

/// Resolve the pass model — the shared chain every LLM pass follows: an
/// explicit per-call override, then `HKASK_MEDIA_PASS_MODEL`, then the
/// configured analysis model (`HKASK_MEDIA_VISION_MODEL`); `None` when
/// nothing is configured (the caller fails visibly naming the env var).
fn resolve_layer_model(model_override: Option<&str>) -> Result<String, LayerPassError> {
    model_override
        .map(str::to_string)
        .or_else(crate::models::pass_model)
        .or_else(crate::models::vision_model)
        .filter(|model| !model.trim().is_empty())
        .ok_or(LayerPassError::NotConfigured {
            kind: "media layer pass",
            env: "HKASK_MEDIA_PASS_MODEL or HKASK_MEDIA_VISION_MODEL (the configured analysis model)",
        })
}

/// Which model chain a layer pass resolves through. The shared chain is
/// per-call → `HKASK_MEDIA_PASS_MODEL` → the configured analysis model.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayerPassModelChain {
    Shared,
}

impl LayerPassModelChain {
    /// Resolve the chain's model for one pass call. `pub(crate)` for the
    /// tool surfaces that run a single bounded vision call through the
    /// same chain as the chunked passes (video_caption, T7) — the resolve
    /// stays crate-internal; no `pub` surface is added.
    pub(crate) fn resolve(self, model_override: Option<&str>) -> Result<String, LayerPassError> {
        match self {
            Self::Shared => resolve_layer_model(model_override),
        }
    }
}
