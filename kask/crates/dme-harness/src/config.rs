//! Run configs — the archived, card-anchored sampling configurations
//! (direct-model-edit-archive/configs/config-{A,B,S}.json), loaded verbatim.
//!
//! DME-0's card values come from the vendor card record
//! (vendor-card/card-notes.md in the archive): config B is the vendor-card
//! config (non-thinking default, card temp 0.7, top_p 0.8, presence_penalty
//! 1.5); config A is the anchor-style trap (thinking, temp 0.6); config S is
//! the Ornith-1.5-9B sibling card general-task config.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::Path;

/// The arm of a zero-shot/few-shot conformance probe. It is part of the run
/// config (embedded in every row), so a conformance producer cannot relabel
/// an arbitrary row file after the fact.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConformanceArm {
    ZeroShot,
    FewShot,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct RunConfig {
    pub name: String,
    pub label: String,
    pub enable_thinking: bool,
    pub temperature: f32,
    pub top_p: f32,
    pub top_k: u32,
    pub min_p: f32,
    pub presence_penalty: f32,
    pub repetition_penalty: f32,
    #[serde(default)]
    pub provenance: Option<String>,
    /// Optional prompt suffix override. The default is the archived
    /// math-prompt standard (`probe::PROMPT_SUFFIX`); an experiment may
    /// pin a shorter instruction, but it must be identical across arms.
    #[serde(default)]
    pub prompt_suffix: Option<String>,
    /// Optional few-shot/instruction prefix prepended before the question.
    /// It changes the rendered prompt, so it is part of the run facts and
    /// of the probe→capture parity binding.
    #[serde(default)]
    pub prompt_prefix: Option<String>,
    /// Conformance arm label for the DME-1S producer. `None` is an ordinary
    /// probe run, not a conformance arm.
    #[serde(default)]
    pub conformance_arm: Option<ConformanceArm>,
}

impl RunConfig {
    pub fn load(path: &Path) -> Result<Self> {
        let raw = std::fs::read_to_string(path)
            .with_context(|| format!("read config {}", path.display()))?;
        serde_json::from_str(&raw).with_context(|| format!("parse config {}", path.display()))
    }
}
