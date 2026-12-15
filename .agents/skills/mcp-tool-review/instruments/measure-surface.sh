#!/usr/bin/env bash
# Description and schema sizes of a tools/list capture, and the bytes the editor forwards per description
# (crates/agent/src/thread.rs build_request_tools: whole if <= 200 bytes, else first ". " within the
# 200-byte char-boundary cutoff, else the cutoff + "...").
# Usage: measure-surface.sh <tools.json>
set -uo pipefail
jq -r '
  def chr: [.] | implode;
  def take_bytes($n):
    reduce explode[] as $c ({s:"", b:0};
      ($c | chr) as $ch
      | ($ch | utf8bytelength) as $w
      | if .b + $w <= $n then {s:(.s + $ch), b:(.b + $w)} else . end)
    | .s;
  def fwd:
    if utf8bytelength <= 200 then .
    else (. | take_bytes(200)) as $cut
      | ($cut | index(". ")) as $p
      | if $p then $cut[0:$p+1] else $cut + "..." end
    end;
  (map(. as $t
    | {name: $t.name,
       d: ($t.description | utf8bytelength),
       f: ($t.description | fwd | utf8bytelength),
       s: ($t.inputSchema | tostring | utf8bytelength),
       closed: ($t.inputSchema.additionalProperties == false)}
    | . + {cut: (.f < .d and ((($t.description | fwd) | endswith("...")) or (($t.description | fwd) | (endswith(".") | not))))})) as $r
  | ($r[] | [.name, "desc=\(.d)", "forwarded=\(.f)", "cut_mid_sentence=\(.cut)", "schema_bytes=\(.s)", "closed=\(.closed)"] | @tsv),
    "TOTAL\tdesc=\($r|map(.d)|add)\tforwarded=\($r|map(.f)|add)\tcut_mid_sentence=\($r|map(select(.cut))|length)\tschema_bytes=\($r|map(.s)|add)\tclosed=\($r|map(select(.closed))|length)"' "$1"
