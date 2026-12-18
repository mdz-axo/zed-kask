#!/usr/bin/env bash
# Selftest for audit/zk-data-layout-audit.sh: effective-root precedence,
# read-only behavior, exact summary counts, and fail-visible scan errors.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
AUDIT="$SCRIPT_DIR/audit/zk-data-layout-audit.sh"

TMP="$(mktemp -d "${TMPDIR:-/tmp}/zk-data-layout-audit-selftest.XXXXXX")"
trap 'rm -rf "$TMP"' EXIT

failures=0

expect() {
    local name="$1" want_rc="$2" want_text="$3"
    shift 3
    local out rc
    set +e
    out="$("$@" 2>&1)"
    rc=$?
    set -e
    if [ "$rc" -ne "$want_rc" ]; then
        echo "FAIL: $name exited $rc, expected $want_rc" >&2
        printf '%s\n' "$out" >&2
        failures=$((failures + 1))
        return
    fi
    if [ -n "$want_text" ] && ! printf '%s' "$out" | grep -Fq -- "$want_text"; then
        echo "FAIL: $name output lacks: $want_text" >&2
        printf '%s\n' "$out" >&2
        failures=$((failures + 1))
        return
    fi
    echo "ok: $name"
}

settings="$TMP/settings.json"
mkdir -p "$TMP/settings-root" "$TMP/env-root" "$TMP/override-root" \
    "$TMP/home/Documents/zk-data" "$TMP/xdg/zk-data"
printf '{"kask":{"artifacts_dir":"%s"}}\n' "$TMP/settings-root" > "$settings"
printf '{"kask":{"artifacts_dir":""}}\n' > "$TMP/empty-settings.json"
printf '{not json\n' > "$TMP/bad-settings.json"

expect "settings beat environment" 0 "Artifact layout audit: $TMP/settings-root" \
    env ZK_DATA_DIR= KASK_SETTINGS_FILE="$settings" HKASK_ARTIFACTS_DIR="$TMP/env-root" \
    HOME="$TMP/home" bash "$AUDIT"

expect "explicit test override beats settings" 0 "Artifact layout audit: $TMP/override-root" \
    env ZK_DATA_DIR="$TMP/override-root" KASK_SETTINGS_FILE="$settings" \
    HKASK_ARTIFACTS_DIR="$TMP/env-root" HOME="$TMP/home" bash "$AUDIT"

expect "environment fallback" 0 "Artifact layout audit: $TMP/env-root" \
    env ZK_DATA_DIR= KASK_SETTINGS_FILE="$TMP/empty-settings.json" \
    HKASK_ARTIFACTS_DIR="$TMP/env-root" HOME="$TMP/home" bash "$AUDIT"

expect "XDG documents fallback" 0 "Artifact layout audit: $TMP/xdg/zk-data" \
    env ZK_DATA_DIR= KASK_SETTINGS_FILE="$TMP/missing-settings.json" \
    HKASK_ARTIFACTS_DIR= XDG_DOCUMENTS_DIR="$TMP/xdg" HOME="$TMP/home" bash "$AUDIT"

expect "HOME documents fallback" 0 "Artifact layout audit: $TMP/home/Documents/zk-data" \
    env ZK_DATA_DIR= KASK_SETTINGS_FILE="$TMP/missing-settings.json" \
    HKASK_ARTIFACTS_DIR= XDG_DOCUMENTS_DIR= HOME="$TMP/home" bash "$AUDIT"

expect "relative environment root is ignored" 0 "Artifact layout audit: $TMP/home/Documents/zk-data" \
    env ZK_DATA_DIR= KASK_SETTINGS_FILE="$TMP/missing-settings.json" \
    HKASK_ARTIFACTS_DIR="relative/zk-data" XDG_DOCUMENTS_DIR= HOME="$TMP/home" bash "$AUDIT"

expect "malformed settings fail visibly" 2 "cannot parse Kask settings" \
    env ZK_DATA_DIR= KASK_SETTINGS_FILE="$TMP/bad-settings.json" \
    HKASK_ARTIFACTS_DIR= HOME="$TMP/home" bash "$AUDIT"

fixture="$TMP/fixture"
mkdir -p "$fixture/legacy" "$fixture/skills/demo/2026-01-01-run/target" "$fixture/emptydir"
printf 'legacy\n' > "$fixture/legacy/file"
printf '123\n' > "$fixture/skills/demo/2026-01-01-run/run.pid"
ln -s "$fixture/legacy" "$fixture/skills/demo/2026-01-01-run/linked-dir"
before="$(find -P "$fixture" -print | sort | sha256sum)"
expect "read-only fixture" 0 "SUMMARY: top_level_outside=2 skills_root_files=0 direct_family_files=0 run_dirs=1 missing_manifests=1 runtime_dirs=1 runtime_files=1 symlinked_entries=1 empty_dirs=2" \
    env ZK_DATA_DIR="$fixture" KASK_SETTINGS_FILE="$TMP/missing-settings.json" bash "$AUDIT"
after="$(find -P "$fixture" -print | sort | sha256sum)"
if [ "$before" != "$after" ]; then
    echo "FAIL: read-only fixture changed the tree" >&2
    failures=$((failures + 1))
else
    echo "ok: read-only fixture made no changes"
fi

ln -s "$fixture" "$TMP/linked-fixture"
expect "symlinked artifacts root" 0 "Artifact layout audit: $fixture" \
    env ZK_DATA_DIR="$TMP/linked-fixture" KASK_SETTINGS_FILE="$TMP/missing-settings.json" bash "$AUDIT"

mkdir -p "$TMP/failbin"
printf '#!/usr/bin/env bash\nexit 2\n' > "$TMP/failbin/find"
chmod +x "$TMP/failbin/find"
expect "scan failure propagates" 2 "FAIL: scan failed" \
    env PATH="$TMP/failbin:$PATH" ZK_DATA_DIR="$fixture" \
    KASK_SETTINGS_FILE="$TMP/missing-settings.json" bash "$AUDIT"

mkdir -p "$TMP/sortbin"
printf '#!/usr/bin/env bash\nexit 2\n' > "$TMP/sortbin/sort"
chmod +x "$TMP/sortbin/sort"
expect "sort failure propagates" 2 "FAIL: could not sort scan output" \
    env PATH="$TMP/sortbin:$PATH" ZK_DATA_DIR="$fixture" \
    KASK_SETTINGS_FILE="$TMP/missing-settings.json" bash "$AUDIT"

if [ "$failures" -ne 0 ]; then
    echo "check-zk-data-layout-audit-selftest: $failures failure(s)" >&2
    exit 1
fi

echo "check-zk-data-layout-audit-selftest: OK"
