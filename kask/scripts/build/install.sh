#!/bin/bash
# zed-kask Installation Script for Linux
#
# Installs zed-kask and the kask MCP servers to $HOME/.local/bin (or a custom
# dir). Default mode builds from source; --binary installs a published release
# archive. Every mode provisions the pinned Lean/Lake toolchain via verified
# Elan. Source builds take system dependencies from ./script/linux and the
# Rust pin from rust-toolchain.toml; raw cargo build stays offline.
#
# Usage:
#   # Binary install (downloads the published release archive):
#   curl -fsSL https://raw.githubusercontent.com/mdz-axo/zed-kask/v0.42.5/script/install.sh | bash -s -- --binary
#   # Source install (clones the tag and builds locally):
#   curl -fsSL https://raw.githubusercontent.com/mdz-axo/zed-kask/v0.42.5/script/install.sh | bash
#   bash kask/scripts/build/install.sh --fast --skip-deps
#
# Environment variables:
#   HKASK_VERSION       Tag to clone/install (default: derived from the workspace
#                       Cargo.toml version, or 0.42.5 if unreadable; falls back
#                       to main only if HKASK_ALLOW_FALLBACK=true)
#   HKASK_BINARY_MODE   Set to "true" by --binary
#   HKASK_RELEASE_URL_BASE  Directory containing release archives (default:
#                       https://github.com/mdz-axo/zed-kask/releases/download/v${HKASK_VERSION})
#   HKASK_BUILD_TYPE    release or release-fast (default: release)
#   HKASK_STRIP_FAST    --fast only: strip the publication at install
#                      (default: false — ships the debugger-workflow
#                      symbols; true strips only the embedded address/
#                      line tables)
#   HKASK_SOURCE_DIR    Use an existing source directory instead of cloning
#   HKASK_REPO_URL      Git URL (default: https://github.com/mdz-axo/zed-kask.git)
#   HKASK_ALLOW_FALLBACK  Set to "true" to allow silent fallback to main when
#                       the requested tag is missing (default: false — hard fail)
#   INSTALL_DIR         Install prefix (default: $HOME/.local)
#   HKASK_SYSTEM_INSTALL  Force system-wide install (same as --system)
#   HKASK_REMOVE_CONFIG  Remove config and data on uninstall (default: false)

set -euo pipefail

# ============================================================================
# Shared helpers (log functions, MCP_SERVERS, add_to_path, print_banner)
# ============================================================================
_HKASK_INSTALL_DIR="$(cd "$(dirname "${BASH_SOURCE[0]:-$0}")" && pwd)"
if [ ! -f "$_HKASK_INSTALL_DIR/install-common.sh" ]; then
    echo "Error: install-common.sh not found beside install.sh." >&2
    echo "Use the bootstrap installer instead:" >&2
    echo "  curl -fsSL https://raw.githubusercontent.com/mdz-axo/zed-kask/v0.42.5/script/install.sh | bash -s -- --binary" >&2
    exit 1
fi
# shellcheck source=install-common.sh
source "$_HKASK_INSTALL_DIR/install-common.sh"
# shellcheck source=ardia-runtime.sh
source "$_HKASK_INSTALL_DIR/ardia-runtime.sh"

# ============================================================================
# Configuration
# ============================================================================

HKASK_VERSION="${HKASK_VERSION:-}"
INSTALL_DIR="${INSTALL_DIR:-$HOME/.local}"
BIN_DIR="${INSTALL_DIR}/bin"

# ============================================================================
# Repository
# ============================================================================

HKASK_REPO_URL="${HKASK_REPO_URL:-https://github.com/mdz-axo/zed-kask.git}"
HKASK_SOURCE_DIR="${HKASK_SOURCE_DIR:-}"
HKASK_STRIP_FAST="${HKASK_STRIP_FAST:-false}"
HKASK_BINARY_MODE="${HKASK_BINARY_MODE:-false}"
HKASK_BINARY_DIR="${HKASK_BINARY_DIR:-}"
HKASK_RELEASE_URL_BASE="${HKASK_RELEASE_URL_BASE:-}"

clone_repo() {
    if [ -n "$HKASK_SOURCE_DIR" ]; then
        log "Using existing source directory: $HKASK_SOURCE_DIR"
        return 0
    fi

    # The root workspace Cargo.toml is a pure [workspace] manifest — the
    # `zed` package lives in crates/zed/Cargo.toml, so `grep 'name = "zed"'`
    # on the root fails. Identify the repo root by [workspace] + crates/zed/.
    if [ -f "Cargo.toml" ] && grep -q '\[workspace\]' Cargo.toml 2>/dev/null && [ -d "crates/zed" ]; then
        HKASK_SOURCE_DIR="$(pwd)"
        log "Running from within zed-kask repo: $HKASK_SOURCE_DIR"
        return 0
    fi

    # Script lives at <root>/kask/scripts/build/install.sh, so the root
    # workspace is three levels up (../../..), not two (../..). Going up only
    # two lands in kask/ — a sub-workspace that inherits deps from the root
    # and cannot build in isolation.
    # When piped via curl|bash, BASH_SOURCE[0] is empty — fall through to clone.
    if [ -n "${BASH_SOURCE[0]:-}" ] && [ -f "$(dirname "${BASH_SOURCE[0]}")/../../../Cargo.toml" ]; then
        HKASK_SOURCE_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
        log "Detected repo from script location: $HKASK_SOURCE_DIR"
        return 0
    fi

    # Resolve the version to install: explicit HKASK_VERSION wins, otherwise
    # derive from the local workspace Cargo.toml (single source of truth),
    # falling back to the hardcoded default only if Cargo.toml is unreadable.
    if [ -z "$HKASK_VERSION" ]; then
        local local_root
        local_root="$(cd "$(dirname "${BASH_SOURCE[0]:-$0}")/../../.." 2>/dev/null && pwd)"
        if [ -n "$local_root" ] && [ -f "$local_root/Cargo.toml" ]; then
            HKASK_VERSION="$(awk -F'"' '/^version *=* "/{print $2; exit}' "$local_root/Cargo.toml")"
        fi
        if [ -z "$HKASK_VERSION" ]; then
            HKASK_VERSION="0.42.5"
            log_warning "Could not derive version from Cargo.toml — using default $HKASK_VERSION"
        fi
    fi

    local clone_dir="${XDG_CACHE_HOME:-$HOME/.cache}/hkask-build"
    log "Cloning zed-kask repository (v${HKASK_VERSION})..."
    rm -rf "$clone_dir"

    # Try the requested tag. If it doesn't exist, fail hard unless the user
    # explicitly opted into fallback — silent fallback breaks reproducibility
    # (two users running the same HKASK_VERSION get different binaries).
    local clone_err
    if clone_err=$(git "${GIT_BOUND_ARGS[@]}" clone --depth 1 --branch "v${HKASK_VERSION}" "$HKASK_REPO_URL" "$clone_dir" 2>&1); then
        log "Checked out tag v${HKASK_VERSION}"
    else
        if echo "$clone_err" | grep -qE '(Remote branch.*not found|pathspec.*did not match|could not find remote branch)'; then
            if [ "${HKASK_ALLOW_FALLBACK:-false}" = "true" ]; then
                log_warning "Tag v${HKASK_VERSION} not found — HKASK_ALLOW_FALLBACK=true, cloning main branch"
                git "${GIT_BOUND_ARGS[@]}" clone --depth 1 "$HKASK_REPO_URL" "$clone_dir"
            else
                log_error "Tag v${HKASK_VERSION} not found in $HKASK_REPO_URL"
                log_error "Set HKASK_ALLOW_FALLBACK=true to fall back to main, or check the tag name."
                echo "$clone_err" >&2
                exit 1
            fi
        else
            log_error "Failed to clone repository:"
            echo "$clone_err" >&2
            exit 1
        fi
    fi
    HKASK_SOURCE_DIR="$clone_dir"
    log_success "Repository cloned to $HKASK_SOURCE_DIR"
}

# ============================================================================
# Binary release download
# ============================================================================

download_file() {
    local url="$1" destination="$2"
    if command -v curl >/dev/null 2>&1; then
        curl "${CURL_BOUND_ARGS[@]}" -fsSL --retry 2 -o "$destination" "$url"
    elif command -v wget >/dev/null 2>&1; then
        wget "${WGET_BOUND_ARGS[@]}" -nv -O "$destination" "$url"
    else
        log_error "Binary installation requires curl or wget"
        return 1
    fi
}

# install_binary_release — download the published archive for HKASK_VERSION,
# verify its checksum, extract it, and point the normal install stages at the
# extracted `bin/` directory. The source build path is never taken.
install_binary_release() {
    local version="$HKASK_VERSION"
    if [ -z "$version" ]; then
        local local_root
        local_root="$(cd "$_HKASK_INSTALL_DIR/../../.." 2>/dev/null && pwd)"
        if [ -n "$local_root" ] && [ -f "$local_root/Cargo.toml" ]; then
            version="$(awk -F'"' '/^version *=* "/{print $2; exit}' "$local_root/Cargo.toml")"
        fi
    fi
    if [ -z "$version" ]; then
        version="0.42.5"
        log_warning "Could not derive version — using default $version"
    fi
    case "$version" in
        *[!A-Za-z0-9.-]*)
            log_error "Invalid release version: $version"
            return 1
            ;;
    esac
    HKASK_VERSION="$version"

    local target
    case "$(uname -s)-$(uname -m)" in
        Linux-x86_64)  target="x86_64-unknown-linux-gnu" ;;
        Linux-aarch64) target="aarch64-unknown-linux-gnu" ;;
        *)
            log_error "Binary installation supports Linux x86_64 and aarch64 only"
            return 1
            ;;
    esac

    local root_name="zed-kask-${version}-${target}"
    local archive_name="${root_name}.tar.gz"
    local url_base="${HKASK_RELEASE_URL_BASE:-https://github.com/mdz-axo/zed-kask/releases/download/v${version}}"
    local cache_root="${XDG_CACHE_HOME:-$HOME/.cache}/hkask-binary/v${version}"

    log "Downloading zed-kask ${version} binary release..."
    rm -rf "$cache_root"
    mkdir -p "$cache_root"

    if ! download_file "$url_base/$archive_name" "$cache_root/$archive_name"; then
        log_error "Failed to download $url_base/$archive_name"
        log_error "Check that the v${version} release exists and publishes $archive_name"
        return 1
    fi
    if ! download_file "$url_base/$archive_name.sha256" "$cache_root/$archive_name.sha256"; then
        log_error "Failed to download $url_base/$archive_name.sha256"
        return 1
    fi
    if ! (cd "$cache_root" && sha256sum -c "$archive_name.sha256" >/dev/null); then
        log_error "Checksum verification failed for $archive_name"
        return 1
    fi
    log_success "Checksum verified: $archive_name"

    # Validate archive paths before extraction — a release archive must be a
    # single top-level directory with no traversal entries.
    local listing entry
    listing="$(tar -tzf "$cache_root/$archive_name")" || {
        log_error "Cannot read $archive_name"
        return 1
    }
    while IFS= read -r entry; do
        case "$entry" in
            "$root_name"|"$root_name"/*) ;;
            *)
                log_error "Archive contains an unexpected path: $entry"
                return 1
                ;;
        esac
        case "$entry" in
            *../*|*/..)
                log_error "Archive contains a path traversal entry: $entry"
                return 1
                ;;
        esac
    done <<< "$listing"

    tar -xzf "$cache_root/$archive_name" -C "$cache_root" --no-same-owner --no-same-permissions
    HKASK_SOURCE_DIR="$cache_root/$root_name"
    HKASK_BINARY_DIR="$HKASK_SOURCE_DIR/bin"

    local name
    for name in "zed-kask" "${MCP_SERVERS[@]}"; do
        if [ ! -x "$HKASK_BINARY_DIR/$name" ]; then
            log_error "Release archive is missing an executable: $name"
            return 1
        fi
    done
    run_cli_smoke_probe "$HKASK_BINARY_DIR/zed-kask" || return 1
    log_success "Binary release extracted to $HKASK_SOURCE_DIR"
}

# check_runtime_tools — media/PDF tools remain distro-managed runtime
# dependencies.
check_runtime_tools() {
    local missing=() tool
    for tool in ffmpeg ffprobe pdftotext pdftoppm pdfimages; do
        if ! command -v "$tool" >/dev/null 2>&1; then
            missing+=("$tool")
        fi
    done
    if [ "${#missing[@]}" -gt 0 ]; then
        log_warning "Missing runtime tools for full media/PDF functionality: ${missing[*]}"
        log_warning "Debian/Ubuntu: sudo apt-get install ffmpeg poppler-utils"
        log_warning "Arch: sudo pacman -S ffmpeg poppler"
    fi
}

# ============================================================================
# System dependencies — delegate to the canonical ./script/linux
# ============================================================================
#
# install.sh does NOT maintain its own dependency list. The canonical list
# lives in script/linux (shared with CI via the zed-check job in
# .github/workflows/kask-invariants.yml).
# A second list here would drift, as it did before this rewrite — the prior
# inline list omitted libasound2-dev, libfontconfig-dev, libxkbcommon-x11-dev,
# libvulkan1, libwayland-dev, and other libs required to build zed/GPUI,
# causing fresh-system source builds to fail.
#
# script/linux handles: Debian/Ubuntu, Fedora/RHEL, openSUSE, Arch, Void,
# Gentoo. It is idempotent (apt-get install is a no-op for already-installed
# packages) and tolerant of pre-existing version conflicts.

install_system_dependencies() {
    local workspace_root="$1"
    if [ ! -x "$workspace_root/script/linux" ]; then
        log_error "script/linux not found or not executable: $workspace_root/script/linux"
        return 1
    fi
    log "Installing system dependencies via script/linux (canonical)..."
    (cd "$workspace_root" && ./script/linux)
    log_success "System dependencies installed"
}

# ============================================================================
# Rust toolchain
# ============================================================================
#
# rust-toolchain.toml (at the repo root) is the canonical pin. We do NOT
# hardcode a version here — rustup's default toolchain is overridden by the
# repo's rust-toolchain.toml on the first cargo invocation inside the repo.

install_rust() {
    # A rustup shim on PATH is not a usable toolchain: `command -v rustc`
    # succeeds even when no default toolchain is configured, and the first
    # cargo invocation then fails with "rustup could not choose a version".
    # Verify both binaries actually run before declaring Rust present.
    local rust_usable=false
    if command -v rustc >/dev/null 2>&1 && command -v cargo >/dev/null 2>&1 \
        && rustc --version >/dev/null 2>&1 && cargo --version >/dev/null 2>&1; then
        rust_usable=true
    fi

    if [ "$rust_usable" = true ]; then
        log "Rust already installed: $(rustc --version)"
    else
        log "Installing Rust toolchain via rustup..."
        if [ "${CI:-}" != "true" ]; then
            if command -v rustup >/dev/null 2>&1; then
                # Rustup is present but has no usable default toolchain.
                rustup default stable
            else
                curl "${CURL_BOUND_ARGS[@]}" --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs \
                            | sh -s -- -y --default-toolchain stable
                if [ -f "$HOME/.cargo/env" ]; then
                    # shellcheck disable=SC1091
                    source "$HOME/.cargo/env"
                fi
            fi
        else
            # Loud and truthful: this branch FAILS the install — a CI image
            # without a usable toolchain must pre-provision it, not get an
            # interactive rustup. The old "skipping" message contradicted the
            # behavior: the last line before an abort must never say
            # "skipping".
            log_error "CI environment without a usable Rust toolchain — CI images must pre-provision Rust (see kask-invariants.yml); refusing an interactive rustup install"
            return 1
        fi
    fi

    # Fail closed: a shim that still cannot run rustc/cargo is not a toolchain.
    if ! rustc --version >/dev/null 2>&1 || ! cargo --version >/dev/null 2>&1; then
        log_error "Rust toolchain is not usable (rustc/cargo --version failed)"
        return 1
    fi

    # rust-toolchain.toml auto-installs the pinned components (rustfmt, clippy,
    # rust-src) on the first cargo invocation. No explicit `rustup component
    # add` needed — and silently swallowing errors with `|| true` hides real
    # failures (violates project .rules).
    log_success "Rust toolchain ready"
}

# ============================================================================
# Build and Install
# ============================================================================

# Shared server build for the release and release-fast paths (D46): the MCP
# servers are I/O daemons and always build on the cheap release-mcp profile —
# only the zed binary's profile differs between build types.
build_mcp_servers() {
    local jobs="$1"
    log "Building MCP servers and hkask-listen on the release-mcp profile..."
    local server_args=(--package hkask-listen)
    for server in "${MCP_SERVERS[@]}"; do
        server_args+=(--package "$server")
    done
    cargo build --locked --jobs "$jobs" --profile release-mcp "${server_args[@]}"
}

run_preflight_checks() {
    local workspace_root="$1"
    if [ "${HKASK_SKIP_CHECKS:-false}" = "true" ]; then
        log_warning "Skipping pre-build hygiene checks (--skip-checks / HKASK_SKIP_CHECKS=true)"
        return 0
    fi

    log "Running fast pre-build hygiene checks..."
    local check
    for check in \
        "$workspace_root/kask/scripts/build/check-zed-isolation.sh" \
        "$workspace_root/kask/scripts/check-version-sync.sh" \
        "$workspace_root/kask/scripts/check-mcp-servers.sh"; do
        if [ ! -f "$check" ]; then
            log_error "Required pre-build check is missing: $check"
            return 1
        fi
        bash "$check"
    done

    # Warn if the build volume has less than 15 GiB free (post-merge rebuilds
    # recompile most of the workspace). Advisory only — never blocks.
    local avail_kb
    avail_kb=$(df -Pk "$workspace_root" 2>/dev/null | awk 'NR==2 {print $4}')
    if [ -n "$avail_kb" ] && [ "$avail_kb" -lt 15728640 ]; then
        local avail_gib=$((avail_kb / 1048576))
        log_warning "Low disk space on $workspace_root (${avail_gib} GiB free; recommend >= 15 GiB for full rebuilds)"
    fi
}

build_hkask() {
    clone_repo
    local workspace_root="$HKASK_SOURCE_DIR"

    # Enter the workspace before any cargo invocation: rustup resolves the
    # toolchain from the current directory's rust-toolchain.toml, so running
    # the preflight checks from the caller's cwd can fail with "rustup could
    # not choose a version" even when the pinned toolchain is installed.
    log "Building zed-kask in $workspace_root..."
    cd "$workspace_root"

    run_preflight_checks "$workspace_root"

    # Cap concurrent rustc invocations. The release profile links the zed
    # binary with thin LTO — every package compiles at codegen-units=16 (the
    # D50 override; the profile-level codegen-units=1 in Cargo.toml is fully
    # overridden) — and uncapped, cargo still spawns one rustc per core
    # (24 on the dev box) and starves the machine. The cap is min(nproc, 16)
    # — 2/3 of the dev box's cores, full parallelism without starving the
    # foreground. Override with HKASK_BUILD_JOBS.
    local default_jobs
    default_jobs=$(( $(nproc) < 16 ? $(nproc) : 16 ))
    local jobs="${HKASK_BUILD_JOBS:-$default_jobs}"

    # sccache — reuse compiled deps across installs and profile switches.
    # Wired only when the binary is present (script/setup-sccache installs
    # it to ~/.local/lib/kask-sccache/, OUTSIDE target/ so a cargo clean
    # cannot delete the wrapper — the 2026-09-07 silent-uncache defect);
    # a missing wrapper must not break the install, but it must be visible
    # to the operator.
    local sccache_bin="${HKASK_SCCACHE_DIR:-$HOME/.local/lib/kask-sccache}/sccache"
    if [ -x "$sccache_bin" ]; then
        export RUSTC_WRAPPER="$sccache_bin"
        log "sccache enabled: $RUSTC_WRAPPER"
    else
        log_warning "sccache not found at $sccache_bin — building uncached (run script/setup-sccache to enable)"
    fi

    # CPU/RSS trace — the build observes itself (D46). Every install leaves
    # a quantified record of what it did to the machine: a per-sample CSV
    # (build-tree proc count, interval CPU%, RSS, busiest proc) — a burn
    # shows up as sustained high rows in the trace, not a user report. The
    # sampler is stopped with SIGTERM below, so the trace covers exactly the
    # build. Override the trace location with HKASK_BUILD_TRACE.
    local trace_file="${HKASK_BUILD_TRACE:-$workspace_root/target/build-cpu-trace.log}"
    mkdir -p "$(dirname "$trace_file")"
    bash "$(dirname "${BASH_SOURCE[0]}")/build-monitor.sh" "$trace_file" &
    local monitor_pid=$!

    local build_ok=0
    if [ "${HKASK_BUILD_TYPE:-release}" = "release" ]; then
        # Two profiles, two invocations (D46): only the zed binary keeps the
        # full release profile (thin LTO; codegen-units=16 per package under
        # the D50 override). The MCP servers are I/O daemons and build on
        # release-mcp (lto=false, codegen-units=16): parallel-friendly, no
        # one-core-per-crate pin. Building every MCP server on `release` was
        # the install CPU-burn defect.
        log "Building zed binary in release mode (thin LTO)..."
        log "Building with at most $jobs concurrent compile jobs..."
        # zed-kask: upstream parity — no default allocator divergence. The
        # 2026-09-29 D85 mimalloc default was removed 2026-09-30: it landed
        # unmeasured on the performance side while the draw-cost regression
        # (2.3–7.5 ms → 20–38 ms per draw, P7c vs 2026-09-30) appeared only
        # after it. mimalloc remains available as an opt-in feature, exactly
        # as upstream. The glibc arena-ratchet memory finding (2026-09-28) is
        # real; if it recurs, address it without a code divergence
        # (MALLOC_ARENA_MAX in the launcher) and re-measure.
        if cargo build --locked --jobs "$jobs" --release --package zed --package zed_ardia_host; then
            build_mcp_servers "$jobs" && build_ok=1
        fi
    else
        # --fast: the release-fast profile (lto=false, codegen-units=16,
        # debug=full, inherits release → debug_assertions OFF) — quick
        # rebuilds with parity flags, and full debug symbols so debugger
        # workflows keep working. Dev-profile installs are removed: they
        # shipped a debug_assertions-on daily-driver (the 2026-10-02
        # "rebuilt and worse" incident, two-symptom findings §7.9).
        log "Building zed binary on the release-fast profile (release flags, no LTO)..."
        log "Building with at most $jobs concurrent compile jobs..."
        if cargo build --locked --jobs "$jobs" --profile release-fast --package zed --package zed_ardia_host; then
            build_mcp_servers "$jobs" && build_ok=1
        fi
    fi

    # Stop the sampler before reporting. SIGTERM (wait status 143) is the
    # expected shutdown; an early exit, kill failure, or missing trace is not.
    local monitor_rc=0 monitor_kill_rc=0 monitor_was_running=false
    if kill -0 "$monitor_pid" 2>/dev/null; then
        monitor_was_running=true
        kill "$monitor_pid" 2>/dev/null || monitor_kill_rc=$?
    fi
    if [ "$monitor_kill_rc" -eq 0 ]; then
        wait "$monitor_pid" 2>/dev/null || monitor_rc=$?
    fi

    if [ "$build_ok" -ne 1 ]; then
        log_error "Build failed — CPU/RSS trace left at $trace_file"
        return 1
    fi
    if [ "$monitor_kill_rc" -ne 0 ]; then
        log_error "Build monitor could not be stopped (kill exit $monitor_kill_rc) — trace may be incomplete: $trace_file"
        return 1
    fi
    if [ "$monitor_was_running" = false ]; then
        log_error "Build monitor exited before shutdown (exit $monitor_rc) — trace may be incomplete: $trace_file"
        return 1
    fi
    if [ "$monitor_rc" -ne 0 ] && [ "$monitor_rc" -ne 143 ]; then
        log_error "Build monitor failed (exit $monitor_rc) — trace may be incomplete: $trace_file"
        return 1
    fi
    if [ ! -f "$trace_file" ] || [ ! -s "$trace_file" ]; then
        log_error "Build monitor left no readable trace at $trace_file"
        return 1
    fi

    log "CPU/RSS trace written to $trace_file"
    if [ -x "$sccache_bin" ]; then
        local sccache_summary
        sccache_summary=$("$sccache_bin" --show-stats 2>/dev/null | awk '/Compile requests|Cache hits / {printf "%s; ", $0}')
        if [ -n "$sccache_summary" ]; then
            log "sccache: $sccache_summary"
        fi
    fi
    log_success "Build complete"
}

# install_binaries — compute the profile output dirs for the configured
# build type and publish them via publish_binaries (install-common.sh):
# staged copies, per-file atomic rename, stale sweep — the working
# installation is never deleted before its replacements are verified and
# staged (the former prepare_install_dir + install_binary pair deleted
# first, so a failure after deletion removed a working install).
#
# Strip policy: release builds strip (binary size); --fast (release-fast)
# keeps the full debug symbols the profile builds — its documented purpose
# is debugger workflows, and stripping at install would silently break
# that promise. (Both install-time profiles — release-fast and
# release-mcp — split their DWARF into .dwo sidecars under the target
# tree — split-debuginfo = "unpacked" — so the linked binaries stay small
# in every install mode; the sidecars carry the symbols.)
install_binaries() {
    local workspace_root="$HKASK_SOURCE_DIR"
    local zed_profile_dir mcp_profile_dir strip_binaries
    if [ "$HKASK_BINARY_MODE" = "true" ]; then
        # Binary mode: the verified archive already carries stripped release
        # binaries and its own provenance file. Publish them through the same
        # atomic staging path as a source install; do not re-strip.
        zed_profile_dir="$HKASK_BINARY_DIR"
        mcp_profile_dir="$HKASK_BINARY_DIR"
        strip_binaries=false
    elif [ "${HKASK_BUILD_TYPE:-release}" = "release" ]; then
        # Profile dirs (D46): release mode takes the zed binary from
        # target/release. The MCP servers always come from target/release-mcp.
        zed_profile_dir="$workspace_root/target/release"
        mcp_profile_dir="$workspace_root/target/release-mcp"
        strip_binaries=true
    else
        # --fast (release-fast) takes the zed binary from target/release-fast.
        # Default: publish unstripped (the profile documents debugger
        # workflows, and stripping at install would silently break that
        # promise). HKASK_STRIP_FAST=true (2026-11-02) strips the --fast
        # publication too: the DWARF split already carried the symbols to
        # the .dwo sidecars under the target tree, so the strip removes
        # only the embedded address/line tables (~815 MB on the zed
        # binary), and post-mortem debugging resolves against the
        # unstripped target/release-fast copies.
        zed_profile_dir="$workspace_root/target/release-fast"
        mcp_profile_dir="$workspace_root/target/release-mcp"
        if [ "$HKASK_STRIP_FAST" = "true" ]; then
            strip_binaries=true
            log "HKASK_STRIP_FAST=true: stripping the --fast publication"
        else
            strip_binaries=false
        fi
    fi
    # Publish a complete engine/host generation before replacing the launcher.
    local engine_cache="${HKASK_ARDIA_ENGINE_DIR:-${XDG_CACHE_HOME:-$HOME/.cache}/zed-kask/ardia-engine}"
    install_ardia_engine "$engine_cache"
    publish_ardia_runtime "$engine_cache/ardiacore-linux-x64" \
        "$zed_profile_dir/libzed_ardia_host.so" "$INSTALL_DIR" "$strip_binaries"
    if [ "$HKASK_BINARY_MODE" = "true" ]; then
            publish_binaries "$zed_profile_dir" "$mcp_profile_dir" "$strip_binaries" "Publishing pre-stripped release archive"
        else
            publish_binaries "$zed_profile_dir" "$mcp_profile_dir" "$strip_binaries"
        fi
    if [ -x "$mcp_profile_dir/hkask-listen" ]; then
        cp -f "$mcp_profile_dir/hkask-listen" "$BIN_DIR/hkask-listen.tmp" && mv -f "$BIN_DIR/hkask-listen.tmp" "$BIN_DIR/hkask-listen"
    fi

    # Stamp build provenance beside the installed binaries so live debugging
    # can tell which commit, upstream base, and profile produced $BIN_DIR.
    local git_sha upstream_base build_ver
    if [ "$HKASK_BINARY_MODE" = "true" ] && [ -f "$workspace_root/.zed-kask-build-info" ]; then
        cp "$workspace_root/.zed-kask-build-info" "$BIN_DIR/.zed-kask-build-info" || return 1
    else
        git_sha=$(git -C "$workspace_root" rev-parse --short HEAD 2>/dev/null || echo "unknown")
        upstream_base=$(git -C "$workspace_root" merge-base HEAD upstream/main 2>/dev/null | cut -c1-10 || echo "unknown")
        build_ver=$(awk -F'"' '/^version *=* "/{print $2; exit}' "$workspace_root/Cargo.toml" 2>/dev/null || echo "unknown")
        cat > "$BIN_DIR/.zed-kask-build-info" <<EOF
commit=$git_sha
upstream_base=$upstream_base
version=$build_ver
profile=${HKASK_BUILD_TYPE:-release}
built_at_utc=$(date -u +%Y-%m-%dT%H:%M:%SZ)
EOF
    fi
    record_installed_binaries
}

# release_channel — the release channel the source tree carries
# (crates/zed/RELEASE_CHANNEL; RELEASE_CHANNEL env or "dev" fallback). One
# home for the channel read shared by install_icon, install_desktop_entry,
# and verify_installation.
release_channel() {
    local workspace_root="$1"
    if [ -f "$workspace_root/crates/zed/RELEASE_CHANNEL" ]; then
        echo "$(< "$workspace_root/crates/zed/RELEASE_CHANNEL")"
    else
        echo "${RELEASE_CHANNEL:-dev}"
    fi
}

# kask_app_id_for_channel — the release-channel app_id (must match
# ReleaseChannel::app_id in crates/release_channel). One home for the
# channel→app_id mapping shared by install_icon, install_desktop_entry, and
# verify_installation — the former per-function case blocks drifted from
# verify_installation's hardcoded stable name, which failed nightly/preview
# channel trees after a successful install.
kask_app_id_for_channel() {
    case "$1" in
        stable)  echo "dev.zed-kask.Zed-Kask" ;;
        nightly) echo "dev.zed-kask.Zed-Kask-Nightly" ;;
        preview) echo "dev.zed-kask.Zed-Kask-Preview" ;;
        *)       echo "dev.zed-kask.Zed-Kask" ;;
    esac
}

# install_icon — install the zed-kask icon into the hicolor theme so the
# running application's window has a proper icon in the taskbar/dock.
#
# NOTE: the hicolor icon alone is NOT sufficient on GNOME. GNOME Shell
# resolves the taskbar/dock icon by matching the window's app_id to a
# .desktop file (filename + StartupWMClass) and reading its Icon= — for a
# window with no matching .desktop, GNOME shows a GENERIC icon, not a themed
# lookup of the app_id. So install_desktop_entry (below) is what actually
# makes the icon appear; this function supplies the named icon it references.
#
# zed-kask is a CLI development tool and must NOT pollute the app launcher,
# dock, or file associations. The .desktop installed by install_desktop_entry
# is NoDisplay=true with NO MimeType and NO Keywords, so it is invisible to
# the launcher and cannot collide with the user's real Zed install (per the
# .rules "zed-kask .desktop files must never collide with upstream Zed").
#
# On Wayland the compositor (GNOME Shell, KDE) resolves the taskbar/dock icon
# by looking up the xdg_toplevel app_id as an icon name in the hicolor theme.
# The app_id is dev.zed-kask.Zed-Kask (see ReleaseChannel::app_id in
# crates/release_channel/src/lib.rs), so the icon MUST be installed under that
# name — a bare "zed-kask" name is never looked up and the WM falls back to a
# generic icon. We also install the friendly "zed-kask" alias for human
# inspection; it is not load-bearing.
install_icon() {
    local workspace_root="$HKASK_SOURCE_DIR"

    local data_root
    if [ "${HKASK_SYSTEM_INSTALL:-false}" = "true" ]; then
        data_root="/usr/local/share"
    else
        data_root="${XDG_DATA_HOME:-$HOME/.local/share}"
    fi

    # Install icons at multiple resolutions so the WM always finds a crisp
    # variant. Some desktop shells (GNOME on HiDPI, KDE) prefer the 1024x1024
    # entry and fall back to 512x512.
    local icon_dir_512="$data_root/icons/hicolor/512x512/apps"
    local icon_dir_1024="$data_root/icons/hicolor/1024x1024/apps"
    mkdir -p "$icon_dir_512" "$icon_dir_1024"

    local channel
    channel="$(release_channel "$workspace_root")"
    local icon_suffix=""
    if [ "$channel" != "stable" ]; then
        icon_suffix="-$channel"
    fi
    local src_icon="$workspace_root/kask/assets/icons/app-icon${icon_suffix}.png"
    local src_icon_2x="$workspace_root/kask/assets/icons/app-icon${icon_suffix}@2x.png"
    if [ ! -f "$src_icon" ]; then
        src_icon="$workspace_root/kask/assets/icons/app-icon.png"
        src_icon_2x="$workspace_root/kask/assets/icons/app-icon@2x.png"
    fi
    if [ ! -f "$src_icon" ]; then
        log_error "No source icon found at $src_icon"
        return 1
    fi

    # app_id must match ReleaseChannel::app_id() in crates/release_channel.
    local app_id_name
    app_id_name="$(kask_app_id_for_channel "$channel")"

    local name
    for name in "$app_id_name" "zed-kask"; do
        assert_not_zed_owned_path "$icon_dir_512/$name.png" "icon write" || return 1
        assert_not_zed_owned_path "$icon_dir_1024/$name.png" "icon write" || return 1

        cp "$src_icon" "$icon_dir_512/$name.png"
        if ! cmp -s "$src_icon" "$icon_dir_512/$name.png"; then
            log_error "Installed icon does not match its source: $icon_dir_512/$name.png"
            return 1
        fi
        log "Installed icon: $icon_dir_512/$name.png"

        if [ -f "$src_icon_2x" ]; then
            cp "$src_icon_2x" "$icon_dir_1024/$name.png"
            if ! cmp -s "$src_icon_2x" "$icon_dir_1024/$name.png"; then
                log_error "Installed icon does not match its source: $icon_dir_1024/$name.png"
                return 1
            fi
            log "Installed icon: $icon_dir_1024/$name.png"
        fi
    done

    # Best-effort icon cache refresh; failures are warned about by the helper.
    local hicolor_root="$data_root/icons/hicolor"
    refresh_icon_cache "$hicolor_root"
}

# install_desktop_entry — install a NoDisplay .desktop entry that binds the
# zed-kask window's Wayland app_id / X11 WM_CLASS to its icon. This is the
# mechanism GNOME Shell actually uses to resolve the taskbar/dock icon: it
# matches the window's app_id to a .desktop file (by filename + StartupWMClass)
# and reads Icon=. Without it GNOME shows a generic icon for the window — the
# hicolor themed-icon-by-app_id fallback is NOT reliable on modern GNOME, so
# the icon installed by install_icon alone never reached the taskbar.
#
# This does NOT register zed-kask in the app launcher/dock or file
# associations: NoDisplay=true hides it from menus, and it declares NO
# MimeType and NO Keywords, so it cannot collide with the user's real Zed
# install (per the .rules "zed-kask .desktop files must never collide with
# upstream Zed" — only x-scheme-handler/zed-kask and Keywords=zed-kask are
# permitted, and we declare neither). It is purely a window→icon binding.
# The filename and StartupWMClass equal the release-channel app_id (see
# ReleaseChannel::app_id in crates/release_channel/src/lib.rs), matching the
# app_id the GPUI window advertises on Wayland (xdg_toplevel.set_app_id) and
# WM_CLASS on X11.
install_desktop_entry() {
    local workspace_root="$HKASK_SOURCE_DIR"

    local data_root
    if [ "${HKASK_SYSTEM_INSTALL:-false}" = "true" ]; then
        data_root="/usr/local/share"
    else
        data_root="${XDG_DATA_HOME:-$HOME/.local/share}"
    fi

    local app_id_name
    app_id_name="$(kask_app_id_for_channel "$(release_channel "$workspace_root")")"

    local apps_dir="$data_root/applications"
    local desktop_file="$apps_dir/$app_id_name.desktop"
    assert_not_zed_owned_path "$desktop_file" "desktop entry write" || return 1
    mkdir -p "$apps_dir"

    # NoDisplay=true: invisible to launcher/dock/menus (no pollution, no
    # collision with upstream Zed). No MimeType/Keywords: zero file-association
    # surface. Icon + StartupWMClass = app_id: binds the window to the icon.
    cat > "$desktop_file" <<EOF
[Desktop Entry]
Type=Application
Name=Zed-Kask
Comment=Zed-Kask editor
Exec=zed-kask %U
Icon=$app_id_name
StartupWMClass=$app_id_name
Terminal=false
NoDisplay=true
EOF

    # Defensive: the .desktop must never carry upstream-Zed-colliding content.
    if grep -Eq 'text/plain|application/x-zerosize|x-scheme-handler/zed;|Keywords=zed;' "$desktop_file"; then
        log_error "desktop entry contains forbidden (upstream-colliding) content: $desktop_file"
        rm -f "$desktop_file"
        return 1
    fi

    log "Installed desktop entry: $desktop_file"

    # Best-effort: refresh the desktop database so the running GNOME Shell's
    # AppSystem reloads and picks up the new entry (it monitors this dir).
    refresh_desktop_database "$apps_dir"
}

setup_environment() {
    log "Setting up environment..."

    # Add zed-kask to PATH (delegates to install-common.sh).
    add_to_path

    # Also export for this script's process. Runtime config/data directories
    # are created by the application under the `zed-kask` app id (D28); the
    # installer does not pre-create the stale `hkask` paths.
    export PATH="$BIN_DIR:$PATH"

    log_success "Environment configured"
}

# ============================================================================
# Corpus bundles — the distribution stage of the corpus pipeline
# ============================================================================
#
# The corpus stage (install_corpus_bundle / install_corpus_bundles, the
# registry constants, and the federated-registration helpers) lives in
# install-common.sh — the same testability move as uninstall_hkask: this
# script runs `main "$@"` at the bottom and is not sourceable, and the
# conformance gate (build/check-install-best-practices.sh) exercises the
# corpus functions directly against a file:// fixture. The stage is
# idempotent by run identity (a machine already holding the bundle's run
# does not re-download), resumable (interrupted parts continue via
# curl -C -), and assembles the database atomically (a failed assembly
# preserves the working registration).

# ============================================================================
# Verification
# ============================================================================

verify_installation() {
    local corpus_status="${1:-unknown}"
    log "Verifying installation..."
    # Every check names its evidence class: [installed] = file presence,
    # [runtime-tested] = a process probe, [skipped] = not exercised here.
    # An unperformed check is never reported as success — the final
    # "Installation complete!" refers to the file layout and the CLI smoke
    # probe only.

    if [ ! -f "$BIN_DIR/zed-kask" ]; then
        log_error "Binary not found at $BIN_DIR/zed-kask"
        return 1
    fi

    # zed-kask is the Zed editor binary — it has no --version flag, so we
    # report the file size as a sanity check that the binary is non-empty.
    local binary_size
    binary_size=$(stat -c%s "$BIN_DIR/zed-kask" 2>/dev/null || echo "unknown")
    log "[installed] CLI: $BIN_DIR/zed-kask (${binary_size} bytes)"
    if [ -f "$BIN_DIR/.zed-kask-build-info" ]; then
        log "[installed] Build info: $(tr '\n' ' ' < "$BIN_DIR/.zed-kask-build-info")"
    fi

    # Runtime smoke probe: --help exercises the binary's CLI path with a hard
    # timeout. A presence check cannot catch a wrong-architecture, hung, or
    # otherwise unrunnable binary; this can.
    run_cli_smoke_probe "$BIN_DIR/zed-kask" || return 1

    local icon_data_root
    if [ "${HKASK_SYSTEM_INSTALL:-false}" = "true" ]; then
        icon_data_root="/usr/local/share"
    else
        icon_data_root="${XDG_DATA_HOME:-$HOME/.local/share}"
    fi
    # The app_id-named icon is the one the Wayland compositor resolves for the
    # taskbar/dock (see install_icon). The app_id is channel-derived — a
    # nightly/preview tree installs under a different name than stable, so
    # verifying a hardcoded stable name would fail those channels.
    local app_id_name
    app_id_name="$(kask_app_id_for_channel "$(release_channel "$HKASK_SOURCE_DIR")")"
    local installed_icon="$icon_data_root/icons/hicolor/512x512/apps/${app_id_name}.png"
    if [ ! -s "$installed_icon" ]; then
        log_error "Icon not found or empty at $installed_icon"
        return 1
    fi
    log "[installed] Icon: $installed_icon ($(stat -c%s "$installed_icon" 2>/dev/null || echo "unknown") bytes)"

    # The NoDisplay .desktop entry is what GNOME actually uses to bind the
    # window's app_id to the icon (see install_desktop_entry). Without it the
    # taskbar shows a generic icon even though the hicolor icon is present.
    local installed_desktop="$icon_data_root/applications/${app_id_name}.desktop"
    if [ ! -s "$installed_desktop" ]; then
        log_error "Desktop entry not found or empty at $installed_desktop"
        return 1
    fi
    log "[installed] Desktop entry: $installed_desktop"

    # Check MCP server binaries
    local mcp_count=0
    for server in "${MCP_SERVERS[@]}"; do
        if [ -x "$BIN_DIR/$server" ]; then
            mcp_count=$((mcp_count + 1))
        else
            log_error "[installed] MCP server missing or not executable: $server"
        fi
    done
    log "[installed] MCP servers: $mcp_count/${#MCP_SERVERS[@]} available"
    if [ "$mcp_count" -ne "${#MCP_SERVERS[@]}" ]; then
        return 1
    fi
    verify_external_mcp_servers "installed" || return 1

    local elan_home="${ELAN_HOME:-$HOME/.elan}"
    if [ ! -x "$elan_home/bin/lake" ]; then
        log_error "Pinned Lean/Lake toolchain launcher missing: $elan_home/bin/lake"
        return 1
    fi
    log "[installed] Lean/Lake launcher: $elan_home/bin/lake"

    # Corpus registrations — the shared generation predicate checks every
    # registered file, metadata hash, commit/receipt schema, and any available
    # live database digest. A failed or skipped stage never reports [installed].
    # Legacy multi-part bundles without a whole-database digest also report
    # [skipped], because runtime admission fails them closed pending re-export.
    local corpus_registry="$HKASK_SOURCE_DIR/$CORPUS_REGISTRY_RELATIVE"
    local c_bundle_list="" c_enumeration_ok=false
    if [ -d "$corpus_registry" ]; then
        if c_bundle_list=$(find "$corpus_registry" -name bundle.json -print); then
            if c_bundle_list=$(sort <<< "$c_bundle_list"); then
                c_enumeration_ok=true
            else
                log "[skipped] Corpus bundle sort failed: $corpus_registry"
            fi
        else
            log "[skipped] Corpus bundle enumeration failed: $corpus_registry"
        fi
    fi
    if [ "$c_enumeration_ok" = true ]; then
        local c_bundle c_sid c_db c_bundle_db_digest c_generation_rc
        while IFS= read -r c_bundle; do
            [ -n "$c_bundle" ] || continue
            if ! c_sid="$(jq -r '.source_id // empty' "$c_bundle" 2>/dev/null)"; then
                log "[skipped] Corpus bundle could not be read: $c_bundle"
                continue
            fi
            if [ -z "$c_sid" ]; then
                log "[skipped] Corpus bundle has no source_id: $c_bundle"
                continue
            fi
            if [ "$corpus_status" != "ok" ]; then
                log "[skipped] Corpus registration: $c_sid (corpus stage $corpus_status)"
                continue
            fi
            if ! c_db="$(corpus_registered_field "$c_sid" database_path)"; then
                log "[skipped] Corpus registration could not be read: $c_sid"
                continue
            fi
            if ! c_bundle_db_digest="$(corpus_bundle_database_digest "$c_bundle")"; then
                log "[skipped] Corpus registration: $c_sid has an invalid bundle database digest"
                continue
            fi
            if [ -z "$c_bundle_db_digest" ]; then
                log "[skipped] Corpus registration: $c_sid has no whole-database digest; runtime admission requires re-export"
                continue
            fi
            if corpus_generation_current "$c_sid" "$c_bundle" "$c_bundle_db_digest"; then
                log "[installed] Corpus registration: $c_sid ($c_db)"
            else
                c_generation_rc=$?
                if [ "$c_generation_rc" -eq 2 ]; then
                    log "[skipped] Corpus registration could not be evaluated: $c_sid"
                else
                    log "[skipped] Corpus registration: $c_sid not complete"
                fi
            fi
        done <<< "$c_bundle_list"
    fi

    # Check symlink in /usr/local/bin
    if [ -L "$SYSTEM_BIN/zed-kask" ]; then
        log "[installed] Symlink: $SYSTEM_BIN/zed-kask → $(readlink "$SYSTEM_BIN/zed-kask")"
    fi

    # Honest coverage: what this verification did NOT exercise. Functional
    # checks beyond the CLI smoke probe belong to the runtime's own startup,
    # not the installer.
    log "[skipped] MCP server function, TLS, and corpus recall are not exercised by the installer"

    # Check if zed-kask is reachable via PATH
    if command -v zed-kask >/dev/null 2>&1; then
        log_success "zed-kask is in PATH: $(command -v zed-kask)"
    else
        log_warning "zed-kask command not yet in PATH for this shell session"
        log "The PATH will take effect in new shell sessions. For now:"
        log "  export PATH=\"$BIN_DIR:\$PATH\""
    fi
}

# ============================================================================
# Uninstall
# ============================================================================
# uninstall_hkask lives in install-common.sh (shared with the regression
# test kask/scripts/build/check-uninstall-paths.sh, which sources
# install-common.sh to exercise it). The --uninstall dispatch in main() below
# calls it; install.sh itself is not sourceable (it runs `main "$@"` at the
# bottom), so the function had to move to install-common.sh to be testable.

# ============================================================================
# Help
# ============================================================================

show_help() {
    cat << EOF
hKask Installation Script

Installs zed-kask and the kask MCP servers. By
default it builds from a git tag; --binary downloads a published binary
release instead.

Usage: $0 [OPTIONS]

Options:
    --install           Install hKask (default)
    --binary            Install the published binary release
    --source            Build from source instead of downloading a binary (default)
    --uninstall         Remove hKask
    --build-only        Build without installing (source mode)
    --fast              Source mode: release-fast profile (parity flags, no LTO)
    --system            Install system-wide (symlink in /usr/local/bin)
    --skip-deps         Source mode: skip system dependency installation
    --skip-rust         Source mode: skip Rust installation
    --skip-corpora      Skip installing the corpus bundles (reference libraries)
    --skip-checks       Source mode: skip pre-build hygiene checks
    --ardia-engine      Download and verify the pinned Ardia browser engine only
                        (also provisioned by normal installation) into HKASK_ARDIA_ENGINE_DIR or
                        ~/.cache/zed-kask/ardia-engine. No sudo.
    --ardia-cli         Download, verify, and stage only Ardia's official Command Line
                        plugin and its default-enable request in the embedded profile for
                        canonical activation at editor startup (also provisioned by normal
                        installation). Restart the editor after staging. The ardia launcher
                        must be on PATH. Canonical activation and program linking are
                        Ardia's at editor startup; the installer records the program's
                        control approval when it is already current and probes the answer
                        only with HKASK_ARDIA_CONTROL_PROBE=true. The MCP handshake itself
                        is NOT RUN.
    --ardia-data-dir DIR Embedded Ardia profile directory (default: \$XDG_DATA_HOME/zed-kask/ardia-browser
                        or \$HOME/.local/share/zed-kask/ardia-browser). Relative values always resolve
                        under the default data root; with --user-data-dir, use an absolute profile here.
    --install-dir DIR   Install to custom directory (default: \$HOME/.local)
    --help              Show this help message

Environment Variables:
    HKASK_VERSION         Tag to install (default: derived from workspace
                          Cargo.toml version, or 0.42.5 if unreadable)
    HKASK_BINARY_MODE     true for --binary, false for --source
    HKASK_RELEASE_URL_BASE Directory containing release archives
                          (default: the v<version> GitHub release)
    HKASK_BUILD_TYPE      Source mode: release or release-fast (default: release)
    HKASK_STRIP_FAST      --fast only: strip the publication at install
                          (default: false — the profile documents debugger
                          workflows and ships unstripped; the strip removes
                          only the embedded address/line tables)
    HKASK_SOURCE_DIR      Use existing source directory instead of cloning
    HKASK_REPO_URL        Git repository URL
    HKASK_ALLOW_FALLBACK  Allow silent fallback to main if tag missing (default: false)
    INSTALL_DIR           Installation directory (default: $HOME/.local)
    HKASK_SYSTEM_INSTALL  Force system-wide install (same as --system; default: false)
    HKASK_REMOVE_CONFIG   Remove config and data on uninstall (default: false)
    HKASK_CORPUS_URL_BASE Release URL base for corpus bundles
                          (default: the zed-kask GitHub releases; each corpus
                          reads the release_tag pinned by its bundle.json —
                          corpus-<id>-<run_id>; legacy manifests fall back to
                          the frozen rolling corpus-<id> tag)
    HKASK_CORPUS_LOCK_TIMEOUT Seconds to wait for another corpus publisher
                          (default: 3600; 0 fails immediately)
    HKASK_ARDIA_DATA_DIR Embedded Ardia browser profile directory (default: the zed-kask data
                          directory plus /ardia-browser; shared by installer, host, and MCP;
                          relative values always resolve under the default data root)
    HKASK_ARDIA_CLI_URL  Offline mirror for the catalog-pinned Command Line plugin archive
                          (default: the pinned GitHub release; file:// is supported; bytes must
                          match the bundled catalog SHA-256; custom version/SHA overrides are refused)
    HKASK_ARDIA_CLI_LOCK_TIMEOUT Seconds to wait for another CLI installer (default: 120)
    HKASK_ARDIA_CONTROL_REQUIRE_APPROVAL
                          Fail the install when Ardia has not approved the ardia program
                          (default: false — the state is reported without failing; true makes it fatal)
    HKASK_ARDIA_CONTROL_PROBE
                          Probe Ardia's answer during the install and report
                          approved/waiting/denied (default: false — an install does not ring
                          the doorbell; the recorded entry is verified at first use)
    HKASK_ARDIA_CONTROL_PROBE_TIMEOUT
                          Seconds the control-approval probe may wait for Ardia's answer
                          (default: 15)

Runtime tools for full media/PDF functionality (not installed automatically):
    ffmpeg ffprobe pdftotext pdftoppm pdfimages
    Debian/Ubuntu: sudo apt-get install ffmpeg poppler-utils

Examples:
    # Install the published binary release
    curl -fsSL https://raw.githubusercontent.com/mdz-axo/zed-kask/v0.42.5/script/install.sh | bash -s -- --binary

    # Build and install from the pinned source tag
    curl -fsSL https://raw.githubusercontent.com/mdz-axo/zed-kask/v0.42.5/script/install.sh | bash -s -- --source

    # Quick rebuild from an existing checkout (parity flags, no LTO)
    bash kask/scripts/build/install.sh --source --fast --skip-deps

    # Install with custom directory
    INSTALL_DIR=/opt/hkask bash install.sh --binary

    # Uninstall
    bash install.sh --uninstall

    # Uninstall with config
    HKASK_REMOVE_CONFIG=true bash install.sh --uninstall

    # Stage only Ardia's official Command Line plugin and its default-enable request;
    # when the program is already current the control approval is recorded and verified;
    # restart the editor for canonical activation and program link; MCP handshake NOT RUN
    bash kask/scripts/build/install.sh --ardia-cli

EOF
}

# ============================================================================
# Main
# ============================================================================

# The Ardia browser engine the browser panel is being built on: the Chromium
# build Ardia publishes per engine key. Normal installation combines these
# engine resources with the matching Zed host library in an immutable runtime.
# Pinned to Ardia source 9bba5d7d248be7a3733acef21f3f3f218c64a5e5.
ARDIA_ENGINE_KEY="256880bff0f2fddcd1e32e7e91d05e30d2853eaa"
ARDIA_ENGINE_TAG="engine-${ARDIA_ENGINE_KEY:0:12}"
ARDIA_ENGINE_ARCHIVE="ArdiaCore-${ARDIA_ENGINE_KEY:0:12}-linux-x64.tar.xz"
ARDIA_ENGINE_SHA256="e7d6a25bf2556e764cb85aff65fb96c2c3c176d0221b9aed7b2ec8a53429c28e"
ARDIA_ENGINE_URL_BASE="https://github.com/ardia-browser/ardia/releases/download/${ARDIA_ENGINE_TAG}"

install_ardia_engine() {
    local dir="$1"
    local archive_path="$dir/$ARDIA_ENGINE_ARCHIVE"
    local extracted="$dir/ardiacore-linux-x64"
    mkdir -p "$dir" || {
        log_error "Could not create the Ardia engine directory $dir"
        return 1
    }
    if [ -f "$extracted/manifest.json" ] && grep -q "$ARDIA_ENGINE_KEY" "$extracted/manifest.json"; then
        log_success "Ardia engine $ARDIA_ENGINE_TAG already present in $dir"
        return 0
    fi
    log "Downloading the Ardia browser engine ($ARDIA_ENGINE_TAG, about 120 MB)..."
    curl "${CURL_BOUND_ARGS[@]}" -fLSs -o "$archive_path.sha256" "$ARDIA_ENGINE_URL_BASE/$ARDIA_ENGINE_ARCHIVE.sha256" || {
        log_error "Could not download the engine checksum"
        return 1
    }
    curl "${CURL_BOUND_ARGS[@]}" -fLSs -o "$archive_path" "$ARDIA_ENGINE_URL_BASE/$ARDIA_ENGINE_ARCHIVE" || {
        log_error "Could not download $ARDIA_ENGINE_ARCHIVE"
        return 1
    }
    if ! (cd "$dir" && sha256sum -c "$ARDIA_ENGINE_ARCHIVE.sha256" >/dev/null 2>&1); then
        log_error "The engine archive does not match its published checksum; not extracting it"
        return 1
    fi
    if [ "${ARDIA_ENGINE_SHA256}" != "$(cut -d' ' -f1 "$archive_path.sha256")" ]; then
        log_error "The published checksum changed from the pinned one; review the pin before using this engine"
        return 1
    fi
    tar -xf "$archive_path" -C "$dir" || {
        log_error "Could not extract the engine archive"
        return 1
    }
    rm -f "$archive_path" "$archive_path.sha256"
    log_success "Ardia engine $ARDIA_ENGINE_TAG verified and unpacked in $dir"
}

main() {
    local action="install"
    local skip_deps=false
    local skip_rust=false
    local ardia_engine_dir="${HKASK_ARDIA_ENGINE_DIR:-${XDG_CACHE_HOME:-$HOME/.cache}/zed-kask/ardia-engine}"
    local skip_corpora=false
    local saw_system="${HKASK_SYSTEM_INSTALL:-false}"
    local saw_install_dir=false
    local install_dir_arg=""

    while [[ $# -gt 0 ]]; do
        case $1 in
            --install)
                action="install"
                shift
                ;;
            --binary)
                HKASK_BINARY_MODE="true"
                shift
                ;;
            --source)
                HKASK_BINARY_MODE="false"
                shift
                ;;
            --uninstall)
                action="uninstall"
                shift
                ;;
            --build-only)
                action="build-only"
                shift
                ;;
            --fast)
                HKASK_BUILD_TYPE="release-fast"
                shift
                ;;
            --system)
                saw_system=true
                HKASK_SYSTEM_INSTALL="true"
                shift
                ;;
            --skip-deps)
                skip_deps=true
                shift
                ;;
            --skip-rust)
                skip_rust=true
                shift
                ;;
            --skip-corpora)
                skip_corpora=true
                shift
                ;;
            --ardia-engine)
                action="ardia-engine"
                shift
                ;;
            --ardia-cli)
                action="ardia-cli"
                shift
                ;;
            --ardia-data-dir)
                if [ $# -lt 2 ]; then
                    log_error "--ardia-data-dir requires a directory argument"
                    exit 1
                fi
                export HKASK_ARDIA_DATA_DIR="$2"
                shift 2
                ;;
            --ardia-engine-dir)
                if [ $# -lt 2 ]; then
                    log_error "--ardia-engine-dir requires a directory argument"
                    exit 1
                fi
                ardia_engine_dir="$2"
                HKASK_ARDIA_ENGINE_DIR="$2"
                shift 2
                ;;
            --skip-checks)
                HKASK_SKIP_CHECKS="true"
                shift
                ;;
            --install-dir)
                if [ $# -lt 2 ]; then
                    log_error "--install-dir requires a directory argument"
                    exit 1
                fi
                saw_install_dir=true
                install_dir_arg="$2"
                shift 2
                ;;
            --help)
                show_help
                exit 0
                ;;
            *)
                log_error "Unknown option: $1"
                show_help
                exit 1
                ;;
        esac
    done

    # Dev-profile installs are removed (2026-10-02 incident, two-symptom
    # findings §7.9): the installer produces release-class binaries only.
    # --fast is the quick-rebuild path; a dev-profile build is a plain
    # `cargo build` in the repo, not an install.
    case "${HKASK_BUILD_TYPE:-release}" in
        release | release-fast) ;;
        *)
            log_error "HKASK_BUILD_TYPE must be 'release' or 'release-fast' (got '${HKASK_BUILD_TYPE}')"
            log_error "Dev-profile installs are removed — use --fast for quick rebuilds (parity flags, full debug symbols)."
            exit 1
            ;;
    esac

    # --fast only: strip the publication. The default (false) ships the
    # profile's full debug symbols — its documented purpose is debugger
    # workflows. true strips them at install (the .dwo sidecars carry the
    # symbols either way; the strip removes only the embedded address/line
    # tables).
    case "${HKASK_STRIP_FAST:-false}" in
        true | false) ;;
        *)
            log_error "HKASK_STRIP_FAST must be 'true' or 'false' (got '${HKASK_STRIP_FAST}')"
            exit 1
            ;;
    esac
    case "$HKASK_BINARY_MODE" in
        true | false) ;;
        *)
            log_error "HKASK_BINARY_MODE must be 'true' or 'false' (got '$HKASK_BINARY_MODE')"
            exit 1
            ;;
    esac
    case "${HKASK_SYSTEM_INSTALL:-false}" in
        true | false) ;;
        *)
            log_error "HKASK_SYSTEM_INSTALL must be 'true' or 'false' (got '${HKASK_SYSTEM_INSTALL:-}')"
            exit 1
            ;;
    esac
    if [ "$HKASK_BINARY_MODE" = "true" ] && [ "$action" != "install" ]; then
        log_error "--binary is only valid with --install"
        exit 1
    fi

    # System installation (--system or HKASK_SYSTEM_INSTALL=true) and
    # --install-dir are mutually exclusive: the former uses fixed system paths
    # (/usr/local/libexec/hkask), while the latter uses a user-specified prefix.
    # Combining them is a user error — reject it rather than silently
    # discarding one (BH-19).
    if [ "$saw_system" = true ] && [ "$saw_install_dir" = true ]; then
        log_error "--system/HKASK_SYSTEM_INSTALL and --install-dir are mutually exclusive"
        log_error "  System installation uses /usr/local/libexec/hkask (system PATH)"
        log_error "  --install-dir installs to a custom prefix"
        exit 1
    fi

    if [ "$saw_system" = true ]; then
        INSTALL_DIR="/usr/local/libexec/hkask"
        BIN_DIR="${INSTALL_DIR}/bin"
    elif [ "$saw_install_dir" = true ]; then
        INSTALL_DIR="$install_dir_arg"
        BIN_DIR="${INSTALL_DIR}/bin"
    fi

    if [ "$action" = "install" ]; then
        if [ -z "${HKASK_ARDIA_DATA_DIR:-}" ]; then
            HKASK_ARDIA_DATA_DIR=$(ardia_embedded_data_dir)
        fi
        export HKASK_ARDIA_DATA_DIR
    fi

    if [ "$action" = "ardia-cli" ]; then
        print_banner "Ardia Command Line Plugin Installer"
    elif [ "$HKASK_BINARY_MODE" = "true" ]; then
        print_banner "Binary Release Installer"
    else
        print_banner "Source Build Installer"
    fi

    case "$action" in
        ardia-engine)
            install_ardia_engine "$ardia_engine_dir"
            ;;
        ardia-cli)
            install_ardia_command_line && verify_external_mcp_servers "installed"
            ;;
        install)
            log "Starting hKask installation..."

            if [ "$HKASK_BINARY_MODE" = "true" ]; then
                # Binary installs do not compile or link, so the upstream-Zed
                # build-environment guard does not apply. They still publish
                # only through the zed-kask-owned path membrane.
                install_binary_release
                check_runtime_tools
            else
                # Refuse to build/install from inside the upstream Zed (or
                # Flatpak Zed) terminal — a contaminated LD_LIBRARY_PATH couples
                # the build to upstream Zed's libraries.
                assert_not_zed_contaminated_env "install"

                # Resolve the source dir early so install_system_dependencies
                # can find script/linux (which lives at the repo root).
                clone_repo

                if [ "$skip_deps" = false ]; then
                    install_system_dependencies "$HKASK_SOURCE_DIR"
                else
                    log "Skipping system dependency installation"
                fi

                if [ "$skip_rust" = false ]; then
                    install_rust
                else
                    log "Skipping Rust installation"
                fi

                build_hkask
            fi

            install_lean_toolchain
            install_binaries
            install_ardia_command_line || exit 1
            verify_external_mcp_servers "required" || exit 1
            install_icon
            install_desktop_entry
            setup_environment
            # Built-in Kask MCP servers are managed by McpRuntime (D3/D45);
            # raw context_servers entries in settings.json are stripped on
            # startup by sync_kask_mcp_servers, so the installer does not write them.

            local corpus_status="skipped"
            if [ "$skip_corpora" = false ]; then
                # A corpus failure is loud but NOT fatal to the product install.
                # Keep errexit active inside the stage with an explicit subshell.
                # This must be a simple parent command: `if ! ( ... )` would
                # disable errexit inside the subshell as well.
                local corpus_rc
                set +e
                ( set -e; install_corpus_bundles )
                corpus_rc=$?
                set -e
                if [ "$corpus_rc" -ne 0 ]; then
                    corpus_status="failed"
                    log_error "Corpus bundle installation failed — the editor and MCP servers remain installed; re-run the installer to retry"
                else
                    corpus_status="ok"
                fi
            else
                log "Skipping corpus bundle installation (--skip-corpora)"
            fi

            verify_installation "$corpus_status"

            echo ""
            log_success "Installation complete!"
            echo ""
            echo "To get started:"
            echo "  1. Run zed-kask:"
            echo "     zed-kask --help"
            echo ""
            if ! command -v zed-kask >/dev/null 2>&1; then
                echo "  Note: Start a new shell session for PATH changes to take effect."
                echo ""
            fi
            ;;
        uninstall)
            # --uninstall is exempt from assert_not_zed_contaminated_env.
            # That guard prevents a *build/install* from linking zed-kask against
            # upstream Zed's bundled libraries (LD_LIBRARY_PATH / ancestor
            # zed-editor detection). Uninstall does no compilation or linking —
            # it only removes files (rm/sed/jq), so there is nothing to couple.
            # Applying the guard here would block the user from uninstalling
            # zed-kask from Zed's own integrated terminal — the terminal they
            # are most likely sitting in when they decide to remove it —
            # turning a safe, file-only operation into a hard failure.
            uninstall_hkask
            ;;
        build-only)
            assert_not_zed_contaminated_env "build"
            clone_repo
            if [ "$skip_deps" = false ]; then
                install_system_dependencies "$HKASK_SOURCE_DIR"
            fi
            if [ "$skip_rust" = false ]; then
                install_rust
            fi
            build_hkask
            install_lean_toolchain
            ;;
    esac
}

main "$@"
