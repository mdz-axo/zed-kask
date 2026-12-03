#!/usr/bin/env bash
# Self-test for the R6 zstd-safe floor: a 7.3.0 lock fails naming the
# advisory cluster, 7.4.0 passes, an absent package passes, and a missing
# lock fails loudly.
set -euo pipefail

KASK_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
GATE="$KASK_ROOT/scripts/check-zstd-safe-version.sh"
[ -f "$GATE" ] || { echo "FAIL: gate not found at $GATE"; exit 1; }

fixture="$(mktemp -d)"
trap 'rm -rf "$fixture"' EXIT
failures=0

write_lock() {
    cat > "$fixture/Cargo.lock" <<EOF
[[package]]
name = "zstd-safe"
version = "$1"
EOF
}

# Case 1: the vulnerable version fails, naming the cluster.
write_lock "7.3.0"
set +e; out="$(CARGO_LOCK="$fixture/Cargo.lock" bash "$GATE" 2>&1)"; rc=$?; set -e
if [ "$rc" -eq 0 ] || ! printf '%s' "$out" | grep -q 'RUSTSEC-2026-0395'; then
    echo "FAIL (case 1 — 7.3.0 refused): rc=$rc"; printf '%s\n' "$out" | tail -3; failures=$((failures + 1))
else
    echo "OK (case 1 — 7.3.0 refused)"
fi

# Case 2: the patched version passes.
write_lock "7.4.0"
set +e; out="$(CARGO_LOCK="$fixture/Cargo.lock" bash "$GATE" 2>&1)"; rc=$?; set -e
if [ "$rc" -ne 0 ]; then
    echo "FAIL (case 2 — 7.4.0 passes): rc=$rc"; printf '%s\n' "$out" | tail -3; failures=$((failures + 1))
else
    echo "OK (case 2 — 7.4.0 passes)"
fi

# Case 3: an absent package is not a failure.
printf '[[package]]\nname = "other"\nversion = "1.0.0"\n' > "$fixture/Cargo.lock"
set +e; out="$(CARGO_LOCK="$fixture/Cargo.lock" bash "$GATE" 2>&1)"; rc=$?; set -e
if [ "$rc" -ne 0 ]; then
    echo "FAIL (case 3 — absent package): rc=$rc"; failures=$((failures + 1))
else
    echo "OK (case 3 — absent package)"
fi

# Case 4: a missing lock fails loudly.
set +e; out="$(CARGO_LOCK="$fixture/absent.lock" bash "$GATE" 2>&1)"; rc=$?; set -e
if [ "$rc" -eq 0 ]; then
    echo "FAIL (case 4 — missing lock): gate exited 0"; failures=$((failures + 1))
else
    echo "OK (case 4 — missing lock fails loudly)"
fi

if (( failures > 0 )); then
    echo "check-zstd-safe-version-selftest: $failures case(s) failed" >&2
    exit 1
fi
echo "check-zstd-safe-version-selftest: all cases passed"