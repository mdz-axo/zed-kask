#!/usr/bin/env bash
# D56: exercise the two build scripts affected by D7 version inheritance (`remote_server` deleted).
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/../.."

COMPLIANCE_FILE="${COMPLIANCE_FILE:-tooling/xtask/src/tasks/workflows/compliance_check.rs}"

if [ -n "${CARGO_CHECK_CMD:-}" ]; then
  eval "$CARGO_CHECK_CMD"
else
  cargo check --locked -p eval_cli -p edit_prediction_cli
fi

# The generated compliance workflow is not executed by cargo check.
grep -q 'workspace\.package' "$COMPLIANCE_FILE"
printf '%s\n' 'Build checks passed; compliance workspace-version reference present (not an executed workflow test).'
