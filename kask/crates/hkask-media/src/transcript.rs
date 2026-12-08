//! Transcript bundle — synchronized audio + word-level timed transcript.
//!
//! A TranscriptBundle links an audio recording with a word-level timed
//! transcript, enabling frontend interactions like:
//! - Highlighting words as audio plays
//! - Clicking a word to seek audio to that position
//! - Searching transcript text
//!
//! Format: `hkask-transcript-v1` JSON bundle.

use serde::{Deserialize, Serialize};

use hkask_types::Confidence;

/// Why a transcript bundle is refused at the store door. A stored bundle
/// is read back by every transcript tool, so one that cannot be read back
/// or tied to its media is refused before it lands.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum BundleError {
    #[error("audio_path is blank; a transcript is keyed to its media")]
    BlankAudioPath,

    #[error("audio_duration_secs must be a finite, non-negative number of seconds, got {0}")]
    InvalidDuration(f32),
}

/// A single timed word in a transcript.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TimedWord {
    /// The word text.
    pub word: String,
    /// Start time in milliseconds from audio beginning.
    pub start_ms: u64,
    /// End time in milliseconds from audio beginning.
    pub end_ms: u64,
    /// Confidence score (0.0–1.0) from the STT model.
    #[serde(default)]
    pub confidence: Option<Confidence>,
}

/// A transcript segment (sentence or phrase) with timing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranscriptSegment {
    /// The segment text.
    pub text: String,
    /// Start time in milliseconds.
    pub start_ms: u64,
    /// End time in milliseconds.
    pub end_ms: u64,
}

/// A synchronized audio + transcript bundle.
///
/// Produced by `transcribe_bundle`, `transcribe_and_store`, or
/// `record_and_transcribe` tools. The frontend uses `words` for word-level
/// highlighting and click-to-seek.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TranscriptBundle {
    /// Format identifier: "hkask-transcript-v1"
    pub format: String,

    /// Path to the audio file (WAV, 16kHz mono).
    pub audio_path: String,

    /// Total audio duration in seconds.
    pub audio_duration_secs: f32,

    /// Full transcript text (plain text, no timings).
    pub full_text: String,

    /// Word-level timing for interactive highlighting.
    /// Empty if word-level timestamps not available from STT model.
    #[serde(default)]
    pub words: Vec<TimedWord>,

    /// Segment-level timing (sentences/phrases).
    #[serde(default)]
    pub segments: Vec<TranscriptSegment>,

    /// Language code (e.g., "en") if known.
    #[serde(default)]
    pub language: Option<String>,

    /// STT model used for transcription.
    #[serde(default)]
    pub model: Option<String>,
}

impl TranscriptBundle {
    /// Create a new bundle with format marker.
    ///
    /// expect: "System types preserve semantic identity and are provenance-aware"
    /// pre:  audio_path is a non-empty file path string; audio_duration_secs >= 0.0;
    ///       full_text is a valid transcript string (may be empty)
    /// post: returns a TranscriptBundle with format "hkask-transcript-v1",
    ///       empty words/segments vectors, and None for language/model
    pub fn new(audio_path: String, audio_duration_secs: f32, full_text: String) -> Self {
        Self {
            format: "hkask-transcript-v1".to_string(),
            audio_path,
            audio_duration_secs,
            full_text,
            words: Vec::new(),
            segments: Vec::new(),
            language: None,
            model: None,
        }
    }

    /// What a bundle must satisfy to be stored, named when it does not.
    ///
    /// A stored bundle is read back by every transcript tool, so one that
    /// cannot be read back or tied to its media is refused at the door: a
    /// duration beyond `f32` (stored as JSON `null`, after which every
    /// listing, read and search of the store failed until the row was
    /// deleted) or a blank media path. Word timings are not judged here:
    /// a provider's words are stored as they arrive, and a range whose
    /// timings run backwards is refused where it is used
    /// (`SelectionError::InvertedTimeRange`).
    pub fn validate(&self) -> Result<(), BundleError> {
        if self.audio_path.trim().is_empty() {
            return Err(BundleError::BlankAudioPath);
        }
        if !self.audio_duration_secs.is_finite() || self.audio_duration_secs < 0.0 {
            return Err(BundleError::InvalidDuration(self.audio_duration_secs));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundle_has_format_marker() {
        let bundle = TranscriptBundle::new(
            "/tmp/audio.wav".to_string(),
            10.0,
            "Hello world.".to_string(),
        );
        assert_eq!(bundle.format, "hkask-transcript-v1");
    }
}
