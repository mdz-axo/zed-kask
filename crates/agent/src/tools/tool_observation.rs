use fs::MTime;
use language_model::LanguageModelToolUseId;
use sha2::{Digest, Sha256};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReadOutcome {
    Success,
    Error,
    Cancelled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReadPathKind {
    Unknown,
    Project,
    GlobalSkill,
    KaskArtifact,
    Spillover,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReadRequestKind {
    Unbounded,
    StartOnly,
    Bounded,
    SpilloverBytes,
}

impl ReadRequestKind {
    pub(crate) fn from_input(
        start_line: Option<u32>,
        end_line: Option<u32>,
        start_byte: Option<u64>,
        end_byte: Option<u64>,
    ) -> Self {
        if start_byte.is_some() || end_byte.is_some() {
            Self::SpilloverBytes
        } else {
            match (start_line, end_line) {
                (None, None) => Self::Unbounded,
                (Some(_), None) => Self::StartOnly,
                _ => Self::Bounded,
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReadResponseKind {
    Unknown,
    Full,
    Range,
    Outline,
    OutlineFallback,
    Spillover,
    Image,
}

#[cfg(any(test, feature = "test-support"))]
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReadResidency {
    Resident,
    Compacted,
    NotResident,
    Unknown,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ReadTimings {
    pub(crate) load: Duration,
    pub(crate) open_buffer: Duration,
    pub(crate) parse_or_outline: Duration,
    pub(crate) format: Duration,
    pub(crate) total: Duration,
}

#[allow(dead_code)]
#[derive(Clone, Debug)]
pub(crate) struct ReadObservation {
    pub(crate) tool_use_id: LanguageModelToolUseId,
    pub(crate) path_sha256: String,
    pub(crate) source_path: Option<PathBuf>,
    pub(crate) path_kind: ReadPathKind,
    pub(crate) request_kind: ReadRequestKind,
    pub(crate) response_kind: ReadResponseKind,
    pub(crate) outcome: ReadOutcome,
    pub(crate) start_line: Option<u32>,
    pub(crate) end_line: Option<u32>,
    pub(crate) start_byte: Option<u64>,
    pub(crate) end_byte: Option<u64>,
    pub(crate) raw_bytes: Option<u64>,
    pub(crate) returned_bytes: u64,
    pub(crate) returned_lines: u64,
    pub(crate) content_sha256: Option<String>,
    pub(crate) truncated_lines: u32,
    pub(crate) file_mtime: Option<MTime>,
    pub(crate) context_epoch: u64,
    pub(crate) timings: ReadTimings,
}

impl ReadObservation {
    pub(crate) fn new(
        tool_use_id: LanguageModelToolUseId,
        path: &str,
        start_line: Option<u32>,
        end_line: Option<u32>,
        start_byte: Option<u64>,
        end_byte: Option<u64>,
        context_epoch: u64,
    ) -> Self {
        Self {
            tool_use_id,
            path_sha256: digest_hex(path.as_bytes()),
            source_path: None,
            path_kind: ReadPathKind::Unknown,
            request_kind: ReadRequestKind::from_input(start_line, end_line, start_byte, end_byte),
            response_kind: ReadResponseKind::Unknown,
            outcome: ReadOutcome::Error,
            start_line,
            end_line,
            start_byte,
            end_byte,
            raw_bytes: None,
            returned_bytes: 0,
            returned_lines: 0,
            content_sha256: None,
            truncated_lines: 0,
            file_mtime: None,
            context_epoch,
            timings: ReadTimings::default(),
        }
    }

    pub(crate) fn set_source(&mut self, path: PathBuf, mtime: Option<MTime>) {
        self.source_path = Some(path);
        self.file_mtime = mtime;
    }

    pub(crate) fn succeed(
        &mut self,
        response_kind: ReadResponseKind,
        raw_bytes: Option<u64>,
        returned_text: &str,
        truncated_lines: u32,
    ) {
        self.outcome = ReadOutcome::Success;
        self.response_kind = response_kind;
        self.raw_bytes = raw_bytes;
        self.returned_bytes = returned_text.len() as u64;
        self.returned_lines = returned_text.lines().count() as u64;
        self.content_sha256 = Some(digest_hex(returned_text.as_bytes()));
        self.truncated_lines = truncated_lines;
    }

    pub(crate) fn succeed_image(&mut self, raw_bytes: Option<u64>) {
        self.outcome = ReadOutcome::Success;
        self.response_kind = ReadResponseKind::Image;
        self.raw_bytes = raw_bytes;
    }
}

#[derive(Clone, Default)]
pub(crate) struct ReadObservationSink {
    inner: Arc<Mutex<Vec<ReadObservation>>>,
}

impl ReadObservationSink {
    pub(crate) fn record(&self, observation: ReadObservation) {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(observation);
    }

    pub(crate) fn clear(&self) {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clear();
    }

    #[cfg(any(test, feature = "test-support"))]
    #[allow(dead_code)]
    pub(crate) fn snapshot(&self) -> Vec<ReadObservation> {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    #[cfg(any(test, feature = "test-support"))]
    #[allow(dead_code)]
    pub(crate) fn latest_for(
        &self,
        tool_use_id: &LanguageModelToolUseId,
    ) -> Option<ReadObservation> {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .iter()
            .rev()
            .find(|observation| observation.tool_use_id == *tool_use_id)
            .cloned()
    }

    #[cfg(any(test, feature = "test-support"))]
    #[allow(dead_code)]
    pub(crate) fn len(&self) -> usize {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .len()
    }
}

pub(crate) fn digest_hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;

    let digest = Sha256::digest(bytes);
    let mut output = String::with_capacity(digest.len() * 2);
    for byte in digest {
        let _ = write!(output, "{byte:02x}");
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_kind_preserves_start_only_distinction() {
        assert_eq!(
            ReadRequestKind::from_input(Some(10), None, None, None),
            ReadRequestKind::StartOnly
        );
        assert_eq!(
            ReadRequestKind::from_input(Some(10), Some(20), None, None),
            ReadRequestKind::Bounded
        );
        assert_eq!(
            ReadRequestKind::from_input(None, None, Some(0), None),
            ReadRequestKind::SpilloverBytes
        );
    }

    #[test]
    fn digest_is_stable_and_content_sensitive() {
        assert_eq!(digest_hex(b"read"), digest_hex(b"read"));
        assert_ne!(digest_hex(b"read"), digest_hex(b"read!"));
        assert_eq!(digest_hex(b"read").len(), 64);
    }

    #[test]
    fn sinks_are_isolated_unless_cloned() {
        let first = ReadObservationSink::default();
        let second = ReadObservationSink::default();
        let shared = first.clone();
        let observation = ReadObservation::new(
            LanguageModelToolUseId::from("read-1"),
            "root/file.rs",
            None,
            None,
            None,
            None,
            0,
        );
        first.record(observation);
        assert_eq!(first.len(), 1);
        assert_eq!(shared.len(), 1);
        assert_eq!(second.len(), 0);
    }
}
