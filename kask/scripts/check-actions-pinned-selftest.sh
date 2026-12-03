#!/usr/bin/env bash
# Self-test for the CI actions SHA-pin gate (check-actions-pinned.sh, R4).
#
# Plants a temporary workflows directory and proves the gate fails on mutable
# tag/branch refs and passes on an all-SHA fixture (including local `./...`
# and `docker://` refs, and a `.yaml`-extension workflow). Runs in CI via the
# kask/scripts/check-*-selftest.sh glob.
set -uo pipefail

# Shared synthetic-repo setup and pass/fail accounting.
# shellcheck disable=SC1091  # the harness path is CWD-independent by design
. "$(cd "$(dirname "$0")" && pwd)/selftest-harness.sh"

selftest_init check-actions-pinned.sh

mkdir -p "$WORK/workflows"
export WORKFLOWS_DIR="$WORK/workflows"

# Case 1: an all-SHA fixture passes (local and docker refs are exempt, and a
# .yaml-extension workflow is scanned).
cat >"$WORKFLOWS_DIR/pinned.yml" <<'YAML'
jobs:
  build:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@11d5960a326750d5838078e36cf38b85af677262 # v4
      - uses: Swatinem/rust-cache@d1527c8f67ef9af357290475d4af4b0fab8f12e0 # v2
      - uses: ./local/action
      - uses: docker://alpine:3.19
YAML
cat >"$WORKFLOWS_DIR/pinned.yaml" <<'YAML'
jobs:
  build:
    runs-on: ubuntu-latest
    steps:
      - name: checkout
        uses: actions/checkout@11d5960a326750d5838078e36cf38b85af677262 # v4
YAML
bash "$GATE" >"$WORK/out1" 2>&1
expect $? 0 "all-SHA fixture passes"

# Case 2: a mutable tag ref fails, and the offending line is printed.
cat >"$WORKFLOWS_DIR/tagged.yml" <<'YAML'
jobs:
  build:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
YAML
bash "$GATE" >"$WORK/out2" 2>&1
expect $? 1 "tag ref fixture fails"
if grep -Eq 'tagged\.yml:[0-9]+:.*actions/checkout@v4' "$WORK/out2"; then
    echo "ok: offending line printed"
else
    echo "FAIL: offending line not printed"
    FAILURES=$((FAILURES + 1))
fi
rm -f "$WORKFLOWS_DIR/tagged.yml"

# Case 3: a mutable branch ref fails.
cat >"$WORKFLOWS_DIR/branch.yml" <<'YAML'
jobs:
  build:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@main
YAML
bash "$GATE" >"$WORK/out3" 2>&1
expect $? 1 "branch ref fixture fails"
rm -f "$WORKFLOWS_DIR/branch.yml"

# Case 4: a short (non-40-hex) SHA fails.
cat >"$WORKFLOWS_DIR/short.yml" <<'YAML'
jobs:
  build:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@11d5960
YAML
bash "$GATE" >"$WORK/out4" 2>&1
expect $? 1 "short SHA fixture fails"
rm -f "$WORKFLOWS_DIR/short.yml"

# Case 5: a missing workflows directory fails closed.
WORKFLOWS_DIR="$WORK/does-not-exist" bash "$GATE" >"$WORK/out5" 2>&1
expect $? 1 "missing workflows directory fails"

# Case 6: an empty workflows directory fails closed.
mkdir -p "$WORK/empty"
WORKFLOWS_DIR="$WORK/empty" bash "$GATE" >"$WORK/out6" 2>&1
expect $? 1 "empty workflows directory fails"

selftest_finish "check-actions-pinned gate fails on mutable refs and passes on SHA-pinned workflows"