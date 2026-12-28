#!/bin/bash
# Shared helpers for zed-kask install scripts.
#
# Sourced by install.sh and by the conformance gate
# (build/check-install-best-practices.sh, which exercises the corpus stage
# against a file:// fixture). Provides:
#   - log/log_success/log_warning/log_error
#   - run_cli_smoke_probe (bounded editor CLI smoke probe)
#   - MCP_SERVERS array (loaded from mcp-servers.txt — single source of truth)
#   - publish_binaries (staged, per-file-atomic binary publication)
#   - add_to_path (symlink-then-shell-config strategy)
#   - print_banner
#   - corpus bundle stage (install_corpus_bundle(s)): idempotent by run
#     identity, per-run release tags with legacy rolling-tag fallback,
#     resumable part downloads, atomic database assembly
#
# The runtime canonical registry is BUILT_IN_MCP_SERVERS in
# kask/crates/kask_bridge/src/mcp_servers/catalog.rs; mcp-servers.txt is the
# build/CI surface, verified by kask/scripts/check-mcp-servers.sh.

# Avoid double-sourcing.
if [ -n "${HKASK_INSTALL_COMMON_LOADED:-}" ]; then
    return 0 2>/dev/null
fi
HKASK_INSTALL_COMMON_LOADED=1

# Colors for output
RED='\033[0;31m'
GREEN='\033[0;32m'
YELLOW='\033[1;33m'
BLUE='\033[0;34m'
NC='\033[0m' # No Color

log()         { printf '%b %s\n' "${BLUE}[INFO]${NC}" "$1"; }
log_success() { printf '%b %s\n' "${GREEN}[SUCCESS]${NC}" "$1"; }
log_warning() { printf '%b %s\n' "${YELLOW}[WARNING]${NC}" "$1"; }
log_error()   { printf '%b %s\n' "${RED}[ERROR]${NC}" "$1" >&2; }

# Best-effort desktop refreshes stay non-fatal, but absent tools and failures
# are always visible and name the affected directory.
refresh_icon_cache() {
    local root="$1"
    [ -d "$root" ] || return 0
    if ! command -v gtk-update-icon-cache >/dev/null 2>&1; then
        log_warning "gtk-update-icon-cache not found — skipping icon cache refresh for $root"
        return 0
    fi
    if ! gtk-update-icon-cache -f "$root" 2>/dev/null; then
        log_warning "Icon cache refresh failed for $root; the desktop may keep using the stale cache"
    fi
    return 0
}

refresh_desktop_database() {
    local apps_dir="$1"
    [ -d "$apps_dir" ] || return 0
    if ! command -v update-desktop-database >/dev/null 2>&1; then
        log_warning "update-desktop-database not found — skipping desktop database refresh for $apps_dir"
        return 0
    fi
    if ! update-desktop-database "$apps_dir" 2>/dev/null; then
        log_warning "Desktop database refresh failed for $apps_dir; the desktop may keep using stale entries"
    fi
    return 0
}

# Bounded outbound transfer: curl and HTTP git fail a dead connection in
# 20s and abort a transfer below 1 KiB/s for 60s. wget's read timeout is an
# idle-peer bound, not a throughput floor. SSH gets connect and dead-peer
# keepalive bounds. Large corpus parts resume from staged bytes on the next
# run, so a stalled transfer is retried rather than hanging forever.
CURL_BOUND_ARGS=(--connect-timeout 20 --speed-time 60 --speed-limit 1024)
WGET_BOUND_ARGS=(--dns-timeout=20 --connect-timeout=20 --read-timeout=60 --tries=3 --waitretry=2)
# Consumed by install.sh after sourcing this file.
# shellcheck disable=SC2034
GIT_BOUND_ARGS=(-c http.connectTimeout=20 -c http.lowSpeedLimit=1024 -c http.lowSpeedTime=60)
# SSH keepalive detects a dead peer; it does not enforce a throughput floor.
export GIT_SSH_COMMAND="${GIT_SSH_COMMAND:-ssh} -o ConnectTimeout=20 -o ServerAliveInterval=20 -o ServerAliveCountMax=3"

CLI_SMOKE_TIMEOUT_SECONDS=15

# Run the editor's CLI probe with a hard bound, including a kill grace for a
# process that ignores SIGTERM. Callers explicitly propagate the failure because
# some invoke this helper with errexit disabled.
run_cli_smoke_probe() {
    local binary="$1" rc=0
    if ! command -v timeout >/dev/null 2>&1; then
        log_error "CLI smoke probe requires timeout (coreutils)"
        return 1
    fi
    timeout -k 5 "$CLI_SMOKE_TIMEOUT_SECONDS" "$binary" --help >/dev/null 2>&1 || rc=$?
    case "$rc" in
        0)
            log "[runtime-tested] CLI --help exited 0: $binary"
            return 0
            ;;
        124 | 137)
            # These can be the command's own exit statuses, so do not claim
            # to distinguish them from a genuine deadline expiry.
            log_error "[runtime-tested] CLI --help failed or timed out (exit $rc; limit ${CLI_SMOKE_TIMEOUT_SECONDS}s): $binary"
            return 1
            ;;
        *)
            log_error "[runtime-tested] CLI --help failed (exit $rc): $binary"
            return 1
            ;;
    esac
}

# Load MCP server binary names from the canonical list file.
# Resolves the list path relative to this script (kask/scripts/build/).
_HKASK_COMMON_DIR="$(cd "$(dirname "${BASH_SOURCE[0]:-$0}")" && pwd)"
MCP_SERVERS_LIST_FILE="${MCP_SERVERS_LIST_FILE:-$_HKASK_COMMON_DIR/mcp-servers.txt}"

if [ ! -f "$MCP_SERVERS_LIST_FILE" ]; then
    log_error "MCP server list not found: $MCP_SERVERS_LIST_FILE"
    exit 1
fi

mapfile -t MCP_SERVERS < <(grep -vE '^\s*#|^\s*$' "$MCP_SERVERS_LIST_FILE" | sed -e 's/^[[:space:]]*//' -e 's/[[:space:]]*$//')

if [ "${#MCP_SERVERS[@]}" -eq 0 ]; then
    log_error "MCP server list is empty: $MCP_SERVERS_LIST_FILE"
    exit 1
fi




# System bin path for optional symlink.
SYSTEM_BIN="/usr/local/bin"

# One pinned baseline for the Lean checker. Elan still honors each checked
# project's own lean-toolchain; this version makes first-run checks ready.
LEAN_CHECK_TOOLCHAIN='leanprover/lean4:v4.34.0'
ELAN_RELEASE_VERSION='v4.2.4'

# Provision the shared, per-user Lean version manager without changing PATH or
# the user's existing Elan default. Both source and verified-binary installs
# call this; plain cargo build does not touch the network or the user's home.
install_lean_toolchain() {
    local elan_home="${ELAN_HOME:-${HOME:?HOME is required}/.elan}"
    if [[ "$elan_home" != /* ]]; then
        log_error "ELAN_HOME must be an absolute path: $elan_home"
        return 1
    fi
    assert_not_zed_owned_path "$elan_home" "Lean toolchain installation" || return 1

    local elan_bin="$elan_home/bin/elan"
    if [ -e "$elan_bin" ] && [ ! -x "$elan_bin" ]; then
        log_error "Elan exists but is not executable: $elan_bin"
        return 1
    fi
    if [ ! -x "$elan_bin" ]; then
        local target digest
        case "$(uname -s)-$(uname -m)" in
            Linux-x86_64)
                target='x86_64-unknown-linux-gnu'
                digest='42b94d4244e8353142c456ec0e4ca6528fd898a6c604d4059f494e706e431f63'
                ;;
            Linux-aarch64)
                target='aarch64-unknown-linux-gnu'
                digest='05febd124d84ebf994b2e7479922a5650b1e950c17ae3bd1ddd776b65bb72bf9'
                ;;
            *) log_error 'Automatic Lean installation supports Linux x86_64 and aarch64'; return 1 ;;
        esac
        for tool in tar sha256sum; do
            command -v "$tool" >/dev/null 2>&1 || { log_error "Lean installation requires $tool"; return 1; }
        done
        local scratch archive listing
        scratch=$(mktemp -d) || return 1
        archive="$scratch/elan.tar.gz"
        local url="https://github.com/leanprover/elan/releases/download/${ELAN_RELEASE_VERSION}/elan-${target}.tar.gz"
        if command -v curl >/dev/null 2>&1; then
            curl "${CURL_BOUND_ARGS[@]}" -fsSL --retry 2 -o "$archive" "$url" \
                || { rm -rf "$scratch"; return 1; }
        elif command -v wget >/dev/null 2>&1; then
            wget "${WGET_BOUND_ARGS[@]}" -nv -O "$archive" "$url" || { rm -rf "$scratch"; return 1; }
        else
            log_error 'Lean installation requires curl or wget'
            rm -rf "$scratch"
            return 1
        fi
        if ! (cd "$scratch" && printf '%s  %s\n' "$digest" elan.tar.gz | sha256sum -c - >/dev/null); then
            log_error "Elan ${ELAN_RELEASE_VERSION} archive checksum mismatch"
            rm -rf "$scratch"
            return 1
        fi
        listing=$(tar -tzf "$archive") || { rm -rf "$scratch"; return 1; }
        if [ "$listing" != 'elan-init' ]; then
            log_error 'Elan archive contains unexpected entries'
            rm -rf "$scratch"
            return 1
        fi
        tar -xzf "$archive" -C "$scratch" --no-same-owner --no-same-permissions elan-init || { rm -rf "$scratch"; return 1; }
        chmod 700 "$scratch/elan-init"
        log "Installing verified Elan ${ELAN_RELEASE_VERSION} into $elan_home..."
        if ! ELAN_HOME="$elan_home" "$scratch/elan-init" -y --no-modify-path --default-toolchain none; then
            rm -rf "$scratch"
            return 1
        fi
        rm -rf "$scratch"
        [ -x "$elan_bin" ] || { log_error "Elan installer did not create $elan_bin"; return 1; }
    fi

    log "Installing Lean ${LEAN_CHECK_TOOLCHAIN} (cached on subsequent runs)..."
    ELAN_HOME="$elan_home" "$elan_bin" toolchain install "$LEAN_CHECK_TOOLCHAIN" || return 1
    local expected="${LEAN_CHECK_TOOLCHAIN#leanprover/lean4:v}" version
    version=$(ELAN_HOME="$elan_home" "$elan_bin" run "$LEAN_CHECK_TOOLCHAIN" lean --version) || return 1
    case "$version" in
        "Lean (version $expected,"*) ;;
        *) log_error "Expected Lean $expected but Elan returned: $version"; return 1 ;;
    esac
    ELAN_HOME="$elan_home" "$elan_bin" run "$LEAN_CHECK_TOOLCHAIN" lake --version || return 1
    log_success "Lean/Lake ready at $elan_home/bin (project pins remain authoritative)"
}

# Reject every destination owned by upstream Zed. This is the installer
# membrane: zed-kask may coexist with Zed, but may never write into Zed's app,
# data, config, launcher, or command paths. `readlink -m` resolves existing
# symlinks and canonicalizes nonexistent leaf paths without creating them.
assert_not_zed_owned_path() {
    local requested_path="$1"
    local operation="${2:-write}"
    if [ -z "${HOME:-}" ]; then
        log_error "$operation refused: HOME is not set"
        return 1
    fi

    local canonical_path canonical_home
    local canonical_data_home canonical_config_home canonical_cache_home canonical_state_home
    canonical_path=$(readlink -m -- "$requested_path") || return 1
    canonical_home=$(readlink -m -- "$HOME") || return 1
    canonical_data_home=$(readlink -m -- "${XDG_DATA_HOME:-$canonical_home/.local/share}") || return 1
    canonical_config_home=$(readlink -m -- "${XDG_CONFIG_HOME:-$canonical_home/.config}") || return 1
    canonical_cache_home=$(readlink -m -- "${XDG_CACHE_HOME:-$canonical_home/.cache}") || return 1
    canonical_state_home=$(readlink -m -- "${XDG_STATE_HOME:-$canonical_home/.local/state}") || return 1

    case "$canonical_path" in
        "$canonical_home/.local/zed.app"|"$canonical_home/.local/zed.app"/*|\
        "$canonical_home/.local"/zed-*.app|"$canonical_home/.local"/zed-*.app/*|\
        "$canonical_home/.local/bin/zed"|\
        "$canonical_data_home/zed"|"$canonical_data_home/zed"/*|\
        "$canonical_config_home/zed"|"$canonical_config_home/zed"/*|\
        "$canonical_cache_home/zed"|"$canonical_cache_home/zed"/*|\
        "$canonical_state_home/zed"|"$canonical_state_home/zed"/*|\
        "$canonical_data_home/applications/dev.zed.Zed.desktop"|\
        "$canonical_data_home/applications/dev.zed.Zed-"*.desktop)
            log_error "$operation refused: destination is owned by upstream Zed: $canonical_path"
            return 1
            ;;
    esac
}

# Recursive deletion requires both the Zed membrane and a bounded target.
# An explicit custom HKASK_DATA_DIR plus HKASK_REMOVE_CONFIG=true is the
# operator's authorization for that custom root; root, HOME, CWD, and their
# ancestors are never safe targets.
assert_safe_recursive_delete() {
    local requested_path="$1" operation="${2:-recursive deletion}"
    local canonical_path canonical_home canonical_cwd
    assert_not_zed_owned_path "$requested_path" "$operation" || return 1
    canonical_path=$(readlink -m -- "$requested_path") || return 1
    canonical_home=$(readlink -m -- "$HOME") || return 1
    canonical_cwd=$(readlink -m -- .) || return 1

    if [ "$canonical_path" = "/" ] || [ "$canonical_path" = "$canonical_home" ] \
        || [ "$canonical_path" = "$canonical_cwd" ]; then
        log_error "$operation refused: recursive deletion target is too broad: $canonical_path"
        return 1
    fi
    case "$canonical_home" in
        "$canonical_path"/*)
            log_error "$operation refused: recursive deletion target contains HOME and is too broad: $canonical_path"
            return 1
            ;;
    esac
    case "$canonical_cwd" in
        "$canonical_path"/*)
            log_error "$operation refused: recursive deletion target contains CWD and is too broad: $canonical_path"
            return 1
            ;;
    esac
}

assert_kask_binary_destination() {
    local destination="$1"
    assert_not_zed_owned_path "$destination" "binary write" || return 1

    case "$(basename "$destination")" in
        zed-kask|hkask-mcp-*)
            ;;
        *)
            log_error "binary write refused: destination name is not zed-kask-owned: $destination"
            return 1
            ;;
    esac
}

# assert_not_zed_contaminated_env — refuse to build or install zed-kask when
# the environment is contaminated by the upstream Zed editor. zed-kask must be
# built and installed from a clean shell; a build run inside the upstream
# Zed's integrated terminal inherits Zed's LD_LIBRARY_PATH (pointing at its
# bundled-lib dir, e.g. the Flatpak Zed's files/lib) and produces a binary
# coupled to upstream Zed's libraries — exactly the collision zed-kask exists
# to avoid. The same contamination can make desktop tools load Zed's mismatched
# libraries; the cache-refresh helpers surface any resulting failure.
#
# This is the environmental counterpart of assert_not_zed_owned_path: that
# guards *paths* from colliding with upstream Zed; this guards the *build
# and install environment* from being coupled to upstream Zed. zed-kask's own
# binary is named "zed-kask" (see crates/zed/Cargo.toml [[bin]] name), so
# detecting an ancestor named "zed-editor" unambiguously identifies upstream
# Zed, never zed-kask itself.
#
# Detection: (1) LD_LIBRARY_PATH pointing at an upstream Zed bundled-lib
# dir (Flatpak Zed or an app bundle), or (2) an ancestor process is the
# upstream Zed editor (comm "zed-editor") — i.e. the script is running inside
# Zed's integrated terminal. Hard-fails so the operator runs from a clean
# shell (Ptyxis / a plain terminal / the app launcher), not upstream Zed's
# terminal.
assert_not_zed_contaminated_env() {
    local operation="${1:-build}"

    # (1) LD_LIBRARY_PATH poisoned by upstream Zed's bundled libraries.
    if [ -n "${LD_LIBRARY_PATH:-}" ]; then
        case "$LD_LIBRARY_PATH" in
            *flatpak/app/dev.zed*|*/dev.zed.Zed*/files/lib*)
                log_error "$operation refused: LD_LIBRARY_PATH is contaminated by the upstream Zed editor:"
                log_error "    $LD_LIBRARY_PATH"
                log_error "A build/install run here would couple zed-kask to upstream Zed's libraries."
                log_error "Run from a clean shell (Ptyxis / a plain terminal / the app launcher),"
                log_error "NOT from inside the upstream Zed (or Flatpak Zed) integrated terminal."
                return 1
                ;;
        esac
    fi

    # (2) Running inside the upstream Zed editor's integrated terminal. Walk
    # ancestors; an ancestor named "zed-editor" is upstream Zed. zed-kask's own
    # binary is "zed-kask", so this never false-positives on zed-kask itself.
    local pid=$$ depth=0
    while [ -n "${pid:-}" ] && [ "$pid" != "0" ] && [ "$pid" != "1" ] && [ "$depth" -lt 12 ]; do
        local comm=""
        comm=$(ps -o comm= -p "$pid" 2>/dev/null | tr -d '[:space:]') || comm=""
        if [ "$comm" = "zed-editor" ]; then
            log_error "$operation refused: running inside the upstream Zed editor (ancestor pid $pid is 'zed-editor')."
            log_error "Building or installing zed-kask from inside Zed's integrated terminal couples it to upstream Zed."
            log_error "Run from a clean shell (Ptyxis / a plain terminal / the app launcher), not inside Zed."
            return 1
        fi
        pid=$(ps -o ppid= -p "$pid" 2>/dev/null | tr -d '[:space:]') || pid=""
        depth=$((depth + 1))
    done

    return 0
}

# strip_jsonc_comments — strip JSONC comments from a file and emit clean JSON
# on stdout.
#
# Zed writes settings.json as JSONC (// line comments and /* */ block comments).
# jq is strict JSON, so comments must be removed before jq parses the file.
#
# Approach: a single awk pass that walks the input line-by-line, tracking
# whether the current position is inside a double-quoted string, and strips
# // line comments and /* */ block comments only when outside a string. This
# preserves // inside string values (e.g. "https://example.com"). Escaped
# quotes (\\") and escaped backslashes (\\\\) are handled so a string-internal
# escaped quote does not flip the string-state tracker.
#
# Mirrors the behavior of the deleted kask/scripts/build/jsonc_load.py
# _strip_comments helper (string-aware, block comments spanning newlines are
# replaced with a newline so downstream line numbers stay meaningful). Does
# NOT strip trailing commas — jq 1.6+ rejects them, but Zed's settings.json
# files in this tree do not use trailing commas; if that changes, add a second
# sed pass for ,] and ,} outside strings.
#
# Args: $1 = path to the JSONC file. Emits stripped JSON to stdout.
strip_jsonc_comments() {
    local file="$1"
    if [ ! -f "$file" ]; then
        log_error "strip_jsonc_comments: file not found: $file"
        return 1
    fi
    awk '
        BEGIN { in_string = 0; out = "" }
        {
            line = $0
            n = length(line)
            i = 1
            while (i <= n) {
                ch = substr(line, i, 1)
                if (in_string) {
                    out = out ch
                    if (ch == "\\" && i < n) {
                        # Preserve the escaped character verbatim (handles \", \\, etc.).
                        out = out substr(line, i + 1, 1)
                        i += 2
                        continue
                    }
                    if (ch == "\"") in_string = 0
                    i++
                    continue
                }
                # Not in a string.
                if (ch == "\"") {
                    in_string = 1
                    out = out ch
                    i++
                    continue
                }
                if (ch == "/" && i < n) {
                    nxt = substr(line, i + 1, 1)
                    if (nxt == "/") {
                        # Line comment: skip rest of line (do not consume the newline).
                        i = n + 1
                        continue
                    }
                    if (nxt == "*") {
                        # Block comment: skip to */. May span multiple lines.
                        # Find closing */ on this line first.
                        rest = substr(line, i + 2)
                        pos = index(rest, "*/")
                        if (pos > 0) {
                            # Single-line block comment.
                            i = i + 2 + pos + 1
                            continue
                        } else {
                            # Multi-line block comment: consume lines until */ found.
                            i = n + 1
                            in_block = 1
                            while (in_block) {
                                if ((getline line) <= 0) {
                                    # EOF inside block comment — unterminated.
                                    print "strip_jsonc_comments: unterminated block comment" > "/dev/stderr"
                                    exit 1
                                }
                                n = length(line)
                                pos = index(line, "*/")
                                if (pos > 0) {
                                    # Resume after */ on this line.
                                    i = pos + 2
                                    in_block = 0
                                    break
                                }
                                # Whole line consumed by block comment.
                                line = ""
                                n = 0
                                i = 1
                            }
                            # Emit a newline so downstream line numbers stay sane
                            # (matches jsonc_load.py behavior for multi-line blocks).
                            out = out "\n"
                            continue
                        }
                    }
                }
                out = out ch
                i++
            }
            print out
            out = ""
        }
    ' "$file"
}

# publish_binaries — stage, prepare, and atomically replace the zed-kask and
# hkask-mcp-* binaries in BIN_DIR.
#
# Replaces the former delete-first sequence (prepare_install_dir unlinked the
# working installation BEFORE install_binary verified the replacements
# existed — any failure after deletion removed a working install). The
# publication order is: preflight the complete inventory → stage every
# replacement as <name>.new inside BIN_DIR (same filesystem) → chmod/strip
# with truthful status → atomic rename onto the final name → sweep stale
# hkask-mcp-* binaries that are no longer in the inventory (the genuine
# purpose of the former prepare_install_dir: servers renamed or removed
# between releases must not linger).
#
# Each existing binary is snapshotted as a same-filesystem hard link
# (<name>.prev) before the rename loop so a mid-loop rename failure rolls back
# every already-moved binary to its exact prior inode (preserving running
# processes and avoiding a mixed version set unless rollback itself fails).
# A failure BEFORE the renames leaves the working installation fully intact.
# Running processes keep their inode across the rename (no ETXTBSY — the
# failure mode of a direct cp onto a live binary); they pick up the new binary
# on next launch.
#
# Strip policy is the caller's ($3): release builds strip (binary size);
# release-fast keeps the full debug symbols its profile promises (debugger
# workflows — stripping at install would silently break that contract);
# both install-time profiles (release-fast and release-mcp) split their
# DWARF into .dwo sidecars (split-debuginfo = "unpacked"), so the linked
# binaries stay small in every install mode. A
# strip failure is non-fatal but VISIBLE: log_warning names the binary and
# strip's own error; the success line prints only on success (the former
# `strip ... || true` + unconditional message reported failed strips as
# done).
#
# Args: $1 = source dir of the zed-kask binary (target/release or
#       target/release-fast), $2 = source dir of the MCP server binaries
#       (target/release-mcp), $3 = "true" to strip, "false" to keep
#       symbols. Expects BIN_DIR and MCP_SERVERS to be set by the caller.
publish_binaries() {
    local zed_src_dir="$1" mcp_src_dir="$2" do_strip="$3"
    local symbol_note="${4:-Keeping debug symbols (release-fast build — debugger workflows)}"
    if [ -z "${BIN_DIR:-}" ]; then
        log_error "publish_binaries: BIN_DIR is not set"
        return 1
    fi
    if [ "${#MCP_SERVERS[@]}" -eq 0 ]; then
        log_error "publish_binaries: MCP_SERVERS is empty"
        return 1
    fi

    assert_not_zed_owned_path "$BIN_DIR" "binary publication" || return 1

    local inventory=("zed-kask" "${MCP_SERVERS[@]}")

    # Preflight the complete inventory BEFORE touching anything in BIN_DIR —
    # a missing built binary must leave the working installation untouched.
    local name src
    for name in "${inventory[@]}"; do
        if [ "$name" = "zed-kask" ]; then
            src="$zed_src_dir/$name"
        else
            src="$mcp_src_dir/$name"
        fi
        if [ ! -x "$src" ]; then
            log_error "Built binary not found or not executable: $src"
            return 1
        fi
    done

    log "Publishing zed-kask + ${#MCP_SERVERS[@]} MCP server(s) to $BIN_DIR (staged, atomic)..."
    mkdir -p "$BIN_DIR"

    # Stage every replacement as <name>.new in BIN_DIR (same filesystem, so
    # the final rename is atomic). The destination membrane is asserted on
    # the FINAL name — a staged "zed-kask.new" basename would not match the
    # zed-kask|hkask-mcp-* destination pattern. cp overwrites any <name>.new
    # left behind by a previous run killed mid-publication, so staging
    # self-heals.
    for name in "${inventory[@]}"; do
        if [ "$name" = "zed-kask" ]; then
            src="$zed_src_dir/$name"
        else
            src="$mcp_src_dir/$name"
        fi
        assert_kask_binary_destination "$BIN_DIR/$name" \
            || { publish_cleanup "${inventory[@]}"; return 1; }
        if ! cp "$src" "$BIN_DIR/$name.new"; then
            log_error "Failed to stage $name into $BIN_DIR"
            publish_cleanup "${inventory[@]}"
            return 1
        fi
        chmod +x "$BIN_DIR/$name.new"
    done

    # Prepare symbols while everything is still staged. Truthful status: the
    # success line prints only on success; a failure is a warning naming the
    # binary and strip's own error — never a false "Stripped" message.
    if [ "$do_strip" = "true" ]; then
        if command -v strip >/dev/null 2>&1; then
            local strip_err
            for name in "${inventory[@]}"; do
                if strip_err=$(strip "$BIN_DIR/$name.new" 2>&1); then
                    log "Stripped debug symbols from $name"
                else
                    log_warning "strip failed on $name — publishing it unstripped: $strip_err"
                fi
            done
        else
            log_warning "strip not found on PATH — publishing unstripped binaries"
        fi
    else
        log "$symbol_note"
    fi

    # Snapshot existing binaries as same-filesystem hard links (<name>.prev) so
    # a mid-loop rename failure can roll back to the exact prior inodes without
    # disturbing running processes or leaving a mixed version set (PR-H12).
    local backed_up=()
    local prev
    for name in "${inventory[@]}"; do
        rm -f "$BIN_DIR/$name.prev"
        if [ -e "$BIN_DIR/$name" ]; then
            if ! ln -f "$BIN_DIR/$name" "$BIN_DIR/$name.prev"; then
                log_error "Failed to snapshot prior binary $name before publication"
                if [ "${#backed_up[@]}" -gt 0 ]; then
                    for prev in "${backed_up[@]}"; do
                        rm -f "$BIN_DIR/$prev.prev"
                    done
                fi
                publish_cleanup "${inventory[@]}"
                return 1
            fi
            backed_up+=("$name")
        fi
    done

    # Atomic rename per file (mv within one filesystem is rename(2)) with
    # immediate rollback on the first failure.
    local moved_names=()
    local publish_failed=false
    for name in "${inventory[@]}"; do
        if mv "$BIN_DIR/$name.new" "$BIN_DIR/$name"; then
            moved_names+=("$name")
        else
            log_error "Failed to publish $name (rename failed in $BIN_DIR)"
            publish_failed=true
            break
        fi
    done
    if [ "$publish_failed" = "true" ]; then
        local rollback_errors=0
        if [ "${#moved_names[@]}" -gt 0 ]; then
            for prev in "${moved_names[@]}"; do
                if [ -e "$BIN_DIR/$prev.prev" ]; then
                    if ! mv -f "$BIN_DIR/$prev.prev" "$BIN_DIR/$prev"; then
                        log_error "Rollback failed for $prev"
                        rollback_errors=$((rollback_errors + 1))
                    fi
                else
                    rm -f "$BIN_DIR/$prev"
                fi
            done
        fi
        for name in "${inventory[@]}"; do
            rm -f "$BIN_DIR/$name.prev"
        done
        publish_cleanup "${inventory[@]}"
        if [ "$rollback_errors" -eq 0 ]; then
            log_error "Publication aborted after ${#moved_names[@]}/${#inventory[@]} binaries — rolled back cleanly to previous installation"
        else
            log_error "Publication aborted and rollback hit $rollback_errors error(s) — $BIN_DIR may hold a mixed version set; re-run the installer"
        fi
        return 1
    fi
    for name in "${inventory[@]}"; do
        rm -f "$BIN_DIR/$name.prev"
    done

    # Stale sweep — only after a fully successful publish, and never touching
    # current inventory names. Also removes <name>.new orphans of NON-inventory
    # servers left by a killed prior run — current-inventory .new files cannot
    # exist here (every staged file was renamed above), so no skip is needed.
    # Glob + guard instead of find: portable and safe when BIN_DIR holds no
    # hkask-mcp-* files.
    local stale is_current removed=0
    for stale in "$BIN_DIR"/hkask-mcp-*; do
        [ -f "$stale" ] || continue
        is_current=false
        for name in "${MCP_SERVERS[@]}"; do
            if [ "$stale" = "$BIN_DIR/$name" ]; then
                is_current=true
                break
            fi
        done
        if [ "$is_current" = "true" ]; then
            continue
        fi
        assert_kask_binary_destination "$stale" || return 1
        rm -f "$stale"
        log "Removed stale MCP server binary: $(basename "$stale")"
        removed=$((removed + 1))
    done

    log_success "Published zed-kask + ${#MCP_SERVERS[@]} MCP server(s) to $BIN_DIR (stale swept: $removed)"
    return 0
}

# publish_cleanup — remove the staged <name>.new files of a publication
# inventory. Idempotent; also removes the partial file a failed cp can leave
# behind. Expects BIN_DIR to be set by the caller.
publish_cleanup() {
    local name
    for name in "$@"; do
        rm -f "$BIN_DIR/$name.new"
    done
}

# add_to_path — make BIN_DIR reachable from the user's shell.
#
# Strategy 1: symlink $SYSTEM_BIN/zed-kask to its BIN_DIR counterpart
# (already in PATH on all Linux/macOS). Tries without sudo first, then with
# sudo.
#
# Strategy 2: append `export PATH="$BIN_DIR:$PATH"` to the user's shell config
# files (.profile + shell-specific rc). Idempotent — skips if the marker is
# already present.
#
# Args: expects BIN_DIR to be set by the caller.
add_to_path() {
    if [ -z "${BIN_DIR:-}" ]; then
        log_error "add_to_path: BIN_DIR is not set"
        return 1
    fi

    assert_not_zed_owned_path "$BIN_DIR" "PATH setup" || return 1
    assert_kask_binary_destination "$BIN_DIR/zed-kask" || return 1
    assert_kask_binary_destination "$SYSTEM_BIN/zed-kask" || return 1

    # Strategy 1: symlink into /usr/local/bin. A system install (flag or
    # environment) always attempts it (using sudo when needed). A per-user install
    # only takes this path when the system bin is already writable — it must
    # never prompt for sudo during a curl|bash install. Custom --install-dir
    # prefixes never touch the system PATH.
    local made_symlink=false
    local system_install="${HKASK_SYSTEM_INSTALL:-false}"
    if [ "$system_install" = "true" ] && [ -w "$SYSTEM_BIN" ]; then
        if ln -sf "$BIN_DIR/zed-kask" "$SYSTEM_BIN/zed-kask" 2>/dev/null; then
            log_success "zed-kask linked into $SYSTEM_BIN (system PATH)"
            made_symlink=true
        fi
    elif [ "$system_install" = "false" ] && [ -w "$SYSTEM_BIN" ] \
        && [ "$BIN_DIR" = "${HOME}/.local/bin" ]; then
        if ln -sf "$BIN_DIR/zed-kask" "$SYSTEM_BIN/zed-kask" 2>/dev/null; then
            log_success "zed-kask linked into $SYSTEM_BIN (system PATH)"
            made_symlink=true
        fi
    fi
    if [ "$system_install" = "true" ] && [ "$made_symlink" = false ] \
        && command -v sudo >/dev/null 2>&1; then
        if sudo ln -sf "$BIN_DIR/zed-kask" "$SYSTEM_BIN/zed-kask" 2>/dev/null; then
            log_success "zed-kask linked into $SYSTEM_BIN (system PATH, via sudo)"
            made_symlink=true
        fi
    fi
    if [ "$made_symlink" = false ]; then
        log "No write access to $SYSTEM_BIN — configuring PATH in shell config"
    fi

    # Strategy 2: add BIN_DIR to PATH via shell config files.
    # Detect the user's login shell from $SHELL (set by login(1)).
    local user_shell
    user_shell=$(basename "${SHELL:-/bin/bash}")

    # .profile is sourced by bash/zsh/sh login shells (ssh, systemd, tty login).
    local configs=("$HOME/.profile")
    case "$user_shell" in
        zsh)
            configs+=("$HOME/.zshrc" "$HOME/.zprofile")
            ;;
        bash|sh)
            configs+=("$HOME/.bashrc")
            ;;
        *)
            # Unknown shell — add bashrc as best-effort fallback.
            configs+=("$HOME/.bashrc")
            ;;
    esac

    # Check if BIN_DIR is already on PATH for this process.
    local needs_local_path=false
    if [[ ":$PATH:" != *":$BIN_DIR:"* ]]; then
        needs_local_path=true
    fi

    local added=false
    if [ "$needs_local_path" = true ]; then
        for cfg in "${configs[@]}"; do
            if ! grep -qF '# zed-kask' "$cfg" 2>/dev/null; then
                {
                    echo ""
                    echo "# zed-kask"
                    echo "export PATH=\"$BIN_DIR:\$PATH\""
                } >> "$cfg"
                log "Added PATH entry to $cfg"
                added=true
            fi
        done
    fi

    if [ "$added" = true ]; then
        log_success "PATH configured in shell profile(s)"
        log "Restart your shell or run: source ~/.profile"
    elif [ "$made_symlink" = false ] && [ "$needs_local_path" = true ]; then
        log_warning "Could not add $BIN_DIR to PATH automatically"
        log "Please add this line to your shell config:"
        log "  export PATH=\"$BIN_DIR:\$PATH\""
    fi
}

# remove_mcp_server_settings — remove kask-managed context_servers entries
# from settings.json. Preserves user-added entries and other installations.
#
# Matches the command's canonical parent directory and the hkask-mcp-* basename
# so a shared settings file does not lose another installation's entries.
remove_mcp_server_settings() {
    local config_dir
    if [ -n "${XDG_CONFIG_HOME:-}" ]; then
        config_dir="$XDG_CONFIG_HOME/zed-kask"
    elif [ -n "${HOME:-}" ]; then
        config_dir="$HOME/.config/zed-kask"
    else
        return 0
    fi
    assert_not_zed_owned_path "$config_dir" "settings removal" || return 1
    local settings_file="$config_dir/settings.json"
    if [ ! -f "$settings_file" ]; then
        return 0
    fi
    # jq is required to clean the context_servers entries. A missing jq must
    # NOT block uninstall (the binaries are still removed) — the skipped
    # cleanup is surfaced loudly instead of passing silently.
    command -v jq >/dev/null 2>&1 || {
        log_warning "jq not found on PATH — cannot clean kask MCP entries from $settings_file (binaries are still removed)"
        return 0
    }

    # Remove entries whose canonical command parent is BIN_DIR and whose
    # basename matches hkask-mcp-*. jq is strict JSON, so strip JSONC comments
    # first (Zed writes settings.json as JSONC). jq is required (checked above).
    local stripped
    if ! stripped=$(strip_jsonc_comments "$settings_file"); then
        log_warning "Could not parse $settings_file; leaving kask MCP entries in place"
        return 0
    fi
    # D7-3: settings.json may be a symlink into a dotfiles repo. `mv` over
    # the link would replace the link itself with a regular file, destroying
    # the user's layout. Resolve the target and replace that instead.
    local settings_target="$settings_file"
    if [ -L "$settings_file" ]; then
        settings_target=$(readlink -f "$settings_file" 2>/dev/null || printf '%s' "$settings_file")
    fi

    # Canonical parent equality covers symlink, `..`, and repeated-slash
    # aliases without treating a nested installation as its parent.
    local bin_dir canonical_bin_dir
    bin_dir="${BIN_DIR%/}"
    if ! canonical_bin_dir=$(kask_canonical_recordable_path "$bin_dir" 2>/dev/null); then
        log_warning "Could not resolve BIN_DIR; leaving kask MCP entries in place"
        return 0
    fi
    local commands_tmp
    if ! commands_tmp=$(mktemp); then
        log_warning "Could not create a settings enumeration file; leaving settings unchanged"
        return 0
    fi
    if ! jq -j -r '.context_servers[]? | .command? | strings | . + "\u0000"' \
        <<< "$stripped" > "$commands_tmp" 2>/dev/null; then
        rm -f "$commands_tmp"
        log_warning "Could not enumerate kask MCP commands; leaving settings unchanged"
        return 0
    fi

    local command command_parent canonical_parent failed_command=""
    local -a remove_commands=()
    while IFS= read -r -d '' command; do
        case "${command##*/}" in
            hkask-mcp-*) ;;
            *) continue ;;
        esac
        command_parent="${command%/*}"
        if [ "$command_parent" = "$command" ]; then
            continue
        fi
        case "$command_parent" in
            /*) ;;
            *) continue ;;
        esac
        if ! canonical_parent=$(readlink -m -- "$command_parent" 2>/dev/null); then
            failed_command="$command"
            break
        fi
        if [ "$canonical_parent" = "$canonical_bin_dir" ]; then
            remove_commands+=("$command")
        fi
    done < "$commands_tmp"
    rm -f "$commands_tmp"
    if [ -n "$failed_command" ]; then
        log_warning "Could not resolve command parent for '$failed_command'; leaving all kask MCP entries unchanged"
        return 0
    fi

    local remove_commands_json
    if ! remove_commands_json=$(jq -n --args '$ARGS.positional' "${remove_commands[@]}"); then
        log_warning "Could not encode kask MCP cleanup candidates; leaving settings unchanged"
        return 0
    fi
    local tmp
    if ! tmp=$(mktemp); then
        log_warning "Could not create temporary settings file; leaving kask MCP entries in place"
        return 0
    fi
    if jq --argjson remove_commands "$remove_commands_json" \
        '.context_servers |= with_entries(select(
            (.value.command as $command |
             ($remove_commands | index($command))) == null))' \
        <<< "$stripped" > "$tmp" 2>/dev/null; then
        mv "$tmp" "$settings_target"
        log "Cleaned kask MCP entries from $settings_file"
    else
        rm -f "$tmp"
        log_warning "Could not clean kask MCP entries from $settings_file (jq parse failed)"
    fi
}

# Accept only a direct, already-canonical parent. Symlinked and .. parents
# fail closed for manifest cleanup rather than being treated as aliases.
kask_manifest_direct_parent() {
    local root="${1%/}" path="$2" parent canonical_root canonical_parent
    [ -n "$root" ] || root='/'
    parent=$(dirname -- "$path") || return 1
    [ "$parent" = "$root" ] || return 1
    canonical_root=$(readlink -m -- "$root") || return 1
    canonical_parent=$(readlink -m -- "$parent") || return 1
    [ "$canonical_root" = "$root" ] && [ "$canonical_parent" = "$parent" ]
}

# Manifest ownership is local-installer evidence, not cryptographic
# attestation. The manifest must be a regular non-symlink file in canonical
# BIN_DIR, owned by the current UID and not group/other-writable. Same-UID
# forgery and check/remove races remain residual local-installer risks.
kask_manifest_metadata_valid() {
    local manifest="$1" bin_root="$2" manifest_canonical
    local stat_line manifest_uid manifest_mode current_uid
    [ -n "$bin_root" ] || return 1
    kask_manifest_direct_parent "$bin_root" "$manifest" || return 1
    [ -f "$manifest" ] && [ ! -L "$manifest" ] || return 1
    manifest_canonical=$(readlink -m -- "$manifest") || return 1
    [ "$manifest_canonical" = "$manifest" ] || return 1

    if ! stat_line=$(stat -c '%u %f' -- "$manifest" 2>/dev/null); then
        return 1
    fi
    manifest_uid=${stat_line%% *}
    manifest_mode=${stat_line##* }
    current_uid=$(id -u) || return 1
    case "$manifest_uid" in ''|*[!0-9]*) return 1 ;; esac
    case "$manifest_mode" in ''|*[!0-9A-Fa-f]*) return 1 ;; esac
    case "$current_uid" in ''|*[!0-9]*) return 1 ;; esac
    [ "$manifest_uid" = "$current_uid" ] || return 1
    if (( (16#$manifest_mode & 8#22) != 0 )); then
        return 1
    fi
}

# Require an exact canonical-path and SHA-256 pair for one file. Missing,
# duplicate, malformed, or mismatched evidence fails closed.
kask_manifest_file_owned() {
    local file="$1" root="$2" manifest="$3" key_prefix="$4"
    local bin_root canonical_path manifest_hash actual_hash
    [ -n "$root" ] || return 1
    [ -f "$file" ] && [ ! -L "$file" ] || return 1
    kask_manifest_direct_parent "$root" "$file" || return 1
    canonical_path=$(kask_canonical_recordable_path "$file") || return 1
    [ "$canonical_path" = "$file" ] || return 1

    bin_root=$(kask_canonical_recordable_path "$BIN_DIR") || return 1
    kask_manifest_metadata_valid "$manifest" "$bin_root" || return 1
    # awk -v interprets backslash escapes; ENVIRON preserves literal paths.
    if ! manifest_hash=$(KASK_EXPECTED_PATH="$canonical_path" awk -F= \
        -v path_key="${key_prefix}_path" \
        -v hash_key="${key_prefix}_sha256" '
        BEGIN { path_match = 1; hash_valid = 1; expected_path = ENVIRON["KASK_EXPECTED_PATH"] }
        $1 == path_key {
            path_count++
            if (substr($0, index($0, "=") + 1) != expected_path) path_match = 0
        }
        $1 == hash_key {
            hash_count++
            hash = substr($0, index($0, "=") + 1)
            if (length(hash) != 64 || hash !~ /^[0-9A-Fa-f]+$/) hash_valid = 0
        }
        END {
            if (path_count != 1 || hash_count != 1 || !path_match || !hash_valid) exit 1
            print tolower(hash)
        }
    ' "$manifest"); then
        return 1
    fi
    if ! actual_hash=$(sha256sum < "$file"); then
        return 1
    fi
    actual_hash=${actual_hash%% *}
    [ "$manifest_hash" = "$actual_hash" ]
}

# Retired Go helpers keep their independent build-metadata check in addition
# to the shared manifest proof. Current installs never fabricate these entries.
kask_legacy_go_helper_owned() {
    local file="$1" tool="$2" root="$3"
    local bin_root manifest key_prefix build_info
    case "$tool" in
        git-nostr) key_prefix='legacy_go_git_nostr' ;;
        git-remote-nostr) key_prefix='legacy_go_git_remote_nostr' ;;
        *) return 1 ;;
    esac
    bin_root=$(kask_canonical_recordable_path "$BIN_DIR") || return 1
    manifest="$bin_root/.zed-kask-build-info"
    kask_manifest_file_owned "$file" "$root" "$manifest" "$key_prefix" || return 1

    if ! build_info=$(go version -m "$file" 2>/dev/null); then
        return 1
    fi
    awk -v expected_path="git-nostr.dev/cmd/$tool" \
        -v expected_revision='v0.0.0-20261210143758-30c761c46e60' '
        $1 == "path" && $2 == expected_path { path_ok = 1 }
        $1 == "mod" && $2 == "git-nostr.dev" && $3 == expected_revision { mod_ok = 1 }
        END { exit !(path_ok && mod_ok) }
    ' <<<"$build_info"
}

kask_recordable_binary_path() {
    case "$1" in ''|*$'\n'*|*$'\r'*) return 1 ;; esac
}

# Validate raw path bytes before command substitution can strip trailing CR/LF.
kask_canonical_recordable_path() {
    kask_recordable_binary_path "$1" || return 1
    readlink -m -- "$1"
}

# Record the complete current editor+MCP inventory separately from build
# provenance and retired-helper evidence. A partial inventory or an unverified
# existing manifest aborts before the new manifest replaces the old one.
record_installed_binaries() {
    local bin_root manifest tmp name file canonical hash
    local inventory=("zed-kask" "${MCP_SERVERS[@]}")
    if [ -z "${BIN_DIR:-}" ]; then
        log_error "record_installed_binaries: BIN_DIR is not set"
        return 1
    fi
    if [ "${#MCP_SERVERS[@]}" -eq 0 ]; then
        log_error "record_installed_binaries: MCP_SERVERS is empty"
        return 1
    fi
    assert_not_zed_owned_path "$BIN_DIR" "ownership recording" || return 1
    if ! bin_root=$(kask_canonical_recordable_path "$BIN_DIR"); then
        log_error "Could not resolve binary directory for ownership recording: $BIN_DIR"
        return 1
    fi
    manifest="$bin_root/.zed-kask-owned-binaries"
    if [ -e "$manifest" ] || [ -L "$manifest" ]; then
        if ! kask_manifest_metadata_valid "$manifest" "$bin_root"; then
            log_error "Refusing to replace unverified ownership manifest: $manifest"
            return 1
        fi
    fi

    # Preflight every name and file before creating the replacement manifest.
    for name in "${inventory[@]}"; do
        case "$name" in
            ''|*[!a-z0-9-]*)
                log_error "Unsafe binary name for ownership recording: $name"
                return 1
                ;;
        esac
        file="$bin_root/$name"
        if [ ! -f "$file" ] || [ -L "$file" ]; then
            log_error "Cannot record ownership for missing or non-regular binary: $file"
            return 1
        fi
        if ! canonical=$(kask_canonical_recordable_path "$file") \
            || ! kask_recordable_binary_path "$canonical" \
            || [ "$canonical" != "$file" ]; then
            log_error "Cannot record a non-canonical or multiline binary path: $file"
            return 1
        fi
    done

    if ! tmp=$(mktemp "$bin_root/.zed-kask-owned-binaries.new.XXXXXX"); then
        log_error "Could not create temporary ownership manifest in $bin_root"
        return 1
    fi
    if ! printf 'owned_schema=1\n' > "$tmp"; then
        rm -f "$tmp" 2>/dev/null || true
        log_error "Could not write ownership manifest schema: $tmp"
        return 1
    fi
    for name in "${inventory[@]}"; do
        file="$bin_root/$name"
        canonical=$(kask_canonical_recordable_path "$file") || {
            rm -f "$tmp" 2>/dev/null || true
            log_error "Could not resolve binary for ownership recording: $file"
            return 1
        }
        if ! kask_recordable_binary_path "$canonical" || [ "$canonical" != "$file" ]; then
            rm -f "$tmp" 2>/dev/null || true
            log_error "Refusing a non-canonical or multiline binary path: $file"
            return 1
        fi
        if ! hash=$(sha256sum < "$file"); then
            rm -f "$tmp" 2>/dev/null || true
            log_error "Could not hash binary for ownership recording: $file"
            return 1
        fi
        hash=${hash%% *}
        if ! printf 'owned_%s_path=%s\nowned_%s_sha256=%s\n' \
            "$name" "$canonical" "$name" "$hash" >> "$tmp"; then
            rm -f "$tmp" 2>/dev/null || true
            log_error "Could not write ownership record for: $file"
            return 1
        fi
    done
    # Validate every generated path and digest before publishing the manifest.
    for name in "${inventory[@]}"; do
        file="$bin_root/$name"
        if ! kask_manifest_file_owned "$file" "$bin_root" "$tmp" "owned_$name"; then
            rm -f "$tmp" 2>/dev/null || true
            log_error "Generated ownership manifest failed validation for: $file"
            return 1
        fi
    done
    if ! chmod 600 "$tmp" || ! mv -f -- "$tmp" "$manifest"; then
        rm -f "$tmp" 2>/dev/null || true
        log_error "Could not publish ownership manifest: $manifest"
        return 1
    fi
    log_success "Recorded ownership for ${#inventory[@]} installed binaries in $manifest"
}

kask_owned_manifest_valid() {
    local bin_root="$1" manifest="$2"
    kask_manifest_metadata_valid "$manifest" "$bin_root" || return 1
    awk -F= '
        BEGIN { valid = 1 }
        $1 == "owned_schema" {
            count++
            if (substr($0, index($0, "=") + 1) != "1") valid = 0
        }
        END { exit !(count == 1 && valid) }
    ' "$manifest"
}

# The manifest is the uninstall worklist, including servers retired from the
# current catalog. Names are restricted to [a-z0-9-] and must be unique.
kask_owned_inventory_names() {
    local bin_root manifest
    bin_root=$(kask_canonical_recordable_path "$BIN_DIR") || return 1
    manifest="$bin_root/.zed-kask-owned-binaries"
    kask_owned_manifest_valid "$bin_root" "$manifest" || return 1
    awk -F= '
        $1 ~ /^owned_.*_path$/ {
            name = $1
            sub(/^owned_/, "", name)
            sub(/_path$/, "", name)
            if (name !~ /^[a-z0-9-]+$/) exit 1
            if (seen[name]++) exit 1
            if (name == "zed-kask") zed = 1
            print name
            count++
        }
        END { if (count < 2 || !zed) exit 1 }
    ' "$manifest"
}

kask_installed_binary_owned() {
    local file="$1" name="$2" bin_root manifest
    case "$name" in ''|*[!a-z0-9-]*) return 1 ;; esac
    bin_root=$(kask_canonical_recordable_path "$BIN_DIR") || return 1
    manifest="$bin_root/.zed-kask-owned-binaries"
    kask_owned_manifest_valid "$bin_root" "$manifest" || return 1
    kask_manifest_file_owned "$file" "$bin_root" "$manifest" "owned_$name"
}

# Missing files need no removal. Every existing file requires proof; there is
# deliberately no path-only fallback for installations without current records.
kask_remove_installed_binary() {
    local file="$1" name="$2" canonical_file bin_root quarantine_dir quarantined
    if [ ! -e "$file" ] && [ ! -L "$file" ]; then
        return 0
    fi
    if [ ! -f "$file" ] || [ -L "$file" ]; then
        log_warning "Keeping unverified installed binary (manual cleanup required): $file"
        return 1
    fi
    if ! canonical_file=$(kask_canonical_recordable_path "$file"); then
        log_warning "Keeping installed binary with an unresolvable path (manual cleanup required): $file"
        return 1
    fi
    if ! kask_installed_binary_owned "$canonical_file" "$name"; then
        log_warning "Keeping installed binary without a matching ownership record (manual cleanup required): $canonical_file"
        return 1
    fi
    if ! bin_root=$(kask_canonical_recordable_path "$BIN_DIR"); then
        log_warning "Keeping installed binary with an unresolvable parent (manual cleanup required): $canonical_file"
        return 1
    fi
    if ! quarantine_dir=$(mktemp -d "$bin_root/.zed-kask-uninstall.XXXXXX"); then
        log_warning "Could not create quarantine for $canonical_file (manual cleanup required)"
        return 1
    fi
    quarantined="$quarantine_dir/$name"
    if ! mv -- "$canonical_file" "$quarantined"; then
        rmdir "$quarantine_dir" 2>/dev/null || true
        log_warning "Could not quarantine owned binary $canonical_file (manual cleanup required)"
        return 1
    fi

    # Recreate a hard link at the recorded path so the exact path+hash proof
    # can be repeated against the quarantined inode before either link is removed.
    if ! ln -- "$quarantined" "$canonical_file"; then
        mv -n -- "$quarantined" "$canonical_file" 2>/dev/null || true
        rmdir "$quarantine_dir" 2>/dev/null || true
        log_warning "Could not revalidate owned binary $canonical_file (manual cleanup required)"
        return 1
    fi
    if ! kask_installed_binary_owned "$canonical_file" "$name"; then
        rm -f -- "$quarantined" 2>/dev/null || true
        rmdir "$quarantine_dir" 2>/dev/null || true
        log_warning "Keeping installed binary after post-proof replacement (manual cleanup required): $canonical_file (quarantine: $quarantine_dir)"
        return 1
    fi
    # Acquire the final directory entry and compare its device/inode with the
    # validated quarantined inode before deleting either link.
    local final_entry="$quarantine_dir/final-$name" final_identity quarantined_identity
    if ! mv -- "$canonical_file" "$final_entry"; then
        log_warning "Could not acquire final directory entry for $canonical_file (manual cleanup required; quarantine: $quarantine_dir)"
        return 1
    fi
    if [ -e "$canonical_file" ] || [ -L "$canonical_file" ]; then
        log_warning "Keeping unexpected replacement at $canonical_file (manual cleanup required; quarantine: $quarantine_dir)"
        return 1
    fi
    if ! final_identity=$(stat -c '%d:%i' -- "$final_entry") \
        || ! quarantined_identity=$(stat -c '%d:%i' -- "$quarantined"); then
        log_warning "Could not verify final binary identity for $canonical_file (manual cleanup required; quarantine: $quarantine_dir)"
        return 1
    fi
    if [ "$final_identity" != "$quarantined_identity" ]; then
        mv -n -- "$final_entry" "$canonical_file" 2>/dev/null || true
        log_warning "Keeping post-proof replacement at $canonical_file (manual cleanup required; original quarantine: $quarantined)"
        return 1
    fi
    if rm -f -- "$final_entry" "$quarantined" 2>/dev/null \
        && rmdir "$quarantine_dir" 2>/dev/null; then
        log "Removed owned binary: $canonical_file"
        return 0
    fi
    # The final entry is identity-checked before deletion. Same-UID changes
    # within the private quarantine remain a residual, not a guarantee.
    log_warning "Could not completely remove owned binary $canonical_file (manual cleanup required; quarantine: $quarantine_dir)"
    return 1
}

# uninstall_hkask — remove everything install.sh deploys.
#
# Lives in the shared helpers file (not install.sh) so it is in scope when
# install-common.sh is sourced by the regression test
# (kask/scripts/build/check-uninstall-paths.sh), the same way
# publish_binaries / add_to_path / remove_mcp_server_settings are tested.
# install.sh's --uninstall dispatch calls this.
#
# Caller must set BIN_DIR, INSTALL_DIR, SYSTEM_BIN, MCP_SERVERS (the first
# three are set by the installer's main(); MCP_SERVERS is loaded by sourcing
# install-common.sh). HKASK_REMOVE_CONFIG=true additionally removes the
# zed-kask config and data directories (named `zed-kask`, matching the app id
# used by remove_mcp_server_settings and the runtime — NOT `hkask`, which is a
# stale name that never existed on disk).
uninstall_hkask() {
    if ! kask_recordable_binary_path "$BIN_DIR"; then
        log_error "Refusing a binary directory containing newline or carriage return"
        return 1
    fi
    log "Uninstalling zed-kask..."

    # Refuse unsafe binary destinations before any removal.
    assert_not_zed_owned_path "$BIN_DIR" "binary removal" || return 1
    assert_kask_binary_destination "$BIN_DIR/zed-kask" || return 1

    local ardia_runtime="$INSTALL_DIR/lib/zed-kask/ardia"
    assert_safe_recursive_delete "$ardia_runtime" "Ardia runtime removal" || return 1

    # Validate optional recursive deletions before touching anything else.
    # Custom roots remain operator-authorized, but Zed paths and catastrophic
    # roots/ancestors are refused.
    local config_dir data_dir
    if [ "${HKASK_REMOVE_CONFIG:-false}" = "true" ]; then
        config_dir="${XDG_CONFIG_HOME:-$HOME/.config}/zed-kask"
        data_dir="$(kask_data_dir)"
        assert_safe_recursive_delete "$config_dir" "config removal" || return 1
        assert_safe_recursive_delete "$data_dir" "data removal" || return 1
    fi

    # Remove only a system symlink that targets this installation.
    if [ -L "$SYSTEM_BIN/zed-kask" ]; then
        local system_target binary_target
        system_target=$(readlink -m -- "$SYSTEM_BIN/zed-kask") || return 1
        binary_target=$(readlink -m -- "$BIN_DIR/zed-kask") || return 1
        if [ "$system_target" = "$binary_target" ]; then
            if sudo rm -f "$SYSTEM_BIN/zed-kask" 2>/dev/null || rm -f "$SYSTEM_BIN/zed-kask" 2>/dev/null; then
                log "Removed symlink: $SYSTEM_BIN/zed-kask"
            else
                log_error "Failed to remove $SYSTEM_BIN/zed-kask (may need sudo)"
            fi
        else
            log "Keeping system symlink owned by another installation: $system_target"
        fi
    fi
    if [ -e "$ardia_runtime" ]; then
        rm -rf -- "$ardia_runtime" || return 1
    fi
    # Remove current binaries only through their ownership records. Older
    # installations without records are preserved for manual cleanup.
    local owned_preserved=false
    local owned_names=() owned_inventory name listed listed_name
    if owned_inventory=$(kask_owned_inventory_names); then
        mapfile -t owned_names <<< "$owned_inventory"
    fi
    # Reject the complete worklist before the first removal if any name crosses
    # the existing binary-destination membrane.
    for name in "${owned_names[@]}"; do
        if ! assert_kask_binary_destination "$BIN_DIR/$name"; then
            log_error "Refusing ownership worklist entry outside the binary destination membrane: $BIN_DIR/$name"
            owned_preserved=true
        fi
    done
    if [ "$owned_preserved" = false ]; then
        for name in "${owned_names[@]}"; do
            if ! kask_remove_installed_binary "$BIN_DIR/$name" "$name"; then
                owned_preserved=true
            fi
        done
    fi
    # A partial or invalid manifest must not make a current binary disappear
    # from the cleanup report merely because it is absent from the worklist.
    for name in zed-kask "${MCP_SERVERS[@]}"; do
        listed=false
        for listed_name in "${owned_names[@]}"; do
            if [ "$listed_name" = "$name" ]; then
                listed=true
                break
            fi
        done
        if [ "$listed" = false ] && { [ -e "$BIN_DIR/$name" ] || [ -L "$BIN_DIR/$name" ]; }; then
            log_warning "Keeping installed binary absent from ownership manifest (manual cleanup required): $BIN_DIR/$name"
            owned_preserved=true
        fi
    done
    # Legacy Go Git-Nostr helpers (pre-Rust-native installs). Every manifest,
    # candidate, and proof target must have a direct canonical parent. Regular
    # targets are removed through that validated canonical proof_path. BIN_DIR
    # links and GOBIN targets are validated as a pair; dangling, invalid, or
    # aliased links are preserved with warnings, while direct-file pairs unlink
    # the link first so cleanup cannot create a dangling link. Validation and rm are separate
    # operations: same-UID rename/symlink races and manifest forgery remain
    # residual local-installer risks, not cryptographic guarantees. Current
    # install.sh writes no legacy entries, so existing installations fail closed.
    local go_bin="${GOBIN:-${GOPATH:-$HOME/go}/bin}"
    go_bin="${go_bin%%:*}"
    local bin_root go_root manifest roots_ok legacy_preserved
    local legacy bin_candidate go_candidate proof_path target
    roots_ok=true
    if ! bin_root=$(kask_canonical_recordable_path "$BIN_DIR"); then roots_ok=false; fi
    if ! go_root=$(kask_canonical_recordable_path "$go_bin"); then roots_ok=false; fi
    manifest="$BIN_DIR/.zed-kask-build-info"
    if [ "$roots_ok" = true ]; then manifest="$bin_root/.zed-kask-build-info"; fi
    legacy_preserved=false
    if [ "$roots_ok" != true ]; then legacy_preserved=true; fi

    for legacy in git-nostr git-remote-nostr; do
        bin_candidate="$BIN_DIR/$legacy"
        go_candidate="$go_bin/$legacy"
        if [ "$roots_ok" != true ]; then
            if [ -e "$bin_candidate" ] || [ -L "$bin_candidate" ]; then
                log_warning "Keeping unverified legacy Go helper: $bin_candidate"
            fi
            if [ -e "$go_candidate" ] || [ -L "$go_candidate" ]; then
                log_warning "Keeping unverified legacy Go helper: $go_candidate"
            fi
            continue
        fi

        if [ -L "$bin_candidate" ]; then
            # Validate the link and its target before removing either one.
            if ! kask_manifest_direct_parent "$BIN_DIR" "$bin_candidate"; then
                legacy_preserved=true
                log_warning "Keeping unverified legacy Go helper: $bin_candidate"
                if [ -e "$go_candidate" ] || [ -L "$go_candidate" ]; then
                    log_warning "Keeping unverified legacy Go helper: $go_candidate"
                fi
                continue
            fi
            if ! proof_path=$(readlink -m -- "$bin_candidate") \
                || ! target=$(readlink -m -- "$go_candidate"); then
                legacy_preserved=true
                log_warning "Keeping unverified legacy Go helper: $bin_candidate"
                log_warning "Keeping unverified legacy Go helper: $go_candidate"
                continue
            fi
            if [ "$proof_path" != "$target" ] \
                || ! kask_manifest_direct_parent "$go_bin" "$proof_path" \
                || [ ! -f "$go_candidate" ] || [ -L "$go_candidate" ] \
                || [ ! -f "$proof_path" ] || [ -L "$proof_path" ]; then
                legacy_preserved=true
                log_warning "Keeping unverified legacy Go helper: $bin_candidate"
                log_warning "Keeping unverified legacy Go helper: $go_candidate"
                continue
            fi
            if ! kask_legacy_go_helper_owned "$proof_path" "$legacy" "$go_root"; then
                legacy_preserved=true
                log_warning "Keeping unverified legacy Go helper: $bin_candidate"
                log_warning "Keeping unverified legacy Go helper: $go_candidate"
                continue
            fi
            if ! rm -f -- "$bin_candidate" 2>/dev/null; then
                legacy_preserved=true
                log_warning "Could not remove $bin_candidate (continuing)"
                log_warning "Keeping unverified legacy Go helper: $go_candidate"
                continue
            fi
            if rm -f -- "$proof_path" 2>/dev/null; then
                log "Removed legacy Go helper: $bin_candidate"
                log "Removed legacy Go helper: $proof_path"
            else
                legacy_preserved=true
                log_warning "Could not remove $proof_path (continuing)"
            fi
            continue
        fi

        if [ -f "$bin_candidate" ]; then
            if ! kask_manifest_direct_parent "$BIN_DIR" "$bin_candidate"; then
                legacy_preserved=true
                log_warning "Keeping unverified legacy Go helper: $bin_candidate"
            else
                proof_path=$(readlink -m -- "$bin_candidate") || proof_path=''
                if [ -z "$proof_path" ] || [ "$proof_path" != "$bin_candidate" ]; then
                    legacy_preserved=true
                    log_warning "Keeping unverified legacy Go helper: $bin_candidate"
                elif ! kask_legacy_go_helper_owned "$proof_path" "$legacy" "$bin_root"; then
                    legacy_preserved=true
                    log_warning "Keeping unverified legacy Go helper: $bin_candidate"
                elif rm -f -- "$proof_path" 2>/dev/null; then
                    log "Removed legacy Go helper: $proof_path"
                else
                    legacy_preserved=true
                    log_warning "Could not remove $proof_path (continuing)"
                fi
            fi
        elif [ -e "$bin_candidate" ]; then
            legacy_preserved=true
            log_warning "Keeping unverified legacy Go helper: $bin_candidate"
        fi

        if [ -L "$go_candidate" ]; then
            legacy_preserved=true
            log_warning "Keeping unverified legacy Go helper: $go_candidate"
        elif [ -f "$go_candidate" ]; then
            if ! kask_manifest_direct_parent "$go_bin" "$go_candidate"; then
                legacy_preserved=true
                log_warning "Keeping unverified legacy Go helper: $go_candidate"
            else
                proof_path=$(readlink -m -- "$go_candidate") || proof_path=''
                if [ -z "$proof_path" ] || [ "$proof_path" != "$go_candidate" ]; then
                    legacy_preserved=true
                    log_warning "Keeping unverified legacy Go helper: $go_candidate"
                elif ! kask_legacy_go_helper_owned "$proof_path" "$legacy" "$go_root"; then
                    legacy_preserved=true
                    log_warning "Keeping unverified legacy Go helper: $go_candidate"
                elif rm -f -- "$proof_path" 2>/dev/null; then
                    log "Removed legacy Go helper: $proof_path"
                else
                    legacy_preserved=true
                    log_warning "Could not remove $proof_path (continuing)"
                fi
            fi
        elif [ -e "$go_candidate" ]; then
            legacy_preserved=true
            log_warning "Keeping unverified legacy Go helper: $go_candidate"
        fi
    done

    # D46-2 precedence: preservation wins. Remove the build-info manifest only
    # when no legacy helper was preserved; otherwise retain the evidence with a
    # warning so invalid ownership proof is not destroyed.
    if [ -e "$manifest" ] || [ -L "$manifest" ]; then
        if [ "$legacy_preserved" = true ]; then
            log_warning "Keeping manifest because legacy helpers were preserved as unverified: $manifest"
        elif [ -f "$manifest" ] && [ ! -L "$manifest" ]; then
            if rm -f -- "$manifest" 2>/dev/null; then
                log "Removed $manifest"
            else
                log_warning "Could not remove $manifest (continuing)"
            fi
        else
            log_warning "Keeping unverified manifest: $manifest"
        fi
    fi
    local owned_manifest="$BIN_DIR/.zed-kask-owned-binaries"
    if [ "$roots_ok" = true ]; then
        owned_manifest="$bin_root/.zed-kask-owned-binaries"
    fi
    if [ -e "$owned_manifest" ] || [ -L "$owned_manifest" ]; then
        if [ "$owned_preserved" = true ]; then
            log_warning "Keeping ownership manifest because installed binaries were preserved: $owned_manifest"
        elif [ -f "$owned_manifest" ] && [ ! -L "$owned_manifest" ]; then
            if rm -f -- "$owned_manifest" 2>/dev/null; then
                log "Removed $owned_manifest"
            else
                owned_preserved=true
                log_warning "Could not remove ownership manifest $owned_manifest (manual cleanup required)"
            fi
        else
            owned_preserved=true
            log_warning "Keeping unverified ownership manifest: $owned_manifest"
        fi
    fi
    if [ "$owned_preserved" = false ]; then
        log "Removed MCP server binaries"
    fi

    # Remove the NoDisplay .desktop entry installed by install_desktop_entry
    # (all release channels — dev/stable, nightly, preview) plus the icon.
    # This .desktop is the window→icon binding GNOME uses for the taskbar; it
    # is NoDisplay=true with no MimeType/Keywords, so it never collided with
    # upstream Zed.
    local data_root
    for data_root in "${XDG_DATA_HOME:-$HOME/.local/share}" "/usr/local/share"; do
        local desktop_app_id
        for desktop_app_id in dev.zed-kask.Zed-Kask dev.zed-kask.Zed-Kask-Nightly dev.zed-kask.Zed-Kask-Preview; do
            local desktop_file="$data_root/applications/$desktop_app_id.desktop"
            if [ -f "$desktop_file" ]; then
                # D7-2: /usr/local/share entries may be root-owned. Under
                # `set -e` an unguarded rm aborts the whole uninstall and
                # skips PATH/settings cleanup. Degrade loudly instead.
                if rm -f "$desktop_file" 2>/dev/null; then
                    log "Removed desktop entry: $desktop_file"
                else
                    log_warning "Could not remove desktop entry: $desktop_file (continuing)"
                fi
            fi
        done
        # Remove both icon names installed by install_icon: the app_id name
        # (load-bearing on Wayland) and the friendly "zed-kask" alias.
        local icon_name
        for icon_name in dev.zed-kask.Zed-Kask dev.zed-kask.Zed-Kask-Nightly dev.zed-kask.Zed-Kask-Preview zed-kask; do
            local icon_file_512="$data_root/icons/hicolor/512x512/apps/$icon_name.png"
            local icon_file_1024="$data_root/icons/hicolor/1024x1024/apps/$icon_name.png"
            if [ -f "$icon_file_512" ]; then
                if rm -f "$icon_file_512" 2>/dev/null; then
                    log "Removed icon: $icon_file_512"
                else
                    log_warning "Could not remove icon: $icon_file_512 (continuing)"
                fi
            fi
            if [ -f "$icon_file_1024" ]; then
                if rm -f "$icon_file_1024" 2>/dev/null; then
                    log "Removed icon: $icon_file_1024"
                else
                    log_warning "Could not remove icon: $icon_file_1024 (continuing)"
                fi
            fi
        done
        refresh_icon_cache "$data_root/icons/hicolor"
        refresh_desktop_database "$data_root/applications"
    done

    # Remove only the exact marker and export written by add_to_path. ENVIRON
    # preserves literal path bytes; a marker without its export is incomplete.
    local path_cleanup_preserved=false
    local cfg cfg_tmp canonical_bin_dir=""
    if ! canonical_bin_dir=$(kask_canonical_recordable_path "$BIN_DIR"); then
        path_cleanup_preserved=true
        log_warning "Could not resolve BIN_DIR for PATH cleanup (manual cleanup required)"
    fi
    for cfg in "$HOME/.bashrc" "$HOME/.zshrc" "$HOME/.zprofile" "$HOME/.profile"; do
        if [ -f "$cfg" ] && grep -qF '# zed-kask' "$cfg" 2>/dev/null; then
            if ! cfg_tmp=$(mktemp "$cfg.kask-clean.XXXXXX"); then
                path_cleanup_preserved=true
                log_warning "Could not create PATH cleanup temporary file for $cfg (manual cleanup required)"
                continue
            fi
            if KASK_BIN_DIR="$BIN_DIR" KASK_CANONICAL_BIN_DIR="$canonical_bin_dir" awk '
                $0 == "# zed-kask" || $0 == "# zed-kask PATH" { next }
                $0 == "export PATH=\"" ENVIRON["KASK_BIN_DIR"] ":$PATH\"" { found = 1; next }
                $0 == "export PATH=\"" ENVIRON["KASK_CANONICAL_BIN_DIR"] ":$PATH\"" { found = 1; next }
                { print }
                END { if (!found) exit 3 }
            ' "$cfg" > "$cfg_tmp" && cat "$cfg_tmp" > "$cfg"; then
                log "Cleaned PATH entry from $cfg"
            else
                path_cleanup_preserved=true
                log_warning "Could not clean PATH entry from $cfg (manual cleanup required)"
            fi
            if ! rm -f "$cfg_tmp"; then
                path_cleanup_preserved=true
                log_warning "Could not remove PATH cleanup temporary file $cfg_tmp (manual cleanup required)"
            fi
        fi
    done

    # Remove kask-managed context_servers entries from settings.json.
    # Preserves any user-added (non-kask) context_servers entries.
    # Only removes entries whose command path points at the (now-removed)
    # BIN_DIR, so a re-install to a different BIN_DIR doesn't lose user data.
    remove_mcp_server_settings

    # Remove config (optional). The runtime dirs are named `zed-kask`
    # (matching the app id used everywhere else — settings.json path in
    # remove_mcp_server_settings, the data dir, logs, db, threads). An earlier
    # version of this block targeted `hkask`, which does not exist on disk, so
    # HKASK_REMOVE_CONFIG silently no-op'd and left real config/data behind.
    if [ "${HKASK_REMOVE_CONFIG:-false}" = "true" ]; then
        rm -rf "$config_dir"
        log "Removed config directory: $config_dir"

        rm -rf "$data_dir"
        log "Removed data directory: $data_dir"
    fi

    if [ "$path_cleanup_preserved" = true ]; then
        log_error "zed-kask uninstall incomplete; manual cleanup required for PATH entries"
        return 1
    fi
    if [ "$owned_preserved" = true ]; then
        log_error "zed-kask uninstall incomplete; manual cleanup required for preserved binaries"
        return 1
    fi
    log_success "zed-kask uninstalled"
}

# print_banner — standard installer header.
# Args: $1 = subtitle line.
print_banner() {
    local subtitle="${1:-zed-kask Installer}"
    echo ""
    echo "╔══════════════════════════════════════════════════════════╗"
    echo "║                  zed-kask Installer                      ║"
    echo "║   Zed × Kask — integrating Zed with the Kask agentic AI  ║"
    echo "║        $subtitle"
    echo "╚══════════════════════════════════════════════════════════╝"
    echo ""
}

# ============================================================================
# Corpus bundles — the distribution stage of the corpus pipeline
# ============================================================================
#
# Every shippable corpus is exported by the `corpus_export_bundle` tool
# (hkask-mcp-corpus) into a package of hash-pinned parts plus metadata,
# described by a bundle.json committed at kask/registry/<corpus-id>/bundle.json.
# The installer downloads each asset, verifies it against the committed
# hashes, reassembles the database, writes the materialization receipt, and
# registers the source for federated recall. The shipped database is locked
# with the PUBLIC bundle key declared in bundle.json (the corpus is openly
# licensed; the encryption is the transport wrapper the database format
# requires) — so installation needs no per-machine rekey and passphrase
# rotation can never orphan a shipped corpus.
#
# Assets download from the release tag the manifest pins
# (`release_tag`, `corpus-<source_id>-<run_id>`): a published corpus run is
# immutable, so an editor release's pinned manifest keeps resolving to its
# own assets after later corpus runs publish. A manifest written before
# per-run tags has no release_tag and falls back to the legacy rolling
# `corpus-<source_id>` tag, which stays frozen at the last pre-versioning
# run for exactly those old installers.
#
# A corpus install failure is loud but not fatal to the product install:
# the editor and MCP servers are already in place; re-running the installer
# retries (verified assets are not re-downloaded, interrupted parts resume).
#
# Escape: --skip-corpora stages nothing.
#
# This stage lives in install-common.sh (not install.sh) for the same reason
# uninstall_hkask does: install.sh runs `main "$@"` at the bottom and is not
# sourceable, and the conformance gate (build/check-install-best-practices.sh)
# exercises these functions directly against a file:// fixture.

CORPUS_REGISTRY_RELATIVE="kask/registry"
CORPUS_URL_BASE_DEFAULT="https://github.com/mdz-axo/zed-kask/releases/download"

# kask_data_dir — the runtime data directory, mirroring
# hkask_types::agent_paths::resolve_data_dir: HKASK_DATA_DIR (absolute or
# .-prefixed only — a relative value is misconfig and falls through), then
# $XDG_DATA_HOME/zed-kask, then $HOME/.local/share/zed-kask. The installer
# must resolve exactly where the running curator reads, or a corpus is
# registered where nothing looks for it.
kask_data_dir() {
    if [ -n "${HKASK_DATA_DIR:-}" ]; then
        case "$HKASK_DATA_DIR" in
            /* | .*) printf '%s\n' "$HKASK_DATA_DIR"; return 0 ;;
        esac
    fi
    printf '%s\n' "${XDG_DATA_HOME:-$HOME/.local/share}/zed-kask"
}

# corpus_sources_manifest — the machine's federated registration manifest.
corpus_sources_manifest() {
    echo "$(kask_data_dir)/agents/curator/federated-sources.json"
}

# corpus_registered_field <source_id> <field> — a registered source's field
# (run_identity_path, database_path, …), or empty when unregistered. One home
# for the federated-sources.json lookup, shared by the up-to-date gate and
# verify_installation.
corpus_registered_field() {
    local source_id="$1" field="$2"
    local manifest value
    manifest="$(corpus_sources_manifest)"
    if [ ! -e "$manifest" ] && [ ! -L "$manifest" ]; then
        return 0
    fi
    if [ -L "$manifest" ] || [ ! -f "$manifest" ]; then
        log_error "registration manifest is not a regular file: $manifest"
        return 2
    fi
    if ! jq -e -s 'length == 1' "$manifest" >/dev/null 2>&1; then
        log_error "could not read one JSON document from registration manifest $manifest"
        return 2
    fi
    if ! value=$(jq -r --arg id "$source_id" \
        "([.sources[]? | select(.id == \$id)] | first | .$field) // empty" \
        "$manifest" 2>/dev/null); then
        log_error "could not read $field from registration manifest $manifest"
        return 2
    fi
    printf '%s\n' "$value"
}

# corpus_file_sha256 <path> — print a file digest without hiding a hash
# failure behind a pipeline's last command.
corpus_file_sha256() {
    local output
    if ! output=$(sha256sum "$1"); then
        log_error "could not hash $1"
        return 1
    fi
    printf '%s\n' "${output%% *}"
}

# corpus_bundle_database_digest <bundle-json> — validate a declared digest,
# or derive the whole-database digest from a legacy single-part bundle.
# Absent/null digests on multi-part bundles produce no digest by design.
# Legacy derivation matches runtime admission: exactly one asset beginning
# with `<source_id>.db.part-`, regardless of whether its suffix is numeric.
# Normalization matches sha256sum and the runtime's case-insensitive comparison.
corpus_bundle_database_digest() {
    local bundle_json="$1"
    jq -r '
        if .database_sha256? != null then
            if (.database_sha256 | type) == "string"
                and (.database_sha256 | test("^[0-9A-Fa-f]{64}$"))
            then (.database_sha256 | ascii_downcase)
            else error("database_sha256 must be null or a 64-character hexadecimal string")
            end
        else
            (.source_id + ".db.part-") as $part_prefix
            | [.assets[]? | select(.name? | strings | startswith($part_prefix))]
            | if length == 1 then (.[0].sha256 | ascii_downcase) else empty end
        end
    ' "$bundle_json"
}

# corpus_generation_current <source-id> <bundle-json> <database-digest> —
# the complete idempotency predicate shared by installation and verification.
# Returns 0 for current, 1 for stale/missing/mismatched state, and 2 when
# evaluation itself fails; callers must not invalidate state after status 2.
corpus_generation_current() {
    local source_id="$1" bundle_json="$2" bundle_db_digest="$3"
    if [ -n "$bundle_db_digest" ] && ! [[ "$bundle_db_digest" =~ ^[0-9A-Fa-f]{64}$ ]]; then
        log_error "invalid database digest for $bundle_json"
        return 2
    fi
    bundle_db_digest="${bundle_db_digest,,}"

    local bundle_run_id bundle_digest
    if ! bundle_run_id=$(jq -r '.run_id // empty' "$bundle_json" 2>/dev/null); then
        log_error "could not read run_id from $bundle_json"
        return 2
    fi
    if ! bundle_digest=$(corpus_file_sha256 "$bundle_json"); then
        return 2
    fi
    if [ -z "$bundle_run_id" ]; then
        log_error "bundle $bundle_json has no run_id"
        return 2
    fi

    local registered_identity registered_database registered_representations
    local registered_bundle registered_receipt registered_commit
    if ! registered_identity=$(corpus_registered_field "$source_id" run_identity_path) \
        || ! registered_database=$(corpus_registered_field "$source_id" database_path) \
        || ! registered_representations=$(corpus_registered_field "$source_id" representations_manifest_path) \
        || ! registered_bundle=$(corpus_registered_field "$source_id" materialized_provenance.bundle_manifest_path) \
        || ! registered_receipt=$(corpus_registered_field "$source_id" materialized_provenance.receipt_path); then
        return 2
    fi
    registered_commit="${registered_receipt%/*}/generation-commit.json"
    if [ -z "$registered_identity" ] || [ ! -f "$registered_identity" ] \
        || [ -z "$registered_database" ] || [ ! -f "$registered_database" ] \
        || [ -z "$registered_representations" ] || [ ! -f "$registered_representations" ] \
        || [ -z "$registered_bundle" ] || [ ! -f "$registered_bundle" ] \
        || [ -z "$registered_receipt" ] || [ ! -f "$registered_receipt" ] \
        || [ ! -f "$registered_commit" ]; then
        return 1
    fi

    if ! jq -e -s 'length == 1' "$registered_commit" >/dev/null 2>&1; then
        log_error "could not read one JSON document from $registered_commit"
        return 2
    fi
    # Canonical writer-output comparison preserves JSON integer tokens and
    # rejects duplicate keys or formatting that normalization could hide.
    local expected_commit actual_commit
    if ! expected_commit=$(jq -n \
        --arg run_id "$bundle_run_id" \
        --arg bundle_sha256 "$bundle_digest" \
        '{schema_version: 1, run_id: $run_id, bundle_sha256: $bundle_sha256}'); then
        log_error "could not encode the expected generation commit for $bundle_json"
        return 2
    fi
    if ! actual_commit=$(cat "$registered_commit"); then
        log_error "could not read generation commit $registered_commit"
        return 2
    fi
    [ "$actual_commit" = "$expected_commit" ] || return 1

    local expected_identity_hash expected_representations_hash
    if ! expected_identity_hash=$(jq -r '.assets[] | select(.name == "run-identity.json") | .sha256 | ascii_downcase' \
        "$bundle_json" 2>/dev/null) \
        || ! expected_representations_hash=$(jq -r '.assets[] | select(.name == "representations-manifest.json") | .sha256 | ascii_downcase' \
        "$bundle_json" 2>/dev/null); then
        log_error "could not read asset pins from $bundle_json"
        return 2
    fi

    local actual_identity_hash actual_representations_hash actual_bundle_hash
    if ! actual_identity_hash=$(corpus_file_sha256 "$registered_identity") \
        || ! actual_representations_hash=$(corpus_file_sha256 "$registered_representations") \
        || ! actual_bundle_hash=$(corpus_file_sha256 "$registered_bundle"); then
        return 2
    fi

    if ! jq -e -s 'length == 1' "$registered_receipt" >/dev/null 2>&1; then
        log_error "could not read one JSON document from $registered_receipt"
        return 2
    fi
    # As with the commit, compare the canonical writer output rather than
    # normalized fields. Valid but noncanonical local JSON is stale/repairable.
    local expected_receipt actual_receipt
    if ! expected_receipt=$(jq -n \
        --arg database "$registered_database" \
        --slurpfile bundle "$bundle_json" \
        '{schema_version: 1,
          asset_sha256: $bundle[0].assets | map(.sha256),
          database_path: $database}'); then
        log_error "could not encode the expected materialization receipt for $bundle_json"
        return 2
    fi
    if ! actual_receipt=$(cat "$registered_receipt"); then
        log_error "could not read materialization receipt $registered_receipt"
        return 2
    fi
    [ "$actual_receipt" = "$expected_receipt" ] || return 1

    [ "$actual_identity_hash" = "$expected_identity_hash" ] || return 1
    [ "$actual_representations_hash" = "$expected_representations_hash" ] || return 1
    [ "$actual_bundle_hash" = "$bundle_digest" ] || return 1

    if [ -n "$bundle_db_digest" ]; then
        local live_digest
        if ! live_digest=$(corpus_file_sha256 "$registered_database"); then
            return 2
        fi
        [ "$live_digest" = "$bundle_db_digest" ] || return 1
    fi
    return 0
}

# is_safe_corpus_component <value> — one path component for a corpus id,
# source id, or bundle asset name. A bundle is release material (possibly
# third-party mirrored), so these names must never traverse: source_id and
# asset names reach `staging/$name`, `$home/$source_id.db`, and the
# assembled-part loop. A slash, `.`/`..`, or a leading dot is refused.
is_safe_corpus_component() {
    local value="$1"
    # `[[ =~ ]]` anchors the whole string; a line-oriented `grep` would
    # accept a value whose second line is a traversal.
    [ -n "$value" ] && [ "${#value}" -le 128 ] \
        && [[ "$value" =~ ^[A-Za-z0-9_][A-Za-z0-9_.-]*$ ]] \
        && [ "$value" != "." ] && [ "$value" != ".." ]
}

# install_corpus_bundle <corpus-id> <bundle-json-path>
install_corpus_bundle_unlocked() {
    local corpus_id="$1"
    local bundle_json="$2"
    if ! is_safe_corpus_component "$corpus_id"; then
        log_error "corpus id must be a single safe path component"
        return 1
    fi
    command -v curl >/dev/null 2>&1 || {
        log_error "corpus '$corpus_id': download requires curl (not found on PATH)"
        return 1
    }
    command -v jq >/dev/null 2>&1 || {
        log_error "corpus '$corpus_id': registration requires jq (not found on PATH)"
        return 1
    }

    local source_id display_name bundle_key bundle_run_id release_tag index_name
    source_id="$(jq -r '.source_id' "$bundle_json")"
    display_name="$(jq -r '.display_name' "$bundle_json")"
    bundle_key="$(jq -r '.bundle_key' "$bundle_json")"
    bundle_run_id="$(jq -r '.run_id' "$bundle_json")"
    release_tag="$(jq -r '.release_tag // empty' "$bundle_json")"
    # index_name arrived in bundle schema 1 as an optional field; manifests
    # written before it shipped only ever carried the exporter's one index,
    # so absent means "fine". A present non-string is malformed.
    index_name="$(jq -r '.index_name // "fine"' "$bundle_json")"
    if [ -z "$source_id" ] || [ "$source_id" = "null" ] \
        || [ -z "$display_name" ] || [ "$display_name" = "null" ] \
        || [ -z "$bundle_key" ] || [ "$bundle_key" = "null" ] \
        || [ -z "$bundle_run_id" ] || [ "$bundle_run_id" = "null" ]; then
        log_error "corpus '$corpus_id': bundle.json is missing source_id, display_name, bundle_key, or run_id"
        return 1
    fi
    # source_id becomes `$home/$source_id.db` and the part-name prefix; a
    # traversing value escapes the corpus home on `mv` below.
    if ! is_safe_corpus_component "$source_id"; then
        log_error "corpus '$corpus_id': bundle.json source_id must be a single safe path component"
        return 1
    fi
    if [ -z "$index_name" ] || [ "${#index_name}" -gt 128 ] \
        || ! printf '%s' "$index_name" | grep -qE '^[A-Za-z0-9_.:]+$' \
        || [ "${index_name#.}" != "$index_name" ]; then
        log_error "corpus '$corpus_id': bundle.json index_name must be a non-empty safe index name of at most 128 characters"
        return 1
    fi
    if [ "$(jq -c '.release_tag' "$bundle_json")" = "null" ]; then
        # Pre-versioning manifest (absent or null): the legacy rolling tag,
        # frozen at the last pre-versioning run for exactly these old
        # installers. A present non-string, empty, or unsafe tag is malformed
        # and fails closed rather than silently taking the legacy path.
        release_tag="corpus-$corpus_id"
    elif ! jq -e '.release_tag | type == "string"' "$bundle_json" >/dev/null \
        || [ -z "$release_tag" ] \
        || [ "${#release_tag}" -gt 100 ] \
        || ! printf '%s' "$release_tag" | grep -qE '^[A-Za-z0-9._-]+$'; then
        log_error "corpus '$corpus_id': bundle.json release_tag must be a non-empty safe tag name of at most 100 characters"
        return 1
    fi

    local manifest
    manifest="$(corpus_sources_manifest)"

    local home
    home="$(kask_data_dir)/agents/curator/$corpus_id"
    # Refuse upstream-Zed roots before any skip or write, even for a complete generation.
    assert_not_zed_owned_path "$home" "corpus installation" || return 1

    # Up-to-date check: generation-commit.json is written only after the
    # database, metadata, and registration all succeed. Final verification
    # uses this same complete predicate.
    local bundle_db_digest
    if ! bundle_db_digest="$(corpus_bundle_database_digest "$bundle_json")"; then
        log_error "corpus '$corpus_id': bundle database_sha256 must be null or a 64-character hexadecimal string"
        return 1
    fi
    local generation_rc
    if corpus_generation_current "$source_id" "$bundle_json" "$bundle_db_digest"; then
        log "corpus '$corpus_id' already up to date (run ${bundle_run_id:0:12}…) — skipping download"
        log "  to force a fresh materialization, remove the '$source_id' entry from $manifest and re-run"
        return 0
    else
        generation_rc=$?
    fi
    if [ "$generation_rc" -eq 2 ]; then
        log_error "corpus '$corpus_id': existing generation could not be evaluated; refusing to invalidate or write"
        return 1
    fi

    # A repair invalidates the previous commit before touching live artifacts.
    if ! rm -f "$home/generation-commit.json"; then
        log_error "corpus '$corpus_id': failed invalidating previous generation commit"
        return 1
    fi
    local staging="$home/.staging"
    mkdir -p "$staging"

    local url_base="${HKASK_CORPUS_URL_BASE:-$CORPUS_URL_BASE_DEFAULT}/$release_tag"
    # Validate every asset name before the tab-delimited loop below: a
    # newline in a name would otherwise split it into two rows, and the
    # first (safe-looking) row would reach the download before the
    # traversal row is read.
    local invalid_asset_name
    if ! jq -e 'all(.assets[]?; (.name // "") | tostring
        | test("^[A-Za-z0-9_][A-Za-z0-9_.-]*$")
            and (contains("\n") | not) and (contains("\r") | not))' \
        "$bundle_json" >/dev/null; then
        invalid_asset_name="$(jq -r 'first(.assets[]? | (.name // "") | tostring
            | select((test("^[A-Za-z0-9_][A-Za-z0-9_.-]*$") | not)
                or contains("\n") or contains("\r")))
            | if . == "" then "<empty>" else . end' "$bundle_json")"
        log_error "corpus '$corpus_id': bundle asset name '$invalid_asset_name' must be a single safe path component"
        return 1
    fi
    local name hash actual curl_rc
    while IFS=$'\t' read -r name hash; do
        [ -n "$name" ] || continue
        # Hex pins are case-insensitive; sha256sum emits lowercase. The
        # receipt still preserves the bundle's original pin text for Serde.
        hash="${hash,,}"
        # `name` reaches `staging/$name` (a curl -o target) and the
        # assembly loop; a `../` component writes outside the staging dir.
        if ! is_safe_corpus_component "$name"; then
            log_error "corpus '$corpus_id': bundle asset name '$name' must be a single safe path component"
            return 1
        fi
        if [ -f "$staging/$name" ] \
            && [ "$(sha256sum "$staging/$name" | cut -d' ' -f1)" = "$hash" ]; then
            log "corpus '$corpus_id': asset already verified: $name"
            continue
        fi
        if [ -f "$staging/$name" ]; then
            log "corpus '$corpus_id': resuming partial download: $name ($(stat -c%s "$staging/$name") bytes staged)"
        fi
        # -C - resumes an interrupted transfer from the staged bytes instead
        # of restarting a multi-hundred-MB part from zero. curl exits 33/22
        # when the staged bytes already cover the remote (typically an
        # already-complete file) — those fall through to the hash check,
        # which is the arbiter.
        curl_rc=0
        curl "${CURL_BOUND_ARGS[@]}" -fL -C - --retry 3 --progress-bar \
            -o "$staging/$name" "$url_base/$name" || curl_rc=$?
        if [ "$curl_rc" -ne 0 ] && [ "$curl_rc" -ne 33 ] && [ "$curl_rc" -ne 22 ]; then
            # Transport interrupted mid-transfer: keep the partial in
            # staging so the next run resumes; the working install (if any)
            # is untouched.
            log_error "corpus '$corpus_id': download of $name interrupted (curl exit $curl_rc) — partial kept in staging for resume; re-run the installer"
            return 1
        fi
        if [ "$curl_rc" -ne 0 ]; then
            log_warning "corpus '$corpus_id': transfer of $name ended with curl exit $curl_rc — verifying staged bytes"
        fi
        actual="$(sha256sum "$staging/$name" | cut -d' ' -f1)"
        if [ "$actual" != "$hash" ]; then
            # Corrupt staged bytes (not a transport interruption): discard
            # and re-download once, cleanly, from zero.
            rm -f "$staging/$name"
            log_warning "corpus '$corpus_id': staged $name failed verification — re-downloading from scratch"
            curl "${CURL_BOUND_ARGS[@]}" -fL --retry 3 --progress-bar \
                -o "$staging/$name" "$url_base/$name" \
                || { log_error "corpus '$corpus_id': download failed: $url_base/$name"; return 1; }
            actual="$(sha256sum "$staging/$name" | cut -d' ' -f1)"
            if [ "$actual" != "$hash" ]; then
                rm -f "$staging/$name"
                log_error "corpus '$corpus_id': asset '$name' sha256 $actual != bundle pin $hash"
                log_error "Transport corrupted or the release is inconsistent with the committed bundle.json — aborting this corpus."
                return 1
            fi
        fi
    done < <(jq -r '.assets[] | "\(.name)\t\(.sha256)"' "$bundle_json")

    # Reassemble the database parts (lexicographic part order is
    # reassembly order — the export's zero-padded suffixes guarantee it).
    # Assemble into a sibling temp and rename into place: a failed or
    # interrupted assembly must never truncate a registered database — the
    # same staged-then-rename contract publish_binaries keeps for binaries
    # (a failure preserves the working install).
    local database="$home/$source_id.db"
    local assembling="$database.assembling"
    rm -f "$assembling"
    : > "$assembling"
    local part_count=0
    local part
    for part in $(jq -r '.assets[].name' "$bundle_json" | grep "^${source_id}\\.db\\.part-" | sort); do
        if ! cat "$staging/$part" >> "$assembling"; then
            rm -f "$assembling"
            log_error "corpus '$corpus_id': failed assembling part $part into $assembling"
            return 1
        fi
        part_count=$((part_count + 1))
    done
    if [ "$part_count" -eq 0 ]; then
        rm -f "$assembling"
        log_error "corpus '$corpus_id': bundle declares no '${source_id}.db.part-NNN' database parts"
        return 1
    fi
    # Bind the assembled bytes to the git-pinned manifest. Part hashes prove
    # transport; this proves the database the curator will open. A legacy
    # single part supplies its whole-database hash. A legacy multi-part bundle
    # has no whole-database pin; admission fails it closed, so surface that here.
    local expected_db_digest
    expected_db_digest="$bundle_db_digest"
    if [ -n "$expected_db_digest" ]; then
        local assembled_digest
        assembled_digest="$(sha256sum "$assembling" | cut -d' ' -f1)"
        if [ "$assembled_digest" != "$expected_db_digest" ]; then
            rm -f "$assembling"
            log_error "corpus '$corpus_id': assembled database sha256 $assembled_digest != bundle database_sha256 $expected_db_digest"
            return 1
        fi
    elif [ "$part_count" -gt 1 ]; then
        log_warning "corpus '$corpus_id': legacy multi-part bundle has no database_sha256; federated admission will refuse it until it is re-exported"
    fi
    mv -f "$assembling" "$database"

    # Place the metadata assets and the git-pinned manifest. These calls are
    # explicit because callers may invoke this function with errexit disabled.
    if ! cp "$staging/run-identity.json" "$home/run-identity.json"; then
        log_error "corpus '$corpus_id': failed copying corpus metadata (run-identity.json)"
        return 1
    fi
    if ! cp "$staging/representations-manifest.json" "$home/representations-manifest.json"; then
        log_error "corpus '$corpus_id': failed copying corpus metadata (representations-manifest.json)"
        return 1
    fi
    if ! cp "$bundle_json" "$home/bundle.json"; then
        log_error "corpus '$corpus_id': failed copying corpus metadata (bundle.json)"
        return 1
    fi

    # Register for federated recall: replace any entry with the same id,
    # preserve every other source (the safe jq merge form — no select-as
    # binding, which silently drops unpatched entries). `manifest` was
    # bound above, before the up-to-date check.
    local spec
    spec="$(jq -n \
        --arg id "$source_id" \
        --arg name "$display_name" \
        --arg database "$database" \
        --arg identity "$home/run-identity.json" \
        --arg representations "$home/representations-manifest.json" \
        --arg bundle "$home/bundle.json" \
        --arg receipt "$home/receipt.json" \
        --arg index_name "$index_name" \
        '{id: $id,
          display_name: $name,
          database_path: $database,
          run_identity_path: $identity,
          representations_manifest_path: $representations,
          index_name: $index_name,
          materialized_provenance: {bundle_manifest_path: $bundle, receipt_path: $receipt}}')"
    local manifest_tmp
    manifest_tmp=$(mktemp "${manifest}.tmp.XXXXXX") || return 1
    if [ -f "$manifest" ]; then
        if ! jq --argjson new "$spec" \
            '.schema_version = (.schema_version // 1) | .sources = ((.sources // []) | map(select(.id != $new.id)) + [$new])' \
            "$manifest" > "$manifest_tmp"; then
            rm -f "$manifest_tmp"
            log_error "corpus '$corpus_id': failed updating registration manifest"
            return 1
        fi
    else
        if ! jq -n --argjson new "$spec" '{schema_version: 1, sources: [$new]}' > "$manifest_tmp"; then
            rm -f "$manifest_tmp"
            log_error "corpus '$corpus_id': failed creating registration manifest"
            return 1
        fi
    fi
    # Verify the candidate registration before publishing it.
    if ! jq -e --arg id "$source_id" \
        '(.sources | map(select(.id == $id)) | length) == 1' \
        "$manifest_tmp" >/dev/null; then
        rm -f "$manifest_tmp"
        log_error "corpus '$corpus_id': registration merge failed verification"
        return 1
    fi
    if [ -L "$manifest" ] || { [ -e "$manifest" ] && [ ! -f "$manifest" ]; }; then
        rm -f "$manifest_tmp"
        log_error "registration manifest is not a regular file: $manifest"
        return 1
    fi
    if ! mv -T "$manifest_tmp" "$manifest"; then
        rm -f "$manifest_tmp"
        log_error "corpus '$corpus_id': failed publishing registration manifest"
        return 1
    fi

    # Preserve the runtime's established receipt schema and keep failed writes
    # in staging so they cannot strand a partial live receipt.
    if ! jq -n \
        --arg database "$database" \
        --slurpfile bundle "$bundle_json" \
        '{schema_version: 1,
          asset_sha256: $bundle[0].assets | map(.sha256),
          database_path: $database}' > "$staging/receipt.json"; then
        log_error "corpus '$corpus_id': failed writing materialization receipt"
        return 1
    fi
    if ! mv -T "$staging/receipt.json" "$home/receipt.json"; then
        log_error "corpus '$corpus_id': failed publishing materialization receipt"
        return 1
    fi

    # Commit the generation only after the receipt and registration both exist.
    local bundle_digest
    bundle_digest="$(sha256sum "$bundle_json" | cut -d' ' -f1)"
    if ! jq -n \
        --arg run_id "$bundle_run_id" \
        --arg bundle_sha256 "$bundle_digest" \
        '{schema_version: 1, run_id: $run_id, bundle_sha256: $bundle_sha256}' \
        > "$staging/generation-commit.json"; then
        log_error "corpus '$corpus_id': failed writing generation commit marker"
        return 1
    fi
    if ! mv -T "$staging/generation-commit.json" "$home/generation-commit.json"; then
        log_error "corpus '$corpus_id': failed publishing generation commit marker"
        return 1
    fi

    rm -rf "$staging"
    log_success "corpus '$corpus_id' installed and registered for federated recall ($part_count database parts)"
    log "It appears as a federated recall option after the next curator-server launch."
    return 0
}

# Serialize the complete read/skip/write path so concurrent publishers cannot
# mix staging, live generations, or the shared registration manifest.
install_corpus_bundle() {
    local manifest manifest_dir lock_file lock_target lock_timeout lock_fd rc
    if ! command -v flock >/dev/null 2>&1; then
        log_error "corpus installation requires flock (util-linux)"
        return 1
    fi
    lock_timeout="${HKASK_CORPUS_LOCK_TIMEOUT:-3600}"
    if ! [[ "$lock_timeout" =~ ^[0-9]+([.][0-9]+)?$ ]]; then
        log_error "invalid HKASK_CORPUS_LOCK_TIMEOUT '$lock_timeout' (expected seconds)"
        return 1
    fi
    manifest="$(corpus_sources_manifest)"
    manifest_dir="${manifest%/*}"
    assert_not_zed_owned_path "$manifest_dir" "corpus installation" || return 1
    if ! mkdir -p "$manifest_dir"; then
        log_error "corpus installation could not create $manifest_dir"
        return 1
    fi
    lock_file="${manifest}.lock"
    if [ -L "$lock_file" ]; then
        log_error "corpus installation lock file must not be a symlink: $lock_file"
        return 1
    fi
    if [ -e "$lock_file" ] && [ ! -f "$lock_file" ]; then
        log_error "corpus installation lock file is not a regular file: $lock_file"
        return 1
    fi
    if ! lock_target=$(readlink -m -- "$lock_file"); then
        log_error "corpus installation could not resolve $lock_file"
        return 1
    fi
    assert_not_zed_owned_path "$lock_target" "corpus installation" || return 1
    # Append-mode opening creates a missing lock without truncating an existing
    # file; flock itself does not write to the descriptor.
    if ! exec {lock_fd}>>"$lock_file"; then
        log_error "corpus installation could not open $lock_file"
        return 1
    fi
    if flock -x -w "$lock_timeout" "$lock_fd"; then
        :
    else
        rc=$?
        exec {lock_fd}>&-
        log_error "corpus installation could not lock $manifest within ${lock_timeout}s (flock exit $rc)"
        return "$rc"
    fi
    install_corpus_bundle_unlocked "$@"
    rc=$?
    flock -u "$lock_fd" || log_warning "corpus installation could not unlock $manifest"
    exec {lock_fd}>&-
    return "$rc"
}

# Run in a subshell so per-bundle status capture never changes caller options.
install_corpus_bundles() (
    set -e
    local registry="$HKASK_SOURCE_DIR/$CORPUS_REGISTRY_RELATIVE"
    if [ ! -d "$registry" ]; then
        log "No corpus registry at $registry — nothing to install"
        return 0
    fi
    local bundle_json corpus_id bundle_rc failed=0 bundle_list
    if ! bundle_list=$(find "$registry" -name bundle.json -print); then
        log_error "could not enumerate corpus bundles under $registry"
        return 1
    fi
    if ! bundle_list=$(sort <<< "$bundle_list"); then
        log_error "could not sort corpus bundle enumeration under $registry"
        return 1
    fi
    while IFS= read -r bundle_json; do
        [ -n "$bundle_json" ] || continue
        corpus_id="$(basename "$(dirname "$bundle_json")")"
        # Continue with later bundles after a failure without disabling
        # errexit inside the failing bundle itself.
        set +e
        ( set -e; install_corpus_bundle "$corpus_id" "$bundle_json" )
        bundle_rc=$?
        set -e
        if [ "$bundle_rc" -ne 0 ]; then
            failed=$((failed + 1))
        fi
    done <<< "$bundle_list"
    if [ "$failed" -gt 0 ]; then
        log_error "$failed corpus bundle(s) failed to install — re-run the installer to retry (verified assets are not re-downloaded, interrupted parts resume)"
        return 1
    fi
    return 0
)
