#!/usr/bin/env bash
# Self-test for the Lean spec-pins gate (check-lean-spec-pins.sh).
#
# The gate needs a real Lean toolchain, so this selftest drives it offline
# over fixture corpora with a fake elan dispatching to a fake lean (the
# check-lean-toolchain.sh pattern): the fake lean classifies fixture files
# by marker, proving the gate fails on every synthetic violation class and
# passes on a good corpus. A gate that cannot fail is not an oracle.
#
# Violation classes pinned:
#   1. a positive pin that does not check        → FAIL, names the file
#   2. a positive pin carrying a sorry            → FAIL, names the hole
#   3. a positive pin with no per-theorem audit   → FAIL, names the theorem
#   4. a positive pin with Lean.ofReduceBool      → FAIL, names the axiom
#   5. a negative control that checks clean       → FAIL, names the oracle
#   6. a negative control missing its .diag       → FAIL, names the sidecar
#   7. a negative control with the wrong class    → FAIL, names the class
#   8. a negative control with a declaration/DECL count mismatch → FAIL
#   9. a corpus with no negative controls         → FAIL, names the vacuity
#  10. a corpus with no positive pins            → FAIL, names the vacuity
#  11. an empty corpus                            → FAIL, names the emptiness
#  12. a good corpus (audited positive + declared-diagnostic negative) → exit 0
set -euo pipefail

KASK_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
gate="$KASK_ROOT/scripts/check-lean-spec-pins.sh"
[ -f "$gate" ] || { echo "FAIL: gate not found at $gate"; exit 1; }

fixture="$(mktemp -d)"
trap 'rm -rf "$fixture"' EXIT

# Fake elan: toolchain install succeeds; `run <pinned> lean` dispatches to the
# fake lean (install_lean_toolchain's own --version calls included); `run
# <pinned> lake` reports a version. Anything else fails closed.
mkdir -p "$fixture/elan/bin" "$fixture/fake"
export ELAN_HOME="$fixture/elan"
cat > "$fixture/elan/bin/elan" <<'ELAN'
#!/bin/bash
case "$1 $2 $3" in
    'toolchain install leanprover/lean4:v4.34.0') exit 0 ;;
esac
if [ "$1" = run ] && [ "$2" = leanprover/lean4:v4.34.0 ]; then
    shift 2
    tool="$1"
    shift
    case "$tool" in
        lean)
            if [ "${1:-}" = --version ]; then
                printf '%s\n' 'Lean (version 4.34.0, test, Release)'
                exit 0
            fi
            exec "$FAKE_LEAN" "$@" ;;
        *) printf '%s\n' 'Lake version test (Lean version 4.34.0)'; exit 0 ;;
    esac
fi
exit 1
ELAN
chmod 700 "$fixture/elan/bin/elan"

# Fake lean: classify fixture files by marker.
#   GATE_FIXTURE_FAIL            → exit 1 with the generic decide diagnostic
#   GATE_FIXTURE_SORRY           → exit 0 with a sorry warning
#   GATE_FIXTURE_FORBIDDEN_AXIOM → exit 0 with a Lean.ofReduceBool audit
#   otherwise                    → exit 0 and emit one axiom-free audit line
#                                  per `#print axioms` in the file
cat > "$fixture/fake/lean" <<'LEAN'
#!/bin/bash
file="${1:-}"
[ -f "$file" ] || exit 1
if grep -q GATE_FIXTURE_FAIL "$file"; then
    printf '%s\n' 'Tactic `decide` proved that the proposition' 'is false'
    exit 1
fi
if grep -q GATE_FIXTURE_SORRY "$file"; then
    printf '%s\n' "-- warning: $file uses 'sorry'" >&2
fi
if grep -q GATE_FIXTURE_FORBIDDEN_AXIOM "$file"; then
    printf '%s\n' "'t' depends on axioms: [Lean.ofReduceBool]"
    exit 0
fi
if grep -q GATE_FIXTURE_NATIVE_DECIDE "$file"; then
    printf '%s\n' "'t' depends on axioms: [compiled._native.native_decide.ax_1_1]"
    exit 0
fi
sed -n 's/^#print axioms //p' "$file" | while IFS= read -r name; do
    [ -n "$name" ] && printf "'%s' does not depend on any axioms\n" "$name"
done
exit 0
LEAN
chmod 700 "$fixture/fake/lean"
export FAKE_LEAN="$fixture/fake/lean"

write_neg_sidecar() { # <dir> <basename> <class> <decl literal>
    printf 'CLASS=%s\nDECL=%s\n' "$3" "$4" > "$1/$(basename "$2" .lean).diag"
}

failures=0
run_case() { # run_case <label> <dir> <expect_zero> <must_mention>
    local label="$1" dir="$2" expect_zero="$3" must_mention="${4:-}"
    local out rc
    set +e
    out="$(LEAN_SPEC_DIR="$dir" bash "$gate" 2>&1)"
    rc=$?
    set -e
    local ok=1
    if [ "$expect_zero" = yes ] && [ "$rc" -ne 0 ]; then ok=0; fi
    if [ "$expect_zero" = no ] && [ "$rc" -eq 0 ]; then ok=0; fi
    if [ -n "$must_mention" ] && ! printf '%s' "$out" | grep -q "$must_mention"; then ok=0; fi
    if [ "$ok" -eq 1 ]; then
        echo "OK ($label)"
    else
        echo "FAIL ($label): rc=$rc expect_zero=$expect_zero mention='$must_mention'"
        printf '%s\n' "$out" | tail -8
        failures=$((failures + 1))
    fi
}

# Case 12 first (the good corpus) — then every violation class.
good="$fixture/lean-good"; mkdir -p "$good"
printf 'theorem t : True := by trivial\n#print axioms t\n' > "$good/pos.lean"
printf 'GATE_FIXTURE_FAIL\nexample : 1 = 2 := by decide\n' > "$good/neg_negative_control.lean"
write_neg_sidecar "$good" neg_negative_control.lean 'Tactic `decide` proved that the proposition' 'is false'
run_case "good corpus passes" "$good" yes

bad_pos="$fixture/lean-bad-pos"; mkdir -p "$bad_pos"
printf 'GATE_FIXTURE_FAIL\nexample : 1 = 2 := by decide\n' > "$bad_pos/pos.lean"
printf 'GATE_FIXTURE_FAIL\nexample : 1 = 2 := by decide\n' > "$bad_pos/neg_negative_control.lean"
write_neg_sidecar "$bad_pos" neg_negative_control.lean 'Tactic `decide` proved that the proposition' 'is false'
run_case "positive that does not check" "$bad_pos" no "does not check"

sorry_pos="$fixture/lean-sorry"; mkdir -p "$sorry_pos"
printf 'GATE_FIXTURE_SORRY\n' > "$sorry_pos/pos.lean"
printf 'GATE_FIXTURE_FAIL\nexample : 1 = 2 := by decide\n' > "$sorry_pos/neg_negative_control.lean"
write_neg_sidecar "$sorry_pos" neg_negative_control.lean 'Tactic `decide` proved that the proposition' 'is false'
run_case "positive carrying a sorry" "$sorry_pos" no "sorry"

no_audit="$fixture/lean-no-audit"; mkdir -p "$no_audit"
printf 'theorem t : True := by trivial\n' > "$no_audit/pos.lean"
printf 'GATE_FIXTURE_FAIL\nexample : 1 = 2 := by decide\n' > "$no_audit/neg_negative_control.lean"
write_neg_sidecar "$no_audit" neg_negative_control.lean 'Tactic `decide` proved that the proposition' 'is false'
run_case "positive without per-theorem axiom audit" "$no_audit" no "no per-theorem axiom audit"

forbidden="$fixture/lean-forbidden-axiom"; mkdir -p "$forbidden"
printf 'GATE_FIXTURE_FORBIDDEN_AXIOM\ntheorem t : True := by trivial\n#print axioms t\n' > "$forbidden/pos.lean"
printf 'GATE_FIXTURE_FAIL\nexample : 1 = 2 := by decide\n' > "$forbidden/neg_negative_control.lean"
write_neg_sidecar "$forbidden" neg_negative_control.lean 'Tactic `decide` proved that the proposition' 'is false'
run_case "positive carrying Lean.ofReduceBool" "$forbidden" no "forbidden axiom"

native_decide_pos="$fixture/lean-native-decide"; mkdir -p "$native_decide_pos"
printf 'GATE_FIXTURE_NATIVE_DECIDE\ntheorem t : True := by trivial\n#print axioms t\n' > "$native_decide_pos/pos.lean"
printf 'GATE_FIXTURE_FAIL\nexample : 1 = 2 := by decide\n' > "$native_decide_pos/neg_negative_control.lean"
write_neg_sidecar "$native_decide_pos" neg_negative_control.lean 'Tactic `decide` proved that the proposition' 'is false'
run_case "positive carrying Lean 4.34 native_decide axiom" "$native_decide_pos" no "forbidden axiom"

passing_neg="$fixture/lean-passing-neg"; mkdir -p "$passing_neg"
printf 'theorem t : True := by trivial\n#print axioms t\n' > "$passing_neg/pos.lean"
printf 'clean negative control — must fail\n' > "$passing_neg/neg_negative_control.lean"
write_neg_sidecar "$passing_neg" neg_negative_control.lean 'Tactic `decide` proved that the proposition' 'is false'
run_case "negative control that checks clean" "$passing_neg" no "not an oracle"

wrong_diag="$fixture/lean-wrong-diag"; mkdir -p "$wrong_diag"
printf 'theorem t : True := by trivial\n#print axioms t\n' > "$wrong_diag/pos.lean"
printf 'GATE_FIXTURE_FAIL\nexample : 1 = 2 := by decide\n' > "$wrong_diag/neg_negative_control.lean"
write_neg_sidecar "$wrong_diag" neg_negative_control.lean 'omega could not prove the goal' 'is false'
run_case "negative control with wrong diagnostic class" "$wrong_diag" no "declared diagnostic class"

missing_diag="$fixture/lean-missing-diag"; mkdir -p "$missing_diag"
printf 'theorem t : True := by trivial\n#print axioms t\n' > "$missing_diag/pos.lean"
printf 'GATE_FIXTURE_FAIL\nexample : 1 = 2 := by decide\n' > "$missing_diag/neg_negative_control.lean"
run_case "negative control missing its sidecar" "$missing_diag" no "no expected-diagnostics sidecar"

count_mismatch="$fixture/lean-decl-count"; mkdir -p "$count_mismatch"
printf 'theorem t : True := by trivial\n#print axioms t\n' > "$count_mismatch/pos.lean"
printf 'GATE_FIXTURE_FAIL\nexample : 1 = 2 := by decide\n' > "$count_mismatch/neg_negative_control.lean"
printf 'CLASS=Tactic `decide` proved that the proposition\nDECL=one\nDECL=two\n' > "$count_mismatch/neg_negative_control.diag"
run_case "negative control declaration/DECL mismatch" "$count_mismatch" no "DECL line"

no_neg="$fixture/lean-no-neg"; mkdir -p "$no_neg"
printf 'theorem t : True := by trivial\n#print axioms t\n' > "$no_neg/pos.lean"
run_case "corpus with no negative controls" "$no_neg" no "no negative controls"

no_pos="$fixture/lean-no-pos"; mkdir -p "$no_pos"
printf 'GATE_FIXTURE_FAIL\nexample : 1 = 2 := by decide\n' > "$no_pos/neg_negative_control.lean"
write_neg_sidecar "$no_pos" neg_negative_control.lean 'Tactic `decide` proved that the proposition' 'is false'
run_case "corpus with no positive pins" "$no_pos" no "no positive spec pins"

empty="$fixture/lean-empty"; mkdir -p "$empty"
run_case "empty corpus" "$empty" no "no .lean files"

if [ "$failures" -eq 0 ]; then
    echo "SELFTEST OK: lean spec-pins gate is alive (good corpus + all eleven violation classes pinned)"
    exit 0
fi
echo "SELFTEST FAIL: $failures case(s) did not behave as expected"
exit 1