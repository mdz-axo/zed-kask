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
# Command Line provisioning is exercised only with local fake packages: no
# network, real Ardia binary, GUI, shell-profile edit, or background refresh.
make_cli_fixture() {
    local version=$1 format=${2:-standalone}
    local reported=${3:-$version}
    local package_dir="$root/package-$version-$format"
    local archive="$root/ardia-cli-$version-linux-x64.tar.gz"
    local package_root
    case "$format" in
        standalone|hanging|special) package_root="ardia-cli-$version" ;;
        plugin) package_root=cli ;;
        *) printf 'unknown fixture format: %s\n' "$format" >&2; return 1 ;;
    esac
    rm -rf "$package_dir" "$archive" "$archive.sha256"
    mkdir -p "$package_dir/$package_root/bin"
    cat > "$package_dir/$package_root/bin/ardia" <<EOF
#!/bin/sh
printf '%s\n' "\$*" >> "\${FAKE_CLI_CALL_LOG:?}"
printf 'ardia-cli $reported\n'
EOF
    chmod 755 "$package_dir/$package_root/bin/ardia"
    if [ "$format" = plugin ]; then
        mkdir -p "$package_dir/$package_root/dist"
        printf 'fake plugin\n' > "$package_dir/$package_root/dist/main.js"
        cat > "$package_dir/$package_root/plugin.json" <<EOF
{"manifest":3,"id":"cli","name":"Command Line","version":"$version","official":true,"alwaysOn":true,"main":"dist/main.js","capabilities":{"programs":true}}
EOF
    else
        printf 'fake core\n' > "$package_dir/$package_root/bin/ardia-core"
        printf 'fake libc\n' > "$package_dir/$package_root/bin/ardia-libc.so"
        mkdir -p "$package_dir/$package_root/libexec"
        printf 'fake esbuild\n' > "$package_dir/$package_root/libexec/esbuild"
    fi
    if [ "$format" = hanging ]; then
        sed -i '2i sleep 5' "$package_dir/$package_root/bin/ardia"
    elif [ "$format" = special ]; then
        ln -s ardia "$package_dir/$package_root/bin/link"
    fi
    (cd "$package_dir" && tar -czf "$archive" "$package_root")
    (cd "$root" && sha256sum "$(basename "$archive")" > "$archive.sha256")
    cut -d' ' -f1 "$archive.sha256"
}

export FAKE_CLI_CALL_LOG="$root/cli-calls.log"
: > "$FAKE_CLI_CALL_LOG"
export XDG_DATA_HOME="$root/xdg"
unset ARDIA_CLI_HOME
cli_profile="$root/standalone profile"
mkdir -p "$cli_profile"
chmod 775 "$cli_profile"
ARDIA_CLI_VERSION=0.0.1
HKASK_ARDIA_CLI_URL="file://$root/ardia-cli-0.0.1-linux-x64.tar.gz"
HKASK_ARDIA_CLI_SHA256=$(make_cli_fixture 0.0.1)
install_ardia_command_line "$cli_profile"
cli_home="$cli_profile"
[[ $(readlink "$cli_home/current") == 0.0.1 ]]
[[ -x $cli_home/current/bin/ardia ]]
[[ -f $cli_home/current/bin/ardia-core ]]
[[ -f $cli_home/current/bin/ardia-libc.so ]]
[[ -f $cli_home/current/libexec/esbuild ]]
[[ $(stat -c '%a' "$cli_profile") == 755 ]]
[[ $(cat "$FAKE_CLI_CALL_LOG") == '--version' ]]

# A current installation does not download again, even with a broken URL.
HKASK_ARDIA_CLI_URL="file://$root/does-not-exist.tar.gz"
install_ardia_command_line "$cli_profile"
[[ $(readlink "$cli_home/current") == 0.0.1 ]]

# Upgrades switch atomically and retain the previous version for running users.
ARDIA_CLI_VERSION=0.0.2
HKASK_ARDIA_CLI_URL="file://$root/ardia-cli-0.0.2-linux-x64.tar.gz"
HKASK_ARDIA_CLI_SHA256=$(make_cli_fixture 0.0.2)
install_ardia_command_line "$cli_profile"
[[ $(readlink "$cli_home/current") == 0.0.2 ]]
[[ -x $cli_home/0.0.1/bin/ardia ]]

# A bad pin cannot replace the working current version.
export ARDIA_CLI_VERSION=0.0.3
export HKASK_ARDIA_CLI_URL="file://$root/ardia-cli-0.0.3-linux-x64.tar.gz"
HKASK_ARDIA_CLI_SHA256=$(make_cli_fixture 0.0.3)
export HKASK_ARDIA_CLI_SHA256=0000000000000000000000000000000000000000000000000000000000000000
if install_ardia_command_line "$cli_profile"; then
    printf 'checksum-mismatched CLI was accepted\n' >&2
    exit 1
fi
[[ $(readlink "$cli_home/current") == 0.0.2 ]]
if grep -Eq 'skills|computer' "$FAKE_CLI_CALL_LOG"; then
    printf 'unrelated post-install command was invoked\n' >&2
    exit 1
fi

# A browser-plugin archive is not the standalone terminal/MCP package.
export ARDIA_CLI_VERSION=0.0.6
export HKASK_ARDIA_CLI_URL="file://$root/ardia-cli-0.0.6-linux-x64.tar.gz"
HKASK_ARDIA_CLI_SHA256=$(make_cli_fixture 0.0.6 plugin)
export HKASK_ARDIA_CLI_SHA256
if install_ardia_command_line "$cli_profile"; then
    printf 'browser plugin archive was accepted as the standalone CLI\n' >&2
    exit 1
fi
[[ $(readlink "$cli_home/current") == 0.0.2 ]]

# A tampered existing binary is rejected by its tree digest before it can run,
# and verification failure leaves the current selection untouched.
export ARDIA_CLI_VERSION=0.0.2
export HKASK_ARDIA_CLI_URL="file://$root/ardia-cli-0.0.2-linux-x64.tar.gz"
HKASK_ARDIA_CLI_SHA256=$(make_cli_fixture 0.0.2)
export HKASK_ARDIA_CLI_SHA256
cp -a "$cli_home/0.0.2" "$root/valid-0.0.2"
cat > "$cli_home/0.0.2/bin/ardia" <<'EOF'
#!/bin/sh
printf 'tamper-executed\n' >> "${FAKE_CLI_CALL_LOG:?}"
printf 'ardia-cli 0.0.2\n'
EOF
chmod 755 "$cli_home/0.0.2/bin/ardia"
: > "$FAKE_CLI_CALL_LOG"
if install_ardia_command_line "$cli_profile"; then
    printf 'tampered CLI was accepted\n' >&2
    exit 1
fi
if grep -q 'tamper-executed' "$FAKE_CLI_CALL_LOG"; then
    printf 'tampered CLI executed before rejection\n' >&2
    exit 1
fi
[[ $(readlink "$cli_home/current") == 0.0.2 ]]
rm -rf "$cli_home/0.0.2"
cp -a "$root/valid-0.0.2" "$cli_home/0.0.2"

# A transient probe failure cannot delete a digest-valid current tree.
mkdir -p "$root/fake-bin"
printf '#!/bin/sh\nexit 124\n' > "$root/fake-bin/timeout"
chmod 755 "$root/fake-bin/timeout"
before=$(cat "$FAKE_CLI_CALL_LOG")
if PATH="$root/fake-bin:$PATH" install_ardia_command_line "$cli_profile"; then
    printf 'failed probe replaced a valid current tree\n' >&2
    exit 1
fi
[[ $(readlink "$cli_home/current") == 0.0.2 ]]
[[ $(cat "$FAKE_CLI_CALL_LOG") == "$before" ]]
rm -rf "$root/fake-bin"

# The destination symlink refusal also covers the already-current fast path.
mv "$cli_home/0.0.2" "$cli_home/real-0.0.2"
ln -s real-0.0.2 "$cli_home/0.0.2"
before=$(cat "$FAKE_CLI_CALL_LOG")
if install_ardia_command_line "$cli_profile"; then
    printf 'symlinked CLI destination was accepted\n' >&2
    exit 1
fi
[[ $(cat "$FAKE_CLI_CALL_LOG") == "$before" ]]
rm -f "$cli_home/0.0.2"
mv "$cli_home/real-0.0.2" "$cli_home/0.0.2"

# Version matching is exact, not a substring match.
export ARDIA_CLI_VERSION=0.0.8
export HKASK_ARDIA_CLI_URL="file://$root/ardia-cli-0.0.8-linux-x64.tar.gz"
HKASK_ARDIA_CLI_SHA256=$(make_cli_fixture 0.0.8 standalone 10.0.8)
export HKASK_ARDIA_CLI_SHA256
if install_ardia_command_line "$cli_profile"; then
    printf 'substring version match was accepted\n' >&2
    exit 1
fi
[[ $(readlink "$cli_home/current") == 0.0.2 ]]

# A sleeping version probe is bounded and cannot replace the working client.
export CLI_SMOKE_TIMEOUT_SECONDS=1
export ARDIA_CLI_VERSION=0.0.9
export HKASK_ARDIA_CLI_URL="file://$root/ardia-cli-0.0.9-linux-x64.tar.gz"
HKASK_ARDIA_CLI_SHA256=$(make_cli_fixture 0.0.9 hanging)
export HKASK_ARDIA_CLI_SHA256
if install_ardia_command_line "$cli_profile"; then
    printf 'hanging CLI version probe was accepted\n' >&2
    exit 1
fi
export CLI_SMOKE_TIMEOUT_SECONDS=15
[[ $(readlink "$cli_home/current") == 0.0.2 ]]

# The checksum record must name this archive as well as carrying its pin.
export ARDIA_CLI_VERSION=0.0.10
export HKASK_ARDIA_CLI_URL="file://$root/ardia-cli-0.0.10-linux-x64.tar.gz"
HKASK_ARDIA_CLI_SHA256=$(make_cli_fixture 0.0.10)
export HKASK_ARDIA_CLI_SHA256
printf '%s  other.tar.gz\n' "$HKASK_ARDIA_CLI_SHA256" > "$root/ardia-cli-0.0.10-linux-x64.tar.gz.sha256"
if install_ardia_command_line "$cli_profile"; then
    printf 'wrong-file checksum record was accepted\n' >&2
    exit 1
fi
[[ $(readlink "$cli_home/current") == 0.0.2 ]]

# Links and special files are refused before extraction.
export ARDIA_CLI_VERSION=0.0.11
export HKASK_ARDIA_CLI_URL="file://$root/ardia-cli-0.0.11-linux-x64.tar.gz"
HKASK_ARDIA_CLI_SHA256=$(make_cli_fixture 0.0.11 special)
export HKASK_ARDIA_CLI_SHA256
if install_ardia_command_line "$cli_profile"; then
    printf 'CLI archive containing a link was accepted\n' >&2
    exit 1
fi
[[ $(readlink "$cli_home/current") == 0.0.2 ]]

# The governed verifier follows the launcher's explicit-home and data-dir
# fallback order.
unset ARDIA_DATA_DIR
export ARDIA_CLI_HOME="$cli_profile"
verify_external_mcp_servers "fixture"
unset ARDIA_CLI_HOME
fallback_profile="$root/fallback profile"
mkdir -p "$fallback_profile/ProgramsV3/cli/current/bin"
cp "$cli_home/current/bin/ardia" "$fallback_profile/ProgramsV3/cli/current/bin/ardia"
export ARDIA_DATA_DIR="$fallback_profile"
verify_external_mcp_servers "fixture"
unset ARDIA_DATA_DIR

# The actual main-action path provisions and verifies without a full build.
unset ARDIA_DATA_DIR
ARDIA_CLI_VERSION=0.0.4
export HKASK_ARDIA_CLI_VERSION=0.0.4
export HKASK_ARDIA_CLI_URL="file://$root/ardia-cli-0.0.4-linux-x64.tar.gz"
HKASK_ARDIA_CLI_SHA256=$(make_cli_fixture 0.0.4)
export HKASK_ARDIA_CLI_SHA256
action_profile="$root/action profile"
export ARDIA_CLI_HOME="$action_profile"
bash "$script_dir/install.sh" --ardia-cli
[[ $(readlink "$action_profile/current") == 0.0.4 ]]
[[ -x $action_profile/current/bin/ardia ]]
unset ARDIA_CLI_HOME

# With no override, main resolves one shared default for provision+verify.
ARDIA_CLI_VERSION=0.0.5
export HKASK_ARDIA_CLI_VERSION=0.0.5
export HKASK_ARDIA_CLI_URL="file://$root/ardia-cli-0.0.5-linux-x64.tar.gz"
HKASK_ARDIA_CLI_SHA256=$(make_cli_fixture 0.0.5)
export HKASK_ARDIA_CLI_SHA256
default_home="$root/default-home"
default_xdg="$root/default-xdg"
mkdir -p "$default_home" "$default_xdg"
env -u HKASK_ARDIA_DATA_DIR -u ARDIA_DATA_DIR -u ARDIA_CLI_HOME \
    HOME="$default_home" XDG_DATA_HOME="$default_xdg" \
    bash "$script_dir/install.sh" --ardia-cli
[[ $(readlink "$default_xdg/ardia/cli/current") == 0.0.5 ]]
[[ -x $default_xdg/ardia/cli/current/bin/ardia ]]

# A contended install lock fails without creating or switching current.
lock_profile="$root/lock profile"
mkdir -p "$lock_profile"
(
    exec 9>"$lock_profile/.lock"
    flock -x 9
    printf 'ready\n' > "$root/cli-lock-ready"
    sleep 2
) &
lock_pid=$!
for _ in $(seq 50); do
    [ -f "$root/cli-lock-ready" ] && break
    sleep 0.02
done
if [ ! -f "$root/cli-lock-ready" ]; then
    kill "$lock_pid" 2>/dev/null || true
    printf 'CLI lock fixture did not become ready\n' >&2
    exit 1
fi
export HKASK_ARDIA_CLI_LOCK_TIMEOUT=1
if install_ardia_command_line "$lock_profile"; then
    printf 'contended CLI installation was accepted\n' >&2
    exit 1
fi
wait "$lock_pid"
unset HKASK_ARDIA_CLI_LOCK_TIMEOUT
[[ ! -e $lock_profile/current ]]

# The source and release installer must build/carry the host, not only zed.
grep -Fq -- '--package zed --package zed_ardia_host' "$script_dir/install.sh"
grep -Fq -- '--package zed --package zed_ardia_host' "$script_dir/package-release.sh"
grep -Fq '"$root/bin/libzed_ardia_host.so"' "$script_dir/package-release.sh"
grep -Fq 'publish_ardia_runtime "$engine_cache/ardiacore-linux-x64"' "$script_dir/install.sh"
catalog="$script_dir/../../../vendor/ardia/apps/browser/official-plugins.json"
catalog_version=$(jq -er '.plugins[] | select(.name == "cli") | .version' "$catalog")
catalog_file=$(jq -er '.plugins[] | select(.name == "cli") | .artifacts["linux-x64-standalone"].file' "$catalog")
catalog_sha256=$(jq -er '.plugins[] | select(.name == "cli") | .artifacts["linux-x64-standalone"].sha256' "$catalog")
[[ $catalog_file == "ardia-cli-$catalog_version-linux-x64.tar.gz" ]]
grep -Fq "ARDIA_CLI_VERSION=\"\${HKASK_ARDIA_CLI_VERSION:-$catalog_version}\"" "$script_dir/ardia-runtime.sh"
grep -Fq "ARDIA_CLI_SHA256_LINUX_X64=\"$catalog_sha256\"" "$script_dir/ardia-runtime.sh"
grep -Fq 'ardia-cli-$version-$asset_platform.tar.gz' "$script_dir/ardia-runtime.sh"
printf 'Ardia installed-runtime fixtures passed (no GUI or network used)\n'
