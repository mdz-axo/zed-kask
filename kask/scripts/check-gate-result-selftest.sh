#!/usr/bin/env bash
# Selftest for gate-result.sh: pass/fail statuses, exit propagation, JSONL
# validity, argument preservation, and no cross-run truncation.
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
runner="$repo_root/kask/scripts/gate-result.sh"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
export KASK_GATE_RESULTS="$tmp/results.jsonl"

bash "$runner" passing true >/dev/null
if bash "$runner" failing false >/dev/null 2>&1; then
    echo "FAIL: failing gate returned success" >&2
    exit 1
fi
bash "$runner" with-args printf '%s' 'argument two' >/dev/null
if bash "$runner" exit-42 sh -c 'exit 42' >/dev/null 2>&1; then
    echo "FAIL: exit-42 gate returned success" >&2
    exit 1
else
    rc=$?
    [ "$rc" -eq 42 ] || {
        echo "FAIL: exit-42 gate returned $rc" >&2
        exit 1
    }
fi

[ -s "$KASK_GATE_RESULTS" ] || {
    echo "FAIL: no JSONL results were written" >&2
    exit 1
}
[ "$(wc -l < "$KASK_GATE_RESULTS")" -eq 4 ] || {
    echo "FAIL: expected three result rows" >&2
    exit 1
}
jq -e 'select(.gate == "passing" and .status == "pass" and .exit_code == 0)' \
    "$KASK_GATE_RESULTS" >/dev/null || {
    echo "FAIL: passing row missing or malformed" >&2
    exit 1
}
jq -e 'select(.gate == "failing" and .status == "fail" and .exit_code == 1)' \
    "$KASK_GATE_RESULTS" >/dev/null || {
    echo "FAIL: failing row missing or malformed" >&2
    exit 1
}
jq -e 'select(.gate == "with-args" and .command == "printf %s argument two")' \
    "$KASK_GATE_RESULTS" >/dev/null || {
    echo "FAIL: argument row did not preserve command arguments" >&2
    exit 1
}
jq -e 'select(.gate == "exit-42" and .status == "fail" and .exit_code == 42)' \
    "$KASK_GATE_RESULTS" >/dev/null || {
    echo "FAIL: exit-42 row did not preserve the gate status" >&2
    exit 1
}

# Attribution failure must be surfaced without replacing the gate verdict.
mkdir -p "$tmp/fake-bin"
printf '#!/usr/bin/env bash\nexit 1\n' >"$tmp/fake-bin/jq"
chmod +x "$tmp/fake-bin/jq"
set +e
PATH="$tmp/fake-bin:$PATH" bash "$runner" attribution-fail-pass true >/dev/null 2>&1
rc=$?
set -e
[ "$rc" -eq 0 ] || {
    echo "FAIL: jq failure changed a passing gate to $rc" >&2
    exit 1
}
set +e
PATH="$tmp/fake-bin:$PATH" bash "$runner" attribution-fail-42 sh -c 'exit 42' >/dev/null 2>&1
rc=$?
set -e
[ "$rc" -eq 42 ] || {
    echo "FAIL: jq failure changed exit 42 to $rc" >&2
    exit 1
}
set +e
KASK_GATE_RESULTS="$tmp" bash "$runner" append-fail sh -c 'exit 7' >/dev/null 2>&1
rc=$?
set -e
[ "$rc" -eq 7 ] || {
    echo "FAIL: append failure changed exit 7 to $rc" >&2
    exit 1
}
echo "gate-result selftest: all cases passed"