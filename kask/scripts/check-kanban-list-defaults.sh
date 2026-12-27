#!/usr/bin/env bash
# CI gate: kanban goal/task list defaults are compact, with explicit full opt-in.
#
# The agent-facing list views regressed once already (compact was the default,
# then a refactor silently flipped one of the two call sites). A wrong default
# is invisible to type-checking — both views deserialize fine — so the default
# itself is pinned here: the `None | Some("compact") => true` match arm must
# appear in both the task-list and the goal-list handlers, and the envelope
# types must exist.
#
# Detectors are exact, rustfmt-stable source patterns. This is a source pin,
# not a behavior proof — the integration tests
# (`goal_list_defaults_to_compact_view_and_full_view_carries_no_artifact_bytes`,
# `task_list_defaults_to_compact_view...`) are the semantic backstop.
#
# Exit codes: 0 = pinned as expected, 1 = drifted.
# Usage: bash kask/scripts/check-kanban-list-defaults.sh
# Selftest: bash kask/scripts/check-kanban-list-defaults-selftest.sh
# Selftest overrides: KASK_ROOT.

set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
KASK_ROOT="${KASK_ROOT:-$(cd "$HERE/.." && pwd)}"
SRC_DIR="$KASK_ROOT/mcp-servers/hkask-mcp-kata-kanban/src"
TASKS_SRC="$SRC_DIR/tools_tasks.rs"
BOARDS_SRC="$SRC_DIR/tools_boards.rs"
TYPES="$SRC_DIR/types.rs"

fail() { echo "[FAIL] $*" >&2; exit 1; }
[ -f "$TASKS_SRC" ] || fail "missing source file: $TASKS_SRC"
[ -f "$BOARDS_SRC" ] || fail "missing source file: $BOARDS_SRC"
[ -f "$TYPES" ] || fail "missing source file: $TYPES"

# Exactly one compact-default and full-opt-in match arm in each list handler.
for src in "$TASKS_SRC" "$BOARDS_SRC"; do
    compact_arms=$(grep -c 'None | Some("compact") => true' "$src" || true)
    [ "$compact_arms" -eq 1 ] \
      || fail "expected 1 'None | Some(\"compact\") => true' arm, found $compact_arms in $src"
    full_arms=$(grep -c 'Some("full") => false' "$src" || true)
    [ "$full_arms" -eq 1 ] \
      || fail "expected 1 'Some(\"full\") => false' arm, found $full_arms in $src"
done

# Envelope projections must exist in the type module.
grep -q 'pub struct CompactGoalInfo' "$TYPES" || fail "types.rs missing CompactGoalInfo"
grep -q 'pub struct GoalListResponse' "$TYPES" || fail "types.rs missing GoalListResponse"
grep -q 'pub struct TaskListResponse' "$TYPES" || fail "types.rs missing TaskListResponse"
grep -q 'compact_goals' "$TYPES" || fail "types.rs missing compact_goals projection field"

# Default descriptions must not silently re-promise the old full default.
! grep -rnq 'view=compact for token-frugal' "$SRC_DIR" \
    || fail "kanban list description still implies compact is opt-in"

echo "kanban list views pinned to compact-by-default (1 arm each in tools_tasks.rs and tools_boards.rs; envelope types present)."
