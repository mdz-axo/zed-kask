#!/usr/bin/env bash
# Self-test for kask/scripts/check-remote-server-version.sh (D56).
#
# Proves the gate fails on both disturbance modes (missing workspace.package
# reference in the version reader file, or failing build check) and passes on a
# clean tree without compiling Zed inside the fast gate-selftests job.
set -euo pipefail

KASK_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
GATE="$KASK_ROOT/scripts/check-remote-server-version.sh"

[ -f "$GATE" ] || { echo "FAIL: gate not found at $GATE" >&2; exit 1; }

TMPDIR="$(mktemp -d)"
trap 'rm -rf "$TMPDIR"' EXIT

failures=0

# Case 1: missing workspace.package reference must fail.
BAD_FILE="$TMPDIR/compliance_bad.rs"
printf '%s\n' 'let version = "0.0.0-literal";' > "$BAD_FILE"
set +e
CARGO_CHECK_CMD="true" COMPLIANCE_FILE="$BAD_FILE" bash "$GATE" >/dev/null 2>&1
rc1=$?
set -e
if [ "$rc1" -eq 0 ]; then
  echo "FAIL: case 1 (missing workspace.package) exited 0; expected non-zero" >&2
  failures=$((failures + 1))
fi

# Case 2: failing cargo check must fail even when compliance file is clean.
GOOD_FILE="$TMPDIR/compliance_good.rs"
printf '%s\n' 'let version = workspace.package.version;' > "$GOOD_FILE"
set +e
CARGO_CHECK_CMD="false" COMPLIANCE_FILE="$GOOD_FILE" bash "$GATE" >/dev/null 2>&1
rc2=$?
set -e
if [ "$rc2" -eq 0 ]; then
  echo "FAIL: case 2 (failing cargo check) exited 0; expected non-zero" >&2
  failures=$((failures + 1))
fi

# Case 3: clean compliance file + passing build check must exit 0.
set +e
CARGO_CHECK_CMD="true" COMPLIANCE_FILE="$GOOD_FILE" bash "$GATE" >/dev/null 2>&1
rc3=$?
set -e
if [ "$rc3" -ne 0 ]; then
  echo "FAIL: case 3 (clean) exited $rc3; expected 0" >&2
  failures=$((failures + 1))
fi

if [ "$failures" -gt 0 ]; then
  echo "FAIL: check-remote-server-version-selftest ($failures failure(s))" >&2
  exit 1
fi
echo "PASS: check-remote-server-version-selftest (3/3 cases)"
