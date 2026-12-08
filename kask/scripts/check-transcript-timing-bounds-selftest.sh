#!/usr/bin/env bash
# Self-test for the transcript timing-bounds gate
# (check-transcript-timing-bounds.sh, BH-001/R-06).
#
# Plants temporary fixture sources and proves the gate fails on the raw u64
# interpolation regression and on a missing regression test, and passes on the
# overflow-safe shape. Runs in CI via the kask/scripts/check-*-selftest.sh glob.
set -uo pipefail

# Shared synthetic-repo setup and pass/fail accounting.
# shellcheck disable=SC1091  # the harness path is CWD-independent by design
. "$(cd "$(dirname "$0")" && pwd)/selftest-harness.sh"

selftest_init check-transcript-timing-bounds.sh

mkdir -p "$WORK/kask/crates/hkask-media/src"
TRANSCRIPT_LAYERS_RS="$WORK/kask/crates/hkask-media/src/transcript_layers.rs"
export TRANSCRIPT_LAYERS_RS

clean_source() {
    cat > "$TRANSCRIPT_LAYERS_RS" <<'RS'
fn reanchored_projection() {
    let count = replacement_tokens.len() as u128;
    let range_len = range.len() as u128;
    let span = span as u128;
    // start_ms: (span_start + token_index * span / count) as u64,
}
#[test]
fn reanchored_extreme_timestamps_stay_within_span() {}
RS
}

# Case 1: the overflow-safe shape passes.
clean_source
bash "$GATE" >/dev/null 2>&1
expect $? 0 "u128 interpolation with the regression test passes"

# Case 2: the raw u64 start_ms interpolation fails.
clean_source
printf 'start_ms: span_start + token_index * span / count,\n' >> "$TRANSCRIPT_LAYERS_RS"
bash "$GATE" >/dev/null 2>&1
expect $? 1 "raw u64 start_ms interpolation fixture fails"

# Case 3: the raw u64 end_ms interpolation fails.
clean_source
printf 'end_ms: span_start + (token_index + 1) * span / count,\n' >> "$TRANSCRIPT_LAYERS_RS"
bash "$GATE" >/dev/null 2>&1
expect $? 1 "raw u64 end_ms interpolation fixture fails"

# Case 4: dropping the u128 intermediate fails.
clean_source
sed -i 's/let count = replacement_tokens.len() as u128;/let count = replacement_tokens.len() as u64;/' "$TRANSCRIPT_LAYERS_RS"
bash "$GATE" >/dev/null 2>&1
expect $? 1 "missing u128 intermediate fixture fails"

# Case 5: losing the regression test fails.
clean_source
sed -i 's/fn reanchored_extreme_timestamps_stay_within_span()/fn renamed_test()/' "$TRANSCRIPT_LAYERS_RS"
bash "$GATE" >/dev/null 2>&1
expect $? 1 "missing regression test fixture fails"

selftest_finish "check-transcript-timing-bounds gate fails on the BH-001/R-06 regressions and passes clean"