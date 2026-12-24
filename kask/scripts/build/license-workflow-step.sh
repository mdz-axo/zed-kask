#!/usr/bin/env bash
# Run unified license verification and preserve evidence without masking status.
# Optional first argument is the repository root (used by the hermetic selftest).
# NOT set -e: capture verifier/diff statuses and always validate the evidence.
set -uo pipefail
if [ "$#" -gt 0 ]; then
    root="$1"
else
    root=$(git rev-parse --show-toplevel) || exit 1
fi
[ -n "$root" ] || exit 1
if ! root=$(cd "$root" && pwd -P); then
    echo "::error::Could not resolve the license workflow repository root"
    exit 1
fi
target="$root/target"
if [ -L "$target" ]; then
    echo "::error::License target directory must not be a symlink: $target"
    exit 1
fi
mkdir -p "$target" || exit 1
if ! canonical_target=$(cd "$target" && pwd -P); then
    echo "::error::Could not resolve the license target directory: $target"
    exit 1
fi
if [ "$canonical_target" != "$target" ]; then
    echo "::error::License target directory escapes repository root: $canonical_target"
    exit 1
fi
report="$target/kask-license-report.json"
candidate="$target/kask-license-candidate.md"
diff_report="$target/kask-license-attribution.diff"
rm -f "$report" "$candidate" "$diff_report" || exit 1

cargo run -p xtask -- licenses --json > "$report"
rc=$?
if [ -L "$candidate" ]; then
    echo "::error::License attribution candidate is a symlink (verifier exit $rc)"
    diff_rc=2
elif [ -f "$candidate" ]; then
    diff -u --label a/assets/licenses.md --label b/target/kask-license-candidate.md \
        "$root/assets/licenses.md" "$candidate" > "$diff_report"
    diff_rc=$?
else
    # Missing candidates remain verifier-owned; the backend fails them closed.
    diff_rc=0
fi

# diff 1 is artifact-only: stale attribution severity belongs to policy.toml.
# Trouble is different: preserve verifier failure, or fail a successful verifier.
if [ "$diff_rc" -gt 1 ]; then
    echo "::error::License attribution diff failed (exit $diff_rc; verifier exit $rc)"
    if [ "$rc" -eq 0 ]; then
        rc="$diff_rc"
    fi
fi

# Always validate the report, including after diff trouble.
if ! jq -e '
    (.policy_version|type == "number") and
    (.additional_workspaces|type == "array") and
    all(.additional_workspaces[]; (.metadata_path|type == "string") and (.repository_root|type == "string") and (.required_root_licenses|type == "array") and all(.required_root_licenses[]; type == "string")) and
    (.inventory_scope|type == "string") and (.inventory_scope|length > 0) and
    (.excluded_workspaces|type == "array") and
    all(.excluded_workspaces[]; (.path|type == "string") and (.reason|type == "string") and (.reason|length > 0)) and
    (.packages_checked|type == "number") and (.notices_checked|type == "number") and
    (.findings|type == "array") and
    all(.findings[]; (.severity == "warning" or .severity == "error") and (.code|type == "string") and (.message|type == "string")) and
    (.backends|type == "array") and
    all(.backends[]; (.status == "passed" or .status == "warning" or .status == "failed" or .status == "not_compared") and (.name|type == "string") and (.detail|type == "string"))
' "$report" >/dev/null 2>&1; then
    rm -f "$report"
    echo "::error::Unified license verifier did not produce a valid JSON report (exit $rc)"
    if [ "$rc" -eq 0 ]; then
        rc=1
    fi
fi
exit "$rc"
