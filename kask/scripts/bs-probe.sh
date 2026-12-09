#!/usr/bin/env bash
# bs-probe.sh — run one BugStalker dynamic probe for the bug-hunt skill.
#
# Builds (or accepts) a debug executable, runs tooling/bs-probe against
# `bs --dap-local --dap-oneshot`, and writes the evidence bundle to
# ~/Documents/zk-data/skills/bug-hunt/{date}-{run}/bs/ (or --out).
#
# When BugStalker is not installed, records unavailable_reason and exits 0 so
# the bug-hunt expedition can fall back to static probing without failing.
#
# Usage:
#   kask/scripts/bs-probe.sh --package hkask-mcp --test reconnect_integration \
#     --features test-fixture --test-filter killed_server_is_reconnected_on_the_next_call \
#     --breakpoint kask/crates/hkask-mcp/src/runtime.rs:1423 \
#     --expectation "try_reconnect runs after the fixture is killed"
#   kask/scripts/bs-probe.sh --binary target/debug/deps/reconnect_integration-abc \
#     --breakpoint kask/crates/hkask-mcp/src/runtime.rs:1856
set -euo pipefail

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
package=""
test_target=""
features=""
test_filter=""
binary=""
oracle="tokio"
out=""
expectation=""
max_stops=5
timeout_secs=120
breakpoints=()
function_breakpoints=()
debuggee_args=()

while [[ $# -gt 0 ]]; do
    case "$1" in
        --package) package="${2:?}"; shift 2 ;;
        --test) test_target="${2:?}"; shift 2 ;;
        --features) features="${2:?}"; shift 2 ;;
        --test-filter) test_filter="${2:?}"; shift 2 ;;
        --binary) binary="${2:?}"; shift 2 ;;
        --oracle) oracle="${2:?}"; shift 2 ;;
        --breakpoint) breakpoints+=("${2:?}"); shift 2 ;;
        --function-breakpoint) function_breakpoints+=("${2:?}"); shift 2 ;;
        --arg) debuggee_args+=("${2:?}"); shift 2 ;;
        --out) out="${2:?}"; shift 2 ;;
        --expectation) expectation="${2:?}"; shift 2 ;;
        --max-stops) max_stops="${2:?}"; shift 2 ;;
        --timeout-secs) timeout_secs="${2:?}"; shift 2 ;;
        *) echo "unknown argument: $1" >&2; exit 2 ;;
    esac
done

if [[ -z "$out" ]]; then
    out="$HOME/Documents/zk-data/skills/bug-hunt/$(date +%F)-run-1/bs"
fi
mkdir -p "$out"

if ! command -v bs >/dev/null 2>&1; then
    cat > "$out/runtime_probe.json" <<EOF
{
  "binary": null,
  "binary_sha256": null,
  "oracle": "$oracle",
  "breakpoints": [],
  "function_breakpoints": [],
  "debuggee_args": [],
  "observations": [],
  "expectation": $(printf '%s' "${expectation:-null}" | jq -Rs .),
  "expectation_match": null,
  "exit_code": null,
  "unavailable_reason": "bs not installed",
  "transcript": null
}
EOF
    echo "bs-probe: unavailable (bs not installed); recorded $out/runtime_probe.json"
    exit 0
fi

if [[ -z "$binary" ]]; then
    if [[ -z "$package" || -z "$test_target" ]]; then
        echo "provide --binary or both --package and --test" >&2
        exit 2
    fi
    build_args=(test -p "$package" --test "$test_target" --no-run --message-format=json)
    if [[ -n "$features" ]]; then
        build_args+=(--features "$features")
    fi
    (cd "$root" && cargo "${build_args[@]}") > "$out/cargo-build.jsonl"
    binary=$(jq -r --arg test "$test_target" \
        'select(.reason == "compiler-artifact" and .target.name == $test and .executable != null) | .executable' \
        "$out/cargo-build.jsonl" | head -n1)
    if [[ -z "$binary" || "$binary" == "null" ]]; then
        echo "bs-probe: could not resolve test executable for $package/$test_target" >&2
        exit 1
    fi
fi

args=(--binary "$binary" --oracle "$oracle" --out "$out" --max-stops "$max_stops" --timeout-secs "$timeout_secs")
for bp in "${breakpoints[@]}"; do
    args+=(--breakpoint "$bp")
done
for fbp in "${function_breakpoints[@]}"; do
    args+=(--function-breakpoint "$fbp")
done
for arg in "${debuggee_args[@]}"; do
    args+=(--arg "$arg")
done
if [[ -n "$test_filter" ]]; then
    args+=(--arg "$test_filter" --arg "--test-threads=1")
fi
if [[ -n "$expectation" ]]; then
    args+=(--expectation "$expectation")
fi

(cd "$root" && cargo run -q -p bs-probe -- "${args[@]}")