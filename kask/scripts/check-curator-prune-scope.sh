#!/usr/bin/env bash
# CI gate (security remediation R3): curator_memory_prune must not expose a
# caller-controlled full-store path, and must carry the episodic prefix
# allowlist.
#
# The MCP tool is model-reachable; full-store pruning would let a model
# delete knowledge-layer memories. The gate fails when tools_write.rs:
#   - contains the full-store `all_layers { None }` branch (the removed
#     `if all_layers { None ... }` explicit-scope shape, whitespace/newline
#     tolerant), or
#   - lacks PRUNABLE_PREFIX_ALLOWLIST.
#
# Exit codes: 0 = clean, 1 = drifted (or a scan error — fail closed).
# Usage: bash kask/scripts/check-curator-prune-scope.sh
# Selftest: bash kask/scripts/check-curator-prune-scope-selftest.sh
# Selftest override: KASK_ROOT.
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
KASK_ROOT="${KASK_ROOT:-$(cd "$HERE/.." && pwd)}"
SRC="$KASK_ROOT/mcp-servers/hkask-mcp-curator/src/tools_write.rs"

fail() { echo "[FAIL] $*" >&2; exit 1; }
[ -f "$SRC" ] || fail "missing source file: $SRC"

# Forbidden full-store branch: `all_layers { None }` (whitespace/newline
# tolerant). This is the shape that made explicit_scope None = full store.
if perl -0777 -ne 'exit 1 if /all_layers\s*\{\s*None\b/s; exit 0' "$SRC"; then
    :
else
    fail "tools_write.rs contains the full-store 'all_layers { None }' branch — R3 requires explicit_scope to always be an allowlisted prefix scope"
fi

grep -q 'PRUNABLE_PREFIX_ALLOWLIST' "$SRC" \
  || fail "tools_write.rs lacks PRUNABLE_PREFIX_ALLOWLIST — R3 requires the episodic prefix allowlist"

echo "OK: curator_memory_prune has no full-store all_layers branch and carries PRUNABLE_PREFIX_ALLOWLIST."