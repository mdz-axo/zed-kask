#!/usr/bin/env bash
# Rebuild the WoN micro-NIP appendices from a scenario directory produced by
# won-interop-a. The prose head (through the Appendix A opening fence) is
# preserved; appendices A-O are replaced.
#
# Usage: bash kask/scripts/build-won-micro-nip.sh <micro-nip.md> <scenario-dir>
set -euo pipefail

MICRO=${1:?usage: build-won-micro-nip.sh <micro-nip.md> <scenario-dir>}
SCENARIO=${2:?usage: build-won-micro-nip.sh <micro-nip.md> <scenario-dir>}
[ -f "$MICRO" ] || { echo "not a file: $MICRO" >&2; exit 1; }
[ -d "$SCENARIO" ] || { echo "not a directory: $SCENARIO" >&2; exit 1; }

appendix_a=$(grep -n '^## Appendix A' "$MICRO" | cut -d: -f1)
[ -n "$appendix_a" ] || { echo "Appendix A heading not found" >&2; exit 1; }

tmp=$(mktemp)
trap 'rm -f "$tmp" /tmp/won-settlement-all.json' EXIT
head -n $((appendix_a + 2)) "$MICRO" > "$tmp"
[ "$(tail -n 1 "$tmp")" = '```json' ] || {
    echo "expected the Appendix A opening fence after the heading" >&2
    exit 1
}

cat "$SCENARIO/minimal-condition.json" >> "$tmp"
echo "" >> "$tmp"
echo '```' >> "$tmp"
append() {
    echo "" >> "$tmp"
    echo "## Appendix $1: $2" >> "$tmp"
    echo "" >> "$tmp"
    echo '```json' >> "$tmp"
    cat "$3" >> "$tmp"
    echo "" >> "$tmp"
    echo '```' >> "$tmp"
}
append B "Minimal Offer of Work" "$SCENARIO/minimal-offer.json"
append C "Condition of Work" "$SCENARIO/condition.json"
append D "Offer of Work" "$SCENARIO/offer.json"
append E "Commit" "$SCENARIO/commit.json"
append F "Submission of Work" "$SCENARIO/submission.json"
append G "Rubric Result (satisfied)" "$SCENARIO/rubric-result.json"
append H "Rubric Result (rejected)" "$SCENARIO/rubric-result-rejected.json"
append I "Escalation" "$SCENARIO/escalation.json"
append J "Human Arbiter Review Record (kind 1)" "$SCENARIO/review-record.json"
append K "Evaluator No-Delivery Attestation (kind 1)" "$SCENARIO/no-delivery-attestation.json"
append L "Milestone Schedule Condition (invalid in v1)" "$SCENARIO/milestone-condition.json"
jq -s '{satisfied: .[0], rejected: .[1], timeout: .[2]}' \
    "$SCENARIO/settlement-satisfied.json" \
    "$SCENARIO/settlement-rejected.json" \
    "$SCENARIO/settlement-timeout.json" > /tmp/won-settlement-all.json
append M "Settlement Transactions" /tmp/won-settlement-all.json
append N "Negative Settlement Cases" "$SCENARIO/negative-cases.json"
append O "Pre-signed Transaction Set (plaintext)" "$SCENARIO/txset.json"

mv "$tmp" "$MICRO"
trap - EXIT
echo "rebuilt $MICRO"