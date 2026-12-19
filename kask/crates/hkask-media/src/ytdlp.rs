//! Runtime-independent yt-dlp selection and diagnostic policy.

pub const PATH_CANDIDATE: &str = "yt-dlp";
pub const USER_CANDIDATE_SUFFIX: &str = ".local/bin/yt-dlp";
pub const SYSTEM_CANDIDATES: &[&str] = &["/usr/local/bin/yt-dlp", "/usr/bin/yt-dlp"];

/// Candidate yt-dlp binaries in priority order: PATH first, then the user's
/// `~/.local/bin`, then the system locations.
#[must_use]
pub fn candidate_paths() -> Vec<String> {
    let mut candidates = vec![PATH_CANDIDATE.to_string()];
    if let Ok(home) = std::env::var("HOME") {
        candidates.push(format!("{home}/{USER_CANDIDATE_SUFFIX}"));
    }
    candidates.extend(
        SYSTEM_CANDIDATES
            .iter()
            .map(|candidate| (*candidate).to_string()),
    );
    candidates
}

/// Parsed dotted yt-dlp version. Malformed components are rejected rather than
/// silently becoming version zero.
pub fn parse_version(output: &str) -> Option<Vec<u64>> {
    let mut version = Vec::new();
    for part in output.trim().split('.') {
        let digits = part
            .chars()
            .take_while(char::is_ascii_digit)
            .collect::<String>();
        if digits.is_empty() {
            return None;
        }
        version.push(digits.parse().ok()?);
    }
    (!version.is_empty()).then_some(version)
}

/// Candidate priority is stable: replace the current candidate only for a
/// strictly newer version; equal versions retain the earlier path.
pub fn candidate_is_preferred(candidate: &[u64], current: &[u64]) -> bool {
    candidate > current
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum YtDlpIssue {
    MissingJavascriptRuntime,
    CliUsage,
    ExtractorFailure,
    AuthorizationFailure,
    UnavailableVideo,
    Other,
}

impl YtDlpIssue {
    pub const fn actionable_message(self) -> &'static str {
        match self {
            Self::MissingJavascriptRuntime => {
                "yt-dlp completed without a supported JavaScript runtime; install a supported runtime such as Deno or Node.js because some formats may be missing"
            }
            Self::CliUsage => {
                "yt-dlp rejected zed-kask's command-line arguments; this is a local media-producer integration defect, not a source access failure — rebuild or update the media producer"
            }
            Self::ExtractorFailure => {
                "yt-dlp could not extract this platform page; update yt-dlp and retry"
            }
            Self::AuthorizationFailure => {
                "yt-dlp was denied access; authenticate outside hKask or choose a public video"
            }
            Self::UnavailableVideo => {
                "the selected video is unavailable, private, removed, or region-restricted"
            }
            Self::Other => "yt-dlp failed; verify the URL and update yt-dlp before retrying",
        }
    }
}

/// Classify stderr without returning signed URLs, cookies, credentials, or the
/// complete subprocess body to callers or logs.
pub fn classify_stderr(stderr: &str) -> Option<YtDlpIssue> {
    let normalized = stderr.to_ascii_lowercase();
    if normalized.trim().is_empty() {
        return None;
    }
    if normalized.contains("no such option")
        || normalized.contains("unrecognized arguments")
        || normalized.contains("usage: yt-dlp")
    {
        Some(YtDlpIssue::CliUsage)
    } else if normalized.contains("no supported javascript runtime")
        || normalized.contains("javascript runtime")
            && normalized.contains("formats may be missing")
    {
        Some(YtDlpIssue::MissingJavascriptRuntime)
    } else if normalized.contains("sign in")
        || normalized.contains("http error 401")
        || normalized.contains("http error 403")
        || normalized.contains("authentication")
        || normalized.contains("cookies")
    {
        Some(YtDlpIssue::AuthorizationFailure)
    } else if normalized.contains("video unavailable")
        || normalized.contains("not available")
        || normalized.contains("private video")
        || normalized.contains("removed")
    {
        Some(YtDlpIssue::UnavailableVideo)
    } else if normalized.contains("unable to extract")
        || normalized.contains("extractor error")
        || normalized.contains("extractorerror")
        || normalized.contains("nsig extraction failed")
    {
        Some(YtDlpIssue::ExtractorFailure)
    } else {
        Some(YtDlpIssue::Other)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn equal_versions_retain_the_first_candidate() {
        let version = parse_version("2026.08.19\n").expect("version parses");
        assert!(!candidate_is_preferred(&version, &version));
        assert!(candidate_is_preferred(&[2026, 8, 20], &version));
        assert!(parse_version("release-candidate").is_none());
    }

    #[test]
    fn diagnostics_are_actionable_and_do_not_echo_stderr() {
        for (stderr, issue) in [
            (
                "WARNING: No supported JavaScript runtime could be found; some formats may be missing",
                YtDlpIssue::MissingJavascriptRuntime,
            ),
            (
                "ERROR: Sign in to confirm your age",
                YtDlpIssue::AuthorizationFailure,
            ),
            ("ERROR: Video unavailable", YtDlpIssue::UnavailableVideo),
            (
                "ERROR: Unable to extract player response",
                YtDlpIssue::ExtractorFailure,
            ),
            (
                "Usage: yt-dlp [OPTIONS] URL [URL...]\n\
                 yt-dlp: error: no such option: --proto",
                YtDlpIssue::CliUsage,
            ),
        ] {
            assert_eq!(classify_stderr(stderr), Some(issue));
            assert!(!issue.actionable_message().contains(stderr));
        }
    }
}

#[cfg(test)]
mod property_tests {
    use super::{candidate_is_preferred, parse_version};
    use proptest::prelude::*;

    proptest! {
        #[test]
        fn version_preference_is_a_strict_order(
            a in proptest::collection::vec(0u64..=100, 0..6),
            b in proptest::collection::vec(0u64..=100, 0..6),
            c in proptest::collection::vec(0u64..=100, 0..6),
        ) {
            prop_assert!(!candidate_is_preferred(&a, &a));
            if candidate_is_preferred(&a, &b) {
                prop_assert!(!candidate_is_preferred(&b, &a));
            }
            if candidate_is_preferred(&a, &b) && candidate_is_preferred(&b, &c) {
                prop_assert!(candidate_is_preferred(&a, &c));
            }
        }

        #[test]
        fn retention_folds_end_on_the_maximum(
            versions in proptest::collection::vec(proptest::collection::vec(0u64..=100, 1..5), 1..40),
        ) {
            let mut current: Option<Vec<u64>> = None;
            for version in &versions {
                let take = current
                    .as_deref()
                    .map_or(true, |held| candidate_is_preferred(version, held));
                if take {
                    current = Some(version.clone());
                }
            }
            let retained = current.expect("a nonempty candidate list retains one");
            let maximum = versions.iter().max().expect("nonempty").clone();
            prop_assert_eq!(retained, maximum);
        }

        #[test]
        fn parse_version_recovers_generated_segments(
            major in 0u64..=1000,
            minor in 0u64..=1000,
            patch in 0u64..=1000,
        ) {
            let text = format!("{major}.{minor}.{patch}");
            prop_assert_eq!(parse_version(&text), Some(vec![major, minor, patch]));
        }
    }
}
