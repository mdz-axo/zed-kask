#!/usr/bin/env bash
# Self-test for kask/scripts/check-principle-constraints.sh.
#
# Proves the gate passes on the live principle-constraints.yaml inventory and
# fails on both a malformed/broken inventory and a missing inventory file.
set -euo pipefail

KASK_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
GATE="$KASK_ROOT/scripts/check-principle-constraints.sh"

[ -f "$GATE" ] || { echo "FAIL: gate not found at $GATE" >&2; exit 1; }

TMPDIR="$(mktemp -d)"
trap 'rm -rf "$TMPDIR"' EXIT

failures=0

# Case 1: live inventory must exit 0.
set +e
bash "$GATE" >/dev/null 2>&1
rc1=$?
set -e
if [ "$rc1" -ne 0 ]; then
  echo "FAIL: case 1 (live inventory) exited $rc1; expected 0" >&2
  failures=$((failures + 1))
fi

# Case 2: corrupted YAML inventory must exit non-zero.
BAD_YAML="$TMPDIR/bad-principle-constraints.yaml"
printf 'not_a_valid_schema: [1, 2, 3]\n' > "$BAD_YAML"
set +e
bash "$GATE" "$BAD_YAML" >/dev/null 2>&1
rc2=$?
set -e
if [ "$rc2" -eq 0 ]; then
  echo "FAIL: case 2 (malformed inventory) exited 0; expected non-zero" >&2
  failures=$((failures + 1))
fi

# Case 3: missing inventory file must exit non-zero.
set +e
bash "$GATE" "$TMPDIR/does-not-exist.yaml" >/dev/null 2>&1
rc3=$?
set -e
if [ "$rc3" -eq 0 ]; then
  echo "FAIL: case 3 (missing inventory) exited 0; expected non-zero" >&2
  failures=$((failures + 1))
fi

if [ "$failures" -gt 0 ]; then
  echo "FAIL: check-principle-constraints-selftest ($failures failure(s))" >&2
  exit 1
fi
echo "PASS: check-principle-constraints-selftest (3/3 cases)"
