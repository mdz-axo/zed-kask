#!/usr/bin/env bash
# CI gate (security remediation R4): every GitHub Actions `uses:` reference in
# .github/workflows must be pinned to a full 40-hex commit SHA. Mutable tags
# and branches (`@v4`, `@main`) are a supply-chain risk: the upstream can
# repoint them at any time. Local (`./...`) actions and `docker://` refs are
# exempt — they carry no upstream-repo ref to pin.
#
# Fails when any workflow `uses:` line names a ref that is not a 40-hex SHA,
# printing each offending line. Fails closed on a missing or empty workflows
# directory.
#
# Fixture override (used by check-actions-pinned-selftest.sh):
#   WORKFLOWS_DIR  directory of workflow files to scan
#                  (default: <repo>/.github/workflows)
set -euo pipefail

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
workflows_dir="${WORKFLOWS_DIR:-$root/.github/workflows}"

if [[ ! -d "$workflows_dir" ]]; then
    echo "FAIL: workflows directory not found at $workflows_dir" >&2
    exit 1
fi

shopt -s nullglob
workflow_files=("$workflows_dir"/*.yml "$workflows_dir"/*.yaml)
shopt -u nullglob

if (( ${#workflow_files[@]} == 0 )); then
    echo "FAIL: no workflow files found in $workflows_dir" >&2
    exit 1
fi

failures=0
checked=0

for file in "${workflow_files[@]}"; do
    while IFS= read -r match; do
        lineno="${match%%:*}"
        content="${match#*:}"
        # Strip the optional list dash and `uses:` key, any trailing comment,
        # surrounding whitespace and optional quotes, leaving the bare ref.
        ref=$(printf '%s\n' "$content" \
            | sed -E 's/^[[:space:]]*(-[[:space:]]+)?uses:[[:space:]]*//; s/[[:space:]]+#.*$//; s/[[:space:]]+$//; s/^"//; s/"$//')
        ref="${ref%\'}"; ref="${ref#\'}"
        checked=$((checked + 1))

        case "$ref" in
            ./*) continue ;;        # local action
            docker://*) continue ;; # container action
        esac

        if [[ "$ref" == *@* ]]; then
            sha="${ref##*@}"
            if [[ "$sha" =~ ^[0-9a-f]{40}$ ]]; then
                continue
            fi
        fi

        echo "FAIL: $file:$lineno:$content"
        failures=$((failures + 1))
    done < <(grep -nE '^[[:space:]]*(-[[:space:]]+)?uses:[[:space:]]*' "$file" || true)
done

if (( failures > 0 )); then
    echo "FAIL: $failures of $checked uses: reference(s) are not pinned to a 40-hex commit SHA." >&2
    exit 1
fi

echo "OK: all $checked uses: reference(s) in $workflows_dir are SHA-pinned."