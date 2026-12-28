#!/usr/bin/env bash
# Selftest for check-diagram-git-churn.sh:
#   1. Passes when verified_date is on/after the latest commit touching cited code.
#   2. Fails when a subsequent commit touches cited code after verified_date.
#   3. Fails when verified_against cites a nonexistent path.
#   4. Ignores the §4.2 DIAG-<AREA>-<NNN> format placeholder.
set -euo pipefail

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
gate="$root/kask/scripts/check-diagram-git-churn.sh"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

mkdir -p "$tmp/crates/demo/src" "$tmp/docs"
git -C "$tmp" init -q
git -C "$tmp" config user.email "selftest@example.com"
git -C "$tmp" config user.name "Selftest"

cat > "$tmp/crates/demo/src/lib.rs" <<'EOF'
pub fn hello() -> u32 { 1 }
EOF
GIT_AUTHOR_DATE="2026-12-10T12:00:00Z" GIT_COMMITTER_DATE="2026-12-10T12:00:00Z" \
    git -C "$tmp" add crates/demo/src/lib.rs
GIT_AUTHOR_DATE="2026-12-10T12:00:00Z" GIT_COMMITTER_DATE="2026-12-10T12:00:00Z" \
    git -C "$tmp" commit -q -m "initial demo crate"

cat > "$tmp/docs/demo.md" <<'EOF'
```mermaid
graph TD
    A --> B
```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-DEMO-001
verified_date: 2026-12-10
verified_against: crates/demo/src/lib.rs:1@hello
status: VERIFIED
-->

<!-- DIAGRAM_ALIGNMENT
id: DIAG-<AREA>-<NNN>
verified_date: YYYY-MM-DD
verified_against: path/to/evidence[:line]
status: VERIFIED | STALE | DEPRECATED
-->
EOF

# 1. Fresh diagram passes
REPO_ROOT="$tmp" DOCS_ROOT="$tmp/docs" bash "$gate" > /dev/null \
    || { echo "FAIL: git-churn gate rejected a fresh diagram" >&2; exit 1; }

# 2. Subsequent commit touching cited code fails
cat > "$tmp/crates/demo/src/lib.rs" <<'EOF'
pub fn hello() -> u32 { 2 }
EOF
GIT_AUTHOR_DATE="2026-12-15T12:00:00Z" GIT_COMMITTER_DATE="2026-12-15T12:00:00Z" \
    git -C "$tmp" add crates/demo/src/lib.rs
GIT_AUTHOR_DATE="2026-12-15T12:00:00Z" GIT_COMMITTER_DATE="2026-12-15T12:00:00Z" \
    git -C "$tmp" commit -q -m "update demo crate"

if REPO_ROOT="$tmp" DOCS_ROOT="$tmp/docs" bash "$gate" > /dev/null 2>&1; then
    echo "FAIL: git-churn gate accepted a diagram with post-verification code churn" >&2
    exit 1
fi
stale_count=$(REPO_ROOT="$tmp" DOCS_ROOT="$tmp/docs" bash "$gate" --count-only || true)
[ "$stale_count" = "1" ] || { echo "FAIL: expected --count-only=1, got $stale_count" >&2; exit 1; }

# 3. Updating verified_date to 2026-12-15 passes again
sed -i 's/verified_date: 2026-12-10/verified_date: 2026-12-15/' "$tmp/docs/demo.md"
REPO_ROOT="$tmp" DOCS_ROOT="$tmp/docs" bash "$gate" > /dev/null \
    || { echo "FAIL: git-churn gate rejected a re-verified diagram" >&2; exit 1; }

# 4. Missing cited path fails
sed -i 's|crates/demo/src/lib.rs:1@hello|crates/demo/src/nonexistent.rs:1|' "$tmp/docs/demo.md"
if REPO_ROOT="$tmp" DOCS_ROOT="$tmp/docs" bash "$gate" > /dev/null 2>&1; then
    echo "FAIL: git-churn gate accepted a missing verified_against path" >&2
    exit 1
fi

# 5. Empty docs directory fails closed (no vacuous pass)
mkdir -p "$tmp/empty-docs"
if REPO_ROOT="$tmp" DOCS_ROOT="$tmp/empty-docs" bash "$gate" > /dev/null 2>&1; then
    echo "FAIL: git-churn gate passed vacuously on an empty docs directory" >&2
    exit 1
fi

echo "diagram git-churn selftest: passes fresh/re-verified, fails on code churn, missing path, and empty docs dir, ignores placeholder"
