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
# The source and release installer must build/carry the host, not only zed.
grep -Fq -- '--package zed --package zed_ardia_host' "$script_dir/install.sh"
grep -Fq -- '--package zed --package zed_ardia_host' "$script_dir/package-release.sh"
grep -Fq '"$root/bin/libzed_ardia_host.so"' "$script_dir/package-release.sh"
grep -Fq 'publish_ardia_runtime "$engine_cache/ardiacore-linux-x64"' "$script_dir/install.sh"
printf 'Ardia installed-runtime fixtures passed (no GUI or network used)\n'
