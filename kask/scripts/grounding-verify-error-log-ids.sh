#!/usr/bin/env bash
# Deterministic ID/count producer for grounding-verify's graduated error log
# (B2-GV-2). Reads {error_log: [{class: E|W|N, ...}, ...]} and emits the same
# entries with IDs assigned in encounter order per class plus reconciled
# totals (corrected=E, data_notes=W, warnings=N). The model supplies the
# findings; it does not number them or compute totals.
set -euo pipefail

if [[ $# -ne 1 ]]; then
    echo "usage: bash kask/scripts/grounding-verify-error-log-ids.sh <error-log.json>" >&2
    exit 2
fi
if [[ ! -r "$1" ]]; then
    echo "error log input is not readable: $1" >&2
    exit 2
fi

jq '
def valid: (.error_log | type == "array")
  and all(.error_log[]; (.class == "E" or .class == "W" or .class == "N"));
if valid then
  . as $in
  | reduce range(0; $in.error_log | length) as $i
      ({error_log: $in.error_log, counters: {}};
       $in.error_log[$i].class as $c
       | .counters[$c] = ((.counters[$c] // 0) + 1)
       | .error_log[$i].id = ($c + (.counters[$c] | tostring)))
  | del(.counters)
  | .valid = true
  | .totals = {
      corrected: ([.error_log[] | select(.class == "E")] | length),
      data_notes: ([.error_log[] | select(.class == "W")] | length),
      warnings: ([.error_log[] | select(.class == "N")] | length)
    }
else
  {valid: false, error: "invalid_error_log"}
end
' "$1"