#!/usr/bin/env bash
# Self-test for check-mcp-config-env.sh:
# 1. A server config.rs reading an unallowlisted HKASK_* var fails naming the var.
# 2. The same server with the var added to catalog.rs passes.
# 3. A missing catalog.rs fails loudly, never silently.
set -euo pipefail

KASK_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
GATE="$KASK_ROOT/scripts/check-mcp-config-env.sh"
[ -f "$GATE" ] || { echo "FAIL: gate not found at $GATE"; exit 1; }

fixture="$(mktemp -d)"
trap 'rm -rf "$fixture"' EXIT

failures=0

mkdir -p "$fixture/servers/hkask-mcp-demo/src"
cat > "$fixture/servers/hkask-mcp-demo/src/config.rs" <<'EOF'
pub const DEMO_ENV: &str = "HKASK_DEMO_POLICY";
pub fn from_env() -> Option<String> {
    std::env::var(DEMO_ENV).ok()
}
#[cfg(test)]
mod tests {
    const TEST_ONLY: &str = "HKASK_TEST_ONLY_VAR";
}
EOF

# Case 1: unallowlisted HKASK_DEMO_POLICY must fail naming the var.
cat > "$fixture/catalog_missing.rs" <<'EOF'
BuiltinMcpServer {
    id: "demo",
    binary: "hkask-mcp-demo",
    config_env: &[
        "HKASK_DATA_DIR",
    ],
},
EOF
set +e
out="$(SERVERS_DIR="$fixture/servers" CATALOG="$fixture/catalog_missing.rs" bash "$GATE" 2>&1)"
rc=$?
set -e
if [ "$rc" -eq 0 ] || ! printf '%s\n' "$out" | grep -qF 'HKASK_DEMO_POLICY'; then
    echo "FAIL (case 1 — missing config_env var detected): rc=$rc"
    printf '%s\n' "$out"
    failures=$((failures + 1))
else
    echo "OK (case 1 — missing config_env var detected)"
fi

# Case 2: allowlisted HKASK_DEMO_POLICY passes (and #[cfg(test)] var is ignored).
cat > "$fixture/catalog_ok.rs" <<'EOF'
BuiltinMcpServer {
    id: "demo",
    binary: "hkask-mcp-demo",
    config_env: &[
        "HKASK_DATA_DIR",
        "HKASK_DEMO_POLICY",
    ],
},
EOF
set +e
out="$(SERVERS_DIR="$fixture/servers" CATALOG="$fixture/catalog_ok.rs" bash "$GATE" 2>&1)"
rc=$?
set -e
if [ "$rc" -ne 0 ]; then
    echo "FAIL (case 2 — allowlisted config_env passes): expected 0, got $rc"
    printf '%s\n' "$out"
    failures=$((failures + 1))
else
    echo "OK (case 2 — allowlisted config_env passes)"
fi

# Case 3: missing catalog fails loudly.
set +e
out="$(SERVERS_DIR="$fixture/servers" CATALOG="$fixture/absent.rs" bash "$GATE" 2>&1)"
rc=$?
set -e
if [ "$rc" -eq 0 ]; then
    echo "FAIL (case 3 — missing catalog): gate exited 0 on absent catalog"
    failures=$((failures + 1))
else
    echo "OK (case 3 — missing catalog fails loudly)"
fi

if (( failures > 0 )); then
    echo "check-mcp-config-env-selftest: $failures case(s) failed" >&2
    exit 1
fi
echo "check-mcp-config-env-selftest: all cases passed"
