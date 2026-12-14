#!/usr/bin/env bash
# Build and package a versioned zed-kask Linux release archive.
#
# The archive contains the production `release` zed-kask binary, every
# MCP server on the `release-mcp` profile, the pinned Git Nostr Tools, the
# icons/desktop assets the installer needs, the binary installer scripts,
# corpus registry manifests, and a SHA-256 checksum. It is the artifact the
# GitHub release workflow uploads and the binary installer downloads.
#
# Usage:
#   bash kask/scripts/build/package-release.sh --version 0.42.2
#   bash kask/scripts/build/package-release.sh --version 0.42.2 --skip-build \
#     --output-dir /tmp/hkask-dist
#
# Options:
#   --version VERSION       Release version (default: workspace Cargo.toml)
#   --target TRIPLE         Rust target triple (default: rustc host)
#   --output-dir DIR        Archive destination (default: <repo>/dist)
#   --zed-profile-dir DIR   Existing zed binary directory (default: target/release)
#   --mcp-profile-dir DIR   Existing MCP binary directory (default: target/release-mcp)
#   --git-nostr-profile-dir DIR  Existing Git Nostr Tools directory (default: target/git-nostr-tools)
#   --skip-build            Package existing binaries instead of building
#   --help                  Show this help

set -euo pipefail

log()         { printf '[INFO] %s\n' "$1"; }
log_success() { printf '[SUCCESS] %s\n' "$1"; }
log_error()   { printf '[ERROR] %s\n' "$1" >&2; }

usage() {
    sed -n '2,/^$/p' "$0" | sed 's/^# \{0,1\}//'
}

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
# shellcheck source=git-nostr-tools.sh
source "$repo_root/kask/scripts/build/git-nostr-tools.sh"
version=""
target=""
output_dir="$repo_root/dist"
skip_build=false
zed_profile_dir=""
mcp_profile_dir=""
git_nostr_profile_dir=""

while [[ $# -gt 0 ]]; do
    case "$1" in
        --version)
            [[ $# -ge 2 ]] || { log_error "--version requires a value"; exit 1; }
            version="$2"
            shift 2
            ;;
        --target)
            [[ $# -ge 2 ]] || { log_error "--target requires a value"; exit 1; }
            target="$2"
            shift 2
            ;;
        --output-dir)
            [[ $# -ge 2 ]] || { log_error "--output-dir requires a value"; exit 1; }
            output_dir="$2"
            shift 2
            ;;
        --zed-profile-dir)
            [[ $# -ge 2 ]] || { log_error "--zed-profile-dir requires a value"; exit 1; }
            zed_profile_dir="$2"
            shift 2
            ;;
        --mcp-profile-dir)
            [[ $# -ge 2 ]] || { log_error "--mcp-profile-dir requires a value"; exit 1; }
            mcp_profile_dir="$2"
            shift 2
            ;;
        --git-nostr-profile-dir)
            [[ $# -ge 2 ]] || { log_error "--git-nostr-profile-dir requires a value"; exit 1; }
            git_nostr_profile_dir="$2"
            shift 2
            ;;
        --skip-build)
            skip_build=true
            shift
            ;;
        --help)
            usage
            exit 0
            ;;
        *)
            log_error "Unknown option: $1"
            usage
            exit 1
            ;;
    esac
done

workspace_version="$(awk -F'"' '/^version *=* "/{print $2; exit}' "$repo_root/Cargo.toml")"
if [[ -z "$version" ]]; then
    version="$workspace_version"
fi
if [[ -z "$version" || "$version" != "$workspace_version" ]]; then
    log_error "Release version '$version' does not match workspace version '$workspace_version'"
    exit 1
fi
case "$version" in
    *[!A-Za-z0-9.-]*)
        log_error "Release version contains unsafe path characters: $version"
        exit 1
        ;;
esac
if [[ -z "$target" ]]; then
    target="$(rustc -vV | awk '/^host:/{print $2}')"
fi
case "$target" in
    x86_64-unknown-linux-gnu|aarch64-unknown-linux-gnu)
        ;;
    *)
        log_error "Unsupported Linux release target: $target"
        exit 1
        ;;
esac

zed_profile_dir="${zed_profile_dir:-$repo_root/target/release}"
mcp_profile_dir="${mcp_profile_dir:-$repo_root/target/release-mcp}"
git_nostr_profile_dir="${git_nostr_profile_dir:-$repo_root/target/git-nostr-tools}"
mcp_list_file="$repo_root/kask/scripts/build/mcp-servers.txt"
mapfile -t mcp_servers < <(grep -vE '^\s*#|^\s*$' "$mcp_list_file" | sed -e 's/^[[:space:]]*//' -e 's/[[:space:]]*$//')
if [[ "${#mcp_servers[@]}" -eq 0 ]]; then
    log_error "MCP server list is empty: $mcp_list_file"
    exit 1
fi

if [[ "$skip_build" = false ]]; then
    jobs="${HKASK_BUILD_JOBS:-}"
    if [[ -z "$jobs" ]]; then
        jobs=$(( $(nproc) < 16 ? $(nproc) : 16 ))
    fi
    log "Building zed-kask on the release profile (jobs=$jobs)..."
    (cd "$repo_root" && cargo build --locked --jobs "$jobs" --release --package zed)

    server_args=()
    for server in "${mcp_servers[@]}"; do
        server_args+=(--package "$server")
    done
    log "Building ${#mcp_servers[@]} MCP servers on the release-mcp profile..."
    (cd "$repo_root" && cargo build --locked --jobs "$jobs" --profile release-mcp "${server_args[@]}")

    host_target="$(rustc -vV | awk '/^host:/{print $2}')"
    goarch=""
    case "$target" in
        x86_64-unknown-linux-gnu) goarch=amd64 ;;
        aarch64-unknown-linux-gnu) goarch=arm64 ;;
    esac
    log "Building Git Nostr Tools from $GIT_NOSTR_REVISION (GOARCH=$goarch)..."
    if [ "$target" = "$host_target" ]; then
        GOOS=linux GOARCH="$goarch" build_git_nostr_tools "$git_nostr_profile_dir" true
    else
        GOOS=linux GOARCH="$goarch" build_git_nostr_tools "$git_nostr_profile_dir" false
    fi
else
    verify_git_nostr_tool_files "$git_nostr_profile_dir"
fi

root_name="zed-kask-${version}-${target}"
archive_name="${root_name}.tar.gz"
scratch="$(mktemp -d)"
trap 'rm -rf "$scratch"' EXIT
root="$scratch/$root_name"
mkdir -p "$root/bin" "$root/kask/assets" "$root/kask/scripts/build" "$root/crates/zed"

log "Staging binaries..."
cp "$zed_profile_dir/zed-kask" "$root/bin/zed-kask"
for server in "${mcp_servers[@]}"; do
    if [[ ! -x "$mcp_profile_dir/$server" ]]; then
        log_error "Built binary not found or not executable: $mcp_profile_dir/$server"
        exit 1
    fi
    cp "$mcp_profile_dir/$server" "$root/bin/$server"
done
for tool in "${GIT_NOSTR_TOOLS[@]}"; do
    if [[ ! -x "$git_nostr_profile_dir/$tool" ]]; then
        log_error "Built Git Nostr Tools binary not found or not executable: $git_nostr_profile_dir/$tool"
        exit 1
    fi
    cp "$git_nostr_profile_dir/$tool" "$root/bin/$tool"
done
chmod 755 "$root/bin/"*

log "Stripping release binaries..."
if ! command -v strip >/dev/null 2>&1; then
    log_error "strip is required to package the release"
    exit 1
fi
for binary in "$root/bin/"*; do
    strip "$binary"
done

log "Staging assets and installer..."
cp -R "$repo_root/kask/assets/icons" "$root/kask/assets/"
cp "$repo_root/crates/zed/RELEASE_CHANNEL" "$root/crates/zed/RELEASE_CHANNEL"
cp "$repo_root/Cargo.toml" "$root/Cargo.toml"
cp "$repo_root/LICENSE-APACHE" "$repo_root/LICENSE-GPL" "$repo_root/README.md" "$root/"
cp "$repo_root/script/install.sh" "$root/"
cp "$repo_root/kask/scripts/build/install.sh" \
   "$repo_root/kask/scripts/build/install-common.sh" \
   "$repo_root/kask/scripts/build/git-nostr-tools.sh" \
   "$repo_root/kask/scripts/build/mcp-servers.txt" \
   "$repo_root/kask/scripts/build/build-monitor.sh" \
   "$root/kask/scripts/build/"

while IFS= read -r -d '' bundle; do
    dest="$root/$(dirname "$bundle")"
    mkdir -p "$dest"
    cp "$repo_root/$bundle" "$dest/"
done < <(cd "$repo_root" && find kask/registry -name bundle.json -print0)

commit="$(git -C "$repo_root" rev-parse --short HEAD 2>/dev/null || echo unknown)"
upstream_base="$(git -C "$repo_root" merge-base HEAD upstream/main 2>/dev/null | cut -c1-10 || echo unknown)"
cat > "$root/.zed-kask-build-info" <<EOF
commit=$commit
upstream_base=$upstream_base
version=$version
profile=release
target=$target
git_nostr_revision=$GIT_NOSTR_REVISION
built_at_utc=$(date -u +%Y-%m-%dT%H:%M:%SZ)
EOF

cat > "$root/README.release.md" <<EOF
# zed-kask $version ($target)

Contents:
- bin/zed-kask — the editor
- bin/hkask-mcp-* — the 11 built-in MCP servers
- bin/git-nostr and bin/git-remote-nostr — pinned NIP-34 Git transport helpers ($GIT_NOSTR_REVISION)
- kask/assets/icons — application icons
- install.sh and kask/scripts/build/install.sh — install this extracted archive
- README.md — the full release and install documentation

Install from this archive:
  bash kask/scripts/build/install.sh --binary --skip-corpora

Install this published release with curl (the bootstrap and archive are both
pinned to $version):
  curl -fsSL https://raw.githubusercontent.com/mdz-axo/zed-kask/v$version/script/install.sh | HKASK_VERSION=$version bash -s -- --binary

Add --skip-corpora to omit the zk-ref-open reference corpus. Runtime tools for
full media/PDF functionality: ffmpeg, ffprobe, pdftotext, pdftoppm, and
pdfimages (Debian/Ubuntu: ffmpeg and poppler-utils).
EOF

log "Verifying staged release..."
"$root/bin/zed-kask" --help >/dev/null
if [ "$target" = "$(rustc -vV | awk '/^host:/{print $2}')" ]; then
    verify_git_nostr_tools "$root/bin"
else
    verify_git_nostr_tool_files "$root/bin"
fi
if command -v ldd >/dev/null 2>&1; then
    if ldd "$root/bin/zed-kask" 2>/dev/null | grep -q 'not found'; then
        log_error "The staged zed-kask has unresolved shared libraries:"
        ldd "$root/bin/zed-kask" | grep 'not found' >&2 || true
        exit 1
    fi
fi

mkdir -p "$output_dir"
rm -f "$output_dir/$archive_name" "$output_dir/$archive_name.sha256"
log "Creating $archive_name..."
tar -C "$scratch" -czf "$output_dir/$archive_name" "$root_name"
(
    cd "$output_dir"
    sha256sum "$archive_name" > "$archive_name.sha256"
    sha256sum -c "$archive_name.sha256" >/dev/null
)

log_success "Release archive: $output_dir/$archive_name"
log_success "Checksum: $output_dir/$archive_name.sha256"