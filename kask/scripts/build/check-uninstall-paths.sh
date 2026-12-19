#!/bin/bash
# Regression test: zed-kask uninstall paths.
#
# The original uninstall regressions are listed first; later tests pin safe
# deletion, nested installations, canonical aliases, and enumeration failures
# (uninstall_hkask and the jq consumers, now in install-common.sh):
#
#   1. HKASK_REMOVE_CONFIG=true removes the REAL runtime dirs
#      ~/.config/zed-kask and ~/.local/share/zed-kask — NOT the stale,
#      nonexistent ~/.config/hkask / ~/.local/share/hkask. A prior version
#      targeted `hkask`, so HKASK_REMOVE_CONFIG silently no-op'd and left
#      config + data (db, threads, credentials) on disk while logging
#      "Removed config directory". This is the regression that motivated
#      moving the function into install-common.sh so it could be tested.
#
#   2. Without HKASK_REMOVE_CONFIG, config + data are PRESERVED (opt-in),
#      while binaries, the system symlink, icons, the
#      desktop entry, shell PATH markers, and kask context_servers entries
#      are still removed.
#
#   3. install.sh's --uninstall dispatch does NOT call
#      assert_not_zed_contaminated_env. That guard prevents a *build/install*
#      from linking zed-kask against upstream Zed's bundled libs; --uninstall
#      does no linking (rm/sed/jq only), so applying the guard there would
#      block uninstall from Zed's own integrated terminal. The install) and
#      build-only) cases must STILL be guarded.
#
#   4. jq is a consumer-side dependency, not a source-time one (the
#      source-time exit was removed): --help works without jq, the
#      install-side settings write fails loudly at its actual dependency,
#      and uninstall degrades loudly (settings cleanup skipped, binaries
#      still removed).
#   5. Custom config/data destinations are refused before any deletion when
#      they resolve into upstream-Zed-owned paths.

set -euo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
install_sh="$script_dir/install.sh"
errors=0

fail() { echo "FAIL: $1" >&2; errors=$((errors + 1)); }

# --- sandbox -------------------------------------------------------------
sandbox="$(mktemp -d)"
trap 'rm -rf "$sandbox"' EXIT
fake_home="$sandbox/home"
install_prefix="$sandbox/install-prefix"
mkdir -p \
    "$fake_home/.local/bin" \
    "$install_prefix/bin" \
    "$sandbox/system-bin"

export HOME="$fake_home"
export XDG_CONFIG_HOME="$fake_home/.config"
export XDG_DATA_HOME="$fake_home/.local/share"
export MCP_SERVERS_LIST_FILE="$script_dir/mcp-servers.txt"
# Hermetic Go bin dir: uninstall's legacy-helper cleanup resolves
# GOBIN/GOPATH at call time, so pin GOPATH into the sandbox.
export GOPATH="$fake_home/go"
unset GOBIN

# shellcheck source=install-common.sh
source "$script_dir/install-common.sh"

# install-common.sh hardcodes SYSTEM_BIN=/usr/local/bin at source time.
# Override to a writable sandbox dir so the symlink-removal path runs
# without touching the real /usr/local/bin.
SYSTEM_BIN="$sandbox/system-bin"
BIN_DIR="$install_prefix/bin"
INSTALL_DIR="$install_prefix"

# `sudo` is unavailable / undesirable in the test sandbox. Override it to
# fail so uninstall_hkask's `sudo rm ... || rm -f ...` falls through to the
# plain `rm -f` on the writable sandbox SYSTEM_BIN.
sudo() { return 1; }

# --- (re)build the installed state ---------------------------------------
seed_installed_state() {
    mkdir -p \
        "$SYSTEM_BIN" \
        "$BIN_DIR" \
        "$INSTALL_DIR/share/zed-kask/install" \
        "$XDG_CONFIG_HOME/zed-kask" \
        "$XDG_DATA_HOME/zed-kask/db" \
        "$XDG_DATA_HOME/zed-kask/threads" \
        "$XDG_DATA_HOME/icons/hicolor/512x512/apps" \
        "$XDG_DATA_HOME/icons/hicolor/1024x1024/apps" \
        "$XDG_DATA_HOME/applications" \
        "$fake_home"

    ln -sf "$BIN_DIR/zed-kask" "$SYSTEM_BIN/zed-kask"
    printf 'cli\n' > "$BIN_DIR/zed-kask"
    local server
    for server in "${MCP_SERVERS[@]}"; do
        printf 'mcp %s\n' "$server" > "$BIN_DIR/$server"
    done
    printf 'icon\n' > "$XDG_DATA_HOME/icons/hicolor/512x512/apps/zed-kask.png"
    printf 'icon\n' > "$XDG_DATA_HOME/icons/hicolor/1024x1024/apps/dev.zed-kask.Zed-Kask.png"
    printf 'desktop\n' > "$XDG_DATA_HOME/applications/dev.zed-kask.Zed-Kask.desktop"
    printf 'creds\n' > "$XDG_CONFIG_HOME/zed-kask/development_credentials"
    printf 'settings\n' > "$XDG_CONFIG_HOME/zed-kask/settings.json"
    printf 'db\n' > "$XDG_DATA_HOME/zed-kask/db/db.sqlite"
    printf 'threads\n' > "$XDG_DATA_HOME/zed-kask/threads/threads.db"
    printf '# zed-kask PATH\nexport PATH="%s:$PATH"\n' "$BIN_DIR" > "$fake_home/.bashrc"
    # Legacy Go Git-Nostr helpers from the rejected pre-Rust-native
    # installer: binaries in the Go bin dir, symlinked into BIN_DIR.
    # `goimports` stands in for the user's unrelated Go tools, which
    # uninstall must never touch.
    mkdir -p "$fake_home/go/bin"
    printf 'go helper\n' > "$fake_home/go/bin/git-nostr"
    printf 'go helper\n' > "$fake_home/go/bin/git-remote-nostr"
    printf 'unrelated go tool\n' > "$fake_home/go/bin/goimports"
    ln -sf "$fake_home/go/bin/git-nostr" "$BIN_DIR/git-nostr"
    ln -sf "$fake_home/go/bin/git-remote-nostr" "$BIN_DIR/git-remote-nostr"
}

assert_legacy_go_helpers_removed() {
    local context="$1"
    { [ ! -e "$BIN_DIR/git-nostr" ] && [ ! -L "$BIN_DIR/git-nostr" ]; } \
        || fail "$context: legacy git-nostr symlink survived uninstall"
    { [ ! -e "$BIN_DIR/git-remote-nostr" ] && [ ! -L "$BIN_DIR/git-remote-nostr" ]; } \
        || fail "$context: legacy git-remote-nostr symlink survived uninstall"
    [ ! -e "$fake_home/go/bin/git-nostr" ] \
        || fail "$context: legacy Go git-nostr binary survived uninstall"
    [ ! -e "$fake_home/go/bin/git-remote-nostr" ] \
        || fail "$context: legacy Go git-remote-nostr binary survived uninstall"
    [ -f "$fake_home/go/bin/goimports" ] \
        || fail "$context: unrelated Go tool was removed by uninstall"
}

# --- Test 1: HKASK_REMOVE_CONFIG=true wipes zed-kask config + data -------
seed_installed_state
log1="$sandbox/uninstall1.log"
HKASK_REMOVE_CONFIG=true uninstall_hkask >"$log1" 2>&1 \
    || { cat "$log1"; fail "uninstall_hkask (HKASK_REMOVE_CONFIG=true) returned non-zero"; }

[ ! -L "$SYSTEM_BIN/zed-kask" ] || fail "system symlink survived uninstall"
[ ! -e "$BIN_DIR/zed-kask" ]    || fail "zed-kask binary survived uninstall"
for s in "${MCP_SERVERS[@]}"; do
    [ ! -e "$BIN_DIR/$s" ] || fail "MCP binary survived uninstall: $s"
done
assert_legacy_go_helpers_removed "HKASK_REMOVE_CONFIG=true"
[ ! -f "$XDG_DATA_HOME/icons/hicolor/512x512/apps/zed-kask.png" ] || fail "icon survived uninstall"
[ ! -f "$XDG_DATA_HOME/applications/dev.zed-kask.Zed-Kask.desktop" ] || fail "desktop entry survived uninstall"
# The core regression: the REAL zed-kask dirs must be gone. If the path were
# `hkask` again, these survive and the test fails.
[ ! -e "$XDG_CONFIG_HOME/zed-kask/development_credentials" ] \
    || fail "config (credentials) survived HKASK_REMOVE_CONFIG=true — uninstall targeted the wrong dir (hkask vs zed-kask)"
[ ! -d "$XDG_CONFIG_HOME/zed-kask" ] || fail "config dir survived HKASK_REMOVE_CONFIG=true"
[ ! -d "$XDG_DATA_HOME/zed-kask" ]   || fail "data dir survived HKASK_REMOVE_CONFIG=true"
if grep -qF '# zed-kask' "$fake_home/.bashrc" 2>/dev/null; then
    fail "shell PATH marker survived uninstall"
fi

# --- Test 2: default preserves config + data (opt-in), still cleans rest --
seed_installed_state
# A kask context_server entry (must be removed) + a user one (must survive).
cat > "$XDG_CONFIG_HOME/zed-kask/settings.json" <<JSON
{
  "context_servers": {
    "kask-server": { "command": "$BIN_DIR/hkask-mcp-media" },
    "user-custom": { "command": "/usr/local/bin/something-else" }
  }
}
JSON

log2="$sandbox/uninstall2.log"
uninstall_hkask >"$log2" 2>&1 \
    || { cat "$log2"; fail "uninstall_hkask (default) returned non-zero"; }

[ ! -L "$SYSTEM_BIN/zed-kask" ] || fail "system symlink survived default uninstall"
[ ! -e "$BIN_DIR/zed-kask" ]    || fail "zed-kask binary survived default uninstall"
assert_legacy_go_helpers_removed "default"
# config + data MUST survive — removal is opt-in.
[ -f "$XDG_CONFIG_HOME/zed-kask/development_credentials" ] \
    || fail "config was removed without HKASK_REMOVE_CONFIG (must be opt-in)"
[ -d "$XDG_CONFIG_HOME/zed-kask" ] || fail "config dir removed without HKASK_REMOVE_CONFIG (must be opt-in)"
[ -d "$XDG_DATA_HOME/zed-kask" ]   || fail "data dir removed without HKASK_REMOVE_CONFIG (must be opt-in)"
# settings.json: kask entry removed, user entry preserved.
kask_remaining=$(jq -r '.context_servers | has("kask-server")' "$XDG_CONFIG_HOME/zed-kask/settings.json")
user_kept=$(jq -r '.context_servers | has("user-custom")' "$XDG_CONFIG_HOME/zed-kask/settings.json")
[ "$kask_remaining" = "false" ] || fail "kask context_server entry survived uninstall"
[ "$user_kept" = "true" ]        || fail "non-kask context_server entry was removed by uninstall"

# --- Test 3 (static): install.sh dispatch guards -------------------------
uninstall_block=$(awk '/^[[:space:]]+uninstall\)/{f=1} f{print} f&&/^[[:space:]]+;;/{exit}' "$install_sh")
[ -n "$uninstall_block" ] || fail "could not locate uninstall) dispatch case in install.sh"
# Strip comment lines before grepping — the exemption comment legitimately
# names the guard to explain why it's absent, and must not count as a call.
uninstall_code=$(printf '%s\n' "$uninstall_block" | grep -vE '^[[:space:]]*#')
if printf '%s\n' "$uninstall_code" | grep -q 'assert_not_zed_contaminated_env'; then
    fail "uninstall) case calls assert_not_zed_contaminated_env — must be exempt (uninstall does no linking)"
fi
if ! printf '%s\n' "$uninstall_code" | grep -q 'uninstall_hkask'; then
    fail "uninstall) case does not call uninstall_hkask"
fi

install_block=$(awk '/^[[:space:]]+install\)/{f=1} f{print} f&&/^[[:space:]]+;;/{exit}' "$install_sh")
printf '%s\n' "$install_block" | grep -vE '^[[:space:]]*#' | grep -q 'assert_not_zed_contaminated_env' \
    || fail "install) case lost its assert_not_zed_contaminated_env guard"
build_block=$(awk '/^[[:space:]]+build-only\)/{f=1} f{print} f&&/^[[:space:]]+;;/{exit}' "$install_sh")
printf '%s\n' "$build_block" | grep -vE '^[[:space:]]*#' | grep -q 'assert_not_zed_contaminated_env' \
    || fail "build-only) case lost its assert_not_zed_contaminated_env guard"

# --- Test 4: jq locality ---------------------------------------------------
# The source-time jq requirement was removed (it killed --help, --build-only
# AND --uninstall on jq-less machines). jq is checked at its remaining
# consumer (loudly-skipped in remove_mcp_server_settings); install.sh no
# longer writes raw context_servers entries into settings.json (McpRuntime
# owns built-in servers, D3/D45).
jq_shim="$sandbox/path-without-jq"
mkdir -p "$jq_shim"
for tool in cat dirname grep readlink sed; do
    ln -s "$(command -v "$tool")" "$jq_shim/$tool"
done

# (a) install.sh --help dispatches without jq (previously dead at source time).
# ($BASH: the env-prefix PATH applies to the command lookup too, so bash
# must be invoked by absolute path.)
if ! PATH="$jq_shim" "$BASH" "$install_sh" --help >"$sandbox/help.log" 2>&1; then
    fail "--help failed without jq on PATH"
    cat "$sandbox/help.log" >&2
fi
grep -q "Usage" "$sandbox/help.log" || fail "--help output missing without jq"

# (b) install.sh must not invoke the obsolete write_mcp_server_settings hook.
if grep -qE '^[[:space:]]*write_mcp_server_settings\b' "$install_sh"; then
    fail "install.sh still invokes obsolete write_mcp_server_settings"
fi

# (c) The uninstall-side cleanup degrades loudly, never blocks uninstall.
printf '{"context_servers":{"kask-server":{"command":"%s/hkask-mcp-media"}}}' "$BIN_DIR" \
    > "$XDG_CONFIG_HOME/zed-kask/settings.json"
if ! (PATH="$jq_shim" remove_mcp_server_settings) >"$sandbox/remove.log" 2>&1; then
    fail "remove_mcp_server_settings failed without jq (must degrade, not block)"
fi
grep -q "cannot clean kask MCP entries" "$sandbox/remove.log" \
    || fail "the jq skip was not surfaced loudly"

# --- Test 5: D46-2 build-info stamp is removed ---------------------------
seed_installed_state
printf 'build\n' > "$BIN_DIR/.zed-kask-build-info"
uninstall_hkask >"$sandbox/uninstall-buildinfo.log" 2>&1 \
    || { cat "$sandbox/uninstall-buildinfo.log"; fail "uninstall_hkask failed with a build-info stamp present"; }
[ ! -e "$BIN_DIR/.zed-kask-build-info" ] \
    || fail ".zed-kask-build-info survived uninstall (D46-2)"

# --- Test 6: D7-3 symlinked settings.json is preserved -------------------
seed_installed_state
dotfiles_settings="$sandbox/dotfiles-settings.json"
cat > "$dotfiles_settings" <<JSON
{
  "context_servers": {
    "kask-server": { "command": "$BIN_DIR/hkask-mcp-media" },
    "user-custom": { "command": "/usr/local/bin/something-else" }
  }
}
JSON
rm -f "$XDG_CONFIG_HOME/zed-kask/settings.json"
ln -s "$dotfiles_settings" "$XDG_CONFIG_HOME/zed-kask/settings.json"
uninstall_hkask >"$sandbox/uninstall-symlink.log" 2>&1 \
    || { cat "$sandbox/uninstall-symlink.log"; fail "uninstall_hkask failed with a symlinked settings.json"; }
[ -L "$XDG_CONFIG_HOME/zed-kask/settings.json" ] \
    || fail "uninstall replaced the settings.json symlink with a regular file (D7-3)"
[ "$(readlink -f "$XDG_CONFIG_HOME/zed-kask/settings.json")" = "$dotfiles_settings" ] \
    || fail "settings.json symlink no longer points at the dotfiles target (D7-3)"
[ "$(jq -r '.context_servers | has("kask-server")' "$dotfiles_settings")" = "false" ] \
    || fail "kask context_server entry survived in the symlinked settings target (D7-3)"
[ "$(jq -r '.context_servers | has("user-custom")' "$dotfiles_settings")" = "true" ] \
    || fail "user context_server entry was removed from the symlinked settings target (D7-3)"

# --- Test 7: D7-2 an unremovable system entry must not abort uninstall ----
seed_installed_state
rm() {
    for arg in "$@"; do
        if [ "$arg" = "$XDG_DATA_HOME/applications/dev.zed-kask.Zed-Kask.desktop" ]; then
            return 1
        fi
    done
    command rm "$@"
}
log7="$sandbox/uninstall-rmfail.log"
if ! uninstall_hkask >"$log7" 2>&1; then
    unset -f rm
    cat "$log7"
    fail "uninstall aborted when a system desktop entry could not be removed (D7-2)"
fi
unset -f rm
grep -q "Could not remove desktop entry" "$log7" \
    || fail "the unremovable desktop entry was not surfaced loudly (D7-2)"
grep -q "Cleaned PATH entry" "$log7" \
    || fail "PATH cleanup was skipped after the rm failure (D7-2)"
[ ! -e "$BIN_DIR/zed-kask" ] \
    || fail "binary removal was skipped after the rm failure (D7-2)"

# --- Test 8: custom config/data destinations cannot bypass the Zed membrane -
seed_installed_state
zed_owned_data="$fake_home/.local/share/zed"
mkdir -p "$zed_owned_data"
printf 'keep\n' > "$zed_owned_data/sentinel"
log8="$sandbox/uninstall-zed-owned-data.log"
if HKASK_DATA_DIR="$zed_owned_data" HKASK_REMOVE_CONFIG=true \
    uninstall_hkask >"$log8" 2>&1; then
    fail "uninstall accepted an upstream-Zed-owned HKASK_DATA_DIR"
fi
[ -f "$zed_owned_data/sentinel" ] \
    || fail "uninstall deleted an upstream-Zed-owned custom data directory"
[ -f "$BIN_DIR/zed-kask" ] \
    || fail "uninstall removed binaries before refusing the unsafe data destination"
grep -q "destination is owned by upstream Zed" "$log8" \
    || fail "the unsafe data destination refusal was not surfaced loudly"

# --- Test 9: recursive deletion refuses catastrophic roots -----------------
seed_installed_state
log9="$sandbox/uninstall-home-data.log"
if HKASK_DATA_DIR="$fake_home" HKASK_REMOVE_CONFIG=true \
    uninstall_hkask >"$log9" 2>&1; then
    fail "uninstall accepted HOME as a recursive data-deletion target"
fi
[ -f "$XDG_DATA_HOME/zed-kask/db/db.sqlite" ] \
    || fail "uninstall deleted HOME before refusing the broad data target"
[ -f "$BIN_DIR/zed-kask" ] \
    || fail "uninstall removed binaries before refusing the broad data target"
grep -q "too broad" "$log9" \
    || fail "the broad data target refusal was not surfaced loudly"

# A custom root remains valid when the operator explicitly selects it; root,
# HOME, and ancestors of HOME/CWD are never safe recursive-delete targets.
if ! assert_safe_recursive_delete "$sandbox/custom-kask-data" "test removal" >/dev/null 2>&1; then
    fail "safe-delete guard refused an explicit custom kask data root"
fi
if assert_safe_recursive_delete / "test removal" >/dev/null 2>&1; then
    fail "safe-delete guard accepted filesystem root"
fi
if assert_safe_recursive_delete "$sandbox" "test removal" >/dev/null 2>&1; then
    fail "safe-delete guard accepted an ancestor of HOME"
fi

# --- Test 10: uninstall preserves another installation ----------------------
seed_installed_state
other_bin="$sandbox/other-install/bin"
mkdir -p "$other_bin"
printf 'other-kask\n' > "$other_bin/zed-kask"
printf 'other-media\n' > "$other_bin/hkask-mcp-media"
ln -sf "$other_bin/zed-kask" "$SYSTEM_BIN/zed-kask"
cat > "$XDG_CONFIG_HOME/zed-kask/settings.json" <<JSON
{
  "context_servers": {
    "other-server": { "command": "$other_bin/hkask-mcp-media" },
    "kask-server": { "command": "$BIN_DIR/hkask-mcp-media" },
    "user-custom": { "command": "/usr/local/bin/something-else" }
  }
}
JSON
uninstall_hkask >"$sandbox/uninstall-other-install.log" 2>&1 \
    || { cat "$sandbox/uninstall-other-install.log"; fail "uninstall failed in the two-install fixture"; }
if [ ! -L "$SYSTEM_BIN/zed-kask" ]; then
    fail "uninstall removed another installation's system symlink"
elif [ "$(readlink -f "$SYSTEM_BIN/zed-kask")" != "$other_bin/zed-kask" ]; then
    fail "uninstall retargeted another installation's system symlink"
fi
other_remaining=$(jq -r '.context_servers | has("other-server")' "$XDG_CONFIG_HOME/zed-kask/settings.json")
[ "$other_remaining" = "true" ] \
    || fail "uninstall removed another installation's context_server entry"
kask_remaining=$(jq -r '.context_servers | has("kask-server")' "$XDG_CONFIG_HOME/zed-kask/settings.json")
[ "$kask_remaining" = "false" ] \
    || fail "uninstall left the removed installation's context_server entry"
user_kept=$(jq -r '.context_servers | has("user-custom")' "$XDG_CONFIG_HOME/zed-kask/settings.json")
[ "$user_kept" = "true" ] \
    || fail "uninstall removed a user context_server entry in the two-install fixture"

# A nested installation is not the same installation as its parent.
nested_bin="$other_bin/nested"
mkdir -p "$nested_bin"
printf 'nested-media\n' > "$nested_bin/hkask-mcp-media"
jq --arg cmd "$nested_bin/hkask-mcp-media" \
    '.context_servers["nested-server"] = {command: $cmd}' \
    "$XDG_CONFIG_HOME/zed-kask/settings.json" > "$XDG_CONFIG_HOME/zed-kask/settings.json.tmp" \
    && mv "$XDG_CONFIG_HOME/zed-kask/settings.json.tmp" "$XDG_CONFIG_HOME/zed-kask/settings.json"
BIN_DIR="$other_bin"
uninstall_hkask >"$sandbox/uninstall-nested-install.log" 2>&1 \
    || { cat "$sandbox/uninstall-nested-install.log"; fail "uninstall failed in the nested-install fixture"; }
nested_remaining=$(jq -r '.context_servers | has("nested-server")' "$XDG_CONFIG_HOME/zed-kask/settings.json")
[ "$nested_remaining" = "true" ] \
    || fail "uninstall removed a nested installation's context_server entry"
other_remaining=$(jq -r '.context_servers | has("other-server")' "$XDG_CONFIG_HOME/zed-kask/settings.json")
[ "$other_remaining" = "false" ] \
    || fail "uninstall left the parent installation's context_server entry"
BIN_DIR="$install_prefix/bin"

# --- Test 11: destination validation precedes every removal ------------------
seed_installed_state
BIN_DIR="$fake_home/.local/share/zed"
set +e
uninstall_hkask >"$sandbox/uninstall-invalid-destination.log" 2>&1
rc=$?
set -e
if [ "$rc" -eq 0 ]; then
    fail "uninstall accepted an upstream-Zed BIN_DIR"
fi
if [ ! -L "$SYSTEM_BIN/zed-kask" ]; then
    fail "uninstall removed the system symlink before refusing BIN_DIR"
fi
grep -q "destination is owned by upstream Zed" "$sandbox/uninstall-invalid-destination.log" \
    || fail "the invalid BIN_DIR refusal was not surfaced loudly"
BIN_DIR="$install_prefix/bin"

# --- Test 12: settings matching canonicalizes installation aliases -----------
seed_installed_state
alias_bin="$sandbox/alias-bin"
ln -s "$install_prefix/bin" "$alias_bin"
cat > "$XDG_CONFIG_HOME/zed-kask/settings.json" <<JSON
{
  "context_servers": {
    "real-server": { "command": "$install_prefix/bin/hkask-mcp-media" },
    "alias-server": { "command": "$alias_bin/hkask-mcp-media" },
    "dotdot-server": { "command": "$install_prefix/bin/../bin/hkask-mcp-media" },
    "other-server": { "command": "$sandbox/other-install/bin/hkask-mcp-media" }
  }
}
JSON
BIN_DIR="$alias_bin"
remove_mcp_server_settings >"$sandbox/uninstall-alias-bin.log" 2>&1 \
    || { cat "$sandbox/uninstall-alias-bin.log"; fail "uninstall failed with an aliased BIN_DIR"; }
for entry in real-server alias-server dotdot-server; do
    remaining=$(jq -r --arg entry "$entry" '.context_servers | has($entry)' \
        "$XDG_CONFIG_HOME/zed-kask/settings.json")
    [ "$remaining" = "false" ] \
        || fail "canonical BIN_DIR matching left $entry behind"
done
other_remaining=$(jq -r '.context_servers | has("other-server")' \
    "$XDG_CONFIG_HOME/zed-kask/settings.json")
[ "$other_remaining" = "true" ] \
    || fail "canonical BIN_DIR matching removed another installation"

# The reverse alias direction must behave identically.
BIN_DIR="$install_prefix/bin"
cat > "$XDG_CONFIG_HOME/zed-kask/settings.json" <<JSON
{
  "context_servers": {
    "alias-server": { "command": "$alias_bin/hkask-mcp-media" },
    "user-custom": { "command": "/usr/local/bin/something-else" }
  }
}
JSON
remove_mcp_server_settings >"$sandbox/uninstall-alias-command.log" 2>&1 \
    || { cat "$sandbox/uninstall-alias-command.log"; fail "uninstall failed with an aliased command parent"; }
alias_remaining=$(jq -r '.context_servers | has("alias-server")' \
    "$XDG_CONFIG_HOME/zed-kask/settings.json")
[ "$alias_remaining" = "false" ] \
    || fail "canonical command-parent matching left an aliased entry behind"
user_kept=$(jq -r '.context_servers | has("user-custom")' \
    "$XDG_CONFIG_HOME/zed-kask/settings.json")
[ "$user_kept" = "true" ] \
    || fail "canonical command-parent matching removed a user entry"

# --- Test 13: command-parent resolution failure leaves settings untouched -----
cat > "$XDG_CONFIG_HOME/zed-kask/settings.json" <<JSON
{
  "context_servers": {
    "alias-server": { "command": "$alias_bin/hkask-mcp-media" },
    "user-custom": { "command": "/usr/local/bin/something-else" }
  }
}
JSON
# shellcheck disable=SC2329
readlink() {
    if [ "${1:-}" = "-m" ] && [ "${3:-}" = "$alias_bin" ]; then
        echo "injected command-parent resolution failure" >&2
        return 1
    fi
    command readlink "$@"
}
set +e
remove_mcp_server_settings >"$sandbox/uninstall-resolution-failure.log" 2>&1
rc=$?
set -e
unset -f readlink
if [ "$rc" -ne 0 ]; then
    fail "settings cleanup resolution failure aborted uninstall"
fi
if ! grep -q "Could not resolve command parent" "$sandbox/uninstall-resolution-failure.log" \
    || ! grep -qF "$alias_bin" "$sandbox/uninstall-resolution-failure.log"; then
    fail "settings cleanup resolution failure did not name the command parent"
fi
if grep -q "Cleaned kask MCP entries" "$sandbox/uninstall-resolution-failure.log"; then
    fail "settings cleanup claimed success after a resolution failure"
fi
alias_remaining=$(jq -r '.context_servers | has("alias-server")' \
    "$XDG_CONFIG_HOME/zed-kask/settings.json")
[ "$alias_remaining" = "true" ] \
    || fail "settings changed after command-parent resolution failed"
user_kept=$(jq -r '.context_servers | has("user-custom")' \
    "$XDG_CONFIG_HOME/zed-kask/settings.json")
[ "$user_kept" = "true" ] \
    || fail "user entry changed after command-parent resolution failed"

# --- Test 14: settings enumeration failure leaves the file untouched ---------
cat > "$XDG_CONFIG_HOME/zed-kask/settings.json" <<JSON
{
  "context_servers": {
    "alias-server": { "command": "$alias_bin/hkask-mcp-media" },
    "user-custom": { "command": "/usr/local/bin/something-else" }
  }
}
JSON
# shellcheck disable=SC2329
jq() {
    if [ "${1:-}" = "-j" ] && [ "${2:-}" = "-r" ]; then
        echo "injected settings enumeration failure" >&2
        return 1
    fi
    command jq "$@"
}
set +e
remove_mcp_server_settings >"$sandbox/uninstall-enumeration-failure.log" 2>&1
rc=$?
set -e
unset -f jq
if [ "$rc" -ne 0 ]; then
    fail "settings enumeration failure aborted uninstall"
fi
if ! grep -q "Could not enumerate kask MCP commands" "$sandbox/uninstall-enumeration-failure.log"; then
    fail "settings enumeration failure was not surfaced"
fi
if grep -q "Cleaned kask MCP entries" "$sandbox/uninstall-enumeration-failure.log"; then
    fail "settings cleanup claimed success after enumeration failed"
fi
alias_remaining=$(jq -r '.context_servers | has("alias-server")' \
    "$XDG_CONFIG_HOME/zed-kask/settings.json")
[ "$alias_remaining" = "true" ] \
    || fail "settings changed after enumeration failed"
user_kept=$(jq -r '.context_servers | has("user-custom")' \
    "$XDG_CONFIG_HOME/zed-kask/settings.json")
[ "$user_kept" = "true" ] \
    || fail "user entry changed after enumeration failed"

if [ "$errors" -gt 0 ]; then
    echo "REGRESSION: $errors uninstall path failure(s) detected." >&2
    exit 1
fi

echo "PASS: zed-kask uninstall removes zed-kask (not hkask) config/data; config removal is opt-in; --uninstall is exempt from the build-coupling guard."