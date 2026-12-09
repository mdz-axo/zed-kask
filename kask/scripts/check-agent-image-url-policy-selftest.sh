#!/usr/bin/env bash
# Self-test for the agent image URL policy gate
# (check-agent-image-url-policy.sh, D127).
#
# Plants a temporary fixture tree and proves the gate fails on the two R1
# regressions (legacy any-http admission; missing byte cap) and passes on a
# clean tree. Runs in CI via the kask/scripts/check-*-selftest.sh glob.
set -uo pipefail

# Shared synthetic-repo setup and pass/fail accounting.
# shellcheck disable=SC1091  # the harness path is CWD-independent by design
. "$(cd "$(dirname "$0")" && pwd)/selftest-harness.sh"

selftest_init check-agent-image-url-policy.sh

mkdir -p "$WORK/crates/agent_ui/src" "$WORK/crates/gpui/src/elements"
AGENT_UI_RS="$WORK/crates/agent_ui/src/agent_ui.rs"
GPUI_IMG_RS="$WORK/crates/gpui/src/elements/img.rs"
export AGENT_UI_RS GPUI_IMG_RS

# Case 1: clean tree passes.
printf 'fn resolve_agent_image() { /* https/public-URL policy */ }\n' > "$AGENT_UI_RS"
printf 'pub const MAX_IMAGE_BYTES: u64 = 32 * 1024 * 1024;\n' > "$GPUI_IMG_RS"
bash "$GATE" >/dev/null 2>&1
expect $? 0 "clean fixture passes"

# Case 2: the legacy any-http admission fails.
printf 'if dest_url.starts_with("http://") || dest_url.starts_with("https://") {}\n' > "$AGENT_UI_RS"
bash "$GATE" >/dev/null 2>&1
expect $? 1 "starts_with(\"http://\") fixture fails"

# Case 3: a missing byte cap fails.
printf 'fn resolve_agent_image() { /* https/public-URL policy */ }\n' > "$AGENT_UI_RS"
printf '// no cap here\n' > "$GPUI_IMG_RS"
bash "$GATE" >/dev/null 2>&1
expect $? 1 "missing MAX_IMAGE_BYTES fixture fails"

selftest_finish "check-agent-image-url-policy gate fails on the R1 regressions and passes clean"