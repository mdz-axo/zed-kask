#!/usr/bin/env bash
# Run one gate and append a machine-readable result to KASK_GATE_RESULTS.
#
# Usage: bash kask/scripts/gate-result.sh <gate-name> <command> [args...]
#
# The gate's combined stdout/stderr is replayed unchanged. The wrapper exits
# with the gate's own status, so callers can use it in place of the command
# without changing pass/fail semantics. Results are JSON Lines, one object per
# invocation, suitable for artifact upload and per-gate failure attribution.
set -uo pipefail

if [ "$#" -lt 2 ]; then
    echo "usage: gate-result.sh <gate-name> <command> [args...]" >&2
    exit 2
fi

gate_name="$1"
shift
results="${KASK_GATE_RESULTS:-${TMPDIR:-/tmp}/kask-gate-results-$$.jsonl}"
mkdir -p "$(dirname "$results")" || exit 2

output="$(mktemp)" || exit 2
trap 'rm -f "$output"' EXIT

start_ms=$(date +%s%3N 2>/dev/null || printf '0')
"$@" >"$output" 2>&1
rc=$?
end_ms=$(date +%s%3N 2>/dev/null || printf '0')
cat "$output"

if [[ "$start_ms" =~ ^[0-9]+$ && "$end_ms" =~ ^[0-9]+$ && "$end_ms" -ge "$start_ms" ]]; then
    duration_ms=$((end_ms - start_ms))
else
    duration_ms=0
fi
if [ "$rc" -eq 0 ]; then
    status=pass
else
    status=fail
fi

if ! jq -cn \
    --arg gate "$gate_name" \
    --arg command "$*" \
    --arg status "$status" \
    --argjson exit_code "$rc" \
    --argjson duration_ms "$duration_ms" \
    --arg recorded_at "$(date -u +%Y-%m-%dT%H:%M:%SZ)" \
    '{gate: $gate, command: $command, status: $status, exit_code: $exit_code, duration_ms: $duration_ms, recorded_at: $recorded_at}' \
    >>"$results"; then
    echo "gate-result.sh: could not append result for '$gate_name' to $results" >&2
    if [ "${GITHUB_ACTIONS:-}" = "true" ]; then
        echo "::error::gate-result.sh could not append result for '$gate_name'"
    fi
fi
# Attribution failure must never change the gate's own verdict.
exit "$rc"