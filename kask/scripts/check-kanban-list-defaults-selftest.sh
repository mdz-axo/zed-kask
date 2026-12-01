#!/usr/bin/env bash
# Selftest for check-kanban-list-defaults.sh. Mirrors the house pattern:
# build a minimal stand-in tree in a mktemp dir, verify the gate passes on
# the good fixture and fails on each broken fixture.
# Exit codes: 0 = pass, 1 = fail.

set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
GATE="$HERE/check-kanban-list-defaults.sh"

fail() { echo "[FAIL] $*" >&2; exit 1; }
pass() { echo "[ok] $*"; }

# Minimal compilable-shape fixture: the gate is a source grep, so the fixture
# only needs the three source files with the pinned lines present.
make_fixture() {
    local root="$1"
    mkdir -p "$root/mcp-servers/hkask-mcp-kata-kanban/src"
    cat >"$root/mcp-servers/hkask-mcp-kata-kanban/src/hkask_mcp_kata_kanban.rs" <<'EOF'
fn dummy() {
    let compact_task = match view {
        None | Some("compact") => true,
        Some("full") => false,
        _ => todo!(),
    };
    let compact_goal = match view {
        None | Some("compact") => true,
        Some("full") => false,
        _ => todo!(),
    };
}
EOF
    cat >"$root/mcp-servers/hkask-mcp-kata-kanban/src/types.rs" <<'EOF'
pub struct CompactGoalInfo {}
pub struct GoalListResponse { pub compact_goals: Vec<CompactGoalInfo>, }
pub struct TaskListResponse {}
EOF
}

run_gate() { local root="$1"; KASK_ROOT="$root" bash "$GATE"; }

# 0. Gate script exists and is executable-ish (bash invoked directly).
[ -f "$GATE" ] || fail "gate script missing: $GATE"
pass "gate script present"

# 1. Good fixture passes.
d="$(mktemp -d)"; trap 'rm -rf "$d" "$d2" "$d3"' EXIT
make_fixture "$d"
if run_gate "$d" >/dev/null 2>&1; then pass "good fixture passes"; else fail "good fixture rejected"; fi

# 2. Flipping either match arm to full-default makes the gate fail.
d2="$(mktemp -d)"; make_fixture "$d2"
perl -0pi -e 's/None \| Some\("compact"\) => true/None | Some("full") => true/g' "$d2/mcp-servers/hkask-mcp-kata-kanban/src/hkask_mcp_kata_kanban.rs"
if run_gate "$d2" >/dev/null 2>&1; then fail "task/goal compact arm removed but gate passed"; else pass "flipped arm rejected"; fi

# 3. Deleting a pinned type makes the gate fail.
d3="$(mktemp -d)"; make_fixture "$d3"
perl -0pi -e 's/pub struct CompactGoalInfo \{\}\n//' "$d3/mcp-servers/hkask-mcp-kata-kanban/src/types.rs"
if run_gate "$d3" >/dev/null 2>&1; then fail "missing CompactGoalInfo but gate passed"; else pass "missing type rejected"; fi

# 4. Missing source tree fails rather than passes.
d4="$(mktemp -d)"
if run_gate "$d4" >/dev/null 2>&1; then fail "empty tree but gate passed"; else pass "missing sources rejected"; fi

echo "check-kanban-list-defaults selftest: all passed"
