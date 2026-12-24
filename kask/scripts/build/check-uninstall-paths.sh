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

# Supply the legacy installer's recorded Go build identity only for seeded
# kask-owned fixtures. R-07 marks an independent file as unverified; all
# filesystem operations still use the real temporary sandbox.
go() {
    if [ "${1:-}" = "version" ] && [ "${2:-}" = "-m" ]; then
        local file="${3:-}" tool
        [ "$file" != "${UNVERIFIED_GO_HELPER:-}" ] || return 1
        tool="${file##*/}"
        case "$tool" in
            git-nostr|git-remote-nostr)
                printf '%s\n' "$file: go1.27.4" \
                    $'\tpath\tgit-nostr.dev/cmd/'"$tool" \
                    $'\tmod\tgit-nostr.dev\tv0.0.0-20261210143758-30c761c46e60'
                return 0
                ;;
        esac
        return 1
    fi
    command go "$@"
}

# Write installer-shaped ownership entries for targets under the supplied root.
# The production reader must independently validate canonical path and hash.
write_legacy_manifest() {
    local root="$1"
    shift
    local tool key canonical hash
    rm -f "$BIN_DIR/.zed-kask-build-info"
    printf 'commit=fixture\n' > "$BIN_DIR/.zed-kask-build-info"
    for tool in "$@"; do
        case "$tool" in
            git-nostr) key='legacy_go_git_nostr' ;;
            git-remote-nostr) key='legacy_go_git_remote_nostr' ;;
            *) return 1 ;;
        esac
        canonical=$(readlink -m -- "$root/$tool")
        hash=$(sha256sum "$root/$tool")
        hash=${hash%% *}
        printf '%s_path=%s\n%s_sha256=%s\n' \
            "$key" "$canonical" "$key" "$hash" >> "$BIN_DIR/.zed-kask-build-info"
    done
    chmod 600 "$BIN_DIR/.zed-kask-build-info"
}

# --- Test 0: diagnostics preserve literal escape-like bytes ---------------
literal_log=$(log 'before\cafter')
case "$literal_log" in
    *'before\cafter'*) ;;
    *) fail "log interpreted a literal backslash-c: $literal_log" ;;
esac
literal_log=$(log 'tab\tpath')
case "$literal_log" in
    *'tab\tpath'*) ;;
    *) fail "log interpreted a literal backslash-t: $literal_log" ;;
esac
literal_log=$(log 'percent%s')
case "$literal_log" in
    *'percent%s'*) ;;
    *) fail "log interpreted a percent format: $literal_log" ;;
esac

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
    rm -rf "$fake_home/go/real"
    mkdir -p "$fake_home/go/bin"
    rm -f "$fake_home/go/bin/git-nostr" "$fake_home/go/bin/git-remote-nostr"
    printf 'go helper\n' > "$fake_home/go/bin/git-nostr"
    printf 'go helper\n' > "$fake_home/go/bin/git-remote-nostr"
    printf 'unrelated go tool\n' > "$fake_home/go/bin/goimports"
    ln -sf "$fake_home/go/bin/git-nostr" "$BIN_DIR/git-nostr"
    ln -sf "$fake_home/go/bin/git-remote-nostr" "$BIN_DIR/git-remote-nostr"
    write_legacy_manifest "$fake_home/go/bin" git-nostr git-remote-nostr
    record_installed_binaries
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

# --- Test 5: D46-2 stamp removal with no preserved legacy helpers --------
seed_installed_state
rm -f "$BIN_DIR/git-nostr" "$BIN_DIR/git-remote-nostr" \
    "$fake_home/go/bin/git-nostr" "$fake_home/go/bin/git-remote-nostr"
printf 'build\n' > "$BIN_DIR/.zed-kask-build-info"
uninstall_hkask >"$sandbox/uninstall-buildinfo.log" 2>&1 \
    || { cat "$sandbox/uninstall-buildinfo.log"; fail "uninstall_hkask failed with a build-info stamp present"; }
[ ! -e "$BIN_DIR/.zed-kask-build-info" ] \
    || fail ".zed-kask-build-info survived uninstall with no preserved helpers (D46-2)"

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
for server in "${MCP_SERVERS[@]}"; do
    if [ ! -f "$other_bin/$server" ]; then
        printf 'other %s\n' "$server" > "$other_bin/$server"
    fi
done
record_installed_binaries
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

assert_r07_preserved() {
    local context="$1" log="$2" disposition="$3" go_root="${4:-$fake_home/go/bin}"
    local tool
    for tool in git-nostr git-remote-nostr; do
        [ -e "$BIN_DIR/$tool" ] || [ -L "$BIN_DIR/$tool" ] \
            || fail "$context: BIN_DIR $tool was removed"
        [ -e "$go_root/$tool" ] || [ -L "$go_root/$tool" ] \
            || fail "$context: GOBIN $tool was removed"
        grep -qF "Keeping unverified legacy Go helper: $BIN_DIR/$tool" "$log" \
            || fail "$context: BIN_DIR $tool warning missing"
        grep -qF "Keeping unverified legacy Go helper: $go_root/$tool" "$log" \
            || fail "$context: GOBIN $tool warning missing"
    done
    case "$disposition" in
        missing)
            [ ! -e "$BIN_DIR/.zed-kask-build-info" ] && [ ! -L "$BIN_DIR/.zed-kask-build-info" ] \
                || fail "$context: missing manifest did not stay absent"
            ;;
        preserved)
            [ -f "$BIN_DIR/.zed-kask-build-info" ] && [ ! -L "$BIN_DIR/.zed-kask-build-info" ] \
                || fail "$context: manifest was not preserved as a regular file"
            grep -qF "Keeping manifest because legacy helpers were preserved as unverified: $BIN_DIR/.zed-kask-build-info" "$log" \
                || fail "$context: manifest preservation warning missing"
            ;;
        symlink)
            [ -L "$BIN_DIR/.zed-kask-build-info" ] \
                || fail "$context: unverified manifest symlink was not preserved"
            grep -qF "Keeping manifest because legacy helpers were preserved as unverified: $BIN_DIR/.zed-kask-build-info" "$log" \
                || fail "$context: manifest preservation warning missing"
            ;;
        *)
            fail "$context: unknown manifest disposition $disposition"
            ;;
    esac
}

# --- Test 15: R-07 symlink containment preserves both helpers -------------
seed_installed_state
mkdir -p "$sandbox/independent"
for tool in git-nostr git-remote-nostr; do
    printf 'independent %s\n' "$tool" > "$sandbox/independent/$tool"
    printf 'independent Go bin %s\n' "$tool" > "$fake_home/go/bin/$tool"
    ln -sf "$sandbox/independent/$tool" "$BIN_DIR/$tool"
done
log15="$sandbox/uninstall-r07.log"
uninstall_hkask >"$log15" 2>&1 \
    || { cat "$log15"; fail "uninstall_hkask failed in the R-07 containment fixture"; }
assert_r07_preserved "R-07 symlink containment" "$log15" preserved

# --- Test 16: identical Go metadata without manifest membership -----------
seed_installed_state
write_legacy_manifest "$fake_home/go/bin"
for tool in git-nostr git-remote-nostr; do
    printf 'independent identical metadata %s\n' "$tool" > "$fake_home/go/bin/$tool"
done
log16="$sandbox/uninstall-r07-identical.log"
uninstall_hkask >"$log16" 2>&1 \
    || { cat "$log16"; fail "uninstall_hkask failed in the identical-metadata fixture"; }
assert_r07_preserved "R-07 identical metadata/no manifest" "$log16" preserved

# --- Test 17: invalid manifest evidence always fails closed ----------------
for evidence in missing malformed pathmismatch hashmismatch unverified parentescape groupwritable otherwritable; do
    seed_installed_state
    evidence_go_root="$fake_home/go/bin"
    disposition=preserved
    case "$evidence" in
        missing)
            rm -f "$BIN_DIR/.zed-kask-build-info"
            disposition=missing
            ;;
        malformed)
            sed -i -e 's/^legacy_go_git_nostr_sha256=.*/legacy_go_git_nostr_sha256=not-a-hash/' \
                -e 's/^legacy_go_git_remote_nostr_sha256=.*/legacy_go_git_remote_nostr_sha256=not-a-hash/' \
                "$BIN_DIR/.zed-kask-build-info"
            ;;
        pathmismatch)
            sed -i -e "s|^legacy_go_git_nostr_path=.*|legacy_go_git_nostr_path=$sandbox/wrong-git-nostr|" \
                -e "s|^legacy_go_git_remote_nostr_path=.*|legacy_go_git_remote_nostr_path=$sandbox/wrong-git-remote-nostr|" \
                "$BIN_DIR/.zed-kask-build-info"
            ;;
        hashmismatch)
            for tool in git-nostr git-remote-nostr; do
                printf 'independent hash mismatch %s\n' "$tool" >> "$fake_home/go/bin/$tool"
            done
            ;;
        unverified)
            mv "$BIN_DIR/.zed-kask-build-info" "$sandbox/manifest-$evidence"
            ln -s "$sandbox/manifest-$evidence" "$BIN_DIR/.zed-kask-build-info"
            disposition=symlink
            ;;
        parentescape)
            escape_root="$sandbox/parent-escape"
            escape_gobin="$sandbox/parent-escape-gobin"
            mkdir -p "$escape_root/go"
            for tool in git-nostr git-remote-nostr; do
                printf 'escaped %s\n' "$tool" > "$escape_root/go/$tool"
                ln -sf "$escape_root/go/$tool" "$BIN_DIR/$tool"
            done
            ln -s "$escape_root/go" "$escape_gobin"
            write_legacy_manifest "$escape_root/go" git-nostr git-remote-nostr
            evidence_go_root="$escape_gobin"
            ;;
        groupwritable|otherwritable)
            if ! stat -c '%u %f' -- "$BIN_DIR/.zed-kask-build-info" >/dev/null 2>&1 \
                || ! id -u >/dev/null 2>&1; then
                printf 'SKIP: %s manifest mode validation unsupported\n' "$evidence" >&2
                continue
            fi
            if [ "$evidence" = groupwritable ]; then
                chmod 664 "$BIN_DIR/.zed-kask-build-info"
            else
                chmod 646 "$BIN_DIR/.zed-kask-build-info"
            fi
            ;;
    esac
    log17="$sandbox/uninstall-r07-$evidence.log"
    if [ "$evidence" = parentescape ]; then
        GOBIN="$evidence_go_root" uninstall_hkask >"$log17" 2>&1 \
            || { cat "$log17"; fail "uninstall_hkask failed for $evidence manifest evidence"; }
    else
        uninstall_hkask >"$log17" 2>&1 \
            || { cat "$log17"; fail "uninstall_hkask failed for $evidence manifest evidence"; }
    fi
    assert_r07_preserved "R-07 $evidence manifest" "$log17" "$disposition" "$evidence_go_root"
done

# --- Test 18: aliased GOBIN links fail closed without dangling targets ------
for tool in git-nostr git-remote-nostr; do
    seed_installed_state
    mkdir -p "$fake_home/go/real"
    mv "$fake_home/go/bin/$tool" "$fake_home/go/real/$tool"
    ln -s "$fake_home/go/real/$tool" "$fake_home/go/bin/$tool"
    write_legacy_manifest "$fake_home/go/real" "$tool"
    log18="$sandbox/uninstall-r07-alias-$tool.log"
    uninstall_hkask >"$log18" 2>&1 \
        || { cat "$log18"; fail "uninstall_hkask failed in the $tool alias fixture"; }
    [ -L "$BIN_DIR/$tool" ] \
        || fail "R-07 alias: BIN_DIR $tool link was removed"
    [ -L "$fake_home/go/bin/$tool" ] \
        || fail "R-07 alias: GOBIN $tool alias was removed"
    [ -f "$fake_home/go/real/$tool" ] \
        || fail "R-07 alias: target $tool was removed and left a dangling link"
    [ -f "$BIN_DIR/.zed-kask-build-info" ] \
        || fail "R-07 alias: manifest was not preserved"
    grep -qF "Keeping unverified legacy Go helper: $BIN_DIR/$tool" "$log18" \
        || fail "R-07 alias: BIN_DIR $tool warning missing"
    grep -qF "Keeping unverified legacy Go helper: $fake_home/go/bin/$tool" "$log18" \
        || fail "R-07 alias: GOBIN $tool warning missing"
done

# --- Test 19: valid manifest-backed removal control ------------------------
seed_installed_state
log18="$sandbox/uninstall-r07-valid.log"
uninstall_hkask >"$log18" 2>&1 \
    || { cat "$log18"; fail "uninstall_hkask failed in the valid manifest control"; }
assert_legacy_go_helpers_removed "R-07 valid manifest control"
[ ! -e "$BIN_DIR/.zed-kask-build-info" ] && [ ! -L "$BIN_DIR/.zed-kask-build-info" ] \
    || fail "R-07: manifest survived although no helper was preserved"

# --- Test 20: direct GOBIN regular-file removal control ---------------------
seed_installed_state
rm -f "$BIN_DIR/git-nostr" "$BIN_DIR/git-remote-nostr"
log20="$sandbox/uninstall-r07-direct-gobin.log"
uninstall_hkask >"$log20" 2>&1 \
    || { cat "$log20"; fail "uninstall_hkask failed in the direct GOBIN control"; }
[ ! -e "$fake_home/go/bin/git-nostr" ] \
    || fail "R-07 direct GOBIN: git-nostr survived"
[ ! -e "$fake_home/go/bin/git-remote-nostr" ] \
    || fail "R-07 direct GOBIN: git-remote-nostr survived"
[ ! -e "$BIN_DIR/.zed-kask-build-info" ] && [ ! -L "$BIN_DIR/.zed-kask-build-info" ] \
    || fail "R-07 direct GOBIN: manifest survived"

# --- Test 21: direct BIN_DIR regular-file removal control -------------------
seed_installed_state
for tool in git-nostr git-remote-nostr; do
    mv "$fake_home/go/bin/$tool" "$BIN_DIR/$tool"
done
write_legacy_manifest "$BIN_DIR" git-nostr git-remote-nostr
log21="$sandbox/uninstall-r07-direct-bindir.log"
uninstall_hkask >"$log21" 2>&1 \
    || { cat "$log21"; fail "uninstall_hkask failed in the direct BIN_DIR control"; }
[ ! -e "$BIN_DIR/git-nostr" ] && [ ! -L "$BIN_DIR/git-nostr" ] \
    || fail "R-07 direct BIN_DIR: git-nostr survived"
[ ! -e "$BIN_DIR/git-remote-nostr" ] && [ ! -L "$BIN_DIR/git-remote-nostr" ] \
    || fail "R-07 direct BIN_DIR: git-remote-nostr survived"
[ ! -e "$BIN_DIR/.zed-kask-build-info" ] && [ ! -L "$BIN_DIR/.zed-kask-build-info" ] \
    || fail "R-07 direct BIN_DIR: manifest survived"

# --- Test 22: an install without current ownership records needs manual cleanup -
seed_installed_state
rm -f "$BIN_DIR/.zed-kask-owned-binaries"
log22="$sandbox/uninstall-no-current-ownership.log"
set +e
uninstall_hkask >"$log22" 2>&1
rc22=$?
set -e
[ "$rc22" -ne 0 ] \
    || fail "uninstall without current ownership records reported success"
[ -f "$BIN_DIR/zed-kask" ] \
    || fail "uninstall removed the unrecorded zed-kask binary"
for server in "${MCP_SERVERS[@]}"; do
    [ -f "$BIN_DIR/$server" ] \
        || fail "uninstall removed unrecorded MCP binary: $server"
done
grep -qF "manual cleanup required" "$log22" \
    || fail "unrecorded-install warning did not explain manual cleanup"

# --- Test 23: a modified binary does not match its ownership fingerprint -----
seed_installed_state
printf 'user modification\n' >> "$BIN_DIR/zed-kask"
log23="$sandbox/uninstall-modified-current-binary.log"
set +e
uninstall_hkask >"$log23" 2>&1
rc23=$?
set -e
[ "$rc23" -ne 0 ] \
    || fail "uninstall reported success after a recorded binary was modified"
[ -f "$BIN_DIR/zed-kask" ] \
    || fail "uninstall removed a binary whose fingerprint no longer matched"
[ -f "$BIN_DIR/.zed-kask-owned-binaries" ] \
    || fail "uninstall destroyed ownership evidence for a modified binary"
grep -qF "manual cleanup required" "$log23" \
    || fail "modified-binary warning did not explain manual cleanup"

# --- Test 24: a complete current ownership record permits clean uninstall ----
seed_installed_state
if ! record_installed_binaries >"$sandbox/record-current-binaries.log" 2>&1; then
    cat "$sandbox/record-current-binaries.log"
    fail "current-binary ownership recorder failed"
else
    [ -f "$BIN_DIR/.zed-kask-owned-binaries" ] \
        || fail "current-binary ownership manifest was not written"
    grep -qx 'owned_schema=1' "$BIN_DIR/.zed-kask-owned-binaries" \
        || fail "current-binary ownership schema is missing"
    grep -qF "owned_zed-kask_path=$BIN_DIR/zed-kask" "$BIN_DIR/.zed-kask-owned-binaries" \
        || fail "current-binary ownership path was not recorded"
    log24="$sandbox/uninstall-valid-current-ownership.log"
    uninstall_hkask >"$log24" 2>&1 \
        || { cat "$log24"; fail "uninstall failed with valid current ownership records"; }
    [ ! -e "$BIN_DIR/zed-kask" ] \
        || fail "validly recorded zed-kask binary survived uninstall"
    for server in "${MCP_SERVERS[@]}"; do
        [ ! -e "$BIN_DIR/$server" ] \
            || fail "validly recorded MCP binary survived uninstall: $server"
    done
    [ ! -e "$BIN_DIR/.zed-kask-owned-binaries" ] \
        || fail "current-binary ownership manifest survived a complete uninstall"
fi
install_block="$sandbox/install-binaries-block.sh"
awk '/^install_binaries\(\)/{f=1} f{print} f&&/^}/{exit}' "$install_sh" > "$install_block"
grep -q 'record_installed_binaries' "$install_block" \
    || fail "install_binaries does not invoke the current-binary ownership recorder"

# --- Test 25: manifest records cannot be injected through a newline path ----
seed_installed_state
newline_bin="$sandbox/line
break"
mkdir -p "$newline_bin"
for name in zed-kask "${MCP_SERVERS[@]}"; do
    cp "$BIN_DIR/$name" "$newline_bin/$name"
done
BIN_DIR="$newline_bin"
if record_installed_binaries >"$sandbox/record-newline-path.log" 2>&1; then
    fail "ownership recorder accepted a newline in a binary path"
fi
[ ! -e "$newline_bin/.zed-kask-owned-binaries" ] \
    || fail "ownership recorder published a manifest for a newline path"
BIN_DIR="$install_prefix/bin"

# A trailing newline must be rejected before command substitution can strip it.
seed_installed_state
trailing_bin="$sandbox/trailing"$'\n'
stripped_bin="$sandbox/trailing"
mkdir -p "$stripped_bin"
for name in zed-kask "${MCP_SERVERS[@]}"; do
    cp "$BIN_DIR/$name" "$stripped_bin/$name"
done
BIN_DIR="$trailing_bin"
if record_installed_binaries >"$sandbox/record-trailing-newline.log" 2>&1; then
    fail "ownership recorder accepted a trailing newline in BIN_DIR"
fi
[ ! -e "$stripped_bin/.zed-kask-owned-binaries" ] \
    || fail "ownership recorder published a manifest in the stripped-name decoy"
set +e
uninstall_hkask >"$sandbox/uninstall-trailing-newline.log" 2>&1
rc25_trailing=$?
set -e
[ "$rc25_trailing" -ne 0 ] \
    || fail "uninstall accepted a trailing newline in BIN_DIR"
[ -f "$stripped_bin/zed-kask" ] \
    || fail "uninstall deleted the stripped-name decoy binary"
BIN_DIR="$install_prefix/bin"

# --- Test 26: the same BIN_DIR alias round-trips through record and removal --
seed_installed_state
alias_bin="$sandbox/current-install-alias"
ln -s "$install_prefix/bin" "$alias_bin"
BIN_DIR="$alias_bin"
record_installed_binaries >"$sandbox/record-alias.log" 2>&1 \
    || { cat "$sandbox/record-alias.log"; fail "ownership recording failed through a BIN_DIR alias"; }
set +e
uninstall_hkask >"$sandbox/uninstall-alias-current.log" 2>&1
rc26=$?
set -e
[ "$rc26" -eq 0 ] \
    || fail "valid ownership records did not uninstall through the same BIN_DIR alias"
[ ! -e "$install_prefix/bin/zed-kask" ] \
    || fail "aliased uninstall preserved the validly recorded zed-kask binary"
if grep -qF "export PATH=\"$install_prefix/bin:\$PATH\"" "$fake_home/.bashrc"; then
    fail "canonical PATH export survived aliased uninstall"
fi
BIN_DIR="$install_prefix/bin"

# --- Test 27: literal path bytes survive recording and uninstall ------------
for path_name in 'back\slash' 'tab\tpath' 'regex[1]*$^' $'actual\ttab'; do
    escape_bin="$sandbox/$path_name"
    mkdir -p "$escape_bin"
    BIN_DIR="$escape_bin"
    seed_installed_state
    set +e
    uninstall_hkask >"$sandbox/uninstall-escape.log" 2>&1
    rc27=$?
    set -e
    [ "$rc27" -eq 0 ] \
        || fail "valid escaped-path ownership records did not uninstall cleanly: $path_name"
    [ ! -e "$escape_bin/zed-kask" ] \
        || fail "escaped-path zed-kask binary survived valid uninstall: $path_name"
    if grep -qF '# zed-kask' "$fake_home/.bashrc"; then
        fail "PATH marker survived uninstall for: $path_name"
    fi
    if grep -qF "export PATH=\"$escape_bin:\$PATH\"" "$fake_home/.bashrc"; then
        fail "exact PATH export survived uninstall for: $path_name"
    fi
done
BIN_DIR="$install_prefix/bin"

# A marker without its matching export is incomplete, not successful cleanup.
seed_installed_state
printf '# zed-kask\nexport PATH="/unrelated:$PATH"\n' > "$fake_home/.bashrc"
set +e
uninstall_hkask >"$sandbox/uninstall-path-no-match.log" 2>&1
rc27_no_match=$?
set -e
[ "$rc27_no_match" -ne 0 ] \
    || fail "marker without a matching PATH export reported successful uninstall"
grep -qF 'manual cleanup required' "$sandbox/uninstall-path-no-match.log" \
    || fail "marker without a matching PATH export produced no manual-cleanup warning"
grep -qF 'export PATH="/unrelated:$PATH"' "$fake_home/.bashrc" \
    || fail "unrelated PATH export was removed during no-match cleanup"
BIN_DIR="$install_prefix/bin"

# --- Test 28: replacement after the first proof is not deleted ---------------
seed_installed_state
original_owned_definition=$(declare -f kask_installed_binary_owned)
eval "${original_owned_definition/kask_installed_binary_owned/original_installed_binary_owned}"
kask_installed_binary_owned() {
    original_installed_binary_owned "$@"
    local rc=$?
    if [ "$rc" -eq 0 ] && [ "${2:-}" = "zed-kask" ]; then
        printf 'post-proof replacement\n' > "$BIN_DIR/zed-kask"
    fi
    return "$rc"
}
set +e
uninstall_hkask >"$sandbox/uninstall-post-proof-replacement.log" 2>&1
rc28=$?
set -e
[ "$rc28" -ne 0 ] \
    || fail "uninstall reported success after a post-proof replacement"
[ -f "$BIN_DIR/zed-kask" ] \
    || fail "uninstall deleted a post-proof replacement"
grep -qF 'post-proof replacement' "$BIN_DIR/zed-kask" \
    || fail "post-proof replacement content was not preserved"
grep -qF "manual cleanup required" "$sandbox/uninstall-post-proof-replacement.log" \
    || fail "post-proof replacement did not produce a manual-cleanup warning"
eval "$original_owned_definition"

# --- Test 29: malformed schema and publication failure preserve evidence -----
seed_installed_state
sed -i 's/^owned_schema=1$/owned_schema=2/' "$BIN_DIR/.zed-kask-owned-binaries"
set +e
uninstall_hkask >"$sandbox/uninstall-bad-current-schema.log" 2>&1
rc29=$?
set -e
[ "$rc29" -ne 0 ] \
    || fail "uninstall accepted an unknown current-manifest schema"
[ -f "$BIN_DIR/zed-kask" ] \
    || fail "unknown-schema uninstall removed the zed-kask binary"

seed_installed_state
cp "$BIN_DIR/.zed-kask-owned-binaries" "$sandbox/owned-manifest.before"
mv() {
    local last
    for last in "$@"; do :; done
    if [ "$last" = "$BIN_DIR/.zed-kask-owned-binaries" ]; then
        return 1
    fi
    command mv "$@"
}
if record_installed_binaries >"$sandbox/record-publication-failure.log" 2>&1; then
    fail "ownership recorder ignored an injected publication failure"
fi
unset -f mv
cmp -s "$sandbox/owned-manifest.before" "$BIN_DIR/.zed-kask-owned-binaries" \
    || fail "publication failure replaced the previous ownership manifest"
if compgen -G "$BIN_DIR/.zed-kask-owned-binaries.new.*" >/dev/null; then
    fail "publication failure left a temporary ownership manifest behind"
fi

# --- Test 30: the manifest worklist includes retired servers -----------------
seed_installed_state
retired_server="${MCP_SERVERS[0]}"
MCP_SERVERS=("${MCP_SERVERS[@]:1}")
set +e
uninstall_hkask >"$sandbox/uninstall-retired-server.log" 2>&1
rc30=$?
set -e
[ "$rc30" -eq 0 ] \
    || fail "valid manifest worklist did not uninstall with a retired server"
[ ! -e "$BIN_DIR/$retired_server" ] \
    || fail "retired server survived manifest-driven uninstall: $retired_server"

# --- Test 31A: replacement after the second proof is preserved ---------------
seed_installed_state
original_owned_definition=$(declare -f kask_installed_binary_owned)
eval "${original_owned_definition/kask_installed_binary_owned/original_installed_binary_owned}"
proof_count=0
kask_installed_binary_owned() {
    original_installed_binary_owned "$@"
    local rc=$?
    if [ "$rc" -eq 0 ] && [ "${2:-}" = "zed-kask" ]; then
        proof_count=$((proof_count + 1))
        if [ "$proof_count" -eq 2 ]; then
            printf 'second-proof replacement\n' > "$sandbox/second-proof-replacement"
            mv -f "$sandbox/second-proof-replacement" "$BIN_DIR/zed-kask"
        fi
    fi
    return "$rc"
}
set +e
uninstall_hkask >"$sandbox/uninstall-second-proof-replacement.log" 2>&1
rc31a=$?
set -e
[ "$rc31a" -ne 0 ] \
    || fail "uninstall reported success after a second-proof directory replacement"
[ -f "$BIN_DIR/zed-kask" ] \
    || fail "uninstall deleted a second-proof directory replacement"
grep -qF 'second-proof replacement' "$BIN_DIR/zed-kask" \
    || fail "second-proof replacement content was not preserved"
eval "$original_owned_definition"

# --- Test 31B: the complete worklist must pass the destination membrane ------
seed_installed_state
printf 'unrelated binary\n' > "$BIN_DIR/zed"
unrelated_hash=$(sha256sum < "$BIN_DIR/zed")
unrelated_hash=${unrelated_hash%% *}
printf 'owned_zed_path=%s\nowned_zed_sha256=%s\n' \
    "$BIN_DIR/zed" "$unrelated_hash" >> "$BIN_DIR/.zed-kask-owned-binaries"
set +e
uninstall_hkask >"$sandbox/uninstall-invalid-worklist-name.log" 2>&1
rc31b=$?
set -e
[ "$rc31b" -ne 0 ] \
    || fail "uninstall accepted a worklist name outside the destination membrane"
[ -f "$BIN_DIR/zed" ] \
    || fail "uninstall removed an unrelated worklist binary"
[ -f "$BIN_DIR/zed-kask" ] \
    || fail "worklist validation did not finish before the first removal"
grep -qF "manual cleanup required" "$sandbox/uninstall-invalid-worklist-name.log" \
    || fail "invalid worklist did not produce a manual-cleanup warning"

# --- Test 31: install modes record after publication and propagate failure ---
install_definition=$(awk '/^install_binaries\(\)/{f=1} f{print} f&&/^}/{exit}' "$install_sh")
eval "$install_definition"
workspace="$sandbox/install-mode-workspace"
mkdir -p "$workspace" "$BIN_DIR"
printf 'version = "0.42.3"\n' > "$workspace/Cargo.toml"
printf 'commit=fixture\n' > "$workspace/.zed-kask-build-info"
install_ardia_engine() { :; }
publish_ardia_runtime() { :; }
publish_binaries() {
    printf 'publish-%s\n' "$HKASK_BINARY_MODE" >> "$call_log"
}
record_installed_binaries() {
    printf 'record-%s\n' "$HKASK_BINARY_MODE" >> "$call_log"
    return "${RECORDER_RC:-0}"
}
for mode in true false; do
    export HKASK_BINARY_MODE="$mode"
    export HKASK_BINARY_DIR="$workspace"
    export HKASK_BUILD_TYPE=release
    export HKASK_SOURCE_DIR="$workspace"
    export HKASK_ARDIA_ENGINE_DIR="$sandbox/ardia-engine"
    call_log="$sandbox/install-mode-$mode.calls"
    : > "$call_log"
    RECORDER_RC=0
    set +e
    install_binaries >"$sandbox/install-mode-$mode.log" 2>&1
    rc31=$?
    set -e
    [ "$rc31" -eq 0 ] \
        || { cat "$sandbox/install-mode-$mode.log"; fail "install_binaries failed in mode $mode"; }
    actual=$(cat "$call_log")
    expected=$(printf 'publish-%s\nrecord-%s' "$mode" "$mode")
    [ "$actual" = "$expected" ] \
        || fail "wrong recording order in mode $mode: $actual"
    RECORDER_RC=42
    set +e
    install_binaries >"$sandbox/install-mode-$mode-failure.log" 2>&1
    rc31=$?
    set -e
    [ "$rc31" -eq 42 ] \
        || fail "recorder failure did not propagate in mode $mode (rc=$rc31)"
done

if [ "$errors" -gt 0 ]; then
    echo "REGRESSION: $errors uninstall path failure(s) detected." >&2
    exit 1
fi

echo "PASS: zed-kask uninstall removes zed-kask (not hkask) config/data; config removal is opt-in; --uninstall is exempt from the build-coupling guard."