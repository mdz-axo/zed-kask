//! Pin the supported Nostr dependency pair so a yanked or pre-fix SDK cannot
//! silently return through a dependency refresh.

use std::path::PathBuf;

fn manifest_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../Cargo.toml")
}

fn pinned_version(manifest: &str, name: &str) -> String {
    let prefix = format!("{name} = {{ version = \"=");
    let line = manifest
        .lines()
        .find(|line| line.starts_with(&prefix))
        .unwrap_or_else(|| panic!("missing exact {name} pin"));
    line[prefix.len()..]
        .split('"')
        .next()
        .expect("version closes")
        .to_string()
}

fn version_tuple(version: &str) -> (u64, u64, u64) {
    let mut parts = version
        .split('.')
        .map(|part| part.parse::<u64>().expect("numeric"));
    (
        parts.next().expect("major"),
        parts.next().expect("minor"),
        parts.next().expect("patch"),
    )
}

#[test]
fn workspace_nostr_pins_are_supported_and_comment_is_current() {
    let manifest = std::fs::read_to_string(manifest_path()).expect("workspace manifest");
    let nostr = version_tuple(&pinned_version(&manifest, "nostr"));
    let sdk = version_tuple(&pinned_version(&manifest, "nostr-sdk"));

    assert!(nostr >= (0, 45, 8), "nostr pin is too old: {nostr:?}");
    assert!(sdk >= (0, 45, 7), "nostr-sdk pin is too old: {sdk:?}");
    assert!(
        !manifest.contains("0.45.6 is the only"),
        "stale Nostr pin comment remains"
    );
}
