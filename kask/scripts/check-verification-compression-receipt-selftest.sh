#!/usr/bin/env bash
set -euo pipefail
script_dir="$(cd "$(dirname "$0")" && pwd)"
checker="$script_dir/audit/check-verification-compression-receipt.sh"
generator="$script_dir/audit/generate-verification-preservation-proof.sh"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
printf 'old\n' > "$tmp/before"
printf 'new\n' > "$tmp/after"
printf 'contract\n' > "$tmp/contract"
printf 'oracle\n' > "$tmp/oracle"
cat > "$tmp/graph" <<'JSON'
{"schema_version":1,"required":[{"expectation_id":"E1","falsifier_id":"F1","oracle_kind":"tool","failure_class":"silent","provenance_tier":"verified"}],"before":[{"artifact_id":"focused","signal":{"expectation_id":"E1","falsifier_id":"F1","oracle_kind":"tool","failure_class":"silent","provenance_tier":"verified"}},{"artifact_id":"suite","signal":{"expectation_id":"E1","falsifier_id":"F1","oracle_kind":"tool","failure_class":"silent","provenance_tier":"verified"}}],"after":[{"artifact_id":"suite","signal":{"expectation_id":"E1","falsifier_id":"F1","oracle_kind":"tool","failure_class":"silent","provenance_tier":"verified"}}],"removed_mappings":[{"removed_artifact":"focused","retained_artifact":"suite","signal":{"expectation_id":"E1","falsifier_id":"F1","oracle_kind":"tool","failure_class":"silent","provenance_tier":"verified"}}]}
JSON
cp "$tmp/graph" "$tmp/graph-after"
bash "$generator" "$tmp/graph-after" "$tmp/proof" > /dev/null
printf 'log before\n' > "$tmp/log-before"
printf 'log after\n' > "$tmp/log-after"
printf '%s\n' '{"scope":"warm","cold":{"status":"not_run","samples_ms":[]},"warm":{"status":"measured","samples_ms":[200,210]}}' > "$tmp/timing-before"
printf '%s\n' '{"scope":"warm","cold":{"status":"not_run","samples_ms":[]},"warm":{"status":"measured","samples_ms":[180,190]}}' > "$tmp/timing-after"
printf '%s\n' '{"workflow":{"nodes":[{"id":"a"},{"id":"b"}],"edges":[{"from":"a","to":"b"}]},"code":{"status":"not_run","nodes":[],"edges":[]}}' > "$tmp/metrics-before"
printf '%s\n' '{"workflow":{"nodes":[{"id":"b"}],"edges":[]},"code":{"status":"not_run","nodes":[],"edges":[]}}' > "$tmp/metrics-after"
diff -u --label source/x --label source/x "$tmp/before" "$tmp/after" > "$tmp/diff" || test "$?" -eq 1
receipt() {
  local role phase id path
  : > "$tmp/receipt"
  for spec in 'graph before graph' 'graph after graph-after' 'source before before' 'source after after' 'contract before contract' 'contract after contract' 'oracle before oracle' 'oracle after oracle' 'proof after proof' 'log before log-before' 'log after log-after' 'timing before timing-before' 'timing after timing-after' 'metrics before metrics-before' 'metrics after metrics-after' 'candidate_diff after diff'; do
    read -r role phase path <<< "$spec"
    id=singleton
    if [[ $role == source ]]; then id=x; fi
    printf '%s\t%s\t%s\t%s\t%s\n' "$role" "$phase" "$id" "$(sha256sum "$tmp/$path" | cut -d ' ' -f 1)" "$tmp/$path" >> "$tmp/receipt"
  done
}
approved=$(sha256sum "$tmp/diff" | cut -d ' ' -f 1)
check() { local authorization=${2:-$approved}; bash "$checker" "$1" "$tmp/receipt" "$(sha256sum "$tmp/receipt" | cut -d ' ' -f 1)" "$authorization"; }
reject() { if check "$1" "${3:-$approved}" > /dev/null 2>&1; then echo "accepted negative control: $2" >&2; exit 1; fi; }
receipt
check execute | jq -e '.verified == true and .source_changed == true and .timing.scope == "warm" and .timing.warm.before_ms == [200,210] and .timing.warm.after_ms == [180,190] and .graph_metrics.workflow_nodes_before == 2 and .graph_metrics.workflow_edges_before == 1 and .graph_metrics.workflow_nodes_after == 1 and .graph_metrics.workflow_edges_after == 0 and .graph_metrics.code_graph_status == "not_run" and .graph_metrics.code_nodes_before == 0' >/dev/null
printf '%s\n' '{"scope":"warm","cold":{"status":"not_run","samples_ms":[]},"warm":{"status":"measured","samples_ms":[-10,190]}}' > "$tmp/timing-after"
receipt
reject execute 'nonpositive pinned timing sample'
printf '%s\n' '{"scope":"warm","cold":{"status":"not_run","samples_ms":[]},"warm":{"status":"measured","samples_ms":[180,190]}}' > "$tmp/timing-after"
receipt
reject execute 'unapproved diff despite valid pinned receipt' "$(printf 'other operator-approved diff\n' | sha256sum | cut -d ' ' -f 1)"
reject analyze 'source changed in analyze mode' '-' 
printf 'forged proof\n' > "$tmp/proof"
receipt
reject execute 'proof does not derive from after graph'
rm -f "$tmp/proof"
bash "$generator" "$tmp/graph-after" "$tmp/proof" > /dev/null
jq '(.required[] | .expectation_id) = "E2" | (.before[].signal | .expectation_id) = "E2" | (.after[].signal | .expectation_id) = "E2" | (.removed_mappings[].signal | .expectation_id) = "E2"' "$tmp/graph" > "$tmp/graph-after"
rm -f "$tmp/proof"
bash "$generator" "$tmp/graph-after" "$tmp/proof" > /dev/null
receipt
reject execute 'after graph substitutes baseline signals'
cp "$tmp/graph" "$tmp/graph-after"
rm -f "$tmp/proof"
bash "$generator" "$tmp/graph-after" "$tmp/proof" > /dev/null
# Path and digest are pinned independently: changing either without repinning must fail.
sed -i "s|$tmp/graph|$tmp/proof|" "$tmp/receipt"
reject execute 'spoofed path'
receipt
printf 'tamper\n' >> "$tmp/log-after"
reject execute 'tampered log'
printf 'log after\n' > "$tmp/log-after"
receipt
printf 'wrong\n' > "$tmp/diff"
receipt
reject execute 'unbound candidate diff' "$(sha256sum "$tmp/diff" | cut -d ' ' -f 1)"
diff -u --label source/x --label source/x "$tmp/before" "$tmp/after" > "$tmp/diff" || test "$?" -eq 1
receipt
printf 'old\n' > "$tmp/after"
receipt
reject execute 'stale diff without source change'
: > "$tmp/diff"
receipt
empty_approval=$(sha256sum "$tmp/diff" | cut -d ' ' -f 1)
check execute "$empty_approval" | jq -e '.verified == true and .authorized_diff_verified == true and .source_changed == false' >/dev/null
check analyze '-' | jq -e '.verified == true and .source_changed == false' >/dev/null
printf '%s\n' '{"workflow":{"nodes":[],"edges":[]},"code":{"status":"not_run","nodes":[1],"edges":[]}}' > "$tmp/metrics-after"
receipt
reject execute 'nonempty not_run code graph' "$empty_approval"
printf '%s\n' '{"workflow":{"nodes":[{"id":"b"}],"edges":[]},"code":{"status":"not_run","nodes":[],"edges":[]}}' > "$tmp/metrics-after"
receipt
printf '%s\n' '{"scope":"not_run","cold":{"status":"not_run","samples_ms":[]},"warm":{"status":"not_run","samples_ms":[]}}' > "$tmp/timing-before"
printf '%s\n' '{"scope":"not_run","cold":{"status":"not_run","samples_ms":[]},"warm":{"status":"not_run","samples_ms":[]}}' > "$tmp/timing-after"
receipt
check execute "$empty_approval" | jq -e '.verified == true and .timing.scope == "not_run"' >/dev/null
printf '%s\n' '{"scope":"not_run","cold":{"status":"measured","samples_ms":[1,2]},"warm":{"status":"not_run","samples_ms":[]}}' > "$tmp/timing-after"
receipt
reject execute 'not_run scope with measured state' "$empty_approval"
echo 'receipt controls passed'
