#!/usr/bin/env bash
# Self-test for kask/scripts/check-ci-static.sh — the canonical static CI gate
# battery and diff-aware local CI guidance component.
#
# Proves:
#   1. Every gate command in the default manifest names an existing script on disk.
#   2. Non-masking failure semantics: a failing synthetic gate does NOT hide a
#      subsequent gate, exits 1, and prints actionable repair guidance.
#   3. --fast skips slow-tier gates while running fast-tier gates.
#   4. --plan accurately maps changed paths to every affected kask-invariants.yml
#      job (license-check, lean-spec-pins, kask-tests, panel-tests, zed-check,
#      installer checks, and matching gate-selftests).
#   5. --help exits 0 and prints usage.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/../.." && pwd)"
GATE="$SCRIPT_DIR/check-ci-static.sh"

[ -f "$GATE" ] || { echo "FAIL: gate script not found at $GATE" >&2; exit 1; }

TMPDIR="$(mktemp -d)"
trap 'rm -rf "$TMPDIR"' EXIT

failures=0

expect_contains() {
  local label="$1" needle="$2" haystack="$3"
  if grep -qF -- "$needle" <<<"$haystack"; then
    echo "ok: $label"
  else
    echo "FAIL: $label — missing expected text: $needle" >&2
    failures=$((failures + 1))
  fi
}

expect_not_contains() {
  local label="$1" needle="$2" haystack="$3"
  if grep -qF -- "$needle" <<<"$haystack"; then
    echo "FAIL: $label — unexpected text present: $needle" >&2
    failures=$((failures + 1))
  else
    echo "ok: $label"
  fi
}

# Case 1: --help exits 0.
if out="$(bash "$GATE" --help 2>&1)"; then
  expect_contains "--help mentions --plan" "--plan" "$out"
else
  echo "FAIL: --help exited non-zero" >&2
  failures=$((failures + 1))
fi

# Case 2: Every default gate command points to an existing script on disk.
missing_scripts=0
gate_count=0
while IFS=$'\t' read -r tier name cmd; do
  [ -n "$tier" ] || continue
  gate_count=$((gate_count + 1))
  script_rel="$(printf '%s\n' "$cmd" | awk '{print $2}')"
  if [ ! -f "$REPO_ROOT/$script_rel" ]; then
    echo "FAIL: manifest gate '$name' points to missing script: $script_rel" >&2
    missing_scripts=$((missing_scripts + 1))
  fi
done < <(bash "$GATE" --list)

if [ "$gate_count" -lt 40 ]; then
  echo "FAIL: default manifest has unexpectedly few gates ($gate_count)" >&2
  failures=$((failures + 1))
elif [ "$missing_scripts" -gt 0 ]; then
  failures=$((failures + 1))
else
  echo "ok: all $gate_count default manifest gates resolve to existing scripts"
fi

# Case 3: Non-masking failure + repair guidance + JSONL attribution.
FIXTURE_GATES=$(printf 'fast\tDuplication ratchet — synthetic red\tfalse\nfast\tFormatting — synthetic green\ttrue\nslow\tInstaller uninstall — synthetic slow\tfalse\n')

set +e
out_full="$(KASK_GATE_RESULTS="$TMPDIR/full.jsonl" CHECK_CI_GATE_LIST="$FIXTURE_GATES" bash "$GATE" --full 2>&1)"
rc_full=$?
set -e
if [ "$rc_full" -ne 1 ]; then
  echo "FAIL: non-masking failure case exited $rc_full, expected 1" >&2
  failures=$((failures + 1))
else
  echo "ok: synthetic red manifest exits 1"
fi
expect_contains "non-masking reports first failure" "Duplication ratchet — synthetic red" "$out_full"
expect_contains "non-masking still runs later slow failure" "Installer uninstall — synthetic slow" "$out_full"
expect_contains "duplication failure prints refresh repair hint" "check-duplication-ratchet.sh --refresh" "$out_full"
if [ "$(wc -l < "$TMPDIR/full.jsonl")" -ne 3 ]; then
  echo "FAIL: expected 3 JSONL records in non-masking run, got $(wc -l < "$TMPDIR/full.jsonl")" >&2
  failures=$((failures + 1))
else
  echo "ok: all 3 synthetic gates recorded in KASK_GATE_RESULTS"
fi

# Case 4: --fast skips slow-tier gates.
FIXTURE_FAST_GREEN=$(printf 'fast\tFormatting — synthetic green\ttrue\nslow\tInstaller uninstall — synthetic slow\tfalse\n')
set +e
out_fast="$(KASK_GATE_RESULTS="$TMPDIR/fast.jsonl" CHECK_CI_GATE_LIST="$FIXTURE_FAST_GREEN" bash "$GATE" --fast 2>&1)"
rc_fast=$?
set -e
if [ "$rc_fast" -ne 0 ]; then
  echo "FAIL: --fast did not skip failing slow gate (exit $rc_fast)" >&2
  failures=$((failures + 1))
else
  echo "ok: --fast skips slow-tier gates and passes when fast gates pass"
fi
expect_contains "--fast reports deferred slow count" "1 slow installer/corpus gates deferred" "$out_fast"

# Case 5: --plan routes changed files to every affected CI job.
CHANGED_FIXTURE=$(printf '%s\n' \
  "Cargo.lock" \
  "kask/lean/Spec.lean" \
  "kask/scripts/build/install.sh" \
  "kask/scripts/check-actions-pinned.sh" \
  "kask/crates/hkask-regulation/src/lib.rs" \
  "crates/kanban_panel/src/lib.rs" \
  "crates/agent/src/agent.rs" \
  "vendor/ardia/Cargo.toml")

out_plan="$(CHECK_CI_CHANGED_FILES="$CHANGED_FIXTURE" bash "$GATE" --plan 2>&1)"
expect_contains "--plan includes fast static battery" "bash kask/scripts/check-ci-static.sh --fast" "$out_plan"
expect_contains "--plan includes installer check" "check-uninstall-paths.sh" "$out_plan"
expect_contains "--plan includes matching selftest" "bash kask/scripts/check-actions-pinned-selftest.sh" "$out_plan"
expect_contains "--plan includes license check" "bash kask/scripts/build/license-workflow-step.sh" "$out_plan"
expect_contains "--plan includes lean-spec-pins" "bash kask/scripts/check-lean-spec-pins.sh" "$out_plan"
expect_contains "--plan includes kask clippy" "bash kask/scripts/check-clippy.sh" "$out_plan"
expect_contains "--plan targets touched kask crate" "bash kask/scripts/test -p hkask-regulation" "$out_plan"
expect_contains "--plan targets touched panel crate" "cargo nextest run -p kanban_panel --lib --all-features" "$out_plan"
expect_contains "--plan includes Ardia regression" "-p ardia_browser --lib" "$out_plan"
expect_contains "--plan includes cargo check -p zed" "cargo check -p zed" "$out_plan"
expect_contains "--plan targets touched seam crate" "cargo nextest run -p agent --lib" "$out_plan"

# Case 6: --plan on docs-only change does NOT recommend heavy Rust or license builds.
out_docs_plan="$(CHECK_CI_CHANGED_FILES="kask/docs/README.md" bash "$GATE" --plan 2>&1)"
expect_contains "docs-only plan still runs fast static battery" "bash kask/scripts/check-ci-static.sh --fast" "$out_docs_plan"
expect_not_contains "docs-only plan skips clippy" "bash kask/scripts/check-clippy.sh" "$out_docs_plan"
expect_not_contains "docs-only plan skips cargo check -p zed" "cargo check -p zed" "$out_docs_plan"
expect_not_contains "docs-only plan skips license check" "license-workflow-step.sh" "$out_docs_plan"

if [ "$failures" -gt 0 ]; then
  echo "FAIL: check-ci-static-selftest ($failures failure(s))" >&2
  exit 1
fi
echo "PASS: check-ci-static-selftest"
