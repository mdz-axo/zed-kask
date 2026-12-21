#!/usr/bin/env bash
# Sourced by the installer: keep engine resources and their host library together.
set -euo pipefail
publish_ardia_runtime() {
    local engine=$1 host_library=$2 prefix=$3 strip_library=$4
    local root="$prefix/lib/zed-kask/ardia" staging digest generation
    assert_safe_recursive_delete "$root" "Ardia runtime publication" || return 1
    if [[ ! -x $engine/chrome || ! -s $engine/manifest.json || ! -s $host_library ]]; then
        log_error "Ardia runtime requires executable chrome, its manifest, and $host_library"
        return 1
    fi
    if ! grep -Fq "$ARDIA_ENGINE_KEY" "$engine/manifest.json"; then
        log_error "Ardia engine manifest does not match the pinned engine key"
        return 1
    fi
    mkdir -p "$root" || return 1
    staging=$(mktemp -d "$root/.staging.XXXXXX") || return 1
    if ! mkdir "$staging/runtime" || ! cp -a "$engine/." "$staging/runtime/" ||
       ! rm -f "$staging/runtime/libardia_app.so" ||
       ! cp "$host_library" "$staging/runtime/libardia_app.so"; then
        rm -rf "$staging"
        return 1
    fi
    if [[ $strip_library == true ]] && ! strip "$staging/runtime/libardia_app.so"; then
        rm -rf "$staging"
        return 1
    fi
    digest=$(sha256sum "$staging/runtime/libardia_app.so") || { rm -rf "$staging"; return 1; }
    digest=${digest%% *}
    generation="$ARDIA_ENGINE_KEY-$digest"
    if [[ -e $root/$generation ]]; then
        local existing
        existing=$(sha256sum "$root/$generation/libardia_app.so") || { rm -rf "$staging"; return 1; }
        if [[ ${existing%% *} != "$digest" || ! -x $root/$generation/chrome ]]; then
            log_error "Existing Ardia runtime generation is incomplete or changed: $root/$generation"
            rm -rf "$staging"
            return 1
        fi
    elif ! mv "$staging/runtime" "$root/$generation"; then
        rm -rf "$staging"
        return 1
    fi
    if ! ln -s "$generation" "$staging/current" || ! mv -Tf "$staging/current" "$root/current"; then
        rm -rf "$staging"
        return 1
    fi
    rm -rf "$staging" || return 1
    log_success "Published Ardia engine and matching Zed host at $root/current"
}

# Ardia Command Line terminal/MCP client provisioning. Archive checks and the
# --version probe follow Ardia's official standalone installer; browser-plugin
# installation remains Ardia's reviewed Settings flow. Unrelated shell,
# skill-refresh, and `ardia computer` post-install steps are deliberately not
# invoked. Versions are retained so a running browser never loses its old CLI.
ARDIA_CLI_VERSION="${HKASK_ARDIA_CLI_VERSION:-0.11.0}"
ARDIA_CLI_SHA256_LINUX_X64="2b1d92816ee2f6fe50765cc98eaa9713c27f70975ca14d627efc3d62905a54bb"

ardia_embedded_data_dir() {
    printf '%s\n' "${HKASK_ARDIA_DATA_DIR:-${XDG_DATA_HOME:-$HOME/.local/share}/zed-kask/ardia-browser}"
}

_ardia_cli_validate_archive() {
    local archive=$1 version=$2 listing targets entry required
    local package_root="ardia-cli-$version"
    if ! listing=$(tar -tzf "$archive" 2>/dev/null); then
        log_error "Could not read the Ardia CLI tarball: $archive"
        return 1
    fi
    if grep -q -e '\\' -e ' -> ' -e '[[:cntrl:]]' <<<"$listing"; then
        log_error "Ardia CLI tarball has control characters, backslashes, or arrows in entry names"
        return 1
    fi
    while IFS= read -r entry; do
        case "$entry" in
            "$package_root"|"$package_root"/*) ;;
            *)
                log_error "Ardia CLI tarball has entries outside $package_root/"
                return 1
                ;;
        esac
    done <<<"$listing"
    for required in bin/ardia bin/ardia-core bin/ardia-libc.so libexec/esbuild; do
        if ! grep -Fqx -- "$package_root/$required" <<<"$listing"; then
            log_error "Ardia CLI tarball is missing $package_root/$required"
            return 1
        fi
    done
    if grep -Eq '(^|/)\.\.(/|$)' <<<"$listing"; then
        log_error "Ardia CLI tarball has parent-directory entries"
        return 1
    fi
    if tar -tvzf "$archive" 2>/dev/null | grep -Eq '^h| link to '; then
        log_error "Ardia CLI tarball contains hard links"
        return 1
    fi
    targets=$(tar -tvzf "$archive" 2>/dev/null | grep -E '^l' | awk '{ i = index($0, " -> "); print (i ? substr($0, i + 4) : "/") }' || true)
    if grep -Eq '^/|(^|/)\.\.(/|$)|\\' <<<"$targets"; then
        log_error "Ardia CLI tarball has a link that points outside it"
        return 1
    fi
}

_ardia_cli_validate_tree() {
    local root=$1
    if [ -n "$(find "$root" -name '*[[:cntrl:]]*' -print -quit)" ]; then
        log_error "Extracted Ardia CLI contains control characters in names"
        return 1
    fi
    if [ -n "$(find "$root" -type f -links +1 -print -quit)" ]; then
        log_error "Extracted Ardia CLI contains hard links"
        return 1
    fi
    if ! find "$root" -type l -exec sh -c '
        for link do
            case $(readlink "$link") in
                /*|..|../*|*/../*|*/..|*[[:cntrl:]]*) exit 1 ;;
            esac
        done' sh {} +; then
        log_error "Extracted Ardia CLI contains a link that points outside it"
        return 1
    fi
}

_ardia_cli_verify_client() {
    local root=$1 version=$2 output relative
    for relative in bin/ardia bin/ardia-core bin/ardia-libc.so libexec/esbuild; do
        if [ ! -f "$root/$relative" ]; then
            log_error "Ardia CLI client is missing $root/$relative"
            return 1
        fi
    done
    if [ ! -x "$root/bin/ardia" ]; then
        log_error "Ardia CLI executable is missing: $root/bin/ardia"
        return 1
    fi
    if ! output=$("$root/bin/ardia" --version 2>&1); then
        log_error "Ardia CLI --version failed for $root/bin/ardia: $output"
        return 1
    fi
    if ! grep -Fq "$version" <<<"$output"; then
        log_error "Ardia CLI version mismatch at $root/bin/ardia: expected $version, got: $output"
        return 1
    fi
}

install_ardia_command_line() (
    set -euo pipefail
    local data_dir version asset_platform pinned url lock_timeout
    data_dir="${1:-$(ardia_embedded_data_dir)}"
    lock_timeout="${HKASK_ARDIA_CLI_LOCK_TIMEOUT:-120}"
    version="$ARDIA_CLI_VERSION"
    if ! grep -Eq '^[0-9]{1,4}\.[0-9]{1,4}\.[0-9]{1,4}(-[a-z]{1,16}\.[0-9]{1,4})?$' <<<"$version"; then
        log_error "Invalid Ardia CLI version: $version"
        return 1
    fi
    case $(uname -m) in
        x86_64)
            asset_platform=linux-x64
            pinned="${HKASK_ARDIA_CLI_SHA256:-$ARDIA_CLI_SHA256_LINUX_X64}"
            ;;
        aarch64|arm64)
            asset_platform=linux-arm64
            pinned="${HKASK_ARDIA_CLI_SHA256:-}"
            ;;
        *)
            log_error "Ardia Command Line supports x86_64 and aarch64 Linux, not $(uname -m)"
            return 1
            ;;
    esac
    if [ -z "$pinned" ]; then
        log_error "HKASK_ARDIA_CLI_SHA256 is required for $asset_platform"
        return 1
    fi
    if ! grep -Eq '^[0-9a-f]{64}$' <<<"$pinned"; then
        log_error "Invalid Ardia CLI SHA-256 pin"
        return 1
    fi
    url="${HKASK_ARDIA_CLI_URL:-https://github.com/ardia-browser/plugins/releases/download/cli-v$version/ardia-cli-$version-$asset_platform.tar.gz}"

    if [ -L "$data_dir" ]; then
        log_error "Refusing a symlinked Ardia profile directory: $data_dir"
        return 1
    fi
    if [ ! -d "$data_dir" ]; then
        mkdir -p "$data_dir" || return 1
    fi
    if [ -L "$data_dir" ] || [ ! -d "$data_dir" ]; then
        log_error "Ardia profile is not a real directory: $data_dir"
        return 1
    fi
    chmod go-w "$data_dir" || return 1

    local cli_home="$data_dir/ProgramsV3/cli"
    mkdir -p "$cli_home" || return 1
    if ! command -v flock >/dev/null 2>&1; then
        log_error "flock is required to serialize Ardia CLI installation"
        return 1
    fi
    if ! exec 9>>"$cli_home/.lock"; then
        log_error "Could not open the Ardia CLI install lock: $cli_home/.lock"
        return 1
    fi
    if ! flock -w "$lock_timeout" 9; then
        log_error "Another Ardia CLI installation holds $cli_home/.lock"
        return 1
    fi
    if [ "$(readlink "$cli_home/current" 2>/dev/null || true)" = "$version" ] && [ -x "$cli_home/current/bin/ardia" ]; then
        _ardia_cli_verify_client "$cli_home/current" "$version" || return 1
        log_success "Ardia Command Line $version is already installed at $cli_home/current"
        return 0
    fi

    local work staged next dest archive published
    work=$(mktemp -d "${TMPDIR:-/tmp}/zed-kask-ardia-cli.XXXXXX") || return 1
    staged="$cli_home/$version.partial"
    next="$cli_home/.install.current.$$"
    dest="$cli_home/$version"
    archive="$work/ardia-cli-$version-$asset_platform.tar.gz"
    trap 'rm -rf "$work" "$staged" "$next"' EXIT
    assert_safe_recursive_delete "$staged" "Ardia CLI staging" || return 1
    rm -rf "$staged" || return 1

    if [ -L "$dest" ]; then
        log_error "Refusing a symlinked Ardia CLI destination: $dest"
        return 1
    fi
    if [ -e "$dest" ]; then
        _ardia_cli_verify_client "$dest" "$version" || return 1
        log "Using the existing verified Ardia CLI destination $dest"
    else
        log "Downloading Ardia Command Line $version ($asset_platform)..."
        if ! curl "${CURL_BOUND_ARGS[@]}" -fLSs -o "$archive.sha256" "$url.sha256"; then
            log_error "Could not download the Ardia CLI checksum from $url.sha256"
            return 1
        fi
        if ! curl "${CURL_BOUND_ARGS[@]}" -fLSs -o "$archive" "$url"; then
            log_error "Could not download Ardia Command Line from $url"
            return 1
        fi
        published=$(cut -d' ' -f1 "$archive.sha256") || return 1
        if [ "$published" != "$pinned" ]; then
            log_error "The published Ardia CLI checksum changed from the pinned one; review the pin before installing"
            return 1
        fi
        if ! (cd "$work" && sha256sum -c "$(basename "$archive").sha256" >/dev/null 2>&1); then
            log_error "The Ardia CLI archive does not match its published checksum"
            return 1
        fi
        _ardia_cli_validate_archive "$archive" "$version" || return 1
        mkdir "$staged" || return 1
        if ! tar -xzf "$archive" -C "$staged" --strip-components 1 --no-same-owner "ardia-cli-$version"; then
            log_error "Could not extract Ardia Command Line $version"
            return 1
        fi
        _ardia_cli_validate_tree "$staged" || return 1
        _ardia_cli_verify_client "$staged" "$version" || return 1
        if ! mv "$staged" "$dest"; then
            log_error "Could not move Ardia Command Line into $dest"
            return 1
        fi
    fi

    rm -f "$next" || return 1
    if ! ln -s "$version" "$next" || ! mv -Tf "$next" "$cli_home/current"; then
        log_error "Could not switch Ardia Command Line current to $version"
        return 1
    fi
    log_success "Installed Ardia Command Line $version at $cli_home/current"
)
