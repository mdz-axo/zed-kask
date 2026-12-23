#!/usr/bin/env bash
# Installed runtime regression fixtures. All executed engines below are shell stubs.
set -euo pipefail
script_dir=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
source "$script_dir/install-common.sh"
source "$script_dir/ardia-runtime.sh"
log_error() { printf '%s\n' "$*" >&2; }
log_success() { printf '%s\n' "$*"; }
root=$(mktemp -d)
trap 'rm -rf "$root"' EXIT
HOME="$root/home"
mkdir -p "$HOME"
export HOME

# Verify external launchers through a fixture, never a host installation.
fake_bin="$root/fixture-bin"
mkdir -p "$fake_bin"
cat > "$fake_bin/ardia" <<'EOF'
#!/bin/sh
printf 'fixture ardia launcher must not be executed: %s\n' "$*" >&2
exit 97
EOF
chmod 755 "$fake_bin/ardia"
export PATH="$fake_bin:$PATH"
[[ $(command -v ardia) == "$fake_bin/ardia" ]]

ARDIA_ENGINE_KEY=fixture-engine-key
mkdir -p "$root/cache" "$root/prefix with spaces/bin"
printf '{"key":"%s"}\n' "$ARDIA_ENGINE_KEY" > "$root/cache/manifest.json"
printf '#!/bin/sh\nprintf "fake-engine:%%s\\n" "$@"\n' > "$root/cache/chrome"
chmod 755 "$root/cache/chrome"
printf 'resource bytes\n' > "$root/cache/icudtl.dat"
printf 'host one\n' > "$root/host.so"
ln -s "$root/host.so" "$root/cache/libardia_app.so"
publish_ardia_runtime "$root/cache" "$root/host.so" "$root/prefix with spaces" false
current="$root/prefix with spaces/lib/zed-kask/ardia/current"
first=$(readlink "$current")
[[ -L $current && -f $current/icudtl.dat && ! -L $current/libardia_app.so ]]
cmp "$root/host.so" "$current/libardia_app.so"
[[ $("$current/chrome" 'path with spaces') == 'fake-engine:path with spaces' ]]
printf 'host two\n' > "$root/host.so"
publish_ardia_runtime "$root/cache" "$root/host.so" "$root/prefix with spaces" false
second=$(readlink "$current")
[[ $first != "$second" && -d ${current%/current}/$first ]]
cmp "$root/host.so" "$current/libardia_app.so"
# A missing host must not replace the currently working generation.
if publish_ardia_runtime "$root/cache" "$root/missing.so" "$root/prefix with spaces" false; then
    printf 'missing host was accepted\n' >&2; exit 1
fi
[[ $(readlink "$current") == "$second" ]]
printf '{"key":"wrong"}\n' > "$root/cache/manifest.json"
if publish_ardia_runtime "$root/cache" "$root/host.so" "$root/prefix with spaces" false; then
    printf 'wrong engine pin was accepted\n' >&2; exit 1
fi
[[ $(readlink "$current") == "$second" ]]
if publish_ardia_runtime "$root/cache" "$root/host.so" "$HOME/.local/zed.app" false; then
    printf 'upstream Zed destination was accepted\n' >&2; exit 1
fi
[[ -L $root/cache/libardia_app.so ]]
[[ -z $(find "${current%/current}" -maxdepth 1 -name '.staging.*' -print -quit) ]]

# Command Line plugin staging uses only local fake packages: no network, real
# Ardia binary, GUI, grants write, skill refresh, or background refresh.
make_cli_fixture() {
    local version=$1 format=${2:-plugin}
    local package_dir="$root/package-$version-$format"
    local package_root=cli
    local archive="$root/cli-plugin-$version-linux-x64.tar.gz"
    case "$format" in
        plugin) ;;
        standalone)
            package_root="ardia-cli-$version"
            archive="$root/ardia-cli-$version-linux-x64.tar.gz"
            ;;
        *) printf 'unknown fixture format: %s\n' "$format" >&2; return 1 ;;
    esac
    rm -rf "$package_dir"
    mkdir -p "$package_dir/$package_root/bin" "$package_dir/$package_root/libexec"
    if [ "$format" = plugin ]; then
        mkdir -p "$package_dir/$package_root/dist"
        cat > "$package_dir/$package_root/plugin.json" <<EOF
{"manifest":3,"id":"cli","name":"Command Line","version":"$version","official":true,"alwaysOn":true,"main":"dist/main.js","capabilities":{"programs":true},"contributes":{"programs":[{"name":"ardia","path":"bin/ardia","claim":true}]}}
EOF
        printf 'export const fixture = true;\n' > "$package_dir/$package_root/dist/main.js"
    fi
    cat > "$package_dir/$package_root/bin/ardia" <<EOF
#!/bin/sh
printf '%s\n' "\$*" >> "\${FAKE_CLI_CALL_LOG:?}"
printf 'ardia %s\n' "$version"
EOF
    chmod 755 "$package_dir/$package_root/bin/ardia"
    printf 'fixture core\n' > "$package_dir/$package_root/bin/ardia-core"
    printf 'fixture libc\n' > "$package_dir/$package_root/bin/ardia-libc.so"
    printf 'fixture esbuild\n' > "$package_dir/$package_root/libexec/esbuild"
    (cd "$package_dir" && tar -czf "$archive" "$package_root")
    (cd "$root" && sha256sum "$(basename "$archive")" > "$archive.sha256")
    cut -d' ' -f1 "$archive.sha256"
}

export FAKE_CLI_CALL_LOG="$root/cli-calls.log"
: > "$FAKE_CLI_CALL_LOG"
export XDG_DATA_HOME="$root/xdg"
unset ARDIA_CLI_HOME ARDIA_DATA_DIR HKASK_ARDIA_CLI_VERSION HKASK_ARDIA_CLI_SHA256
cli_profile="$root/embedded profile"
mkdir -p "$cli_profile"
export HKASK_ARDIA_DATA_DIR="$cli_profile"
export ARDIA_CLI_VERSION=0.0.1
export HKASK_ARDIA_CLI_URL="file://$root/cli-plugin-0.0.1-linux-x64.tar.gz"
ARDIA_CLI_SHA256_LINUX_X64=$(make_cli_fixture 0.0.1 plugin)
export ARDIA_CLI_SHA256_LINUX_X64
# Staging must not mutate existing permissions; the host owns hardening at startup.
mkdir -p "$cli_profile/ProgramsV3/cli" "$HOME/.local/bin"
chmod 0775 "$root" "$cli_profile" "$cli_profile/ProgramsV3" \
    "$cli_profile/ProgramsV3/cli" "$HOME/.local/bin"
for lock in "$cli_profile/.ardia-cli-plugin.lock" \
    "$cli_profile/ProgramsV3/.cli.lock" "$cli_profile/ProgramsV3/cli/.lock"; do
    : > "$lock"
    chmod 0664 "$lock"
done
install_ardia_command_line
staged="$cli_profile/.zed-kask-cli-plugin.tar.gz"
enable_request="$cli_profile/.zed-kask-cli-plugin-enable"
[[ -f $staged ]]
[[ -f $enable_request ]]
[[ $(cat "$enable_request") == "0.0.1" ]]
[[ -d $cli_profile/ProgramsV3/cli ]]
[[ ! -e $cli_profile/ProgramsV3/cli/current ]]
[[ $(stat -c %a "$root") == 775 ]]
[[ $(stat -c %a "$cli_profile") == 775 ]]
[[ $(stat -c %a "$cli_profile/ProgramsV3") == 775 ]]
[[ $(stat -c %a "$cli_profile/ProgramsV3/cli") == 775 ]]
for lock in "$cli_profile/.ardia-cli-plugin.lock" \
    "$cli_profile/ProgramsV3/.cli.lock" "$cli_profile/ProgramsV3/cli/.lock"; do
    [[ $(stat -c %a "$lock") == 664 ]]
done
[[ $(stat -c %a "$HOME/.local/bin") == 775 ]]
[[ ! -e $cli_profile/PluginsV3/grants.json ]]
[[ ! -e $cli_profile/ardia ]]
[[ ! -s $FAKE_CLI_CALL_LOG ]]
first_digest=$(sha256sum "$staged")

# A verified staged archive is reusable without network or binary execution.
export HKASK_ARDIA_CLI_URL="file://$root/does-not-exist.tar.gz"
install_ardia_command_line
[[ $(sha256sum "$staged") == "$first_digest" ]]
[[ $(cat "$enable_request") == "0.0.1" ]]
[[ ! -s $FAKE_CLI_CALL_LOG ]]

# A bad pin and a standalone command tarball leave the verified stage unchanged.
export ARDIA_CLI_VERSION=0.0.2
export HKASK_ARDIA_CLI_URL="file://$root/cli-plugin-0.0.2-linux-x64.tar.gz"
ARDIA_CLI_SHA256_LINUX_X64=$(make_cli_fixture 0.0.2 plugin)
export ARDIA_CLI_SHA256_LINUX_X64
ARDIA_CLI_SHA256_LINUX_X64=0000000000000000000000000000000000000000000000000000000000000000
if install_ardia_command_line; then
    printf 'checksum-mismatched plugin was accepted\n' >&2
    exit 1
fi
[[ $(sha256sum "$staged") == "$first_digest" ]]

export ARDIA_CLI_VERSION=0.0.3
export HKASK_ARDIA_CLI_URL="file://$root/ardia-cli-0.0.3-linux-x64.tar.gz"
ARDIA_CLI_SHA256_LINUX_X64=$(make_cli_fixture 0.0.3 standalone)
export ARDIA_CLI_SHA256_LINUX_X64
if install_ardia_command_line; then
    printf 'standalone command tarball was accepted as the plugin\n' >&2
    exit 1
fi
[[ $(sha256sum "$staged") == "$first_digest" ]]

# The action dispatch and direct staging path report connectivity honestly.
action_profile="$root/action profile"
export HKASK_ARDIA_DATA_DIR="$action_profile"
export ARDIA_CLI_VERSION=0.0.4
export HKASK_ARDIA_CLI_URL="file://$root/cli-plugin-0.0.4-linux-x64.tar.gz"
ARDIA_CLI_SHA256_LINUX_X64=$(make_cli_fixture 0.0.4 plugin)
export ARDIA_CLI_SHA256_LINUX_X64
install_ardia_command_line
grep -Fq 'install_ardia_command_line && verify_external_mcp_servers "installed"' "$script_dir/install.sh"
[[ -f $action_profile/.zed-kask-cli-plugin.tar.gz ]]
[[ -f $action_profile/.zed-kask-cli-plugin-enable ]]
verification=$(verify_external_mcp_servers "fixture" 2>&1)
grep -Fq 'handshake NOT RUN' <<<"$verification"
rm -f "$action_profile/.zed-kask-cli-plugin.tar.gz"
if verify_external_mcp_servers "fixture" >"$root/missing-plugin.log" 2>&1; then
    printf 'missing plugin program and stage passed verification\n' >&2
    exit 1
fi

# A relative XDG_DATA_HOME is ignored consistently by installation and discovery.
relative_home="$root/relative-home"
mkdir -p "$relative_home"
(
    cd "$root"
    unset HKASK_ARDIA_DATA_DIR ARDIA_DATA_DIR ARDIA_CLI_HOME
    HOME="$relative_home"
    XDG_DATA_HOME=relative-xdg
    export HOME XDG_DATA_HOME
    ARDIA_CLI_VERSION=0.0.4
    install_ardia_command_line
)
[[ -f $relative_home/.local/share/zed-kask/ardia-browser/.zed-kask-cli-plugin.tar.gz ]]
[[ ! -e $root/relative-xdg ]]

# Profile overrides use the same precedence and relative root as the host/MCP resolver.
(
    export HKASK_ARDIA_DATA_DIR=/tmp/hkask-profile
    export ARDIA_DATA_DIR=/tmp/ardia-profile
    [[ $(ardia_embedded_data_dir) == /tmp/hkask-profile ]]
    unset HKASK_ARDIA_DATA_DIR
    [[ $(ardia_embedded_data_dir) == /tmp/ardia-profile ]]
    export ARDIA_DATA_DIR=relative-profile
    [[ $(ardia_embedded_data_dir) == "$root/xdg/zed-kask/relative-profile" ]]
)

# Public custom version/SHA overrides must not stage bytes the production catalog rejects.
export HKASK_ARDIA_DATA_DIR="$root/custom override profile"
export ARDIA_CLI_VERSION=0.0.5
export HKASK_ARDIA_CLI_VERSION=0.0.5
export HKASK_ARDIA_CLI_URL="file://$root/cli-plugin-0.0.5-linux-x64.tar.gz"
HKASK_ARDIA_CLI_SHA256=$(make_cli_fixture 0.0.5 plugin)
export HKASK_ARDIA_CLI_SHA256
if install_ardia_command_line >"$root/custom-override.log" 2>&1; then
    printf 'custom version/SHA override staged a non-catalog archive\n' >&2
    exit 1
fi
grep -Fq 'bundled Ardia catalog is authoritative' "$root/custom-override.log"
[[ ! -e $HKASK_ARDIA_DATA_DIR/.zed-kask-cli-plugin.tar.gz ]]
unset HKASK_ARDIA_CLI_VERSION HKASK_ARDIA_CLI_SHA256

# A receipt-backed current plugin needs only an enable request, not another
# archive download or a redundant staged archive.
current_digest=$(make_cli_fixture 0.0.6 plugin)
current_profile="$root/current profile"
mkdir -p "$current_profile/PluginsV3" \
    "$current_profile/ProgramsV3/cli/0.0.6-fixture/bin"
cp "$root/package-0.0.6-plugin/cli/bin/ardia" \
    "$current_profile/ProgramsV3/cli/0.0.6-fixture/bin/ardia"
chmod 755 "$current_profile/ProgramsV3/cli/0.0.6-fixture/bin/ardia"
ln -s "0.0.6-fixture" "$current_profile/ProgramsV3/cli/current"
jq -n --arg version "0.0.6" --arg pinned "$current_digest" \
    '{version:1,plugins:{cli:{version:$version,sha256:$pinned,digest:"fixture"}}}' \
    > "$current_profile/PluginsV3/official.json"
cp "$root/cli-plugin-0.0.6-linux-x64.tar.gz" \
    "$current_profile/.zed-kask-cli-plugin.tar.gz"
export HKASK_ARDIA_DATA_DIR="$current_profile"
export ARDIA_CLI_VERSION=0.0.6
export ARDIA_CLI_SHA256_LINUX_X64="$current_digest"
export HKASK_ARDIA_CLI_URL="file://$root/does-not-exist-current.tar.gz"
install_ardia_command_line >"$root/current-install.log" 2>&1
grep -Fq 'already current' "$root/current-install.log"
[[ ! -e $current_profile/.zed-kask-cli-plugin.tar.gz ]]
[[ $(cat "$current_profile/.zed-kask-cli-plugin-enable") == "0.0.6" ]]
rm -f "$current_profile/.zed-kask-cli-plugin-enable"
install_ardia_command_line >"$root/current-install-second.log" 2>&1
grep -Fq 'already current' "$root/current-install-second.log"
[[ ! -e $current_profile/.zed-kask-cli-plugin.tar.gz ]]
[[ $(cat "$current_profile/.zed-kask-cli-plugin-enable") == "0.0.6" ]]
[[ ! -s $FAKE_CLI_CALL_LOG ]]

# The source and release installer must build/carry the host, not only zed.
grep -Fq -- '--package zed --package zed_ardia_host' "$script_dir/install.sh"
grep -Fq -- '--package zed --package zed_ardia_host' "$script_dir/package-release.sh"
grep -Fq '"$root/bin/libzed_ardia_host.so"' "$script_dir/package-release.sh"
grep -Fq 'publish_ardia_runtime "$engine_cache/ardiacore-linux-x64"' "$script_dir/install.sh"
catalog="$script_dir/../../../vendor/ardia/apps/browser/official-plugins.json"
catalog_version=$(jq -er '.plugins[] | select(.name == "cli") | .version' "$catalog")
catalog_file=$(jq -er '.plugins[] | select(.name == "cli") | .artifacts["linux-x64"].file' "$catalog")
catalog_sha256=$(jq -er '.plugins[] | select(.name == "cli") | .artifacts["linux-x64"].sha256' "$catalog")
catalog_sha256_arm64=$(jq -er '.plugins[] | select(.name == "cli") | .artifacts["linux-arm64"].sha256' "$catalog")
[[ $catalog_file == "cli-plugin-$catalog_version-linux-x64.tar.gz" ]]
grep -Fq "ARDIA_CLI_VERSION=\"$catalog_version\"" "$script_dir/ardia-runtime.sh"
grep -Fq "ARDIA_CLI_SHA256_LINUX_X64=\"$catalog_sha256\"" "$script_dir/ardia-runtime.sh"
grep -Fq "ARDIA_CLI_SHA256_LINUX_ARM64=\"$catalog_sha256_arm64\"" "$script_dir/ardia-runtime.sh"
grep -Fq 'cli-plugin-$version-$asset_platform.tar.gz' "$script_dir/ardia-runtime.sh"
printf 'Ardia installed-runtime fixtures passed (no GUI, network, or MCP handshake used)\n'
