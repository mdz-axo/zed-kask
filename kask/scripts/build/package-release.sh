#!/usr/bin/env bash
# Build and package a versioned zed-kask Linux release archive.
#
# The archive contains the production `release` zed-kask binary, every
# MCP server on the `release-mcp` profile, the icons/desktop assets the
# installer needs, the binary installer scripts, corpus registry manifests,
# generated third-party license attribution, and a SHA-256 checksum. It is
# the artifact the GitHub release workflow uploads and the binary installer
# downloads.
#
# Usage:
#   bash kask/scripts/build/package-release.sh --version 0.42.3
#   bash kask/scripts/build/package-release.sh --version 0.42.3 --skip-build \
#     --output-dir /tmp/hkask-dist
#
# Options:
#   --version VERSION       Release version (default: workspace Cargo.toml)
#   --target TRIPLE         Rust target triple (default: rustc host)
#   --output-dir DIR        Archive destination (default: <repo>/dist)
#   --zed-profile-dir DIR   Existing zed binary directory (default: target/release)
#   --mcp-profile-dir DIR   Existing MCP binary directory (default: target/release-mcp)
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
version=""
target=""
output_dir="$repo_root/dist"
skip_build=false
zed_profile_dir=""
mcp_profile_dir=""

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
if [[ ! -s "$repo_root/LICENSE-APACHE" ]]; then
    log_error "Apache license is missing or empty: LICENSE-APACHE"
    exit 1
fi
if [[ ! -s "$repo_root/LICENSE-GPL" ]] || \
   ! grep -q '^GNU GENERAL PUBLIC LICENSE$' "$repo_root/LICENSE-GPL" || \
   [[ "$(wc -c < "$repo_root/LICENSE-GPL")" -lt 30000 ]]; then
    log_error "LICENSE-GPL is not the full GPL-3.0 text"
    exit 1
fi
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
mcp_list_file="$repo_root/kask/scripts/build/mcp-servers.txt"
mapfile -t mcp_servers < <(grep -vE '^\s*#|^\s*$' "$mcp_list_file" | sed -e 's/^[[:space:]]*//' -e 's/[[:space:]]*$//')
if [[ "${#mcp_servers[@]}" -eq 0 ]]; then
    log_error "MCP server list is empty: $mcp_list_file"
    exit 1
fi
external_list_file="$repo_root/kask/scripts/build/mcp-servers-external.txt"
if [[ ! -f "$external_list_file" ]]; then
    log_error "External MCP server list is missing: $external_list_file"
    exit 1
fi
mapfile -t mcp_external_servers < <(grep -vE '^\s*#|^\s*$' "$external_list_file" | sed -e 's/^[[:space:]]*//' -e 's/[[:space:]]*$//')

if [[ "$skip_build" = false ]]; then
    jobs="${HKASK_BUILD_JOBS:-}"
    if [[ -z "$jobs" ]]; then
        jobs=$(( $(nproc) < 16 ? $(nproc) : 16 ))
    fi
    log "Building zed-kask on the release profile (jobs=$jobs)..."
    (cd "$repo_root" && cargo build --locked --jobs "$jobs" --release --package zed --package zed_ardia_host)

    server_args=()
    for server in "${mcp_servers[@]}"; do
        server_args+=(--package "$server")
    done
    log "Building ${#mcp_servers[@]} MCP servers on the release-mcp profile..."
    (cd "$repo_root" && cargo build --locked --jobs "$jobs" --profile release-mcp "${server_args[@]}")

    fi

root_name="zed-kask-${version}-${target}"
archive_name="${root_name}.tar.gz"
scratch="$(mktemp -d)"
trap 'rm -rf "$scratch"' EXIT
root="$scratch/$root_name"
mkdir -p "$root/bin" "$root/kask/assets" "$root/kask/scripts/build" "$root/crates/zed"

log "Staging binaries..."
cp "$zed_profile_dir/zed-kask" "$root/bin/zed-kask"
cp "$zed_profile_dir/libzed_ardia_host.so" "$root/bin/libzed_ardia_host.so"
for server in "${mcp_servers[@]}"; do
    if [[ ! -x "$mcp_profile_dir/$server" ]]; then
        log_error "Built binary not found or not executable: $mcp_profile_dir/$server"
        exit 1
    fi
    cp "$mcp_profile_dir/$server" "$root/bin/$server"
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

log "Generating third-party license attribution..."
# assets/licenses.md is generated and gitignored; a clean release checkout
# does not carry it. Generate it from the exact dependency graph being
# packaged so the archive never ships stale or missing attribution.
(cd "$repo_root" && bash script/generate-licenses "$repo_root/assets/licenses.md")

log "Staging assets and installer..."
cp -R "$repo_root/kask/assets/icons" "$root/kask/assets/"
cp "$repo_root/crates/zed/RELEASE_CHANNEL" "$root/crates/zed/RELEASE_CHANNEL"
cp "$repo_root/Cargo.toml" "$root/Cargo.toml"
cp "$repo_root/LICENSE-APACHE" "$repo_root/LICENSE-GPL" "$repo_root/README.md" "$root/"
cp "$repo_root/assets/licenses.md" "$root/THIRD-PARTY-LICENSES.md"
cp "$repo_root/script/install.sh" "$root/"
cp "$repo_root/kask/scripts/build/install.sh" \
   "$repo_root/kask/scripts/build/install-common.sh" \
   "$repo_root/kask/scripts/build/ardia-runtime.sh" \
   "$repo_root/kask/scripts/build/mcp-servers.txt" \
   "$repo_root/kask/scripts/build/mcp-servers-external.txt" \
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
built_at_utc=$(date -u +%Y-%m-%dT%H:%M:%SZ)
EOF

cat > "$root/README.release.md" <<EOF
# zed-kask $version ($target)

Contents:
- bin/zed-kask — the editor launcher (CLI-only modes run without the browser)
- bin/libzed_ardia_host.so — matching Ardia-hosted editor; installation provisions the pinned engine
- bin/hkask-mcp-* — the ${#mcp_servers[@]} workspace-built MCP servers
- external MCP executables — ${#mcp_external_servers[@]} (ardia); launcher required on PATH, official Command Line plugin staged with a default-enable request by the installer, not bundled or executed by packaging; restart the editor for canonical activation and program link; MCP handshake NOT RUN
- THIRD-PARTY-LICENSES.md — generated dependency license attribution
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
for required in LICENSE-APACHE LICENSE-GPL THIRD-PARTY-LICENSES.md README.md; do
    if [[ ! -s "$root/$required" ]]; then
        log_error "Required release file is missing or empty: $required"
        exit 1
    fi
done
if ! grep -q '^GNU GENERAL PUBLIC LICENSE$' "$root/LICENSE-GPL"; then
    log_error "Staged LICENSE-GPL is not the full GPL-3.0 text"
    exit 1
fi
"$root/bin/zed-kask" --help >/dev/null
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