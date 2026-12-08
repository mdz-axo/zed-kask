#!/usr/bin/env bash
# Selftest for check-curator-prune-scope.sh. Mirrors the house pattern:
# build a minimal stand-in tree in a mktemp dir, verify the gate passes on
# the good fixture and fails on each broken fixture (forbidden full-store
# branch, missing allowlist, missing source).
# Exit codes: 0 = pass, 1 = fail.

set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
GATE="$HERE/check-curator-prune-scope.sh"

fail() { echo "[FAIL] $*" >&2; exit 1; }
pass() { echo "[ok] $*"; }

[ -f "$GATE" ] || fail "gate script missing: $GATE"
pass "gate script present"

make_fixture() {
    local root="$1"
    mkdir -p "$root/mcp-servers/hkask-mcp-curator/src"
    cat >"$root/mcp-servers/hkask-mcp-curator/src/tools_write.rs" <<'EOF'
const PRUNABLE_PREFIX_ALLOWLIST: &[&str] = &[thread_turns::SHARED_TURN_PREFIX, "skill_use_issue:"];

fn prune(prefixes: Option<Vec<String>>) {
    let explicit_scope: Vec<&str> = if let Some(prefixes) = prefixes.as_deref() {
        prefixes.iter().map(String::as_str).collect()
    } else {
        vec![thread_turns::SHARED_TURN_PREFIX]
    };
}
EOF
}

run_gate() { local root="$1"; KASK_ROOT="$root" bash "$GATE"; }

d="$(mktemp -d)"; d2="$(mktemp -d)"; d3="$(mktemp -d)"; d4="$(mktemp -d)"
trap 'rm -rf "$d" "$d2" "$d3" "$d4"' EXIT

# 1. Good fixture passes.
make_fixture "$d"
if run_gate "$d" >/dev/null 2>&1; then pass "good fixture passes"; else fail "good fixture rejected"; fi

# 2. The removed full-store `all_layers { None }` branch fails.
d2="$(mktemp -d)"; make_fixture "$d2"
cat >>"$d2/mcp-servers/hkask-mcp-curator/src/tools_write.rs" <<'EOF'
fn regressed(all_layers: bool) {
    let explicit_scope: Option<Vec<&str>> = if all_layers {
        None
    } else {
        Some(vec![thread_turns::SHARED_TURN_PREFIX])
    };
}
EOF
if run_gate "$d2" >/dev/null 2>&1; then fail "full-store all_layers branch but gate passed"; else pass "full-store branch rejected"; fi

# 3. Missing allowlist fails.
d3="$(mktemp -d)"; make_fixture "$d3"
perl -0pi -e 's/const PRUNABLE_PREFIX_ALLOWLIST.*\n//' "$d3/mcp-servers/hkask-mcp-curator/src/tools_write.rs"
if run_gate "$d3" >/dev/null 2>&1; then fail "missing allowlist but gate passed"; else pass "missing allowlist rejected"; fi

# 4. Missing source tree fails rather than passes.
if run_gate "$d4" >/dev/null 2>&1; then fail "empty tree but gate passed"; else pass "missing source rejected"; fi

echo "check-curator-prune-scope selftest: all passed"