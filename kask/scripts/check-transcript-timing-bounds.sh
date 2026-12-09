#!/usr/bin/env bash
# CI gate (BH-001/R-06): re-anchored transcript interpolation must be total
# over caller-supplied u64 word timings.
#
# Fails when kask/crates/hkask-media/src/transcript_layers.rs:
#   - reintroduces the raw u64 multiply-add interpolation that overflowed
#     (debug panic / release wrap into inverted timings), or
#   - drops the u128 intermediate that makes the interpolation total, or
#   - loses the extreme-timestamp regression test.
#
# Fixture override (used by check-transcript-timing-bounds-selftest.sh):
#   TRANSCRIPT_LAYERS_RS  path to the transcript_layers.rs under test
set -euo pipefail

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
transcript_layers_rs="${TRANSCRIPT_LAYERS_RS:-$root/kask/crates/hkask-media/src/transcript_layers.rs}"

if [[ ! -f "$transcript_layers_rs" ]]; then
    echo "FAIL: transcript_layers source not found at $transcript_layers_rs" >&2
    exit 1
fi

failures=0

if grep -nF 'start_ms: span_start + token_index * span / count,' "$transcript_layers_rs" >/dev/null; then
    echo "FAIL: $transcript_layers_rs reintroduced the raw u64 start_ms interpolation;" >&2
    echo "  form the product in u128 (BH-001/R-06)." >&2
    failures=$((failures + 1))
fi

if grep -nF 'end_ms: span_start + (token_index + 1) * span / count,' "$transcript_layers_rs" >/dev/null; then
    echo "FAIL: $transcript_layers_rs reintroduced the raw u64 end_ms interpolation;" >&2
    echo "  form the product in u128 (BH-001/R-06)." >&2
    failures=$((failures + 1))
fi

if ! grep -qF 'let count = replacement_tokens.len() as u128;' "$transcript_layers_rs"; then
    echo "FAIL: $transcript_layers_rs lacks the u128 interpolation intermediate;" >&2
    echo "  caller-supplied timings must not overflow (BH-001/R-06)." >&2
    failures=$((failures + 1))
fi

if ! grep -qF 'fn reanchored_extreme_timestamps_stay_within_span()' "$transcript_layers_rs"; then
    echo "FAIL: $transcript_layers_rs lost the extreme-timestamp regression test;" >&2
    echo "  restore reanchored_extreme_timestamps_stay_within_span (BH-001/R-06)." >&2
    failures=$((failures + 1))
fi

if (( failures > 0 )); then
    exit 1
fi

echo "OK: transcript re-anchoring is overflow-safe and its extreme-timestamp regression test is present (BH-001/R-06)."