#!/usr/bin/env bash
# Selftest for kask/scripts/check-banned-crates.sh:
# verifies positive (clean tree) and negative (resurrected dir, workspace
# member, workspace dep) controls fail closed.
set -euo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
gate="$script_dir/check-banned-crates.sh"

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

# 1. Positive control: clean Cargo.toml + empty crates/
mkdir -p "$tmp/clean/crates"
cat > "$tmp/clean/Cargo.toml" <<'EOF'
[workspace]
members = ["crates/zed"]

[workspace.dependencies]
zed = { path = "crates/zed" }
EOF

if ! REPO_ROOT="$tmp/clean" bash "$gate" >/dev/null 2>&1; then
    echo "FAIL: clean fixture should pass" >&2
    exit 1
fi

# 2. Negative control: resurrected crate directory
cp -r "$tmp/clean" "$tmp/neg_dir"
mkdir -p "$tmp/neg_dir/crates/crashes"
if REPO_ROOT="$tmp/neg_dir" bash "$gate" >/dev/null 2>&1; then
    echo "FAIL: resurrected crates/crashes dir should fail" >&2
    exit 1
fi

# 3. Negative control: resurrected workspace member
cp -r "$tmp/clean" "$tmp/neg_member"
cat > "$tmp/neg_member/Cargo.toml" <<'EOF'
[workspace]
members = [
    "crates/zed",
    "crates/bedrock",
]
EOF
if REPO_ROOT="$tmp/neg_member" bash "$gate" >/dev/null 2>&1; then
    echo "FAIL: resurrected workspace member crates/bedrock should fail" >&2
    exit 1
fi

# 4. Negative control: resurrected workspace dependency. x_ai is one of
# the D119 crates that stays banned (D133 restored only mistral, deepseek,
# and opencode — open-model frameworks).
cp -r "$tmp/clean" "$tmp/neg_dep"
cat > "$tmp/neg_dep/Cargo.toml" <<'EOF'
[workspace]
members = ["crates/zed"]

[workspace.dependencies]
x_ai = { path = "crates/x_ai" }
EOF
if REPO_ROOT="$tmp/neg_dep" bash "$gate" >/dev/null 2>&1; then
    echo "FAIL: resurrected workspace dep x_ai should fail" >&2
    exit 1
fi

echo "OK: check-banned-crates-selftest passed (1 positive + 3 negative controls)."
