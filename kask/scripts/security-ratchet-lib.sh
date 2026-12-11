#!/usr/bin/env bash
# Shared helpers for the P2.9 security ratchets.
#
# Each check script is a static, fast source invariant that runs in the CI
# `check` job. Behavioral coverage lives in the Rust tests named by the check
# and runs in `kask-tests`. Selftests source security-ratchet-fixtures.sh and
# exercise a valid fixture plus a planted violation / over-broad mutation.
set -uo pipefail

ratchet_fail() {
    echo "FAIL: $*" >&2
    exit 1
}

require_file() {
    local file="$1"
    [[ -f "$file" ]] || ratchet_fail "missing required file: $file"
}

require_pattern() {
    local file="$1"
    local pattern="$2"
    local label="$3"
    require_file "$file"
    grep -Eq -- "$pattern" "$file" || ratchet_fail "$label ($file)"
}

forbid_pattern() {
    local file="$1"
    local pattern="$2"
    local label="$3"
    require_file "$file"
    if grep -Eq -- "$pattern" "$file"; then
        ratchet_fail "$label ($file)"
    fi
}

require_nonzero_constant() {
    local file="$1"
    local name="$2"
    local ty="$3"
    require_pattern \
        "$file" \
        "const ${name}: ${ty} = [1-9][0-9_]*" \
        "${name} must be a non-zero constant"
}

# Resolve a fixture-friendly root. The scripts live in kask/scripts; the
# repository root is two levels up. Tests set REPO_ROOT/KASK_ROOT to a fixture.
security_ratchet_roots() {
    local here
    here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
    REPO_ROOT="${REPO_ROOT:-$(cd "$here/../.." && pwd)}"
    KASK_ROOT="${KASK_ROOT:-$REPO_ROOT/kask}"
    export REPO_ROOT KASK_ROOT
}