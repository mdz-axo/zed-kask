#!/usr/bin/env bash
# P2.9 / CG-10 ratchet: every MCP server's build.rs delegates tool-name
# generation to the shared audited scanner; no build script introduces its
# own filesystem-writing or process-spawning codegen path, and generated
# files stay out of the source tree.
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=security-ratchet-lib.sh
source "$HERE/security-ratchet-lib.sh"
security_ratchet_roots

SERVER_LIST="$KASK_ROOT/scripts/build/mcp-servers.txt"
SHARED="$KASK_ROOT/crates/hkask-mcp-server/build_support/tool_names.rs"
require_file "$SERVER_LIST"
require_file "$SHARED"

require_pattern "$SHARED" 'BTreeSet' \
    "shared generator must use deterministic name ordering"
require_pattern "$SHARED" 'cargo:rerun-if-changed' \
    "shared generator must declare its change inputs"
require_pattern "$SHARED" 'fn write_if_changed' \
    "shared generator must avoid needless writes"
require_pattern "$SHARED" 'OUT_DIR' \
    "generated code must go to cargo's OUT_DIR"
require_pattern "$SHARED" 'pub fn scan_tool_fns' \
    "shared scanner must remain the single selection implementation"
forbid_pattern "$SHARED" 'std::process::Command' \
    "tool-name generation must not spawn processes"

seen=0
while IFS= read -r server; do
    case "$server" in ''|'#'*) continue ;; esac
    seen=$((seen + 1))
    build_script="$KASK_ROOT/mcp-servers/$server/build.rs"
    require_file "$build_script"
    require_pattern "$build_script" \
        'hkask-mcp-server/build_support/tool_names.rs' \
        "$server build.rs must use the shared scanner"
    require_pattern "$build_script" 'generate_tool_names\(\)' \
        "$server build.rs must delegate generation"
    forbid_pattern "$build_script" \
        'std::process::Command|std::fs::write|reqwest|curl|wget' \
        "$server build.rs must not add ad-hoc codegen/network/process behavior"
done < "$SERVER_LIST"
[[ "$seen" -gt 0 ]] || ratchet_fail "canonical server list is empty"

if find "$KASK_ROOT/mcp-servers" -path '*/src/tool_names.gen.rs' -print -quit | grep -q .; then
    ratchet_fail "generated tool_names.gen.rs must not be committed under src/"
fi

echo "OK: build-codegen ratchet ($seen server build.rs files delegate to the shared scanner)."