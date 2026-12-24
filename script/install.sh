#!/usr/bin/env bash
# zed-kask bootstrap installer.
#
# Two modes:
#   source (default): clone the pinned release tag and build locally.
#   binary (--binary): download the published release archive, verify its
#     SHA-256 checksum, and install the prebuilt binaries.
#
# This wrapper is the supported curl|bash entry point. It always pins a
# version (HKASK_VERSION, default 0.42.3); it never silently installs a
# floating main branch. The lower-level kask/scripts/build/install.sh must be
# run from a checkout (or through this wrapper) because it sources sibling
# files.
#
# Usage:
#   curl -fsSL https://raw.githubusercontent.com/mdz-axo/zed-kask/v0.42.3/script/install.sh | bash -s -- --binary
#   curl -fsSL https://raw.githubusercontent.com/mdz-axo/zed-kask/v0.42.3/script/install.sh | bash -s -- --source
#   bash script/install.sh --fast --skip-deps
#
# Environment:
#   HKASK_VERSION       Release tag to install (default: 0.42.3)
#   HKASK_REPO_URL      Git URL (default: https://github.com/mdz-axo/zed-kask.git)
#   HKASK_RAW_URL_BASE  Raw script base (default: the zed-kask GitHub repo)
#   HKASK_ALLOW_FALLBACK  Source mode only: fall back to main if tag is missing
#
set -euo pipefail

HKASK_VERSION="${HKASK_VERSION:-0.42.3}"
HKASK_REPO_URL="${HKASK_REPO_URL:-https://github.com/mdz-axo/zed-kask.git}"
HKASK_RAW_URL_BASE="${HKASK_RAW_URL_BASE:-https://raw.githubusercontent.com/mdz-axo/zed-kask}"
HKASK_ALLOW_FALLBACK="${HKASK_ALLOW_FALLBACK:-false}"

# Bounded outbound transfer: curl and HTTP git fail a dead connection in
# 20s and abort a transfer below 1 KiB/s for 60s. wget's read timeout is an
# idle-peer bound, not a throughput floor. SSH gets connect and dead-peer
# keepalive bounds.
CURL_BOUND_ARGS=(--connect-timeout 20 --speed-time 60 --speed-limit 1024)
WGET_BOUND_ARGS=(--dns-timeout=20 --connect-timeout=20 --read-timeout=60 --tries=3 --waitretry=2)
GIT_BOUND_ARGS=(-c http.connectTimeout=20 -c http.lowSpeedLimit=1024 -c http.lowSpeedTime=60)
export GIT_SSH_COMMAND="${GIT_SSH_COMMAND:-ssh} -o ConnectTimeout=20 -o ServerAliveInterval=20 -o ServerAliveCountMax=3"

case "$HKASK_VERSION" in
    *[!A-Za-z0-9.-]*)
        echo "Invalid HKASK_VERSION: $HKASK_VERSION" >&2
        exit 1
        ;;
esac

binary_mode=false
for arg in "$@"; do
    case "$arg" in
        --binary) binary_mode=true ;;
        --source) binary_mode=false ;;
    esac
done

# File-based invocation: use this checkout directly. Piped invocation has no
# usable BASH_SOURCE path, so it always bootstraps below.
script_path="${BASH_SOURCE[0]:-}"
if [ -n "$script_path" ] && [ -f "$script_path" ]; then
    repo_root="$(cd "$(dirname "$script_path")/.." && pwd)"
    if [ -x "$repo_root/kask/scripts/build/install.sh" ]; then
        exec "$repo_root/kask/scripts/build/install.sh" "$@"
    fi
fi

temp="$(mktemp -d)"
trap 'rm -rf "$temp"' EXIT

if [ "$binary_mode" = true ]; then
    # Download the installer scripts from the same pinned tag. The binary
    # installer then downloads and verifies the release archive itself.
    mkdir -p "$temp/kask/scripts/build"
    for script in install.sh install-common.sh ardia-runtime.sh mcp-servers.txt mcp-servers-external.txt build-monitor.sh; do
        url="$HKASK_RAW_URL_BASE/v${HKASK_VERSION}/kask/scripts/build/$script"
        if command -v curl >/dev/null 2>&1; then
            curl "${CURL_BOUND_ARGS[@]}" -fsSL --retry 2 -o "$temp/kask/scripts/build/$script" "$url"
        elif command -v wget >/dev/null 2>&1; then
            wget "${WGET_BOUND_ARGS[@]}" -nv -O "$temp/kask/scripts/build/$script" "$url"
        else
            echo "Binary installation requires curl or wget" >&2
            exit 1
        fi
    done
    chmod +x "$temp/kask/scripts/build/install.sh"
    export HKASK_VERSION
    "$temp/kask/scripts/build/install.sh" --binary "$@"
    exit $?
fi

# Source mode: clone the pinned tag. --binary is the only path that skips
# this checkout.
if clone_err="$(git "${GIT_BOUND_ARGS[@]}" clone --depth 1 --branch "v${HKASK_VERSION}" "$HKASK_REPO_URL" "$temp/repo" 2>&1)"; then
    :
else
    if [ "$HKASK_ALLOW_FALLBACK" = "true" ]; then
        echo "Tag v${HKASK_VERSION} not found; HKASK_ALLOW_FALLBACK=true, cloning main" >&2
        git "${GIT_BOUND_ARGS[@]}" clone --depth 1 "$HKASK_REPO_URL" "$temp/repo"
    else
        echo "Failed to clone tag v${HKASK_VERSION} from $HKASK_REPO_URL" >&2
        echo "$clone_err" >&2
        echo "Set HKASK_ALLOW_FALLBACK=true to clone main instead (not reproducible)." >&2
        exit 1
    fi
fi

export HKASK_VERSION
"$temp/repo/kask/scripts/build/install.sh" --source "$@"
exit $?