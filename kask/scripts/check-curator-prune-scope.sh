#!/usr/bin/env bash
# CI gate (security remediation R3): curator_memory_prune must not expose a
# caller-controlled full-store path, and must use the shared episodic prefix
# allowlist.
#
# The MCP tool is model-reachable; full-store pruning would let a model
# delete knowledge-layer memories. The gate fails when tools_write.rs:
#   - contains the full-store `all_layers { None }` branch (the removed
#     `if all_layers { None ... }` explicit-scope shape, whitespace/newline
#     tolerant),
#   - does not reference the shared `hkask_memory::AUTO_PRUNABLE_ENTITY_PREFIXES`
#     allowlist, or
#   - reintroduces a local `PRUNABLE_PREFIX_ALLOWLIST` copy (the pre-2026-12-09
#     private constant; the shared allowlist is the single source of truth).
# It also fails when the shared allowlist or its predicate is missing from
# hkask-memory, so the MCP tool cannot silently lose its boundary.
#
# Exit codes: 0 = clean, 1 = drifted (or a scan error — fail closed).
# Usage: bash kask/scripts/check-curator-prune-scope.sh
# Selftest: bash kask/scripts/check-curator-prune-scope-selftest.sh
# Selftest override: KASK_ROOT.
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
KASK_ROOT="${KASK_ROOT:-$(cd "$HERE/.." && pwd)}"
SRC="$KASK_ROOT/mcp-servers/hkask-mcp-curator/src/tools_write.rs"
MEMORY_SRC="$KASK_ROOT/crates/hkask-memory/src/hkask_memory.rs"

fail() { echo "[FAIL] $*" >&2; exit 1; }
[ -f "$SRC" ] || fail "missing source file: $SRC"
[ -f "$MEMORY_SRC" ] || fail "missing shared allowlist source: $MEMORY_SRC"

# Forbidden full-store branch: `all_layers { None }` (whitespace/newline
# tolerant). This is the shape that made explicit_scope None = full store.
if perl -0777 -ne 'exit 1 if /all_layers\s*\{\s*None\b/s; exit 0' "$SRC"; then
    :
else
    fail "tools_write.rs contains the full-store 'all_layers { None }' branch — R3 requires explicit_scope to always be an allowlisted prefix scope"
fi

grep -q 'pub const AUTO_PRUNABLE_ENTITY_PREFIXES' "$MEMORY_SRC" \
  || fail "hkask-memory lacks AUTO_PRUNABLE_ENTITY_PREFIXES — the shared episodic allowlist"
grep -q 'pub fn is_auto_prunable_entity' "$MEMORY_SRC" \
  || fail "hkask-memory lacks is_auto_prunable_entity — the shared allowlist predicate"
grep -q 'hkask_memory::AUTO_PRUNABLE_ENTITY_PREFIXES' "$SRC" \
  || fail "tools_write.rs does not use hkask_memory::AUTO_PRUNABLE_ENTITY_PREFIXES — R3 requires the shared episodic prefix allowlist"
if grep -q 'PRUNABLE_PREFIX_ALLOWLIST' "$SRC"; then
    fail "tools_write.rs reintroduces a local PRUNABLE_PREFIX_ALLOWLIST — use the shared hkask_memory::AUTO_PRUNABLE_ENTITY_PREFIXES"
fi

echo "OK: curator_memory_prune has no full-store all_layers branch and uses the shared episodic allowlist."