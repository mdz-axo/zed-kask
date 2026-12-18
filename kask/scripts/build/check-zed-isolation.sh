#!/bin/bash

set -euo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# Overridable via env so the self-test can point at a fixture tree; the
# default preserves the production behavior exactly.
repo_root="${REPO_ROOT:-$(cd "$script_dir/../../.." && pwd)}"
errors=0

fail() {
    echo "FAIL: $1" >&2
    errors=$((errors + 1))
}

assert_absent() {
    [ ! -e "$1" ] || fail "forbidden upstream Zed packaging surface exists: $1"
}

assert_no_match() {
    if grep -Eq "$2" "$1"; then
        fail "$3: $1"
    fi
}

for path in \
    "$repo_root/crates/zed/resources/zed.desktop.in" \
    "$repo_root/crates/zed/resources/flatpak" \
    "$repo_root/crates/zed/resources/snap" \
    "$repo_root/script/flatpak" \
    "$repo_root/kask/scripts/build/zed-kask.desktop.in" \
    "$repo_root/.github/workflows/release.yml" \
    "$repo_root/.github/workflows/release_nightly.yml" \
    "$repo_root/.github/workflows/run_bundling.yml" \
    "$repo_root/crates/zed/resources/info" \
    "$repo_root/crates/zed/resources/windows" \
    "$repo_root/.github/actions/run_tests_windows" \
    "$repo_root/crates/auto_update" \
    "$repo_root/crates/auto_update_helper" \
    "$repo_root/crates/auto_update_ui" \
    "$repo_root/crates/collab" \
    "$repo_root/crates/call" \
    "$repo_root/crates/collab_ui" \
    "$repo_root/crates/livekit_api" \
    "$repo_root/crates/livekit_client" \
    "$repo_root/crates/channel" \
    "$repo_root/nix" \
    "$repo_root/flake.nix" \
    "$repo_root/flake.lock" \
    "$repo_root/default.nix" \
    "$repo_root/shell.nix"; do
    assert_absent "$path"
done

for script in bundle-linux bundle-mac snap-build; do
    if ! grep -q 'is disabled in zed-kask' "$repo_root/script/$script"; then
        fail "script/$script is not fail-closed"
    fi
done
if ! grep -q 'is disabled in zed-kask' "$repo_root/script/bundle-windows.ps1"; then
    fail "script/bundle-windows.ps1 is not fail-closed"
fi

# zed-kask: the auto_update, auto_update_helper, and auto_update_ui
# crates are deleted (D7). Updates are a source rebuild (script/install.sh);
# the download-only updater was removed 2026-10-02 (no releases published —
# every download path 404'd). The assertions above pin that the crates stay
# deleted; also reject reintroduced initialization or a simulated updater
# that could falsely claim an update was installed in the surviving host.
assert_absent "$repo_root/crates/title_bar/src/update_version.rs"
assert_no_match "$repo_root/crates/title_bar/src/title_bar.rs" \
    'SimulateUpdateAvailable|Restart to update Zed|update_version' \
    "title bar presents a simulated upstream Zed update"
assert_no_match "$repo_root/crates/zed/src/main.rs" 'auto_update::init|auto_update_ui::init' \
    "zed-kask initializes upstream Zed's updater"

# zed-kask: D90 — the collab/call/LiveKit stack is deleted (operator ruling
# 2026-10-06: never uses real-time collab/calls/screen-sharing; the stack
# embedded a second crypto system — libwebrtc's BoringSSL — alongside the
# editor's system OpenSSL). These pins hold the deletion against upstream
# merges re-introducing the crates or the wiring.
for stack_crate in collab call collab_ui livekit_api livekit_client channel; do
    assert_absent "$repo_root/crates/$stack_crate"
done
assert_no_match "$repo_root/crates/zed/src/main.rs" '\bcollab_ui::init|\bcall::init|\bchannel::init|livekit' \
    "zed-kask initializes the deleted collab/call stack"
assert_no_match "$repo_root/crates/zed/src/zed.rs" '\bcollab_ui::init|\bcall::init|\bchannel::init' \
    "zed-kask's alternate init path initializes the deleted collab/call stack"
assert_no_match "$repo_root/Cargo.toml" \
    'livekit-rust-sdks|webrtc-sys|libwebrtc|patches/scratch' \
    "the workspace re-pins the deleted LiveKit/webrtc SDKs or the orphaned cxx scratch patch"
# zed-kask: D90 — the `[patch] scratch = { path = "tooling/corgi/patches/scratch" }`
# entry (upstream's OUT_DIR workaround for cxx-build's shared cxxbridge headers)
# was orphaned by this stack's removal: upstream's only scratch consumers are
# cxx-build/webrtc-sys-build, both inside the deleted livekit stack. Removed
# 2026-10-31 after the unused-`[patch]` build warning surfaced it; the pinned
# patch crate directory went with it.
assert_absent "$repo_root/tooling/corgi/patches/scratch"

# zed-kask: D90 — upstream chains title_bar::init inside collab_ui::init,
# which this fork deleted. Removing the collab_ui::init call from main.rs
# silently dropped the title bar init with it: no TitleBar mounts, so the
# workspace renders without a title bar and without the application
# (File/App) menus (observed live 2026-10-06). The call is re-homed directly
# in main.rs; this pins it against the same silent drop on future removals
# or upstream merges.
if ! grep -q 'title_bar::init' "$repo_root/crates/zed/src/main.rs"; then
    fail "main.rs lost title_bar::init (D90 re-home from deleted collab_ui::init — no title bar or application menus without it)"
fi

# zed-kask is not distributed as a flatpak. Upstream's CLI flatpak module
# hard-codes upstream Zed's app ID (`dev.zed.Zed`) and binary layout, so a
# zed-kask CLI running inside upstream Zed's sandbox would re-exec and
# launch upstream Zed's editor. Similarly, honoring FLATPAK_XDG_* env vars
# in paths.rs would point zed-kask at upstream Zed's data directories.
# Both were removed under D7; these checks pin the removal against upstream
# merges re-introducing them.
assert_no_match "$repo_root/crates/cli/src/main.rs" 'mod flatpak|flatpak-spawn|FLATPAK_ID' \
    "zed-kask CLI contains upstream Zed's flatpak sandbox-escape code"
assert_no_match "$repo_root/crates/paths/src/paths.rs" 'FLATPAK_XDG_' \
    "zed-kask paths honor upstream Zed's flatpak XDG overrides"

assert_no_match "$repo_root/crates/zed/src/zed.rs" 'auto_update::|install_release_linux' \
    "zed-kask safe action reaches the upstream updater"
assert_no_match "$repo_root/crates/zed_actions/src/lib.rs" 'pub mod auto_update' \
    "zed-kask actions restore the upstream auto_update action module"
assert_no_match "$repo_root/crates/workspace/src/workspace.rs" 'auto_update::Check' \
    "zed-kask workspace reaches the upstream updater action"
assert_no_match "$repo_root/crates/zed/src/zed/app_menus.rs" 'auto_update::Check|auto_update::UpdateZedKask' \
    "menu reaches the upstream updater"
assert_absent "$repo_root/kask/crates/kask_bridge/src/github_update.rs"

# zed-kask icons live in kask/assets/icons/ — the upstream icon files in
# crates/zed/resources/ must NOT exist. Leaving them creates a collision
# surface where upstream merge could restore upstream Zed icons and
# zed-kask code might accidentally reference them (commit dcc5aa6dd3).
for icon_path in \
    "$repo_root/crates/zed/resources/app-icon.png" \
    "$repo_root/crates/zed/resources/app-icon@2x.png" \
    "$repo_root/crates/zed/resources/app-icon-dev.png" \
    "$repo_root/crates/zed/resources/app-icon-dev@2x.png" \
    "$repo_root/crates/zed/resources/app-icon-nightly.png" \
    "$repo_root/crates/zed/resources/app-icon-nightly@2x.png" \
    "$repo_root/crates/zed/resources/app-icon-preview.png" \
    "$repo_root/crates/zed/resources/app-icon-preview@2x.png" \
    "$repo_root/crates/zed/resources/Document.icns" \
    "$repo_root/crates/zed/resources/windows/app-icon.ico" \
    "$repo_root/crates/zed/resources/windows/app-icon-dev.ico" \
    "$repo_root/crates/zed/resources/windows/app-icon-nightly.ico" \
    "$repo_root/crates/zed/resources/windows/app-icon-preview.ico"; do
    assert_absent "$icon_path"
done

# zed-kask code must reference icons from kask/assets/icons/, not crates/zed/resources/
for src_file in \
    "$repo_root/crates/zed/build.rs" \
    "$repo_root/crates/zed/src/zed.rs" \
    "$repo_root/crates/zed/src/visual_test_runner.rs" \
    "$repo_root/crates/windows_resources/src/windows_resources.rs" \
    "$repo_root/kask/scripts/build/install.sh" \
    "$repo_root/script/rasterize-zk-icon/src/main.rs"; do
    assert_no_match "$src_file" 'resources/app-icon|resources/windows/app-icon' \
        "zed-kask code references upstream Zed icon path instead of kask/assets/icons/"
done

assert_no_match "$repo_root/crates/zed/Cargo.toml" 'osx_url_schemes.*"zed"' \
    "crates/zed/Cargo.toml has osx_url_schemes = [\"zed\"] (must be absent or zed-kask)"

# Selftest seam: the installer-confinement suite below is exercised by the
# gate's own CI step on every run; the selftests set this to skip the
# redundant re-run. The fixture checks above have already run and their
# verdict is honored here — a violating fixture still fails. Loud by
# design: the skip is announced, never silent.
if [ -n "${ZED_ISOLATION_SKIP_INSTALLER_SUITE:-}" ]; then
    if [ "$errors" -gt 0 ]; then
        echo "REGRESSION: $errors Zed isolation violation(s) detected." >&2
        exit 1
    fi
    echo "SKIP: installer-confinement suite skipped (ZED_ISOLATION_SKIP_INSTALLER_SUITE set — selftest mode)"
    exit 0
fi

sandbox="$(mktemp -d)"
trap 'rm -rf "$sandbox"' EXIT
fake_home="$sandbox/home"
mkdir -p \
    "$fake_home/.local/bin" \
    "$fake_home/.local/zed.app/bin" \
    "$fake_home/.local/share/zed/threads" \
    "$fake_home/.local/share/applications" \
    "$fake_home/.config/zed" \
    "$fake_home/.cache/zed" \
    "$fake_home/.local/state/zed" \
    "$sandbox/system-bin"
printf 'real-zed-binary\n' > "$fake_home/.local/zed.app/bin/zed"
printf 'real-zed-command\n' > "$fake_home/.local/bin/zed"
printf 'valuable-thread-data\n' > "$fake_home/.local/share/zed/threads/threads.db"
printf 'real-zed-settings\n' > "$fake_home/.config/zed/settings.json"
printf 'real-zed-launcher\n' > "$fake_home/.local/share/applications/dev.zed.Zed.desktop"
printf 'real-zed-cache\n' > "$fake_home/.cache/zed/cache.db"
printf 'real-zed-state\n' > "$fake_home/.local/state/zed/state.json"
zed_before="$(sha256sum "$fake_home/.local/zed.app/bin/zed" "$fake_home/.local/bin/zed" "$fake_home/.local/share/zed/threads/threads.db" "$fake_home/.config/zed/settings.json" "$fake_home/.local/share/applications/dev.zed.Zed.desktop" "$fake_home/.cache/zed/cache.db" "$fake_home/.local/state/zed/state.json")"

export HOME="$fake_home"
export XDG_CONFIG_HOME="$fake_home/.config"
export SYSTEM_BIN="$sandbox/system-bin"
export BIN_DIR="$fake_home/.local/bin"
export INSTALL_DIR="$fake_home/.local"
export MCP_SERVERS_LIST_FILE="$script_dir/mcp-servers.txt"
# shellcheck source=install-common.sh
source "$script_dir/install-common.sh"

# Publication confinement (publish_binaries replaced the former
# prepare_install_dir + install_binary delete-first pair): a successful
# publish replaces the old zed-kask, sweeps stale hkask-mcp-* servers, and
# leaves the Zed-owned sentinels untouched; Zed-owned bin dirs are refused
# directly and through symlinks. (The failed-publish contract — preflight
# and staging failures preserve the working installation — is pinned by
# kask/scripts/build/check-publish-paths.sh, the dedicated publication
# regression test; one invariant, one home.)
publish_src="$sandbox/publish-src"
mkdir -p "$publish_src"
printf 'new-kask\n' > "$publish_src/zed-kask"
chmod +x "$publish_src/zed-kask"
for server in "${MCP_SERVERS[@]}"; do
    printf 'new-server\n' > "$publish_src/$server"
    chmod +x "$publish_src/$server"
done

printf 'old-kask\n' > "$BIN_DIR/zed-kask"
printf 'old-server\n' > "$BIN_DIR/hkask-mcp-test"
if ! publish_binaries "$publish_src" "$publish_src" false >/dev/null 2>&1; then
    fail "publish_binaries failed on a clean fixture"
fi
[ "$(cat "$BIN_DIR/zed-kask")" = "new-kask" ] \
    || fail "publish left the old zed-kask binary in place"
[ ! -e "$BIN_DIR/hkask-mcp-test" ] || fail "publish left a stale MCP binary in place"
for server in "${MCP_SERVERS[@]}"; do
    [ -f "$BIN_DIR/$server" ] || fail "publish did not install MCP server: $server"
done

BIN_DIR="$fake_home/.local/zed.app/bin"
if publish_binaries "$publish_src" "$publish_src" false >/dev/null 2>&1; then
    fail "installer accepted Zed's application bin directory"
fi
ln -s "$fake_home/.local/zed.app/bin" "$sandbox/aliased-bin"
BIN_DIR="$sandbox/aliased-bin"
if publish_binaries "$publish_src" "$publish_src" false >/dev/null 2>&1; then
    fail "installer accepted a symlink into Zed's application bundle"
fi
if assert_kask_binary_destination "$fake_home/.local/bin/zed" >/dev/null 2>&1; then
    fail "installer accepted upstream Zed's command as a binary destination"
fi
# D7-1: the membrane must also cover upstream Zed's cache and state roots.
if assert_not_zed_owned_path "$fake_home/.cache/zed" "cache write" >/dev/null 2>&1; then
    fail "installer accepted upstream Zed's cache directory"
fi
if assert_not_zed_owned_path "$fake_home/.local/state/zed" "state write" >/dev/null 2>&1; then
    fail "installer accepted upstream Zed's state directory"
fi

# Upstream Zed resolves these roots through dirs/ on Linux, so custom XDG
# locations are Zed-owned too, not just the HOME defaults above.
custom_xdg="$sandbox/custom-xdg"
if XDG_DATA_HOME="$custom_xdg/data" assert_not_zed_owned_path "$custom_xdg/data/zed" "data write" >/dev/null 2>&1; then
    fail "installer accepted upstream Zed's custom XDG data directory"
fi
if XDG_CONFIG_HOME="$custom_xdg/config" assert_not_zed_owned_path "$custom_xdg/config/zed" "config write" >/dev/null 2>&1; then
    fail "installer accepted upstream Zed's custom XDG config directory"
fi
if XDG_CACHE_HOME="$custom_xdg/cache" assert_not_zed_owned_path "$custom_xdg/cache/zed" "cache write" >/dev/null 2>&1; then
    fail "installer accepted upstream Zed's custom XDG cache directory"
fi
if XDG_STATE_HOME="$custom_xdg/state" assert_not_zed_owned_path "$custom_xdg/state/zed" "state write" >/dev/null 2>&1; then
    fail "installer accepted upstream Zed's custom XDG state directory"
fi

zed_after="$(sha256sum "$fake_home/.local/zed.app/bin/zed" "$fake_home/.local/bin/zed" "$fake_home/.local/share/zed/threads/threads.db" "$fake_home/.config/zed/settings.json" "$fake_home/.local/share/applications/dev.zed.Zed.desktop" "$fake_home/.cache/zed/cache.db" "$fake_home/.local/state/zed/state.json")"
if [ "$zed_before" != "$zed_after" ]; then
    fail "installer confinement test modified a Zed-owned sentinel"
fi

# assert_not_zed_contaminated_env must block a build/install when the
# environment is coupled to the upstream Flatpak Zed (LD_LIBRARY_PATH pointing
# at a flatpak dev.zed lib dir). Pins the guard added to install.sh so the
# build can never silently couple to upstream Zed.
# (install-common.sh is sourced above, so the function is in scope.)
if LD_LIBRARY_PATH="/var/lib/flatpak/app/dev.zed.Zed/x86_64/stable/0000000000000000000000000000000000000000000000000000000000000000/files/lib" \
   assert_not_zed_contaminated_env "test" >/dev/null 2>&1; then
    fail "assert_not_zed_contaminated_env allowed a Flatpak-Zed-contaminated LD_LIBRARY_PATH"
fi

if [ "$errors" -gt 0 ]; then
    echo "REGRESSION: $errors Zed isolation violation(s) detected." >&2
    exit 1
fi

echo "PASS: zed-kask installer cannot write into upstream Zed-owned paths."
