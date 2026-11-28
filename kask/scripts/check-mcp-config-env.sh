#!/usr/bin/env bash
# check-mcp-config-env.sh — MCP server config_env delivery gate.
#
# Every `HKASK_*` environment variable read in an MCP server's `src/config.rs`
# (outside `#[cfg(test)]`) must appear in that server's `config_env` list in
# `kask/crates/kask_bridge/src/mcp_servers/catalog.rs`. The host launcher strips
# any unlisted env var silently, turning an unallowlisted config read into dead
# security/policy code at runtime (caught live in Batch 2 CR-1, 2026-11-28).
set -euo pipefail

ROOT="$(git rev-parse --show-toplevel)"
SERVERS_DIR="${SERVERS_DIR:-$ROOT/kask/mcp-servers}"
CATALOG="${CATALOG:-$ROOT/kask/crates/kask_bridge/src/mcp_servers/catalog.rs}"

if [ ! -f "$CATALOG" ]; then
    echo "error: catalog not found: $CATALOG" >&2
    exit 2
fi
if [ ! -d "$SERVERS_DIR" ]; then
    echo "error: servers directory not found: $SERVERS_DIR" >&2
    exit 2
fi

# Extract every `"HKASK_*"` string literal in a server's `src/config.rs` before
# any `#[cfg(test)]` block.
extract_config_vars() {
    local cfg="$1"
    awk '
        /^[[:space:]]*#\[cfg\(test\)\]/ { exit }
        { print }
    ' "$cfg" | grep -oE '"HKASK_[A-Z0-9_]+"' | tr -d '"' | sort -u || true
}

# Extract the `config_env` entries for a given `binary: "<pkg>"` block in
# `catalog.rs`. Prints one env var name per line.
extract_catalog_env_for_binary() {
    local pkg="$1"
    awk -v pkg="$pkg" '
        $0 ~ "binary:[[:space:]]*\"" pkg "\"" { in_server = 1; next }
        in_server && /config_env:[[:space:]]*&\[/ { in_env = 1; next }
        in_env && /\],/ { exit }
        in_env {
            while (match($0, /"HKASK_[A-Z0-9_]+"/)) {
                print substr($0, RSTART + 1, RLENGTH - 2)
                $0 = substr($0, RSTART + RLENGTH)
            }
        }
    ' "$CATALOG" | sort -u
}

checked=0
fail=0

for cfg in "$SERVERS_DIR"/*/src/config.rs; do
    [ -f "$cfg" ] || continue
    pkg="$(basename "$(dirname "$(dirname "$cfg")")")"
    checked=$((checked + 1))

    vars="$(extract_config_vars "$cfg")"
    [ -n "$vars" ] || continue

    allowed="$(extract_catalog_env_for_binary "$pkg")"
    if [ -z "$allowed" ]; then
        echo "FAIL: $pkg — no catalog.rs config_env block found for binary \"$pkg\"" >&2
        fail=$((fail + 1))
        continue
    fi

    while IFS= read -r var; do
        [ -n "$var" ] || continue
        if ! printf '%s\n' "$allowed" | grep -qxF "$var"; then
            echo "FAIL: $pkg — src/config.rs reads $var, which is missing from catalog.rs config_env for binary \"$pkg\"" >&2
            fail=$((fail + 1))
        fi
    done <<< "$vars"
done

if [ "$checked" -eq 0 ]; then
    echo "error: no src/config.rs files found under $SERVERS_DIR" >&2
    exit 2
fi

if [ "$fail" -gt 0 ]; then
    echo "check-mcp-config-env: $fail violation(s) across $checked server config(s)" >&2
    exit 1
fi

echo "check-mcp-config-env: OK ($checked server config(s) verified against catalog.rs)"
