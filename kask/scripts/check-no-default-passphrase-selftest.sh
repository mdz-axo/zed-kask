#!/usr/bin/env bash
# Self-test for the no-default-passphrase gate
# (check-no-default-passphrase.sh): a fixture carrying the retired
# passphrase literal or its constant identifier fails; a clean tree
# passes; a missing scan root fails loudly, never as a silent pass.
set -euo pipefail

KASK_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
GATE="$KASK_ROOT/scripts/check-no-default-passphrase.sh"
[ -f "$GATE" ] || { echo "FAIL: gate not found at $GATE"; exit 1; }

fixture="$(mktemp -d)"
trap 'rm -rf "$fixture"' EXIT

failures=0

run_gate() {
    set +e
    out="$(KASK_ROOT="$1" bash "$GATE" 2>&1)"
    rc=$?
    set -e
}

# Case 1: the retired passphrase literal fails.
mkdir -p "$fixture/literal/src"
printf 'pub const DB_PASSPHRASE: &str = "allostery";\n' > "$fixture/literal/src/lib.rs"
run_gate "$fixture/literal"
if [ "$rc" -eq 0 ] || ! printf '%s\n' "$out" | grep -qF 'allostery'; then
    echo "FAIL (case 1 — retired literal detected): rc=$rc"; printf '%s\n' "$out" | tail -4; failures=$((failures + 1))
else
    echo "OK (case 1 — retired literal detected)"
fi

# Case 2: the removed constant identifier fails.
mkdir -p "$fixture/ident/src"
printf 'pub const DEFAULT_PASSPHRASE: &str = "x";\n' > "$fixture/ident/src/lib.rs"
run_gate "$fixture/ident"
if [ "$rc" -eq 0 ] || ! printf '%s\n' "$out" | grep -qF 'DEFAULT_PASSPHRASE'; then
    echo "FAIL (case 2 — removed identifier detected): rc=$rc"; printf '%s\n' "$out" | tail -4; failures=$((failures + 1))
else
    echo "OK (case 2 — removed identifier detected)"
fi

# Case 3: a clean tree passes.
mkdir -p "$fixture/clean/src"
printf 'pub fn generate_passphrase() -> String { String::from("random") }\n' > "$fixture/clean/src/lib.rs"
run_gate "$fixture/clean"
if [ "$rc" -ne 0 ]; then
    echo "FAIL (case 3 — clean tree passes): expected 0, got $rc"; printf '%s\n' "$out" | tail -4; failures=$((failures + 1))
else
    echo "OK (case 3 — clean tree passes)"
fi

# Case 4: a missing scan root fails loudly, never as a silent pass.
run_gate "$fixture/absent"
if [ "$rc" -eq 0 ]; then
    echo "FAIL (case 4 — missing scan root): gate exited 0 on an absent root"; failures=$((failures + 1))
else
    echo "OK (case 4 — missing scan root fails loudly)"
fi

if (( failures > 0 )); then
    echo "check-no-default-passphrase-selftest: $failures case(s) failed" >&2
    exit 1
fi
echo "check-no-default-passphrase-selftest: all cases passed"