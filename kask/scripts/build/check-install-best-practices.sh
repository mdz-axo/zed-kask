#!/bin/bash
# Conformance gate: install/build best practices.
#
# Anchored to the published install/build/CI practices —
# the published practices (Google Shell Style Guide, ShellCheck, rustup's
# installer design, curl's documented resume behavior, the Cargo Book's CI
# guidance) behind the operator's 2026-10-11 requirement: the installer
# must check presence and status of large assets before doing expensive
# work, and that conformance must be checked, tested, and pinned — so
# waste like re-downloading a multi-GB corpus the machine already holds
# is a class of error the tree guards against, not a one-off patch.
#
# Two sections:
#   A. Static conformance — ShellCheck clean, explicit fail-fast stances,
#      --locked cargo builds, pinned-version sync (the installer's
#      hardcoded HKASK_VERSION default == the workspace version), no
#      silent main-branch fallback, non-fatal corpus dispatch, and
#      registry integrity (every committed bundle.json is well-formed).
#   B. Behavioral suite — exercises bounded CLI probes, system-prefix dispatch,
#      required-preflight and cache-refresh failure paths, and the REAL corpus
#      functions (install-common.sh) against a file:// fixture release: fresh
#      install, idempotent same-run skip, different-run re-download, partial
#      resume, corrupt-partial recovery, transport failure, atomic assembly,
#      metadata-copy and nested-dispatch failure propagation, legacy rolling-tag
#      fallback, and malformed-tag refusal.
#
# Overrides for the selftest (check-install-best-practices-selftest.sh):
#   IBP_SCRIPTS_DIR       scripts dir under test (default: this dir)
#   IBP_REPO_ROOT         repo root for Cargo.toml + registry (default: ../../..)
#   IBP_SKIP_BEHAVIORAL=1 skip section B (static-mutation probes)
#
# Run locally: bash kask/scripts/build/check-install-best-practices.sh

set -euo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
IBP_SCRIPTS_DIR="${IBP_SCRIPTS_DIR:-$script_dir}"
IBP_REPO_ROOT="${IBP_REPO_ROOT:-$(cd "$script_dir/../../.." && pwd)}"

errors=0
fail() { echo "FAIL: $1" >&2; errors=$((errors + 1)); }

# ============================================================================
# A. Static conformance
# ============================================================================

# A1. ShellCheck clean at warning severity over every build script — the
# published enforcement instrument for shell practice.
if command -v shellcheck >/dev/null 2>&1; then
    sc_out="$(shellcheck -S warning "$IBP_SCRIPTS_DIR"/*.sh 2>&1)" || true
    if [ -n "$sc_out" ]; then
        fail "shellcheck findings (warning+) under $IBP_SCRIPTS_DIR:"
        printf '%s\n' "$sc_out" | head -30 >&2
    fi
else
    fail "shellcheck not found on PATH — required by this gate"
fi

# A2. Every build script carries an explicit fail-fast stance, derived from
# the tree (not a filename list):
#   - `set -euo pipefail` (the default discipline), or
#   - `set -uo pipefail` with an adjacent NOT-set-e justification comment
#     (a sampler must survive bad samples — the documented deviation), or
#   - the HKASK_INSTALL_COMMON_LOADED double-source guard (a sourced
#     library governed by the sourcing script's errexit).
for f in "$IBP_SCRIPTS_DIR"/*.sh; do
    base="$(basename "$f")"
    if grep -q '^set -euo pipefail' "$f"; then
        continue
    fi
    if grep -q '^set -uo pipefail' "$f" && grep -q 'NOT set -e' "$f"; then
        continue
    fi
    if grep -q 'HKASK_INSTALL_COMMON_LOADED' "$f"; then
        continue
    fi
    fail "$base carries no explicit fail-fast stance (set -euo pipefail, a commented set -uo pipefail deviation, or the sourced-library guard)"
done

# A3. Every cargo build invocation in install.sh is --locked — the Cargo
# Book's reproducibility practice: a stale Cargo.lock fails loudly instead
# of silently re-resolving.
total_builds="$(grep -cE '^[[:space:]]*cargo build' "$IBP_SCRIPTS_DIR/install.sh" || true)"
locked_builds="$(grep -cE '^[[:space:]]*cargo build --locked' "$IBP_SCRIPTS_DIR/install.sh" || true)"
if [ "$total_builds" != "$locked_builds" ]; then
    fail "install.sh: $total_builds cargo build invocation(s), only $locked_builds carry --locked (reproducible-build practice)"
fi

# A4. Pinned-version sync: the installer's hardcoded HKASK_VERSION fallback
# (the version the curl|bash path pins when Cargo.toml is unreadable) must
# equal the workspace version — otherwise every release silently ships a
# stale default until someone remembers to edit it.
ws_version="$(awk -F'"' '/^version *=* "/{print $2; exit}' "$IBP_REPO_ROOT/Cargo.toml" || true)"
default_literal="$(grep -oE 'HKASK_VERSION="[0-9]+\.[0-9]+\.[0-9]+"' "$IBP_SCRIPTS_DIR/install.sh" | head -1 || true)"
installer_default="${default_literal#HKASK_VERSION=\"}"
installer_default="${installer_default%\"}"
if [ -z "$ws_version" ] || [ -z "$installer_default" ]; then
    fail "version sync unreadable: workspace='$ws_version' installer default='$installer_default'"
elif [ "$ws_version" != "$installer_default" ]; then
    fail "install.sh: hardcoded HKASK_VERSION default ($installer_default) != workspace version ($ws_version) — the curl|bash path pins this default; keep them in sync"
fi

# A4b. The bootstrap wrapper's own default must match too. It is the public
# curl|bash entry point, and a stale default there would install an older
# release even when the workspace is current.
wrapper="$IBP_REPO_ROOT/script/install.sh"
if [ -f "$wrapper" ]; then
    wrapper_default="$(grep -oE 'HKASK_VERSION:-[0-9]+\.[0-9]+\.[0-9]+' "$wrapper" | head -1 || true)"
    wrapper_default="${wrapper_default#HKASK_VERSION:-}"
    if [ -z "$wrapper_default" ]; then
        fail "script/install.sh: cannot read the HKASK_VERSION default"
    elif [ "$wrapper_default" != "$ws_version" ]; then
        fail "script/install.sh: HKASK_VERSION default ($wrapper_default) != workspace version ($ws_version)"
    fi
    if ! grep -q 'git clone --depth 1 --branch "v${HKASK_VERSION}"' "$wrapper"; then
        fail "script/install.sh: source installs must clone the pinned tag, not a floating branch"
    fi
fi

# A5. No silent fallback to a floating branch: the main-branch fallback must
# default to false (two users running the same HKASK_VERSION must get the
# same binaries).
if ! grep -q 'HKASK_ALLOW_FALLBACK:-false' "$IBP_SCRIPTS_DIR/install.sh"; then
    fail "install.sh: the main-branch fallback must default to false (HKASK_ALLOW_FALLBACK:-false) — reproducibility"
fi

# A6. Non-fatal corpus dispatch must not disable errexit inside the stage.
# A subshell in an `if !` context also ignores errexit, so the parent captures
# the status of a simple subshell command instead. Fatal stages likewise run
# as simple commands rather than on the left of `||`.
if ! grep -qF '( set -e; install_corpus_bundles )' "$IBP_SCRIPTS_DIR/install.sh"; then
    fail "install.sh: corpus stage must run in an explicit fail-fast subshell"
fi
if ! grep -qF 'corpus_rc=$?' "$IBP_SCRIPTS_DIR/install.sh"; then
    fail "install.sh: corpus stage status must be captured before reporting it"
fi
if grep -qF 'if ! install_corpus_bundles' "$IBP_SCRIPTS_DIR/install.sh"; then
    fail "install.sh: conditional corpus dispatch disables errexit inside the stage"
fi
if ! grep -qF '( set -e; install_corpus_bundle "$corpus_id" "$bundle_json" )' "$IBP_SCRIPTS_DIR/install-common.sh"; then
    fail "install-common.sh: each corpus bundle must run in an explicit fail-fast subshell"
fi
if ! grep -qF 'bundle_rc=$?' "$IBP_SCRIPTS_DIR/install-common.sh"; then
    fail "install-common.sh: each corpus bundle status must be captured before continuing"
fi
if grep -qF 'if ! install_corpus_bundle' "$IBP_SCRIPTS_DIR/install-common.sh"; then
    fail "install-common.sh: conditional bundle dispatch disables errexit inside the bundle"
fi
for stage in install_binary_release install_lean_toolchain install_ardia_engine assert_not_zed_contaminated_env; do
    if grep -qE "^[[:space:]]*${stage}([[:space:]]|$).*(\||&&)" "$IBP_SCRIPTS_DIR/install.sh" \
        || grep -qE "^[[:space:]]*((if|while|until)[[:space:]]+!?[[:space:]]*|![[:space:]]*)[({]?[[:space:]]*${stage}([[:space:];)}]|$)" "$IBP_SCRIPTS_DIR/install.sh"; then
        fail "install.sh: $stage must not run in a conditional context that disables errexit"
    fi
done

# A6b. Binary installs must verify the release checksum before extraction.
if ! grep -q 'sha256sum -c "$archive_name.sha256"' "$IBP_SCRIPTS_DIR/install.sh"; then
    fail "install.sh: the binary install path must verify the release SHA-256 before extraction"
fi

# A6c. Every outbound curl in the install path carries the bounded
# connect/stall arguments (a stalled multi-hundred-MB download must not hang
# the installer forever). The usage examples live in install.sh's help
# heredoc, so the scan skips that block; every other line-start curl is code,
# including the curl|bash bootstrap in script/install.sh. The exemption is
# structural, not URL-based — a raw.githubusercontent.com URL is not evidence
# that a line is documentation.
install_curl_lines() {
    awk '
        /^[[:space:]]*cat <</ && /EOF/ { in_help = 1; next }
        in_help { if ($0 ~ /^EOF[[:space:]]*$/) in_help = 0; next }
        /^[[:space:]]*curl / { print FILENAME ":" FNR ":" $0 }
    ' "$IBP_SCRIPTS_DIR/install.sh" "$IBP_SCRIPTS_DIR/install-common.sh" \
        "$IBP_REPO_ROOT/script/install.sh"
}
while IFS= read -r hit; do
    case "$hit" in
        *CURL_BOUND_ARGS*) ;;
        *) fail "install path has an unbounded curl (missing CURL_BOUND_ARGS): $hit" ;;
    esac
done < <(install_curl_lines)

# A6d. Both CLI smoke probes share the bounded helper; neither may invoke the
# editor directly without a timeout.
smoke_calls="$(grep -c 'run_cli_smoke_probe' "$IBP_SCRIPTS_DIR/install.sh" || true)"
if [ "$smoke_calls" -ne 2 ]; then
    fail "install.sh: expected 2 bounded CLI smoke-probe call sites, found $smoke_calls"
fi
if grep -qF 'zed-kask" --help' "$IBP_SCRIPTS_DIR/install.sh"; then
    fail "install.sh: a direct zed-kask --help probe bypasses the bounded helper"
fi

# A6e. Cache refreshes are connected and never silently discard failures.
if grep -qE '(gtk-update-icon-cache|update-desktop-database).*\|\|[[:space:]]*true' \
    "$IBP_SCRIPTS_DIR/install.sh" "$IBP_SCRIPTS_DIR/install-common.sh"; then
    fail "installer cache refresh still discards failures with || true"
fi
for helper in refresh_icon_cache refresh_desktop_database; do
    install_calls="$(grep -cE "^[[:space:]]*${helper}[[:space:]]" "$IBP_SCRIPTS_DIR/install.sh" || true)"
    common_calls="$(grep -cE "^[[:space:]]*${helper}[[:space:]]" "$IBP_SCRIPTS_DIR/install-common.sh" || true)"
    if [ "$install_calls" -ne 1 ] || [ "$common_calls" -ne 1 ]; then
        fail "$helper is disconnected (install.sh=$install_calls, install-common.sh=$common_calls; expected 1 call in each)"
    fi
done

# A7. Registry integrity: every committed bundle.json is well-formed —
# required fields, a safe per-run release_tag, safe asset names, 64-hex
# sha256 pins, at least one database part, and exactly one of each metadata
# asset. The installer trusts these manifests enough to fetch gigabytes
# against them.
for bundle in "$IBP_REPO_ROOT"/kask/registry/*/bundle.json; do
    [ -f "$bundle" ] || continue
    for field in source_id display_name bundle_key run_id release_tag; do
        if [ -z "$(jq -r ".$field // empty" "$bundle" 2>/dev/null)" ]; then
            fail "$bundle: missing/empty $field"
        fi
    done
    if ! jq -e '(.release_tag | length) <= 100 and (.release_tag | test("^[A-Za-z0-9._-]+$"))' \
        "$bundle" >/dev/null 2>&1; then
        fail "$bundle: release_tag must be a safe tag name of at most 100 characters"
    fi
    sid="$(jq -r '.source_id' "$bundle" 2>/dev/null || true)"
    if [ "$(jq '.assets | length' "$bundle" 2>/dev/null || echo 0)" -eq 0 ]; then
        fail "$bundle: no assets"
        continue
    fi
    if ! jq -e '([.assets[] | select((.name | test("^[A-Za-z0-9._-]+$")) and (.sha256 | test("^[a-f0-9]{64}$")))] | length) == (.assets | length)' \
        "$bundle" >/dev/null 2>&1; then
        fail "$bundle: every asset needs a safe name (^[A-Za-z0-9._-]+$) and a 64-hex sha256"
    fi
    if ! jq -e --arg sid "$sid" \
        '([.assets[] | select(.name | startswith($sid + ".db.part-"))] | length) >= 1' \
        "$bundle" >/dev/null 2>&1; then
        fail "$bundle: no '${sid}.db.part-*' database part assets"
    fi
    for meta in run-identity.json representations-manifest.json; do
        if ! jq -e --arg m "$meta" '([.assets[] | select(.name == $m)] | length) == 1' \
            "$bundle" >/dev/null 2>&1; then
            fail "$bundle: needs exactly one '$meta' metadata asset"
        fi
    done
done

# ============================================================================
# B. Behavioral corpus suite
# ============================================================================
#
# Exercises the real install_corpus_bundle against a file:// "release":
# curl handles file:// with -C - resume and fails loudly (exit 37) on a
# missing file, so the suite needs no network and no HTTP server.

if [ "${IBP_SKIP_BEHAVIORAL:-0}" = "1" ]; then
    if [ "$errors" -gt 0 ]; then
        echo "REGRESSION: $errors install-best-practice violation(s) detected (static section)." >&2
        exit 1
    fi
    echo "PASS: install/build scripts conform (static section; behavioral skipped)."
    exit 0
fi

sandbox="$(mktemp -d)"
trap 'rm -rf "$sandbox"' EXIT

export HOME="$sandbox/home"
export XDG_DATA_HOME="$sandbox/home/.local/share"
# The suite's paths are XDG-based; an inherited HKASK_DATA_DIR would move
# the install target. B12 sets it explicitly for the custom-dir case.
unset HKASK_DATA_DIR
mkdir -p "$HOME" "$XDG_DATA_HOME"
export MCP_SERVERS_LIST_FILE="$IBP_SCRIPTS_DIR/mcp-servers.txt"

# shellcheck source=install-common.sh
source "$IBP_SCRIPTS_DIR/install-common.sh"

# --- B0. CLI smoke probes are bounded and report timeout vs success --------
printf '#!/bin/bash\nexit 0\n' > "$sandbox/cli-smoke"
chmod 700 "$sandbox/cli-smoke"
# shellcheck disable=SC2329
timeout() {
    printf '%s\n' "$*" > "$sandbox/timeout-args"
    return 124
}
set +e
out="$(run_cli_smoke_probe "$sandbox/cli-smoke" 2>&1)"
rc=$?
set -e
unset -f timeout
if [ "$rc" -eq 0 ]; then
    fail "B0: CLI smoke probe succeeded despite a timeout"
fi
if ! grep -q "failed or timed out (exit 124; limit 15s)" <<<"$out"; then
    fail "B0: CLI smoke timeout-class status was not reported honestly with its bound"
fi
if [ ! -f "$sandbox/timeout-args" ] || ! grep -q -- '-k 5 15 ' "$sandbox/timeout-args"; then
    fail "B0: CLI smoke probe did not pass the 15-second bound to timeout"
fi
set +e
out="$(run_cli_smoke_probe "$sandbox/cli-smoke" 2>&1)"
rc=$?
set -e
if [ "$rc" -ne 0 ]; then
    fail "B0: successful CLI smoke probe returned rc=$rc"
fi
if ! grep -q "CLI --help exited 0" <<<"$out"; then
    fail "B0: successful CLI smoke probe was not reported"
fi

# --- B0b. HKASK_SYSTEM_INSTALL selects the same prefix as --system ----------
engine_key="$(awk -F'"' '/^ARDIA_ENGINE_KEY=/{print $2; exit}' "$IBP_SCRIPTS_DIR/install.sh")"
mkdir -p "$sandbox/ardia/ardiacore-linux-x64" "$sandbox/home"
printf '{"key":"%s"}\n' "$engine_key" > "$sandbox/ardia/ardiacore-linux-x64/manifest.json"
set +e
env HOME="$sandbox/home" HKASK_SYSTEM_INSTALL=true \
    HKASK_ARDIA_ENGINE_DIR="$sandbox/ardia" \
    bash -x "$IBP_SCRIPTS_DIR/install.sh" --ardia-engine \
    >"$sandbox/system-env.log" 2>&1
rc=$?
set -e
if [ "$rc" -ne 0 ]; then
    fail "B0b: system-env ardia early-exit path returned rc=$rc"
fi
grep -q 'INSTALL_DIR=/usr/local/libexec/hkask' "$sandbox/system-env.log" \
    || fail "B0b: HKASK_SYSTEM_INSTALL did not select the system prefix"
grep -q 'BIN_DIR=/usr/local/libexec/hkask/bin' "$sandbox/system-env.log" \
    || fail "B0b: HKASK_SYSTEM_INSTALL did not select the system binary directory"
set +e
env HOME="$sandbox/home" HKASK_SYSTEM_INSTALL=true \
    HKASK_ARDIA_ENGINE_DIR="$sandbox/ardia" \
    bash "$IBP_SCRIPTS_DIR/install.sh" --ardia-engine --install-dir "$sandbox/custom" \
    >"$sandbox/system-env-conflict.log" 2>&1
rc=$?
set -e
if [ "$rc" -eq 0 ]; then
    fail "B0b: system env and --install-dir were accepted together"
fi
grep -q "mutually exclusive" "$sandbox/system-env-conflict.log" \
    || fail "B0b: system env/--install-dir conflict was not named"

# --- B0c. Missing required preflight checks stop before cargo ---------------
mkdir -p "$sandbox/missing-checks-repo" "$sandbox/bin"
printf 'version = "0.42.3"\n' > "$sandbox/missing-checks-repo/Cargo.toml"
cat > "$sandbox/bin/cargo" <<'EOF'
#!/bin/bash
printf 'called\n' >> "$CARGO_MARKER"
exit 99
EOF
printf '#!/bin/bash\nexit 0\n' > "$sandbox/bin/ps"
chmod 700 "$sandbox/bin/cargo" "$sandbox/bin/ps"
set +e
env PATH="$sandbox/bin:$PATH" HOME="$sandbox/home" LD_LIBRARY_PATH= \
    CARGO_MARKER="$sandbox/cargo-called" HKASK_SOURCE_DIR="$sandbox/missing-checks-repo" \
    HKASK_SKIP_CHECKS=false HKASK_BUILD_TRACE="$sandbox/missing-checks-trace.csv" \
    HKASK_SCCACHE_DIR="$sandbox/no-sccache" \
    bash "$IBP_SCRIPTS_DIR/install.sh" --build-only --skip-deps --skip-rust \
    >"$sandbox/missing-checks.log" 2>&1
rc=$?
set -e
if [ "$rc" -eq 0 ]; then
    fail "B0c: build-only succeeded with required preflight checks missing"
fi
grep -q "Required pre-build check is missing" "$sandbox/missing-checks.log" \
    || fail "B0c: missing preflight check was not named"
if [ -e "$sandbox/cargo-called" ]; then
    fail "B0c: cargo ran despite missing required preflight checks"
fi

# --- B0d. Cache refresh failures warn without aborting best-effort work -----
mkdir -p "$sandbox/cache-root" "$sandbox/apps"
gtk-update-icon-cache() { return 1; }
update-desktop-database() { return 1; }
set +e
out="$(refresh_icon_cache "$sandbox/cache-root" 2>&1)"
icon_rc=$?
out_desktop="$(refresh_desktop_database "$sandbox/apps" 2>&1)"
desktop_rc=$?
set -e
unset -f gtk-update-icon-cache update-desktop-database
if [ "$icon_rc" -ne 0 ] || [ "$desktop_rc" -ne 0 ]; then
    fail "B0d: best-effort cache refresh became fatal (icon=$icon_rc desktop=$desktop_rc)"
fi
grep -q "Icon cache refresh failed" <<<"$out" \
    || fail "B0d: icon cache failure was not surfaced"
grep -q "Desktop database refresh failed" <<<"$out_desktop" \
    || fail "B0d: desktop database failure was not surfaced"

CID="ibp-fixture"
SID="ibp-fixture"
RUN_A="aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
RUN_B="bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"
RUN_C="cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc"

release_root="$sandbox/release"
repo="$sandbox/repo"
mkdir -p "$release_root" "$repo/kask/registry/$CID"

# Per-run release tags: each run's assets live in their own immutable
# directory, exactly as each published run lives on its own GitHub release.
part0="$sandbox/part0"
part1="$sandbox/part1"
head -c 262144 /dev/urandom > "$part0"
head -c 262144 /dev/urandom > "$part1"
cp "$part0" "$sandbox/part0.pristine"
h0="$(sha256sum "$part0" | cut -d' ' -f1)"
h1="$(sha256sum "$part1" | cut -d' ' -f1)"

release_dir_for() { # <run-id> — the run's per-run release directory
    echo "$release_root/corpus-$CID-$1"
}
stage_run() { # <run-id> — publish the fixture assets under the run's tag
    local run="$1" dir
    dir="$(release_dir_for "$run")"
    mkdir -p "$dir"
    cp "$part0" "$dir/$SID.db.part-000"
    cp "$part1" "$dir/$SID.db.part-001"
    printf '{"run_id":"%s"}\n' "$run" > "$dir/run-identity.json"
    printf '{"schema_version":1,"index":"fine"}\n' > "$dir/representations-manifest.json"
}
stage_run "$RUN_A"
stage_run "$RUN_B"
stage_run "$RUN_C"

bundle="$repo/kask/registry/$CID/bundle.json"
write_bundle_run() { # <run-id> [index-name] — (re)write the fixture bundle for a run
    local run="$1" index="${2:-fine}" dir
    dir="$(release_dir_for "$run")"
    local hi hr
    hi="$(sha256sum "$dir/run-identity.json" | cut -d' ' -f1)"
    hr="$(sha256sum "$dir/representations-manifest.json" | cut -d' ' -f1)"
    jq -n --arg sid "$SID" --arg run "$run" --arg tag "corpus-$CID-$run" \
        --arg h0 "$h0" --arg h1 "$h1" --arg hi "$hi" --arg hr "$hr" --arg idx "$index" \
        '{source_id: $sid, display_name: "IBP fixture", bundle_key: "ibp-fixture-key", run_id: $run,
          release_tag: $tag, index_name: $idx,
          assets: [
            {name: ($sid + ".db.part-000"), sha256: $h0},
            {name: ($sid + ".db.part-001"), sha256: $h1},
            {name: "run-identity.json", sha256: $hi},
            {name: "representations-manifest.json", sha256: $hr}
          ]}' > "$bundle"
}
write_bundle_run "$RUN_A"

export HKASK_CORPUS_URL_BASE="file://$sandbox/release"
export HKASK_SOURCE_DIR="$repo"

corpus_home="$XDG_DATA_HOME/zed-kask/agents/curator/$CID"
db="$corpus_home/$SID.db"
staging="$corpus_home/.staging"
# Deliberate resolution order: B7 below defines a cat() fault-injection
# mock (define, inject one failure, unset -f cat) AFTER this top-level call,
# so this cat runs the real binary by design — a same-named function
# existing later is the injection mechanism, not a use-before-definition
# bug. The mock definition carries its own SC2329 disable.
# shellcheck disable=SC2218
cat "$part0" "$part1" > "$sandbox/expected.db"

# registered_run_of <source-id> — the registered run_id, or empty. Guarded:
# an unregistered/missing identity must produce a reportable failure, not
# abort the suite mid-case.
registered_run_of() {
    local ident
    ident="$(corpus_registered_field "$1" run_identity_path)"
    if [ -n "$ident" ] && [ -f "$ident" ]; then
        jq -r '.run_id // empty' "$ident" 2>/dev/null || true
    fi
}

# --- B1. Fresh install: downloads, verifies, assembles, registers ---------
set +e
out="$(install_corpus_bundle "$CID" "$bundle" 2>&1)"
rc=$?
set -e
if [ "$rc" -ne 0 ]; then
    fail "B1 fresh install: rc=$rc"
    printf '%s\n' "$out" | tail -5 >&2
fi
if [ ! -s "$db" ]; then
    fail "B1: database not materialized at $db"
fi
if ! cmp -s "$db" "$sandbox/expected.db"; then
    fail "B1: assembled database != concatenated parts"
fi
if [ ! -f "$corpus_home/receipt.json" ]; then
    fail "B1: receipt missing"
fi
if [ -d "$staging" ]; then
    fail "B1: staging not cleaned after success"
fi
reg_db="$(corpus_registered_field "$SID" database_path)"
if [ "$reg_db" != "$db" ]; then
    fail "B1: registration database_path mismatch ($reg_db)"
fi
reg_run="$(registered_run_of "$SID")"
if [ "$reg_run" != "$RUN_A" ]; then
    fail "B1: registered run identity != bundle run"
fi
reg_index="$(corpus_registered_field "$SID" index_name)"
if [ "$reg_index" != "fine" ]; then
    fail "B1: registration index_name != bundle index_name ($reg_index)"
fi

# --- B2. Idempotence: same run → skip, zero transfers, DB untouched --------
db_mtime_before="$(stat -c%Y "$db")"
set +e
out="$(install_corpus_bundle "$CID" "$bundle" 2>&1)"
rc=$?
set -e
if [ "$rc" -ne 0 ]; then
    fail "B2 idempotent skip: rc=$rc"
fi
if ! grep -q "already up to date" <<<"$out"; then
    fail "B2: no 'already up to date' skip message — the presence/status gate is gone or broken"
fi
if [ "$(stat -c%Y "$db")" != "$db_mtime_before" ]; then
    fail "B2: database was rewritten on an up-to-date skip"
fi

# --- B3. Different run: the gate must NOT over-skip — new content fetches -
write_bundle_run "$RUN_B"
set +e
out="$(install_corpus_bundle "$CID" "$bundle" 2>&1)"
rc=$?
set -e
if [ "$rc" -ne 0 ]; then
    fail "B3 different-run install: rc=$rc"
    printf '%s\n' "$out" | tail -5 >&2
fi
if grep -q "already up to date" <<<"$out"; then
    fail "B3: skipped a DIFFERENT run — the gate over-skips"
fi
reg_run="$(registered_run_of "$SID")"
if [ "$reg_run" != "$RUN_B" ]; then
    fail "B3: registration not updated to the new run"
fi
# Per-run tags are immutable: installing the new run must not disturb the
# prior run's published assets.
if [ ! -f "$(release_dir_for "$RUN_A")/$SID.db.part-000" ]; then
    fail "B3: the prior run's release assets were disturbed"
fi

# --- B4. Resume: a partial part continues via curl -C - --------------------
# (Removing the DB also pins the presence half of the gate: a registration
# whose files are missing falls through to download, not skip.)
rm -f "$db"
mkdir -p "$staging"
head -c 1000 "$part0" > "$staging/$SID.db.part-000"
rm -f "$staging/$SID.db.part-001" "$staging/run-identity.json" "$staging/representations-manifest.json"
curl_log="$sandbox/curl-invocations.txt"
: > "$curl_log"
# shellcheck disable=SC2329
curl() {
    printf '%s\n' "$*" >> "$curl_log"
    command curl "$@"
}
set +e
out="$(install_corpus_bundle "$CID" "$bundle" 2>&1)"
rc=$?
set -e
unset -f curl
if [ "$rc" -ne 0 ]; then
    fail "B4 resume install: rc=$rc"
    printf '%s\n' "$out" | tail -5 >&2
fi
if ! grep -q "resuming partial download" <<<"$out"; then
    fail "B4: no resume notice for the staged partial"
fi
if ! grep -q -- "-C -" "$curl_log"; then
    fail "B4: the part download did not carry curl -C - (no physical resume)"
fi
if ! cmp -s "$db" "$sandbox/expected.db"; then
    fail "B4: resumed assembly != concatenated parts"
fi

# --- B5. Corrupt partial: hash failure → one clean re-download recovers ----
rm -f "$db"
mkdir -p "$staging"
head -c 1000 /dev/urandom > "$staging/$SID.db.part-000" # NOT a prefix of part0
rm -f "$staging/$SID.db.part-001" "$staging/run-identity.json" "$staging/representations-manifest.json"
set +e
out="$(install_corpus_bundle "$CID" "$bundle" 2>&1)"
rc=$?
set -e
if [ "$rc" -ne 0 ]; then
    fail "B5 corrupt-partial recovery: rc=$rc"
    printf '%s\n' "$out" | tail -5 >&2
fi
if ! grep -q "re-downloading from scratch" <<<"$out"; then
    fail "B5: no clean re-download after a hash failure"
fi
if ! cmp -s "$db" "$sandbox/expected.db"; then
    fail "B5: recovered database != concatenated parts"
fi

# --- B6. Transport failure: partial kept, working registration preserved ---
write_bundle_run "$RUN_C"
rm -f "$(release_dir_for "$RUN_C")/$SID.db.part-000" # the remote part goes missing
mkdir -p "$staging"
head -c 1000 "$sandbox/part0.pristine" > "$staging/$SID.db.part-000"
rm -f "$staging/$SID.db.part-001" "$staging/run-identity.json" "$staging/representations-manifest.json"
good_hash="$(sha256sum "$db" | cut -d' ' -f1)"
set +e
out="$(install_corpus_bundle "$CID" "$bundle" 2>&1)"
rc=$?
set -e
if [ "$rc" -eq 0 ]; then
    fail "B6: install succeeded despite a missing remote part"
fi
if ! grep -q "partial kept in staging for resume" <<<"$out"; then
    fail "B6: transport failure did not keep the partial for resume"
fi
if [ ! -f "$staging/$SID.db.part-000" ] \
    || [ "$(stat -c%s "$staging/$SID.db.part-000")" != "1000" ]; then
    fail "B6: the partial was not preserved at its interrupted size"
fi
if [ "$(sha256sum "$db" | cut -d' ' -f1)" != "$good_hash" ]; then
    fail "B6: the registered database was disturbed by a failed install"
fi
reg_run="$(registered_run_of "$SID")"
if [ "$reg_run" != "$RUN_B" ]; then
    fail "B6: registration was replaced by a failed install"
fi

# --- B7. Atomic assembly: an injected cat failure preserves the DB -------
cp "$sandbox/part0.pristine" "$(release_dir_for "$RUN_C")/$SID.db.part-000" # restore the remote
cat_fail_part="$staging/$SID.db.part-001"
# shellcheck disable=SC2329
cat() {
    if [ "$1" = "$cat_fail_part" ]; then
        echo "injected cat failure" >&2
        return 1
    fi
    command cat "$@"
}
set +e
out="$(install_corpus_bundle "$CID" "$bundle" 2>&1)"
rc=$?
set -e
unset -f cat
if [ "$rc" -eq 0 ]; then
    fail "B7: assembly succeeded despite an injected cat failure"
fi
if ! grep -q "failed assembling part" <<<"$out"; then
    fail "B7: assembly failure was not reported loudly"
fi
if [ "$(sha256sum "$db" | cut -d' ' -f1)" != "$good_hash" ]; then
    fail "B7: the registered database was truncated by a failed assembly"
fi
if [ -e "$db.assembling" ]; then
    fail "B7: the .assembling temp was left behind"
fi

# --- B7b. Metadata publication failures propagate instead of reporting success
write_bundle_run "$RUN_C"
rm -rf "$staging"
cp_fail_dest="$XDG_DATA_HOME/zed-kask/agents/curator/$CID/run-identity.json"
# shellcheck disable=SC2329
cp() {
    if [ "$2" = "$cp_fail_dest" ]; then
        echo "injected cp failure" >&2
        return 1
    fi
    command cp "$@"
}
set +e
out="$(install_corpus_bundle "$CID" "$bundle" 2>&1)"
rc=$?
set -e
unset -f cp
if [ "$rc" -eq 0 ]; then
    fail "B7b: corpus install succeeded despite an injected metadata-copy failure"
fi
if ! grep -q "failed copying corpus metadata" <<<"$out"; then
    fail "B7b: metadata-copy failure was not reported loudly"
fi

# --- B7c. Nested bundle dispatch preserves fail-fast behavior ---------------
write_bundle_run "$RUN_C"
rm -rf "$staging"
# shellcheck disable=SC2329
mv() {
    if [ "$1" = "-f" ] && [ "$2" = "$db.assembling" ]; then
        echo "injected mv failure" >&2
        return 1
    fi
    command mv "$@"
}
set +e
out="$(install_corpus_bundles 2>&1)"
rc=$?
set -e
unset -f mv
if [ "$rc" -eq 0 ]; then
    fail "B7c: nested corpus dispatch succeeded despite an injected assembly-rename failure"
fi

# --- B7d. Corpus dispatch preserves the caller's shell options --------------
write_bundle_run "$RUN_C"
rm -rf "$staging"
set +e
install_corpus_bundles >"$sandbox/corpus-errexit.log" 2>&1
rc=$?
if [[ "$-" == *e* ]]; then
    fail "B7d: corpus dispatch enabled errexit in its caller"
fi
set -e
if [ "$rc" -ne 0 ]; then
    fail "B7d: valid corpus dispatch returned rc=$rc"
fi

# --- B8. Legacy manifest (no release_tag) → rolling corpus-<id> tag -------
legacy_release="$release_root/corpus-$CID"
mkdir -p "$legacy_release"
cp "$part0" "$legacy_release/$SID.db.part-000"
cp "$part1" "$legacy_release/$SID.db.part-001"
printf '{"run_id":"%s"}\n' "$RUN_A" > "$legacy_release/run-identity.json"
printf '{"schema_version":1,"index":"fine"}\n' > "$legacy_release/representations-manifest.json"
legacy_hi="$(sha256sum "$legacy_release/run-identity.json" | cut -d' ' -f1)"
legacy_hr="$(sha256sum "$legacy_release/representations-manifest.json" | cut -d' ' -f1)"
jq -n --arg sid "$SID" --arg run "$RUN_A" --arg h0 "$h0" --arg h1 "$h1" \
    --arg hi "$legacy_hi" --arg hr "$legacy_hr" \
    '{source_id: $sid, display_name: "IBP fixture", bundle_key: "ibp-fixture-key", run_id: $run,
      assets: [
        {name: ($sid + ".db.part-000"), sha256: $h0},
        {name: ($sid + ".db.part-001"), sha256: $h1},
        {name: "run-identity.json", sha256: $hi},
        {name: "representations-manifest.json", sha256: $hr}
      ]}' > "$bundle"
rm -f "$db"
rm -rf "$staging"
set +e
out="$(install_corpus_bundle "$CID" "$bundle" 2>&1)"
rc=$?
set -e
if [ "$rc" -ne 0 ]; then
    fail "B8 legacy-manifest install: rc=$rc"
    printf '%s\n' "$out" | tail -5 >&2
fi
if ! cmp -s "$db" "$sandbox/expected.db"; then
    fail "B8: legacy rolling-tag install did not materialize the expected database"
fi
# A pre-index_name manifest shipped the exporter's only index: absent means
# "fine", not a refusal and not an empty registration field.
reg_index="$(corpus_registered_field "$SID" index_name)"
if [ "$reg_index" != "fine" ]; then
    fail "B8: a manifest without index_name did not default to fine ($reg_index)"
fi

# --- B9. Malformed release_tag fails closed, never a silent legacy fallback
jq '.release_tag = ""' "$bundle" > "$bundle.tmp" && mv "$bundle.tmp" "$bundle"
rm -f "$db"
rm -rf "$staging"
set +e
out="$(install_corpus_bundle "$CID" "$bundle" 2>&1)"
rc=$?
set -e
if [ "$rc" -eq 0 ]; then
    fail "B9: an empty release_tag was accepted"
fi
if ! grep -q "release_tag must be a non-empty safe tag name" <<<"$out"; then
    fail "B9: the malformed release_tag did not produce its named error"
fi
jq '.release_tag = ("a" * 101)' "$bundle" > "$bundle.tmp" && mv "$bundle.tmp" "$bundle"
set +e
out="$(install_corpus_bundle "$CID" "$bundle" 2>&1)"
rc=$?
set -e
if [ "$rc" -eq 0 ]; then
    fail "B9: an over-long release_tag was accepted"
fi
if ! grep -q "release_tag must be a non-empty safe tag name" <<<"$out"; then
    fail "B9: the over-long release_tag did not produce its named error"
fi

# --- B10. Non-fine index_name is registered, not hardcoded to "fine" -------
write_bundle_run "$RUN_A" "coarse"
rm -f "$db"
rm -rf "$staging"
set +e
out="$(install_corpus_bundle "$CID" "$bundle" 2>&1)"
rc=$?
set -e
if [ "$rc" -ne 0 ]; then
    fail "B10 non-fine index install: rc=$rc"
    printf '%s\n' "$out" | tail -5 >&2
fi
reg_index="$(corpus_registered_field "$SID" index_name)"
if [ "$reg_index" != "coarse" ]; then
    fail "B10: registration index_name != bundle index_name ($reg_index)"
fi

# --- B11. Malformed index_name fails closed --------------------------------
jq '.index_name = "bad/name"' "$bundle" > "$bundle.tmp" && mv "$bundle.tmp" "$bundle"
set +e
out="$(install_corpus_bundle "$CID" "$bundle" 2>&1)"
rc=$?
set -e
if [ "$rc" -eq 0 ]; then
    fail "B11: a path-shaped index_name was accepted"
fi
if ! grep -q "index_name must be a non-empty safe index name" <<<"$out"; then
    fail "B11: the malformed index_name did not produce its named error"
fi

# --- B13. Bundle path components cannot traverse --------------------------
# source_id reaches `$home/$source_id.db` and asset names reach
# `staging/$name`; a `../` component must fail closed before any write.
write_bundle_run "$RUN_A"
jq '.source_id = "../../escaped"' "$bundle" > "$bundle.tmp" && mv "$bundle.tmp" "$bundle"
set +e
out="$(install_corpus_bundle "$CID" "$bundle" 2>&1)"
rc=$?
set -e
if [ "$rc" -eq 0 ]; then
    fail "B13: a path-shaped source_id was accepted"
fi
if ! grep -q "source_id must be a single safe path component" <<<"$out"; then
    fail "B13: the traversing source_id did not produce its named error"
fi
if [ -e "$XDG_DATA_HOME/zed-kask/agents/escaped.db" ]; then
    fail "B13: a traversing source_id wrote outside the corpus home"
fi

write_bundle_run "$RUN_A"
rm -f "$db"
rm -rf "$staging"
jq '.assets[0].name = "../../../escaped-asset"' "$bundle" > "$bundle.tmp" && mv "$bundle.tmp" "$bundle"
set +e
out="$(install_corpus_bundle "$CID" "$bundle" 2>&1)"
rc=$?
set -e
if [ "$rc" -eq 0 ]; then
    fail "B13: a path-shaped asset name was accepted"
fi
if ! grep -q "asset name '../../../escaped-asset' must be a single safe path component" <<<"$out"; then
    fail "B13: the traversing asset name did not produce its named error"
fi
if [ -e "$XDG_DATA_HOME/zed-kask/agents/escaped-asset" ]; then
    fail "B13: a traversing asset name wrote outside the staging directory"
fi

set +e
out="$(install_corpus_bundle "../.." "$bundle" 2>&1)"
rc=$?
set -e
if [ "$rc" -eq 0 ]; then
    fail "B13: a path-shaped corpus id was accepted"
fi
if ! grep -q "corpus id must be a single safe path component" <<<"$out"; then
    fail "B13: the traversing corpus id did not produce its named error"
fi

# A line-oriented validator would accept a traversal hidden on a second
# line, so B13 also pins the whole-string matcher.
multiline_id="$(printf 'x\n/../../../../escaped-corpus')"
set +e
out="$(install_corpus_bundle "$multiline_id" "$bundle" 2>&1)"
rc=$?
set -e
if [ "$rc" -eq 0 ]; then
    fail "B13: a multi-line corpus id was accepted"
fi
if ! grep -q "corpus id must be a single safe path component" <<<"$out"; then
    fail "B13: the multi-line corpus id did not produce its named error"
fi

write_bundle_run "$RUN_A"
rm -f "$db"
rm -rf "$staging"
multiline_name="$(printf 'x\n../../../escaped-asset')"
jq --arg name "$multiline_name" '.assets[0].name = $name' "$bundle" > "$bundle.tmp" && mv "$bundle.tmp" "$bundle"
set +e
out="$(install_corpus_bundle "$CID" "$bundle" 2>&1)"
rc=$?
set -e
if [ "$rc" -eq 0 ]; then
    fail "B13: a multi-line asset name was accepted"
fi
if ! grep -q "must be a single safe path component" <<<"$out"; then
    fail "B13: the multi-line asset name did not produce its named error"
fi

write_bundle_run "$RUN_A"
rm -f "$db"
rm -rf "$staging"
jq '.assets[0].name = ""' "$bundle" > "$bundle.tmp" && mv "$bundle.tmp" "$bundle"
set +e
out="$(install_corpus_bundle "$CID" "$bundle" 2>&1)"
rc=$?
set -e
if [ "$rc" -eq 0 ]; then
    fail "B13: an empty asset name was accepted"
fi
if ! grep -q "asset name '<empty>' must be a single safe path component" <<<"$out"; then
    fail "B13: the empty asset name did not produce its named error"
fi

# --- B12. HKASK_DATA_DIR is the install target, matching the runtime -------
# resolve_data_dir (hkask_types::agent_paths): absolute HKASK_DATA_DIR wins;
# a relative value is misconfig and falls through to XDG/HOME.
custom_data="$sandbox/custom-data"
export HKASK_DATA_DIR="$custom_data"
resolved="$(kask_data_dir)"
if [ "$resolved" != "$custom_data" ]; then
    fail "B12: kask_data_dir did not honor an absolute HKASK_DATA_DIR ($resolved)"
fi
write_bundle_run "$RUN_A"
rm -rf "$staging"
set +e
out="$(install_corpus_bundle "$CID" "$bundle" 2>&1)"
rc=$?
set -e
if [ "$rc" -ne 0 ]; then
    fail "B12 custom-data-dir install: rc=$rc"
    printf '%s\n' "$out" | tail -5 >&2
fi
custom_db="$custom_data/agents/curator/$CID/$SID.db"
custom_manifest="$custom_data/agents/curator/federated-sources.json"
if [ ! -s "$custom_db" ]; then
    fail "B12: database not materialized under HKASK_DATA_DIR"
fi
if [ ! -f "$custom_manifest" ]; then
    fail "B12: registration manifest not written under HKASK_DATA_DIR"
fi
if [ -f "$custom_manifest" ] \
    && [ "$(jq -r --arg id "$SID" '.sources[] | select(.id == $id) | .index_name' "$custom_manifest")" != "fine" ]; then
    fail "B12: custom-dir registration did not carry the bundle index_name"
fi
export HKASK_DATA_DIR="relative-dir"
resolved="$(kask_data_dir)"
if [ "$resolved" != "$XDG_DATA_HOME/zed-kask" ]; then
    fail "B12: a relative HKASK_DATA_DIR did not fall through to XDG ($resolved)"
fi
unset HKASK_DATA_DIR

if [ "$errors" -gt 0 ]; then
    echo "REGRESSION: $errors install-best-practice violation(s) detected." >&2
    exit 1
fi

echo "PASS: install/build scripts conform (static + behavioral corpus suite)."
