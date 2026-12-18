#![allow(missing_docs)]

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

pub const FRAME_TAP_ENV: &str = "ARDIA_FRAME_TAP";
pub const BACKGROUND_ENV: &str = "ARDIA_BACKGROUND";

static FRAME_TAP_DIR: OnceLock<Option<PathBuf>> = OnceLock::new();

pub fn frame_tap_dir() -> Option<&'static Path> {
    FRAME_TAP_DIR
        .get_or_init(|| {
            frame_tap_dir_from(
                std::env::var_os(FRAME_TAP_ENV).as_deref(),
                std::env::var_os(BACKGROUND_ENV).as_deref(),
            )
        })
        .as_deref()
}

pub fn films_hidden_windows() -> bool {
    frame_tap_dir().is_some()
}

pub fn frame_tap_dir_from(tap: Option<&OsStr>, background: Option<&OsStr>) -> Option<PathBuf> {
    let tap = tap.filter(|tap| !tap.is_empty())?;
    let background = background?.to_str()?.trim();
    if matches!(background, "" | "0" | "false" | "no") {
        return None;
    }
    Some(PathBuf::from(tap))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(tap: Option<&str>, background: Option<&str>) -> Option<PathBuf> {
        frame_tap_dir_from(tap.map(OsStr::new), background.map(OsStr::new))
    }

    #[test]
    fn the_tap_is_off_unless_both_switches_are_set() {
        assert_eq!(dir(None, None), None);
        assert_eq!(dir(None, Some("1")), None);
        assert_eq!(dir(Some(""), Some("1")), None);
        assert_eq!(dir(Some("/tmp/film"), None), None);
        for off in ["", "0", "false", "no"] {
            assert_eq!(dir(Some("/tmp/film"), Some(off)), None, "{off:?}");
        }
        assert_eq!(
            dir(Some("/tmp/film"), Some("1")),
            Some(PathBuf::from("/tmp/film"))
        );
    }

    #[test]
    fn the_test_process_runs_without_the_tap() {
        if std::env::var_os(FRAME_TAP_ENV).is_none() {
            assert!(!films_hidden_windows());
        }
    }
}
