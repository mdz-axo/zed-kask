#!/usr/bin/env bash
# security-audit-report.sh — deterministic assembly for the security-audit
# skill's report (SKILL.md Step 5, CON-5).
#
# The model supplies only narrative, coverage honesty and ratchet proposals.
# This script derives the counts and verdict from the adjudicated record and
# merges them into the exact report schema. SA-3 independently re-derives the
# same fields; SA-1 validates the adjudication and ratchet contract.
#
# Usage:
#   bash kask/scripts/security-audit-report.sh \
#     --adjudicated <adjudicated.json> --narrative <narrative.json> [--out <report.json>]
#   bash kask/scripts/security-audit-report.sh --selftest
#
# adjudicated.json may be the adjudicated object itself or {"adjudicated": {...}}.
# narrative.json may be the narrative object itself or {"narrative": {...}}.
# Without --out, the report is written to stdout.

set -euo pipefail

usage() {
    echo "usage: $0 --adjudicated <file> --narrative <file> [--out <file>]" >&2
    echo "       $0 --selftest" >&2
}

assemble_json() {
    local adjudicated_file=$1 narrative_file=$2
    jq -n --slurpfile a "$adjudicated_file" --slurpfile n "$narrative_file" '
      ($a[0].adjudicated // $a[0]) as $adj
      | ($n[0].narrative // $n[0]) as $nar
      | def nonneg_count($rows; $field; $value):
          [$rows[] | select(.[$field] == $value)] | length;
        def valid_narrative:
          ($nar | type == "object")
          and ($nar.summary | type == "string")
          and ($nar.coverage_honesty | type == "object")
          and ($nar.coverage_honesty.checked | type == "array")
          and ($nar.coverage_honesty.not_checked | type == "array")
          and ($nar.coverage_honesty.residual_risk | type == "string")
          and ($nar.ratchet_proposals | type == "array")
          and ($nar.limitations | type == "string");
        if ($adj | type) != "object" then
          error("adjudicated input must be an object")
        elif ($adj.findings | type) != "array" then
          error("adjudicated.findings must be an array")
        elif ($adj.surfaces | type) != "array" then
          error("adjudicated.surfaces must be an array")
        elif ($adj.defense_layer_coverage | type) != "object" then
          error("adjudicated.defense_layer_coverage must be an object")
        elif (valid_narrative | not) then
          error("narrative must carry summary, coverage_honesty{checked,not_checked,residual_risk}, ratchet_proposals and limitations")
        else
          nonneg_count($adj.findings; "severity"; "blocker") as $blockers
          | nonneg_count($adj.findings; "severity"; "should_fix") as $should_fix
          | nonneg_count($adj.findings; "severity"; "nit") as $nit
          | nonneg_count($adj.findings; "severity"; "fyi") as $fyi
          | nonneg_count($adj.surfaces; "status"; "checked") as $checked
          | nonneg_count($adj.surfaces; "status"; "not_checked") as $not_checked
          | (if $blockers > 0 then "fail"
             elif ($should_fix > 0 or $not_checked > 0) then "conditional"
             else "pass" end) as $verdict
          | {
              report: {
                verdict: $verdict,
                summary: $nar.summary,
                counts: {
                  blockers: $blockers,
                  should_fix: $should_fix,
                  nit: $nit,
                  fyi: $fyi,
                  checked: $checked,
                  not_checked: $not_checked
                },
                coverage_honesty: $nar.coverage_honesty,
                defense_layer_coverage: $adj.defense_layer_coverage,
                ratchet_proposals: $nar.ratchet_proposals,
                limitations: $nar.limitations
              }
            }
        end
    '
}

selftest() {
    local dir adjudicated narrative out
    dir=$(mktemp -d)
    trap 'rm -rf "${dir:-}"' EXIT
    adjudicated="$dir/adjudicated.json"
    narrative="$dir/narrative.json"
    jq -n '{summary:"s",coverage_honesty:{checked:["r"],not_checked:[],residual_risk:"residual"},ratchet_proposals:[],limitations:"limits"}' > "$narrative"

    run_case() {
        local name=$1 findings=$2 surfaces=$3 expected_verdict=$4 expected_counts=$5
        jq -n --argjson findings "$findings" --argjson surfaces "$surfaces" \
            '{findings:$findings,surfaces:$surfaces,defense_layer_coverage:{layers:[],verdict:"Pass"}}' \
            > "$adjudicated"
        out=$(assemble_json "$adjudicated" "$narrative")
        printf '%s' "$out" | jq -e \
            --arg verdict "$expected_verdict" \
            --argjson counts "$expected_counts" \
            '.report.verdict == $verdict
             and .report.counts == $counts
             and .report.summary == "s"
             and .report.defense_layer_coverage == {layers:[],verdict:"Pass"}
             and .report.limitations == "limits"' >/dev/null \
            || { echo "FAIL: $name: $out" >&2; return 1; }
        printf 'ok: %s\n' "$name"
    }

    run_case blocker \
        '[{"severity":"blocker"},{"severity":"should_fix"}]' \
        '[{"status":"checked"}]' \
        fail '{"blockers":1,"should_fix":1,"nit":0,"fyi":0,"checked":1,"not_checked":0}'
    run_case should-fix \
        '[{"severity":"should_fix"}]' \
        '[{"status":"checked"}]' \
        conditional '{"blockers":0,"should_fix":1,"nit":0,"fyi":0,"checked":1,"not_checked":0}'
    run_case not-checked \
        '[]' \
        '[{"status":"checked"},{"status":"not_checked"}]' \
        conditional '{"blockers":0,"should_fix":0,"nit":0,"fyi":0,"checked":1,"not_checked":1}'
    run_case clean \
        '[]' \
        '[{"status":"checked"}]' \
        pass '{"blockers":0,"should_fix":0,"nit":0,"fyi":0,"checked":1,"not_checked":0}'

    jq -n '{coverage_honesty:{checked:[],not_checked:[],residual_risk:"r"},ratchet_proposals:[],limitations:"l"}' \
        > "$narrative"
    if assemble_json "$adjudicated" "$narrative" >/dev/null 2>&1; then
        echo "FAIL: malformed narrative was accepted" >&2
        return 1
    fi
    echo "ok: malformed narrative refused"
    echo "security-audit-report selftest: 5 cases passed"
}

mode=""
adjudicated=""
narrative=""
out=""
while [ $# -gt 0 ]; do
    case "$1" in
        --selftest) mode="selftest" ;;
        --adjudicated) adjudicated="${2:?--adjudicated requires a file}"; shift ;;
        --narrative) narrative="${2:?--narrative requires a file}"; shift ;;
        --out) out="${2:?--out requires a file}"; shift ;;
        -h|--help) usage; exit 0 ;;
        *) echo "unknown argument: $1" >&2; usage; exit 1 ;;
    esac
    shift
done

if [ "$mode" = "selftest" ]; then
    selftest
    exit $?
fi
if [ -z "$adjudicated" ] || [ -z "$narrative" ]; then
    usage
    exit 1
fi

if [ -n "$out" ]; then
    tmp=$(mktemp "${out}.tmp.XXXXXX")
    trap 'rm -f "$tmp"' EXIT
    assemble_json "$adjudicated" "$narrative" > "$tmp"
    mv "$tmp" "$out"
    trap - EXIT
else
    assemble_json "$adjudicated" "$narrative"
fi