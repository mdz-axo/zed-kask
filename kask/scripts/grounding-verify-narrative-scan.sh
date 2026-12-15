#!/usr/bin/env bash
# Deterministic mechanical producer for grounding-verify's narrative scan
# (B2-GV-2). Reads one JSON object with:
#   narrative_fields: [{field_name, text, char_offset}]
#   sourced_blocks:   [{block_name, is_sourced}]
#   leak_rules:       [{block_name, rule_type: Word|Quantity, pattern}]
#
# Emits JSON: {valid, matches, field_counts}. `matches` carries every Word or
# digit-preceded Quantity occurrence with its field, block, rule, matched text
# and jq character offset; `field_counts` carries rules_checked per field.
# Case folding is ASCII (`ascii_downcase`); non-ASCII case variants need an
# explicit rule. The GV-NARRATIVE lisp gate turns these mechanics into leak
# verdicts from the final sourced flags — the model does not.
set -euo pipefail

if [[ $# -ne 1 ]]; then
    echo "usage: bash kask/scripts/grounding-verify-narrative-scan.sh <scan-input.json>" >&2
    exit 2
fi
if [[ ! -r "$1" ]]; then
    echo "narrative scan input is not readable: $1" >&2
    exit 2
fi

jq '
def lower: ascii_downcase;
def nonblank: type == "string" and test("\\S");
def word_hits($f; $r):
  ($f.text | lower) as $t
  | ($r.pattern | lower) as $p
  | if ($p | length) == 0 then []
    else
      ($t | indices($p)) as $ix
      | [ $ix[] | {
          field_name: $f.field_name,
          block: $r.block_name,
          rule_type: "Word",
          pattern: $r.pattern,
          matched_text: $f.text[.:.+($r.pattern | length)],
          char_offset: .
        } ]
    end;
def quantity_hits($f; $r):
  ($f.text | lower) as $t
  | ($r.pattern | lower) as $u
  | if ($u | length) == 0 then []
    else
      ($t | indices($u)) as $ix
      | [ $ix[] as $i
          | ($t[0:$i]) as $prefix
          | ($prefix | gsub("[ ~–-]+$"; "")) as $trimmed
          | ($trimmed | match("[0-9]+$")) as $digits
          | if $digits == null then empty
            else
              ($i - $digits.length - (($prefix | length) - ($trimmed | length))) as $start
              | {
                  field_name: $f.field_name,
                  block: $r.block_name,
                  rule_type: "Quantity",
                  pattern: $r.pattern,
                  matched_text: $f.text[$start:($i + ($r.pattern | length))],
                  char_offset: $start
                }
            end ]
    end;
def valid($root):
  ($root.narrative_fields | type == "array")
  and all($root.narrative_fields[]; (.field_name | nonblank) and (.text | type == "string") and (.char_offset | type == "number"))
  and ($root.leak_rules | type == "array")
  and all($root.leak_rules[]; (.block_name | nonblank) and (.rule_type == "Word" or .rule_type == "Quantity") and (.pattern | nonblank))
  and ($root.sourced_blocks | type == "array")
  and all($root.sourced_blocks[]; (.block_name | nonblank) and (.is_sourced | type == "boolean"));
. as $root
| {
    valid: valid($root),
    matches: (if valid($root) then [ $root.narrative_fields[] as $f | $root.leak_rules[] as $r
               | if $r.rule_type == "Word" then word_hits($f; $r)[]
                 elif $r.rule_type == "Quantity" then quantity_hits($f; $r)[]
                 else empty end ] else [] end),
    field_counts: [ $root.narrative_fields[] | {field_name: .field_name, rules_checked: ($root.leak_rules | length)} ]
  }
' "$1"