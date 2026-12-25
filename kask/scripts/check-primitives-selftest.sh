#!/usr/bin/env bash
# Self-test for kask/scripts/check-primitives.sh.
#
# Proves the gate passes on the live primitive registry and fails on a
# malformed registry, a registry with an enforcement claim but no check,
# and a missing file.
set -euo pipefail

KASK_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
GATE="$KASK_ROOT/scripts/check-primitives.sh"

[ -f "$GATE" ] || { echo "FAIL: gate not found at $GATE" >&2; exit 1; }

TMPDIR="$(mktemp -d)"
trap 'rm -rf "$TMPDIR"' EXIT

failures=0

# Case 1: live registry must pass.
set +e
bash "$GATE" >/dev/null 2>&1
rc1=$?
set -e
if [ "$rc1" -ne 0 ]; then
  echo "FAIL: case 1 (live registry) exited $rc1; expected 0" >&2
  failures=$((failures + 1))
fi

# Case 2: malformed registry must fail.
BAD="$TMPDIR/bad-primitives.yaml"
printf 'primitives: [this is not it]\n' > "$BAD"
set +e
bash "$GATE" "$BAD" >/dev/null 2>&1
rc2=$?
set -e
if [ "$rc2" -eq 0 ]; then
  echo "FAIL: case 2 (malformed registry) exited 0; expected non-zero" >&2
  failures=$((failures + 1))
fi

# Case 3: an enforcement claim without a check must fail.
NO_CHECK="$TMPDIR/no-check.yaml"
cat > "$NO_CHECK" <<'EOF'
schema: primitives/1
primitives:
  - id: demo-gapless
    tier: architectural
    name: demo
    assertion: claims enforcement without one
    status: ci_enforced
    scope: demo
    owner: demo
    enforced_at: .github/workflows/kask-invariants.yml
EOF
set +e
bash "$GATE" "$NO_CHECK" >/dev/null 2>&1
rc3=$?
set -e
if [ "$rc3" -eq 0 ]; then
  echo "FAIL: case 3 (enforced claim without check) exited 0; expected non-zero" >&2
  failures=$((failures + 1))
fi

# Case for --run-checks: a fixture whose check.command passes must exit 0,
# and one whose check.command fails must exit non-zero. Pass a synthetic
# --composition fixture as well so --run-checks tests the runner mechanics
# without executing live cargo test commands from kask/registry/composition.yaml.
PASS_REG="$TMPDIR/pass.yaml"
FAIL_REG="$TMPDIR/fail.yaml"
PASS_COMP="$TMPDIR/pass-composition.yaml"
cat > "$PASS_REG" <<'EOF'
schema: primitives/1
primitives:
  - id: demo-pass
    tier: runtime
    name: demo pass
    assertion: passes when its command passes
    status: runtime_enforced
    scope: demo
    owner: demo
    enforced_at: kask/crates/hkask-regulation/Cargo.toml
    check:
      path: kask/crates/hkask-regulation/Cargo.toml
      command: exit 0
EOF
cat > "$FAIL_REG" <<'EOF'
schema: primitives/1
primitives:
  - id: demo-fail
    tier: runtime
    name: demo fail
    assertion: fails when its command fails
    status: runtime_enforced
    scope: demo
    owner: demo
    enforced_at: kask/crates/hkask-regulation/Cargo.toml
    check:
      path: kask/crates/hkask-regulation/Cargo.toml
      command: exit 3
EOF
cat > "$PASS_COMP" <<'EOF'
schema: composition/1
edges:
  - id: demo-comp-pass
    from: a
    to: b
    via: demo
    pre: p
    post: q
    failure: f
    status: runtime_enforced
    owner: demo
    enforced_at: kask/crates/hkask-regulation/Cargo.toml
    check:
      path: kask/crates/hkask-regulation/Cargo.toml
      command: exit 0
EOF
set +e
bash "$GATE" "$PASS_REG" --composition "$PASS_COMP" --run-checks >/dev/null 2>&1
rc5=$?
bash "$GATE" "$FAIL_REG" --composition "$PASS_COMP" --run-checks >/dev/null 2>&1
rc6=$?
set -e
if [ "$rc5" -ne 0 ]; then
  echo "FAIL: case 5 (--run-checks with passing command) exited $rc5; expected 0" >&2
  failures=$((failures + 1))
fi
if [ "$rc6" -eq 0 ]; then
  echo "FAIL: case 6 (--run-checks with failing command) exited 0; expected non-zero" >&2
  failures=$((failures + 1))
fi

# Case 7: a malformed composition registry must fail even if primitives pass.
BAD_COMP="$TMPDIR/bad-composition.yaml"
printf 'schema: composition/1\nedges:\n  - id: broken\n    from: a\n    to: b\n    status: ci_enforced\n' > "$BAD_COMP"
set +e
bash "$GATE" --composition "$BAD_COMP" >/dev/null 2>&1
rc7=$?
set -e
if [ "$rc7" -eq 0 ]; then
  echo "FAIL: case 7 (malformed composition registry) exited 0; expected non-zero" >&2
  failures=$((failures + 1))
fi

# Case 8: a composition registry whose edge lacks a check for an enforced status must fail.
NOCHECK="$TMPDIR/nocheck-composition.yaml"
cat > "$NOCHECK" <<'EOF'
schema: composition/1
edges:
  - id: demo-edge
    from: a
    to: b
    via: demo
    pre: p
    post: q
    failure: f
    status: runtime_enforced
    owner: demo
    enforced_at: kask/crates/hkask-regulation/Cargo.toml
EOF
set +e
bash "$GATE" --composition "$NOCHECK" >/dev/null 2>&1
rc8=$?
set -e
if [ "$rc8" -eq 0 ]; then
  echo "FAIL: case 8 (enforced edge without check) exited 0; expected non-zero" >&2
  failures=$((failures + 1))
fi

# Case 4: missing registry must fail.
set +e
bash "$GATE" "$TMPDIR/does-not-exist.yaml" >/dev/null 2>&1
rc4=$?
set -e
if [ "$rc4" -eq 0 ]; then
  echo "FAIL: case 4 (missing registry) exited 0; expected non-zero" >&2
  failures=$((failures + 1))
fi

if [ "$failures" -gt 0 ]; then
  echo "FAIL: check-primitives-selftest ($failures failure(s))" >&2
  exit 1
fi
echo "PASS: check-primitives-selftest (8/8 cases)"
