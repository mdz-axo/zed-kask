#!/usr/bin/env bash
# D56: exercise the build script affected by D7 version inheritance (`remote_server`,
# `edit_prediction_cli`, and upstream `xtask` workflow generators deleted).
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/../.."

COMPLIANCE_FILE="${COMPLIANCE_FILE:-crates/eval_cli/build.rs}"

if [ -n "${CARGO_CHECK_CMD:-}" ]; then
  eval "$CARGO_CHECK_CMD"
else
  cargo check --locked -p eval_cli
fi

# Verify the workspace-version reader references `[workspace.package]` directly.
grep -q 'workspace\.package' "$COMPLIANCE_FILE"
printf '%s\n' 'Build checks passed; workspace-version reference present.'
