#!/usr/bin/env bash
# Selftest for license-workflow-step.sh using mocked cargo/diff and real jq.
set -euo pipefail
script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
step="$script_dir/license-workflow-step.sh"
real_jq=$(command -v jq)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
valid_report='{"policy_version":1,"additional_workspaces":[],"inventory_scope":"fixture","excluded_workspaces":[],"packages_checked":0,"notices_checked":0,"findings":[],"backends":[]}'

write_mocks() {
    local bin="$1"
    mkdir -p "$bin"
    cat > "$bin/cargo" <<'EOF'
#!/usr/bin/env bash
printf 'called\n' >> "${MOCK_CARGO_LOG:-/dev/null}"
case "${MOCK_CANDIDATE_MODE:-present}" in
    present) printf 'candidate\n' > "$MOCK_TARGET_DIR/kask-license-candidate.md" ;;
    symlink)
        printf 'outside\n' > "$MOCK_TARGET_DIR/outside.md"
        ln -s "$MOCK_TARGET_DIR/outside.md" "$MOCK_TARGET_DIR/kask-license-candidate.md"
        ;;
    absent) ;;
esac
printf '%s\n' "$MOCK_REPORT"
exit "${MOCK_CARGO_RC:-0}"
EOF
    cat > "$bin/diff" <<'EOF'
#!/usr/bin/env bash
exit "${MOCK_DIFF_RC:-0}"
EOF
    cat > "$bin/jq" <<'EOF'
#!/usr/bin/env bash
printf 'called\n' >> "$MOCK_JQ_LOG"
exec "$REAL_JQ" "$@"
EOF
    chmod +x "$bin/cargo" "$bin/diff" "$bin/jq"
}

run_case() {
    local name="$1" cargo_rc="$2" diff_rc="$3" candidate_mode="$4" expected_rc="$5" report="${6:-$valid_report}"
    local root="$tmp/$name"
    mkdir -p "$root/target" "$root/assets"
    write_mocks "$root/bin"
    printf 'baseline\n' > "$root/assets/licenses.md"
    case "$candidate_mode" in
        present) printf 'candidate\n' > "$root/target/kask-license-candidate.md" ;;
        absent) ;;
        symlink)
            printf 'outside\n' > "$root/outside.md"
            ln -s "$root/outside.md" "$root/target/kask-license-candidate.md"
            ;;
        *) echo "unknown candidate mode: $candidate_mode" >&2; return 1 ;;
    esac
    set +e
    MOCK_CARGO_RC="$cargo_rc" \
    MOCK_DIFF_RC="$diff_rc" \
    MOCK_REPORT="$report" \
    MOCK_CANDIDATE_MODE="$candidate_mode" \
    MOCK_TARGET_DIR="$root/target" \
    MOCK_JQ_LOG="$root/jq.log" \
    REAL_JQ="$real_jq" \
    PATH="$root/bin:$PATH" \
        bash "$step" "$root" > "$root/output.log" 2>&1
    local rc=$?
    set -e
    if [ "$rc" -ne "$expected_rc" ]; then
        echo "FAIL: $name returned $rc, expected $expected_rc" >&2
        cat "$root/output.log" >&2
        return 1
    fi
    if [ ! -f "$root/jq.log" ]; then
        echo "FAIL: $name skipped JSON validation" >&2
        cat "$root/output.log" >&2
        return 1
    fi
    case "$name" in
        verifier_failure_and_diff_trouble)
            grep -q 'exit 42' "$root/output.log" \
                && grep -q 'exit 2' "$root/output.log" \
                || { echo "FAIL: $name masked a status" >&2; return 1; }
            ;;
        invalid_report)
            [ ! -e "$root/target/kask-license-report.json" ] \
                || { echo "FAIL: $name retained an invalid report" >&2; return 1; }
            ;;
    esac
    printf 'PASS: %s (rc=%s, jq validated)\n' "$name" "$rc"
}

run_target_symlink_case() {
    local name=target_symlink
    local root="$tmp/$name"
    mkdir -p "$root/assets" "$root/outside"
    write_mocks "$root/bin"
    printf 'baseline\n' > "$root/assets/licenses.md"
    local artifact
    for artifact in kask-license-report.json kask-license-candidate.md kask-license-attribution.diff; do
        printf 'keep\n' > "$root/outside/$artifact"
    done
    ln -s "$root/outside" "$root/target"
    set +e
    MOCK_CARGO_RC=0 \
    MOCK_DIFF_RC=0 \
    MOCK_REPORT="$valid_report" \
    MOCK_CANDIDATE_MODE=present \
    MOCK_TARGET_DIR="$root/target" \
    MOCK_CARGO_LOG="$root/cargo.log" \
    MOCK_JQ_LOG="$root/jq.log" \
    REAL_JQ="$real_jq" \
    PATH="$root/bin:$PATH" \
        bash "$step" "$root" > "$root/output.log" 2>&1
    local rc=$?
    set -e
    if [ "$rc" -ne 1 ]; then
        echo "FAIL: $name returned $rc, expected 1" >&2
        cat "$root/output.log" >&2
        return 1
    fi
    for artifact in kask-license-report.json kask-license-candidate.md kask-license-attribution.diff; do
        if [ ! -f "$root/outside/$artifact" ] || ! grep -q '^keep$' "$root/outside/$artifact"; then
            echo "FAIL: $name altered outside-target artifact $artifact" >&2
            return 1
        fi
    done
    if [ -e "$root/cargo.log" ] || [ -e "$root/jq.log" ]; then
        echo "FAIL: $name ran the verifier before rejecting the target" >&2
        return 1
    fi
    grep -q 'target directory' "$root/output.log" \
        || { echo "FAIL: $name did not name the target rejection" >&2; return 1; }
    printf 'PASS: %s (rc=%s, outside artifacts preserved, verifier not called)\n' "$name" "$rc"
}

run_case verifier_failure_and_diff_trouble 42 2 present 42
run_case verifier_success_and_diff_trouble 0 2 present 2
run_case verifier_failure_missing_candidate 42 0 absent 42
run_case difference_is_artifact_only 0 1 present 0
run_case invalid_report 0 0 present 1 '{}'
run_case candidate_symlink 0 0 symlink 2
run_target_symlink_case
