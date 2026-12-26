#!/usr/bin/env bash
# Lean spec pins gate:
#   * every positive pin in kask/lean checks clean under the pinned toolchain
#     (exit 0, no `sorry` in the output), and every named theorem/lemma carries
#     per-theorem `#print axioms` evidence. A theorem whose audit line reports
#     `sorryAx` or `Lean.ofReduceBool` fails; other disclosed axioms are
#     reported, never silently accepted as axiom-free;
#   * every negative control FAILS for its declared reason: a `<name>.diag`
#     sidecar names the diagnostic class on its first line
#     (`CLASS=<literal>`) and one declaration-specific literal per declaration
#     (`DECL=<literal>`). The gate requires the class literal, one DECL per
#     `example`/`theorem`/`lemma`, and each DECL literal in the compiler output
#     — a syntax error or missing import cannot masquerade as the intended
#     failure. stdout and stderr are captured together and shown on failure.
#
# The gate also fails when either class is empty: a corpus with no positive
# pins checks nothing, and a corpus with no negative controls has no oracle
# proof.
#
# The toolchain is provisioned by the shared install_lean_toolchain
# (build/install-common.sh): elan v4.2.4 + the pinned
# leanprover/lean4:v4.34.0, checksum-gated, cached in $ELAN_HOME (default
# ~/.elan). The pins are core-Lean only (no Mathlib), so per-file `lean` needs
# no lake environment.
#
# Overrides (used by check-lean-spec-pins-selftest.sh, which drives this gate
# offline over fixture corpora with a fake elan/lean):
#   LEAN_SPEC_DIR  the corpus directory (default: ../lean from this script)
#   ELAN_HOME      the elan installation (install_lean_toolchain's own default)
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
source "$here/build/install-common.sh"

lean_dir="${LEAN_SPEC_DIR:-$here/../lean}"
[ -d "$lean_dir" ] || { echo "FAIL: LEAN_SPEC_DIR is not a directory: $lean_dir"; exit 1; }

install_lean_toolchain
elan_home="${ELAN_HOME:-${HOME:?HOME is required}/.elan}"
elan_bin="$elan_home/bin/elan"

# Run `lean` from the pinned toolchain over one file.
lean_check_file() {
    ELAN_HOME="$elan_home" "$elan_bin" run "$LEAN_CHECK_TOOLCHAIN" lean "$1"
}

theorem_names() {
    grep -E '^[[:space:]]*(private |protected )?(theorem|lemma) ' "$1" \
        | sed -E 's/^[[:space:]]*(private |protected )?(theorem|lemma) ([^ :({]+).*/\3/'
}

declaration_count() {
    grep -cE '^[[:space:]]*(example|theorem|lemma)\b' "$1"
}

# One theorem's audit line, accepting unqualified, namespace-qualified, and
# Lean's private-name mangled forms. Empty when no audit was emitted.
audit_line_for() {
    local out="$1" name="$2" line
    line=$(printf '%s\n' "$out" | grep -F ".${name}'" \
        | grep -E 'does not depend on any axioms|depends on axioms:' | head -1 || true)
    if [ -z "$line" ]; then
        line=$(printf '%s\n' "$out" | grep -F "'${name}'" \
            | grep -E 'does not depend on any axioms|depends on axioms:' | head -1 || true)
    fi
    printf '%s' "$line"
}

positives=0
negatives=0
fail=0
for f in "$lean_dir"/*.lean; do
    [ -e "$f" ] || { echo "FAIL: no .lean files in $lean_dir"; exit 1; }
    name=$(basename "$f")
    if [[ "$name" == *negative_control* ]]; then
        negatives=$((negatives + 1))
        neg_out=$(lean_check_file "$f" 2>&1) && {
            echo "FAIL: negative control $name checks clean — it must fail (a checker that accepts it is not an oracle)"
            fail=1
            continue
        }
        diag="${f%.lean}.diag"
        if [ ! -f "$diag" ]; then
            echo "FAIL: negative control $name has no expected-diagnostics sidecar $diag"
            fail=1
            continue
        fi
        class_line=$(head -n 1 "$diag")
        case "$class_line" in
            CLASS=*) class_pattern=${class_line#CLASS=} ;;
            *)
                echo "FAIL: negative control $name sidecar $diag must start with CLASS=<literal>"
                fail=1
                continue
                ;;
        esac
        if ! printf '%s' "$neg_out" | grep -Fq -- "$class_pattern"; then
            echo "FAIL: negative control $name did not produce its declared diagnostic class '$class_pattern':"
            printf '%s\n' "$neg_out"
            fail=1
            continue
        fi
        decl_count=$(declaration_count "$f")
        decl_literals=$(grep -c '^DECL=' "$diag" || true)
        if [ "$decl_count" -ne "$decl_literals" ]; then
            echo "FAIL: negative control $name has $decl_count declaration(s) but $decl_literals DECL line(s) in $diag"
            fail=1
            continue
        fi
        while IFS= read -r decl; do
            case "$decl" in
                DECL=*) literal=${decl#DECL=} ;;
                *) continue ;;
            esac
            if ! printf '%s' "$neg_out" | grep -Fq -- "$literal"; then
                echo "FAIL: negative control $name is missing its declaration-specific diagnostic '$literal':"
                printf '%s\n' "$neg_out"
                fail=1
            fi
        done < "$diag"
        echo "ok: negative control $name fails with its declared diagnostics"
    else
        positives=$((positives + 1))
        out=$(lean_check_file "$f" 2>&1) || {
            echo "FAIL: positive pin $name does not check:"
            printf '%s\n' "$out"
            fail=1
            continue
        }
        if [[ "$out" == *sorry* ]]; then
            echo "FAIL: positive pin $name carries a proof hole (sorry):"
            printf '%s\n' "$out"
            fail=1
            continue
        fi
        if [[ "$out" == *Lean.ofReduceBool* || "$out" == *native_decide* ]]; then
            echo "FAIL: positive pin $name carries forbidden axiom (native_decide / Lean.ofReduceBool):"
            printf '%s\n' "$out"
            fail=1
            continue
        fi
        pin_ok=1
        while IFS= read -r theorem; do
            [ -n "$theorem" ] || continue
            line=$(audit_line_for "$out" "$theorem")
            if [ -z "$line" ]; then
                echo "FAIL: positive pin $name has no per-theorem axiom audit for $theorem"
                fail=1
                pin_ok=0
                continue
            fi
            case "$line" in
                *"does not depend on any axioms"*) ;;
                *sorryAx*|*Lean.ofReduceBool*|*native_decide*)
                    echo "FAIL: positive pin $name carries a forbidden axiom for $theorem: $line"
                    fail=1
                    pin_ok=0
                    ;;
                *"depends on axioms:"*)
                    echo "axiom disclosure: positive pin $name $theorem: $line"
                    ;;
                *)
                    echo "FAIL: positive pin $name has an unreadable axiom audit for $theorem: $line"
                    fail=1
                    pin_ok=0
                    ;;
            esac
        done < <(theorem_names "$f")
        [ "$pin_ok" -eq 1 ] && echo "ok: positive pin $name checks clean with per-theorem axiom audits"
    fi
done
[ "$positives" -gt 0 ] || { echo "FAIL: no positive spec pins found in $lean_dir — the gate is vacuous"; exit 1; }
[ "$negatives" -gt 0 ] || { echo "FAIL: no negative controls found in $lean_dir — the oracle check is vacuous"; exit 1; }

if [ "$fail" -eq 0 ]; then
    echo "Lean spec pins: $positives positive pin(s) clean, $negatives negative control(s) failing with declared diagnostics, under $LEAN_CHECK_TOOLCHAIN"
fi
exit "$fail"