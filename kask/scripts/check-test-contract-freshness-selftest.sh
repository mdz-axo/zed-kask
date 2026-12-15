#!/usr/bin/env bash
# Selftest: check-test-contract-freshness.sh must fail on stale, incomplete,
# missing-source, and vacuous inputs, and pass a fresh contract.
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
gate="$here/check-test-contract-freshness.sh"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
mkdir -p "$tmp/src" "$tmp/tests"
printf 'pub fn answer() -> u32 { 42 }\n' > "$tmp/src/lib.rs"

write_contract() {
  local hash="$1"
  cat > "$tmp/tests/contract.rs" <<EOF
// expectation-contract: selftest-contract
// contract-source: src/lib.rs
// contract-sha256: $hash
// expectation: answer returns the documented value.
// falsifier: answer returns any other value.
// oracle: the public function result.
// live-disturbance: source edits to the answer implementation.
// retirement-trigger: the function is retired.
// authority: selftest fixture.
#[test]
fn answer_is_documented() {
    assert_eq!(answer(), 42);
}
EOF
}

hash="$(sha256sum "$tmp/src/lib.rs" | awk '{print $1}')"
write_contract "$hash"
files=$'src/lib.rs\ntests/contract.rs'

run_gate() {
  CONTRACT_ROOT="$tmp" CONTRACT_FILES="$files" bash "$gate" >/dev/null 2>&1
}

expect_pass() {
  local label="$1"
  if ! run_gate; then
    echo "FAIL: gate rejected $label" >&2
    exit 1
  fi
}

expect_fail() {
  local label="$1"
  if run_gate; then
    echo "FAIL: gate accepted $label" >&2
    exit 1
  fi
}

expect_pass "a fresh contract"

printf '// changed\n' >> "$tmp/src/lib.rs"
expect_fail "a stale source hash"

hash="$(sha256sum "$tmp/src/lib.rs" | awk '{print $1}')"
write_contract "$hash"
expect_pass "a deliberately refreshed hash"

sed -i '/^\/\/ falsifier:/d' "$tmp/tests/contract.rs"
expect_fail "a missing required field"

write_contract "$hash"
sed -i 's|^// contract-source: .*|// contract-source: src/missing.rs|' "$tmp/tests/contract.rs"
expect_fail "a missing source"

write_contract "$hash"
files='src/lib.rs'
expect_fail "a tree with no contracts (vacuous pass)"

echo "SELFTEST OK: test-contract freshness gate is alive."
