#!/usr/bin/env bash
# CI gate (DIVERGENCE.md D127): agent-markdown remote images are admitted
# only by the https/public-URL policy in agent_ui, and the gpui remote image
# body read is capped at MAX_IMAGE_BYTES (32 MiB).
#
# Fails when:
#   - crates/agent_ui/src/agent_ui.rs still contains the legacy
#     `starts_with("http://")` admission (any-http remote images), or
#   - crates/gpui/src/elements/img.rs lacks `MAX_IMAGE_BYTES` (the cap).
#
# Fixture overrides (used by check-agent-image-url-policy-selftest.sh):
#   AGENT_UI_RS  path to the agent_ui.rs under test
#   GPUI_IMG_RS  path to the gpui img.rs under test
set -euo pipefail

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
agent_ui_rs="${AGENT_UI_RS:-$root/crates/agent_ui/src/agent_ui.rs}"
gpui_img_rs="${GPUI_IMG_RS:-$root/crates/gpui/src/elements/img.rs}"

if [[ ! -f "$agent_ui_rs" ]]; then
    echo "FAIL: agent_ui source not found at $agent_ui_rs" >&2
    exit 1
fi
if [[ ! -f "$gpui_img_rs" ]]; then
    echo "FAIL: gpui img source not found at $gpui_img_rs" >&2
    exit 1
fi

failures=0

if grep -nF 'starts_with("http://")' "$agent_ui_rs" >/dev/null; then
    echo "FAIL: $agent_ui_rs still admits remote images via starts_with(\"http://\");" >&2
    echo "  route remote URLs through the https/public-URL policy (D127)." >&2
    failures=$((failures + 1))
fi

if ! grep -qF 'MAX_IMAGE_BYTES' "$gpui_img_rs"; then
    echo "FAIL: $gpui_img_rs lacks MAX_IMAGE_BYTES;" >&2
    echo "  the remote image body read must be capped at 32 MiB (D127)." >&2
    failures=$((failures + 1))
fi

if (( failures > 0 )); then
    exit 1
fi

echo "OK: agent image URL policy and 32 MiB body cap are in place (D127)."