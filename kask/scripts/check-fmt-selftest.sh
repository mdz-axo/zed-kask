#!/usr/bin/env bash
# Self-test for the workflow's cargo-fmt step (kask-invariants.yml,
# "Formatting — cargo fmt --check"). There is no check-fmt.sh gate script —
# the step invokes cargo fmt directly — so this selftest pins the step's
# mechanism: the pinned toolchain's rustfmt must reject drift (exit nonzero
# on an unformatted fixture crate) and accept a formatted one.
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
[ -f "$REPO_ROOT/rust-toolchain.toml" ] || { echo "FAIL: rust-toolchain.toml missing at $REPO_ROOT"; exit 1; }

fixture="$(mktemp -d)"
trap 'rm -rf "$fixture"' EXIT
cat > "$fixture/Cargo.toml" <<'EOF'
[package]
name = "fmt-selftest-fixture"
version = "0.0.0"
edition = "2021"

[workspace]
EOF
mkdir "$fixture/src"
printf 'pub fn add(a:i32,b:i32)->i32{a+b}\n' > "$fixture/src/lib.rs"

failures=0

# Run from REPO_ROOT with --manifest-path so rustup resolves the pinned
# rust-toolchain.toml (including its rustfmt component) and auto-installs it
# on fresh CI runners, matching the workflow's cargo fmt step.
set +e
(cd "$REPO_ROOT" && cargo fmt --manifest-path "$fixture/Cargo.toml" -- --check) >"$fixture/out" 2>&1
rc=$?
set -e
if [ "$rc" -eq 0 ]; then
  echo "FAIL (drift case): cargo fmt --check accepted an unformatted fixture (exit 0)"
  failures=$((failures + 1))
elif ! grep -q "Diff in " "$fixture/out"; then
  echo "FAIL (drift case): cargo fmt --check exited $rc without reporting formatting drift:"
  cat "$fixture/out"
  failures=$((failures + 1))
else
  echo "OK (drift case): cargo fmt --check rejected the unformatted fixture"
fi

set +e
(cd "$REPO_ROOT" && cargo fmt --manifest-path "$fixture/Cargo.toml") >"$fixture/fmt.out" 2>&1
fmt_rc=$?
set -e
if [ "$fmt_rc" -ne 0 ]; then
  echo "FAIL (format step): cargo fmt exited $fmt_rc:"
  cat "$fixture/fmt.out"
  failures=$((failures + 1))
else
  set +e
  (cd "$REPO_ROOT" && cargo fmt --manifest-path "$fixture/Cargo.toml" -- --check) >"$fixture/check.out" 2>&1
  rc=$?
  set -e
  if [ "$rc" -ne 0 ]; then
    echo "FAIL (formatted case): expected 0 after cargo fmt, got $rc:"
    cat "$fixture/check.out"
    failures=$((failures + 1))
  else
    echo "OK (formatted case): cargo fmt --check accepted the formatted fixture"
  fi
fi

if [ "$failures" -eq 0 ]; then
  echo "SELFTEST OK: the fmt step's mechanism is alive (drift rejected, formatted accepted)"
  exit 0
fi
echo "SELFTEST FAIL: $failures case(s) did not behave as expected"
exit 1
