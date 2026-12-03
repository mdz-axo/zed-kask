#!/usr/bin/env bash
# R6 floor: the zstd-safe 7.3.0 unsound cluster (RUSTSEC-2026-0395..0406)
# must stay patched in the lockfile. The deny.toml entries are the audit
# trail; this gate is the regression tripwire an ignore list cannot be.
set -uo pipefail

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
LOCK="${CARGO_LOCK:-$ROOT/Cargo.lock}"
MIN="7.4.0"

if [ ! -f "$LOCK" ]; then
    echo "FAIL: Cargo.lock not found at $LOCK"
    exit 1
fi

versions="$(awk '/^name = "zstd-safe"$/ { getline; line=$0; sub(/^version = "/, "", line); sub(/"$/, "", line); print line }' "$LOCK")"

if [ -z "$versions" ]; then
    echo "ok: zstd-safe is not in the lockfile"
    exit 0
fi

fail=0
for version in $versions; do
    lowest="$(printf '%s\n%s\n' "$MIN" "$version" | sort -V | head -1)"
    if [ "$lowest" != "$MIN" ]; then
        echo "FAIL: zstd-safe $version is below the $MIN floor (RUSTSEC-2026-0395..0406)"
        fail=1
    else
        echo "ok: zstd-safe $version >= $MIN"
    fi
done
exit "$fail"