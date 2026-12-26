#!/usr/bin/env bash
# Selftest for kask/scripts/diff-affinity.sh (Priority 3).
# Verifies: lockfile/binary exclusion, 0-based file indexing, cross-directory stem/test pairing,
# shared changed-symbol affinity edges, and empty-diff handling.

set -euo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
tool="${script_dir}/diff-affinity.sh"

# Test 1: Multi-file diff with cross-directory test pairing, shared symbol, and lockfile exclusion
out=$(bash "$tool" <<'EOF'
diff --git a/Cargo.lock b/Cargo.lock
index 1111111..2222222 100644
--- a/Cargo.lock
+++ b/Cargo.lock
@@ -1,2 +1,2 @@
-version = "0.1.0"
+version = "0.2.0"
diff --git a/crates/foo/src/billing.rs b/crates/foo/src/billing.rs
index 1111111..2222222 100644
--- a/crates/foo/src/billing.rs
+++ b/crates/foo/src/billing.rs
@@ -1,3 +1,4 @@
+pub fn compute_invoice_total(amount: u64) -> u64 {
+    amount * 2
+}
diff --git a/crates/bar/src/handler.rs b/crates/bar/src/handler.rs
index 1111111..2222222 100644
--- a/crates/bar/src/handler.rs
+++ b/crates/bar/src/handler.rs
@@ -10,2 +10,3 @@
+let total = compute_invoice_total(req.amount);
diff --git a/crates/foo/tests/billing_test.rs b/crates/foo/tests/billing_test.rs
index 1111111..2222222 100644
--- a/crates/foo/tests/billing_test.rs
+++ b/crates/foo/tests/billing_test.rs
@@ -1,2 +1,3 @@
+assert_eq!(compute_invoice_total(5), 10);
diff --git a/assets/logo.png b/assets/logo.png
Binary files a/assets/logo.png and b/assets/logo.png differ
EOF
)

printf '%s\n' "$out" | jq -e '
  (.files | length) == 3
  and .files[0].index == 0 and .files[0].path == "crates/foo/src/billing.rs"
  and .files[1].index == 1 and .files[1].path == "crates/bar/src/handler.rs"
  and .files[2].index == 2 and .files[2].path == "crates/foo/tests/billing_test.rs"
  and (.excluded | length) == 2
  and ([.excluded[].file] | index("Cargo.lock")) != null
  and ([.excluded[].file] | index("assets/logo.png")) != null
  and (.affinity_edges | map(select(.left == 0 and .right == 2 and .score >= 125)) | length) == 1
  and (.affinity_edges | map(select(.left == 0 and .right == 1 and .score >= 45)) | length) == 1
' >/dev/null || { echo "FAIL test 1: $out" >&2; exit 1; }

# Test 2: Empty diff
empty_out=$(printf '' | bash "$tool")
printf '%s\n' "$empty_out" | jq -e '
  .files == [] and .excluded == [] and .affinity_edges == []
' >/dev/null || { echo "FAIL test 2: $empty_out" >&2; exit 1; }

echo "PASS: diff-affinity-selftest (2/2 cases)"
