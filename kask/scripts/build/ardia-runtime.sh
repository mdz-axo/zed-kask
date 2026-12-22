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

# Resolve the shared data home exactly as Ardia's official installer does:
# relative XDG_DATA_HOME values are ignored rather than interpreted differently
# by installation and discovery.
ardia_data_home() {
    local data_home="${XDG_DATA_HOME:-}"
    if [[ "$data_home" != /* ]]; then
        data_home="${HOME:?HOME is required}/.local/share"
    fi
    printf '%s\n' "$data_home"
}

ardia_embedded_data_dir() {
    local data_home profile_override
    data_home=$(ardia_data_home)
    profile_override="${HKASK_ARDIA_DATA_DIR:-${ARDIA_DATA_DIR:-}}"
    if [ -z "$profile_override" ]; then
        printf '%s\n' "$data_home/zed-kask/ardia-browser"
    elif [[ "$profile_override" = /* ]]; then
        printf '%s\n' "$profile_override"
    else
        printf '%s\n' "$data_home/zed-kask/$profile_override"
    fi
}

# Stage Ardia's official Command Line **plugin** and a one-time default-enable
# request for the host's canonical manager path. The manager owns manifest
# validation, receipts, activation, leases, ProgramsV3 reconciliation, and program
# linking. Restart the editor after staging; the request is consumed only after
# the persisted grant, running plugin, and program link are observed. This script
# never extracts, executes, or writes grants itself.
ARDIA_CLI_VERSION="0.11.0"
ARDIA_CLI_SHA256_LINUX_X64="30690396e9e660b433b2144565a7807dfc64ecc450f86d36fd2c7927cdd13ca8"
ARDIA_CLI_SHA256_LINUX_ARM64="eb581a862885812537a64176d19fe53faa819213fd416e301c529e337342d3df"

ardia_cli_asset_platform() {
    case $(uname -m) in
        x86_64) printf '%s\n' linux-x64 ;;
        aarch64|arm64) printf '%s\n' linux-arm64 ;;
        *) return 1 ;;
    esac
}

ardia_cli_plugin_pin() {
    local asset_platform=$1 default_pin
    if [ -n "${HKASK_ARDIA_CLI_VERSION:-}" ] || [ -n "${HKASK_ARDIA_CLI_SHA256:-}" ]; then
        log_error "HKASK_ARDIA_CLI_VERSION and HKASK_ARDIA_CLI_SHA256 are not supported; the bundled Ardia catalog is authoritative"
        return 1
    fi
    case "$asset_platform" in
        linux-x64) default_pin="$ARDIA_CLI_SHA256_LINUX_X64" ;;
        linux-arm64) default_pin="$ARDIA_CLI_SHA256_LINUX_ARM64" ;;
        *) return 1 ;;
    esac
    printf '%s\n' "$default_pin"
}

_ardia_cli_plugin_archive_valid() {
    local archive=$1 pinned=$2 listing actual entry required
    if [ -L "$archive" ] || [ ! -f "$archive" ]; then
        return 1
    fi
    if ! actual=$(sha256sum "$archive"); then
        return 1
    fi
    actual=${actual%% *}
    if [ "$actual" != "$pinned" ]; then
        return 1
    fi
    if ! listing=$(tar -tzf "$archive" 2>/dev/null); then
        return 1
    fi
    if grep -q -e '\\' -e ' -> ' -e '[[:cntrl:]]' <<<"$listing"; then
        return 1
    fi
    if grep -Eq '(^|/)\.\.(/|$)' <<<"$listing"; then
        return 1
    fi
    while IFS= read -r entry; do
        case "$entry" in
            cli|cli/*) ;;
            *) return 1 ;;
        esac
    done <<<"$listing"
    for required in cli/plugin.json cli/dist/main.js cli/bin/ardia; do
        if ! grep -Fqx -- "$required" <<<"$listing"; then
            return 1
        fi
    done
}

# Repair legacy permissions without creating program state or following links.
_ardia_cli_harden_existing_path() {
    local path=$1 kind=$2 mode=$3 logical physical owner
    if [ -L "$path" ]; then
        log_error "Refusing a symlinked Ardia CLI permission path: $path"
        return 1
    fi
    if [ ! -e "$path" ]; then
        return 0
    fi
    case "$kind" in
        directory)
            if [ ! -d "$path" ]; then
                log_error "Ardia CLI permission path is not a directory: $path"
                return 1
            fi
            ;;
        file)
            if [ ! -f "$path" ]; then
                log_error "Ardia CLI permission path is not a regular file: $path"
                return 1
            fi
            ;;
        *)
            log_error "Unknown Ardia CLI permission path kind: $kind"
            return 1
            ;;
    esac
    logical=$(realpath -s -m -- "$path") || return 1
    physical=$(realpath -e -- "$path") || return 1
    if [ "$logical" != "$physical" ]; then
        log_error "Ardia CLI permission path goes through a symlink: $path"
        return 1
    fi
    owner=$(stat -c %u -- "$path") || return 1
    if [ "$owner" = "$(id -u)" ]; then
        chmod "$mode" -- "$path" || return 1
    fi
}

_ardia_cli_enable_request() {
    local data_dir=$1 version=$2 request temporary
    request="$data_dir/.zed-kask-cli-plugin-enable"
    if [ -L "$request" ]; then
        log_error "Refusing a symlinked Ardia CLI enable request: $request"
        return 1
    fi
    temporary=$(mktemp "$data_dir/.zed-kask-cli-plugin-enable.XXXXXX") || return 1
    if ! printf '%s\n' "$version" > "$temporary"; then
        rm -f "$temporary"
        log_error "Could not write the Ardia CLI default-enable request"
        return 1
    fi
    if ! mv -fT "$temporary" "$request"; then
        rm -f "$temporary"
        log_error "Could not stage the Ardia CLI default-enable request at $request"
        return 1
    fi
}

_ardia_cli_request_valid() {
    local data_dir=$1 version=$2 request
    request="$data_dir/.zed-kask-cli-plugin-enable"
    [ -f "$request" ] && [ ! -L "$request" ] || return 1
    [ "$(cat "$request")" = "$version" ]
}

_ardia_cli_current_program_valid() {
    local data_dir=$1 version=$2 pinned=$3 receipt current target version_dir
    receipt="$data_dir/PluginsV3/official.json"
    current="$data_dir/ProgramsV3/cli/current"
    [ -f "$receipt" ] && [ ! -L "$receipt" ] || return 1
    if ! jq -er --arg version "$version" --arg pinned "$pinned" \
        '.plugins.cli | select(.version == $version and .sha256 == $pinned)' \
        "$receipt" >/dev/null 2>&1; then
        return 1
    fi
    [ -L "$current" ] || return 1
    target=$(readlink "$current") || return 1
    case "$target" in
        ""|/*|..|../*|*/../*|*/..) return 1 ;;
    esac
    version_dir="$data_dir/ProgramsV3/cli/$target"
    [ -d "$version_dir" ] && [ ! -L "$version_dir" ] || return 1
    [ -x "$current/bin/ardia" ]
}

# Externally packaged built-ins share the runtime catalog but not the Cargo
# build/publish surface. Fixture trees may omit this optional file;
# production drift gate requires it and reconciles it with the catalog.
_HKASK_ARDIA_RUNTIME_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
MCP_EXTERNAL_SERVERS_LIST_FILE="${MCP_EXTERNAL_SERVERS_LIST_FILE:-$_HKASK_ARDIA_RUNTIME_DIR/mcp-servers-external.txt}"
MCP_EXTERNAL_SERVERS=()
if [ -f "$MCP_EXTERNAL_SERVERS_LIST_FILE" ]; then
    mapfile -t MCP_EXTERNAL_SERVERS < <(grep -vE '^\s*#|^\s*$' "$MCP_EXTERNAL_SERVERS_LIST_FILE" | sed -e 's/^[[:space:]]*//' -e 's/[[:space:]]*$//')
fi

# Verify launchers and Ardia receipt/stage artifacts without running them.
# Artifact presence is not activation or connectivity proof; Ardia's manager and
# live acceptance own those results.
verify_external_mcp_servers() {
    local evidence="${1:-artifact}"
    local server path launcher
    local count=0
    for server in "${MCP_EXTERNAL_SERVERS[@]}"; do
        case "$server" in
            ardia)
                if ! launcher=$(command -v "$server" 2>/dev/null) || [ ! -x "$launcher" ]; then
                    log_error "[$evidence] Ardia launcher missing or not executable on PATH: $server"
                    continue
                fi
                local data_dir staged asset_platform pinned
                if ! asset_platform=$(ardia_cli_asset_platform); then
                    log_error "[$evidence] Ardia Command Line plugin platform is unsupported: $(uname -m)"
                    continue
                fi
                if ! pinned=$(ardia_cli_plugin_pin "$asset_platform"); then
                    continue
                fi
                data_dir=$(ardia_embedded_data_dir)
                staged="$data_dir/.zed-kask-cli-plugin.tar.gz"
                if _ardia_cli_current_program_valid "$data_dir" "$ARDIA_CLI_VERSION" "$pinned"; then
                    count=$((count + 1))
                    log "[$evidence] Ardia Command Line receipt-backed current program artifact present: $data_dir/ProgramsV3/cli/current/bin/ardia (activation state and MCP handshake NOT RUN)"
                elif _ardia_cli_plugin_archive_valid "$staged" "$pinned" \
                    && _ardia_cli_request_valid "$data_dir" "$ARDIA_CLI_VERSION"; then
                    count=$((count + 1))
                    log "[$evidence] Ardia Command Line plugin artifact and default-enable request verified: $staged (restart the editor for canonical activation and program link; MCP handshake NOT RUN)"
                else
                    log_error "[$evidence] Ardia Command Line plugin receipt-backed current program or verified stage plus default-enable request is missing for $server; launcher $launcher is insufficient and MCP handshake NOT RUN"
                fi
                ;;
            *)
                if path=$(command -v "$server" 2>/dev/null) && [ -x "$path" ]; then
                    count=$((count + 1))
                    log "[$evidence] External MCP server: $server ($path)"
                else
                    log_error "[$evidence] External MCP server missing or not executable on PATH: $server"
                fi
                ;;
        esac
    done
    if [ "${#MCP_EXTERNAL_SERVERS[@]}" -gt 0 ]; then
        log "[$evidence] External MCP artifacts: $count/${#MCP_EXTERNAL_SERVERS[@]} present; connections NOT RUN"
    fi
    [ "$count" -eq "${#MCP_EXTERNAL_SERVERS[@]}" ]
}

install_ardia_command_line() (
    set -euo pipefail
    local data_dir version asset_platform pinned url lock_timeout
    local staged work archive published recorded_name extra actual path
    data_dir=$(ardia_embedded_data_dir)
    lock_timeout="${HKASK_ARDIA_CLI_LOCK_TIMEOUT:-120}"
    version="$ARDIA_CLI_VERSION"
    if ! grep -Eq '^[0-9]{1,4}\.[0-9]{1,4}\.[0-9]{1,4}(-[a-z]{1,16}\.[0-9]{1,4})?$' <<<"$version"; then
        log_error "Invalid Ardia CLI plugin version: $version"
        return 1
    fi
    if ! asset_platform=$(ardia_cli_asset_platform); then
        log_error "Ardia Command Line plugin supports x86_64 and aarch64 Linux, not $(uname -m)"
        return 1
    fi
    if ! pinned=$(ardia_cli_plugin_pin "$asset_platform"); then
        return 1
    fi
    if ! grep -Eq '^[0-9a-f]{64}$' <<<"$pinned"; then
        log_error "Invalid Ardia CLI plugin SHA-256 pin"
        return 1
    fi
    url="${HKASK_ARDIA_CLI_URL:-https://github.com/ardia-browser/plugins/releases/download/cli-v$version/cli-plugin-$version-$asset_platform.tar.gz}"
    staged="$data_dir/.zed-kask-cli-plugin.tar.gz"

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
    for path in "$(dirname "$data_dir")" "$data_dir" \
        "$data_dir/ProgramsV3" "$data_dir/ProgramsV3/cli" \
        "${HOME:?HOME is required}/.local/bin"; do
        _ardia_cli_harden_existing_path "$path" directory go-w || return 1
    done
    for path in "$data_dir/.ardia-cli-plugin.lock" \
        "$data_dir/ProgramsV3/.cli.lock" "$data_dir/ProgramsV3/cli/.lock"; do
        _ardia_cli_harden_existing_path "$path" file 600 || return 1
    done
    if [ -L "$staged" ]; then
        log_error "Refusing a symlinked Ardia CLI plugin stage: $staged"
        return 1
    fi
    if ! command -v flock >/dev/null 2>&1; then
        log_error "flock is required to serialize Ardia CLI plugin installation"
        return 1
    fi
    if ! exec 9>>"$data_dir/.ardia-cli-plugin.lock"; then
        log_error "Could not open the Ardia CLI plugin install lock: $data_dir/.ardia-cli-plugin.lock"
        return 1
    fi
    if ! flock -w "$lock_timeout" 9; then
        log_error "Another Ardia CLI plugin installation holds $data_dir/.ardia-cli-plugin.lock"
        return 1
    fi

    if _ardia_cli_current_program_valid "$data_dir" "$version" "$pinned"; then
        if [ -e "$staged" ] && _ardia_cli_plugin_archive_valid "$staged" "$pinned"; then
            rm -f "$staged" || return 1
        fi
        _ardia_cli_enable_request "$data_dir" "$version" || return 1
        log_success "Ardia Command Line plugin $version is already current; refreshed its default-enable request without downloading an archive; restart the editor for canonical activation and program link; MCP handshake NOT RUN"
        return 0
    fi

    if [ -e "$staged" ] && _ardia_cli_plugin_archive_valid "$staged" "$pinned"; then
        _ardia_cli_enable_request "$data_dir" "$version" || return 1
        log_success "Ardia Command Line plugin $version and its default-enable request are staged at $staged; restart the editor for canonical activation and program link; MCP handshake NOT RUN"
        return 0
    fi

    work=$(mktemp -d "$data_dir/.ardia-cli-stage.XXXXXX") || return 1
    archive="$work/cli-plugin-$version-$asset_platform.tar.gz"
    trap 'rm -f "$archive" "$archive.sha256"; rmdir "$work" 2>/dev/null || true' EXIT
    log "Downloading Ardia Command Line plugin $version ($asset_platform)..."
    if ! curl "${CURL_BOUND_ARGS[@]}" -fLSs -o "$archive.sha256" "$url.sha256"; then
        log_error "Could not download the Ardia CLI plugin checksum from $url.sha256"
        return 1
    fi
    if ! curl "${CURL_BOUND_ARGS[@]}" -fLSs -o "$archive" "$url"; then
        log_error "Could not download the Ardia CLI plugin from $url"
        return 1
    fi
    published=
    recorded_name=
    extra=
    if ! read -r published recorded_name extra < "$archive.sha256"; then
        log_error "Could not read the Ardia CLI plugin checksum record"
        return 1
    fi
    if [ "$published" != "$pinned" ]; then
        log_error "The published Ardia CLI plugin checksum changed from the pinned one; review the pin before installing"
        return 1
    fi
    if [ "$recorded_name" != "$(basename "$archive")" ] || [ -n "$extra" ] || [ "$(wc -l < "$archive.sha256")" -ne 1 ]; then
        log_error "The Ardia CLI plugin checksum record does not name exactly this archive"
        return 1
    fi
    if ! actual=$(sha256sum "$archive"); then
        log_error "Could not hash the downloaded Ardia CLI plugin archive"
        return 1
    fi
    actual=${actual%% *}
    if [ "$actual" != "$pinned" ]; then
        log_error "The Ardia CLI plugin archive does not match its pinned checksum"
        return 1
    fi
    if ! _ardia_cli_plugin_archive_valid "$archive" "$pinned"; then
        log_error "The downloaded artifact is not the official cli/ Command Line plugin archive"
        return 1
    fi
    if ! mv -fT "$archive" "$staged"; then
        log_error "Could not stage the Ardia CLI plugin at $staged"
        return 1
    fi
    _ardia_cli_enable_request "$data_dir" "$version" || return 1
    log_success "Staged Ardia Command Line plugin $version and its default-enable request at $staged; restart the editor for canonical activation and program link; MCP handshake NOT RUN"
)
