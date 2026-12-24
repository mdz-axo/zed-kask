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
#      fallback, malformed-tag refusal, generation/schema validation, publisher
#      locking, and failure-atomic JSON publication.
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
#     (documented deviations such as status capture or a sampler surviving bad samples), or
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
    if ! grep -q 'GIT_BOUND_ARGS.*clone --depth 1 --branch "v${HKASK_VERSION}"' "$wrapper"; then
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
# script/install.sh is the optional public bootstrap; minimal/fixture repos
# may omit it. Scan every file that exists rather than letting awk emit a
# missing-file error, and let the SSH check below distinguish the required
# shared library from the optional wrapper.
install_scan_files=("$IBP_SCRIPTS_DIR/install.sh" "$IBP_SCRIPTS_DIR/install-common.sh")
if [ -f "$wrapper" ]; then
    install_scan_files+=("$wrapper")
fi

install_curl_lines() {
    awk '
        /^[[:space:]]*cat <</ && /EOF/ { in_help = 1; next }
        in_help { if ($0 ~ /^EOF[[:space:]]*$/) in_help = 0; next }
        /^[[:space:]]*curl / { print FILENAME ":" FNR ":" $0 }
    ' "${install_scan_files[@]}"
}
while IFS= read -r hit; do
    case "$hit" in
        *CURL_BOUND_ARGS*) ;;
        *) fail "install path has an unbounded curl (missing CURL_BOUND_ARGS): $hit" ;;
    esac
done < <(install_curl_lines)

# A6c-2. The wget fallbacks carry connect/read/retry bounds, and every git
# clone carries HTTP connect/low-speed limits. A missing bound is a regression
# even though curl is the primary path. Quiet wget also hides the diagnostic
# operators need when an install fails.
# The call-site scans above prove the variables are used. Pin their effective
# definitions too: an empty or weakened array would otherwise pass the gate
# while removing the transfer bound.
bound_definition_files=("$IBP_SCRIPTS_DIR/install-common.sh")
if [ -f "$wrapper" ]; then
    bound_definition_files+=("$wrapper")
fi
require_literal() {
    local file="$1" literal="$2" description="$3"
    if ! grep -Fqx -- "$literal" "$file"; then
        fail "$description is missing or weakened in $file"
    fi
}
for file in "${bound_definition_files[@]}"; do
    require_literal "$file" \
        'CURL_BOUND_ARGS=(--connect-timeout 20 --speed-time 60 --speed-limit 1024)' \
        "bounded curl definition"
    require_literal "$file" \
        'WGET_BOUND_ARGS=(--dns-timeout=20 --connect-timeout=20 --read-timeout=60 --tries=3 --waitretry=2)' \
        "bounded wget definition"
    require_literal "$file" \
        'GIT_BOUND_ARGS=(-c http.connectTimeout=20 -c http.lowSpeedLimit=1024 -c http.lowSpeedTime=60)' \
        "bounded git clone definition"
    require_literal "$file" \
        'export GIT_SSH_COMMAND="${GIT_SSH_COMMAND:-ssh} -o ConnectTimeout=20 -o ServerAliveInterval=20 -o ServerAliveCountMax=3"' \
        "unbounded SSH clone (GIT_SSH_COMMAND bounds)"
done

install_wget_lines() {
    awk '
        /^[[:space:]]*wget / { print FILENAME ":" FNR ":" $0 }
    ' "${install_scan_files[@]}"
}
while IFS= read -r hit; do
    case "$hit" in
        *WGET_BOUND_ARGS*) ;;
        *) fail "install path has an unbounded wget (missing WGET_BOUND_ARGS): $hit" ;;
    esac
    case "$hit" in
        *[[:space:]]-q*|*--quiet*) fail "install path has a quiet wget (failure hidden): $hit" ;;
    esac
done < <(install_wget_lines)

install_git_clone_lines() {
    awk '
        /^[[:space:]]*#/ { next }
        /git .* clone/ { print FILENAME ":" FNR ":" $0 }
    ' "${install_scan_files[@]}"
}
while IFS= read -r hit; do
    case "$hit" in
        *GIT_BOUND_ARGS*) ;;
        *) fail "install path has an unbounded git clone (missing GIT_BOUND_ARGS): $hit" ;;
    esac
done < <(install_git_clone_lines)

# SSH clones get connect and dead-peer keepalive limits where the shared
# installer environment is defined. The exact definition is pinned above;
# install-common.sh is required and the bootstrap is optional (A4b).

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
# shellcheck source=ardia-runtime.sh
source "$IBP_SCRIPTS_DIR/ardia-runtime.sh"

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

# --- B14. Corpus writes refuse upstream-Zed roots before mkdir ---------------
write_bundle_run "$RUN_A"
zed_data="$XDG_DATA_HOME/zed"
mkdir -p "$zed_data"
printf 'keep\n' > "$zed_data/sentinel"
export HKASK_DATA_DIR="$zed_data"
set +e
out="$(install_corpus_bundle "$CID" "$bundle" 2>&1)"
rc=$?
set -e
unset HKASK_DATA_DIR
if [ "$rc" -eq 0 ]; then
    fail "B14: corpus install succeeded beneath an upstream-Zed data root"
fi
if [ -d "$zed_data/agents" ]; then
    fail "B14: corpus install created directories beneath an upstream-Zed data root"
fi
if [ ! -f "$zed_data/sentinel" ]; then
    fail "B14: corpus refusal disturbed the upstream-Zed sentinel"
fi

# A complete generation must not bypass the root guard through the skip path.
complete_data="$sandbox/complete-data"
rm -rf "$complete_data"
export HKASK_DATA_DIR="$complete_data"
write_bundle_run "$RUN_A"
set +e
out="$(install_corpus_bundle "$CID" "$bundle" 2>&1)"
rc=$?
set -e
if [ "$rc" -ne 0 ]; then
    fail "B14: complete-generation fixture setup failed: $out"
fi
cp -a "$complete_data/." "$zed_data/"
export HKASK_DATA_DIR="$zed_data"
set +e
out="$(install_corpus_bundle "$CID" "$bundle" 2>&1)"
rc=$?
set -e
unset HKASK_DATA_DIR
if [ "$rc" -eq 0 ]; then
    fail "B14: complete-generation skip bypassed the upstream-Zed root guard"
fi

# --- B15. Same-run retry repairs partial metadata before skipping ------------
write_bundle_run "$RUN_A"
registration="$XDG_DATA_HOME/zed-kask/agents/curator/federated-sources.json"
mkdir -p "$corpus_home" "$(dirname "$registration")"
cp "$sandbox/expected.db" "$db"
rm -f "$corpus_home/run-identity.json" \
    "$corpus_home/representations-manifest.json" \
    "$corpus_home/bundle.json" "$corpus_home/receipt.json"
rm -rf "$staging"
jq -n --arg id "$SID" --arg db "$db" \
    --arg identity "$corpus_home/run-identity.json" \
    --arg representations "$corpus_home/representations-manifest.json" \
    --arg bundle "$corpus_home/bundle.json" \
    --arg receipt "$corpus_home/receipt.json" \
    '{schema_version: 1, sources: [{
        id: $id,
        display_name: "IBP fixture",
        database_path: $db,
        run_identity_path: $identity,
        representations_manifest_path: $representations,
        index_name: "fine",
        materialized_provenance: {
            bundle_manifest_path: $bundle,
            receipt_path: $receipt
        }
    }]}' > "$registration"
cp_fail_dest="$corpus_home/representations-manifest.json"
# shellcheck disable=SC2329
cp() {
    if [ "$2" = "$cp_fail_dest" ]; then
        echo "injected representations copy failure" >&2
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
    fail "B15: injected metadata failure did not fail the first install"
fi
if [ ! -f "$corpus_home/run-identity.json" ]; then
    fail "B15: first install did not reach the identity-copy precondition"
fi
rm -f "$corpus_home/representations-manifest.json"
set +e
out="$(install_corpus_bundle "$CID" "$bundle" 2>&1)"
rc=$?
set -e
if [ "$rc" -eq 0 ] && [ ! -f "$corpus_home/representations-manifest.json" ]; then
    fail "B15: same-run retry returned success while required metadata was missing"
fi
if [ "$rc" -ne 0 ]; then
    fail "B15: same-run retry did not repair the partial registration: $out"
fi
if [ ! -f "$corpus_home/representations-manifest.json" ]; then
    fail "B15: same-run retry left representations-manifest.json missing"
fi
set +e
out="$(install_corpus_bundle "$CID" "$bundle" 2>&1)"
rc=$?
set -e
if [ "$rc" -ne 0 ]; then
    fail "B15: complete-generation install failed: $out"
fi
if ! grep -q "already up to date" <<<"$out"; then
    fail "B15: complete generation did not take the idempotent skip"
fi
if ! jq -e 'keys == ["asset_sha256", "database_path", "schema_version"]' \
    "$corpus_home/receipt.json" >/dev/null; then
    fail "B15: materialization receipt schema gained incompatible fields"
fi
if [ ! -f "$corpus_home/generation-commit.json" ]; then
    fail "B15: generation commit marker was not written"
fi

# Unsupported or extended commit schemas must not certify an idempotent skip.
for mutation in schema extra; do
    case "$mutation" in
        schema) jq '.schema_version = 2' "$corpus_home/generation-commit.json" > "$corpus_home/generation-commit.json.tmp" ;;
        extra) jq '.unexpected = true' "$corpus_home/generation-commit.json" > "$corpus_home/generation-commit.json.tmp" ;;
    esac
    mv "$corpus_home/generation-commit.json.tmp" "$corpus_home/generation-commit.json"
    set +e
    out="$(install_corpus_bundle "$CID" "$bundle" 2>&1)"
    rc=$?
    set -e
    if [ "$rc" -ne 0 ]; then
        fail "B15: $mutation commit-schema repair failed: $out"
    fi
    if grep -q "already up to date" <<<"$out"; then
        fail "B15: $mutation commit schema certified an idempotent skip"
    fi
    if ! jq -e '(.schema_version == 1) and (keys == ["bundle_sha256", "run_id", "schema_version"])' \
        "$corpus_home/generation-commit.json" >/dev/null; then
        fail "B15: $mutation commit-schema repair did not restore the fixed schema"
    fi
done

# Receipt schema types must match Serde, not merely render as the same text.
jq '.schema_version = "1"' "$corpus_home/receipt.json" > "$corpus_home/receipt.json.tmp"
mv "$corpus_home/receipt.json.tmp" "$corpus_home/receipt.json"
set +e
out="$(install_corpus_bundle "$CID" "$bundle" 2>&1)"
rc=$?
set -e
if [ "$rc" -ne 0 ]; then
    fail "B15: string receipt-schema repair failed: $out"
fi
if grep -q "already up to date" <<<"$out"; then
    fail "B15: string receipt schema certified an idempotent skip"
fi
if ! jq -e '(.schema_version | type) == "number" and .schema_version == 1' \
    "$corpus_home/receipt.json" >/dev/null; then
    fail "B15: string receipt-schema repair did not restore a numeric schema"
fi

# Floating-point and exponent tokens are not Serde u32 schema versions.
for schema_token in 1.0 1e0; do
    jq '.schema_version = 1' "$corpus_home/receipt.json" > "$corpus_home/receipt.json.tmp"
    mv "$corpus_home/receipt.json.tmp" "$corpus_home/receipt.json"
    sed "s/\"schema_version\": 1,/\"schema_version\": $schema_token,/" \
        "$corpus_home/receipt.json" > "$corpus_home/receipt.json.tmp"
    if cmp -s "$corpus_home/receipt.json" "$corpus_home/receipt.json.tmp"; then
        fail "B15: $schema_token receipt fixture did not mutate the schema token"
    fi
    mv "$corpus_home/receipt.json.tmp" "$corpus_home/receipt.json"
    set +e
    out="$(install_corpus_bundle "$CID" "$bundle" 2>&1)"
    rc=$?
    set -e
    if [ "$rc" -ne 0 ]; then
        fail "B15: $schema_token receipt-schema repair failed: $out"
    fi
    if grep -q "already up to date" <<<"$out"; then
        fail "B15: $schema_token receipt schema certified an idempotent skip"
    fi
    if ! grep -qF '"schema_version": 1,' "$corpus_home/receipt.json"; then
        fail "B15: $schema_token receipt-schema repair did not restore an integer token"
    fi
done

# A matching commit record must not hide stale or partial metadata.
printf 'partial' > "$corpus_home/representations-manifest.json"
set +e
out="$(install_corpus_bundle "$CID" "$bundle" 2>&1)"
rc=$?
set -e
if [ "$rc" -ne 0 ]; then
    fail "B15: stale-metadata repair failed: $out"
fi
if ! cmp -s "$corpus_home/representations-manifest.json" \
    "$(release_dir_for "$RUN_A")/representations-manifest.json"; then
    fail "B15: stale metadata was accepted without repair"
fi

# A failed repair invalidates the previous commit before any live write.
printf 'partial-again' > "$corpus_home/representations-manifest.json"
cp_fail_dest="$corpus_home/representations-manifest.json"
# shellcheck disable=SC2329
cp() {
    if [ "$2" = "$cp_fail_dest" ]; then
        echo "injected repair failure" >&2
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
    fail "B15: injected repair failure returned success"
fi
if [ -f "$corpus_home/generation-commit.json" ]; then
    fail "B15: failed repair left the previous generation commit valid"
fi
set +e
out="$(install_corpus_bundle "$CID" "$bundle" 2>&1)"
rc=$?
set -e
if [ "$rc" -ne 0 ]; then
    fail "B15: recovery after invalidated commit failed: $out"
fi
if [ ! -f "$corpus_home/generation-commit.json" ]; then
    fail "B15: recovery did not write a fresh generation commit"
fi

# --- B16. Registration is verified before publication and final reporting ----
registration_block="$(awk '/local manifest_tmp/{f=1} f{print} f&&/rm -rf "\$staging"/{exit}' \
    "$IBP_SCRIPTS_DIR/install-common.sh")"
invariant_line="$(printf '%s\n' "$registration_block" | grep -n 'jq -e --arg id' | cut -d: -f1)"
publish_line="$(printf '%s\n' "$registration_block" | grep -n 'mv -T "\$manifest_tmp" "\$manifest"' | cut -d: -f1 || true)"
if [ -z "$invariant_line" ] || [ -z "$publish_line" ] || [ "$invariant_line" -gt "$publish_line" ]; then
    fail "B16: registration invariant does not precede publication"
fi
verify_block="$(awk '/# Corpus registrations/{f=1} f{print} f&&/# Check symlink/{exit}' \
    "$IBP_SCRIPTS_DIR/install.sh")"
if ! grep -q 'corpus_generation_current' <<<"$verify_block"; then
    fail "B16: final verification does not share the complete generation predicate"
fi
if ! grep -q 'corpus_bundle_database_digest' <<<"$verify_block"; then
    fail "B16: final verification does not validate the bundle database digest"
fi
if ! grep -qF 'if [ "$corpus_status" != "ok" ]' <<<"$verify_block"; then
    fail "B16: failed or skipped corpus stages can still report installed generations"
fi
if ! grep -qF 'verify_installation "$corpus_status"' "$IBP_SCRIPTS_DIR/install.sh"; then
    fail "B16: main does not pass corpus stage status into final verification"
fi

# Execute the real verification block with only its external helpers stubbed.
verify_source="$sandbox/verify-source"
mkdir -p "$verify_source/$CORPUS_REGISTRY_RELATIVE/fixture"
printf '{"source_id":"verify-source"}\n' \
    > "$verify_source/$CORPUS_REGISTRY_RELATIVE/fixture/bundle.json"
run_verify_corpus_probe() {
    # eval reads corpus_status through Bash dynamic scope, not a static reference.
    # shellcheck disable=SC2034
    local corpus_status="$1" generation_result="$2" find_result="${3:-0}" sort_result="${4:-0}"
    local digest_output="${5-0000000000000000000000000000000000000000000000000000000000000000}"
    local HKASK_SOURCE_DIR="$verify_source"
    log() { printf '%s\n' "$1"; }
    corpus_registered_field() {
        printf 'registered\n' >> "$sandbox/verify-helper-called"
        printf '%s\n' "$sandbox/verify.db"
    }
    corpus_bundle_database_digest() {
        printf 'digest\n' >> "$sandbox/verify-helper-called"
        printf '%s\n' "$digest_output"
        return 0
    }
    corpus_generation_current() {
        printf 'generation\n' >> "$sandbox/verify-helper-called"
        return "$generation_result"
    }
    find() {
        if [ "$find_result" -ne 0 ]; then
            printf 'injected registry enumeration failure\n' >&2
            return "$find_result"
        fi
        command find "$@"
    }
    sort() {
        if [ "$sort_result" -ne 0 ]; then
            printf 'injected registry sort failure\n' >&2
            return "$sort_result"
        fi
        command sort "$@"
    }
    eval "$verify_block"
}
rm -f "$sandbox/verify-helper-called"
out="$(run_verify_corpus_probe failed 0)"
if ! grep -q "\[skipped\].*corpus stage failed" <<<"$out" \
    || grep -q "\[installed\]" <<<"$out" \
    || [ -f "$sandbox/verify-helper-called" ]; then
    fail "B16: failed stage executed or reported a corpus generation as installed: $out"
fi
rm -f "$sandbox/verify-helper-called"
out="$(run_verify_corpus_probe ok 0)"
if ! grep -q "\[installed\] Corpus registration: verify-source" <<<"$out"; then
    fail "B16: current generation was not reported as installed: $out"
fi
rm -f "$sandbox/verify-helper-called"
out="$(run_verify_corpus_probe ok 0 0 0 "")"
if ! grep -q "\[skipped\].*no whole-database digest" <<<"$out" \
    || grep -q "\[installed\]" <<<"$out"; then
    fail "B16: legacy multi-part generation was reported as runtime-admissible: $out"
fi
rm -f "$sandbox/verify-helper-called"
out="$(run_verify_corpus_probe ok 2)"
if ! grep -q "\[skipped\] Corpus registration could not be evaluated: verify-source" <<<"$out" \
    || grep -q "\[installed\]" <<<"$out"; then
    fail "B16: generation evaluation error was not reported distinctly: $out"
fi
rm -f "$sandbox/verify-helper-called"
set +e
out="$(run_verify_corpus_probe ok 0 1)"
rc=$?
set -e
if ! grep -q "\[skipped\] Corpus bundle enumeration failed" <<<"$out" \
    || grep -q "\[installed\]" <<<"$out"; then
    fail "B16: registry enumeration failure was not reported: $out"
fi
rm -f "$sandbox/verify-helper-called"
set +e
out="$(run_verify_corpus_probe ok 0 0 1)"
rc=$?
set -e
if ! grep -q "\[skipped\] Corpus bundle sort failed" <<<"$out" \
    || grep -q "\[installed\]" <<<"$out"; then
    fail "B16: registry sort failure was not reported distinctly: $out"
fi

# --- B17. Corpus publishers honor the manifest lock ---------------------------
write_bundle_run "$RUN_A"
rm -rf "$corpus_home" "$registration"
lock_ready="$sandbox/lock-ready"
bash -c 'exec 9>"$1"; flock -x 9; printf "ready\n" > "$2"; sleep 30' \
    _ "${registration}.lock" "$lock_ready" &
lock_holder=$!
for _ in $(seq 100); do
    [ -f "$lock_ready" ] && break
    sleep 0.05
done
if [ ! -f "$lock_ready" ]; then
    kill "$lock_holder" 2>/dev/null || true
    wait "$lock_holder" 2>/dev/null || true
    fail "B17: lock fixture did not become ready"
fi
install_corpus_bundle "$CID" "$bundle" >"$sandbox/locked-install.log" 2>&1 &
install_pid=$!
sleep 2
lock_ignored=false
install_exited=false
if [ -f "$corpus_home/generation-commit.json" ]; then
    lock_ignored=true
fi
if ! kill -0 "$install_pid" 2>/dev/null; then
    install_exited=true
fi
kill "$lock_holder" 2>/dev/null || true
wait "$lock_holder" 2>/dev/null || true
set +e
wait "$install_pid"
rc=$?
set -e
if [ "$lock_ignored" = true ]; then
    fail "B17: publisher ignored the manifest lock"
fi
if [ "$install_exited" = true ]; then
    fail "B17: publisher exited while the manifest lock was held"
fi
if [ "$rc" -ne 0 ]; then
    fail "B17: locked publisher failed after lock release: $rc"
fi
if [ ! -f "$corpus_home/generation-commit.json" ]; then
    fail "B17: publisher did not commit after lock release"
fi

# A lock path must not follow a symlink or truncate an existing lock file.
lock_file="${registration}.lock"
lock_sentinel="$sandbox/lock-sentinel"
printf 'keep-lock-sentinel\n' > "$lock_sentinel"
rm -f "$lock_file"
ln -s "$lock_sentinel" "$lock_file"
set +e
out="$(install_corpus_bundle "$CID" "$bundle" 2>&1)"
rc=$?
set -e
if [ "$rc" -eq 0 ]; then
    fail "B17: symlinked corpus lock was accepted"
fi
if [ "$(cat "$lock_sentinel")" != "keep-lock-sentinel" ]; then
    fail "B17: symlinked corpus lock truncated its target"
fi
if ! grep -q "lock file must not be a symlink" <<<"$out"; then
    fail "B17: symlinked corpus lock refusal was not surfaced"
fi
rm -f "$lock_file"

printf 'preserve-lock-contents\n' > "$lock_file"
set +e
out="$(install_corpus_bundle "$CID" "$bundle" 2>&1)"
rc=$?
set -e
if [ "$rc" -ne 0 ]; then
    fail "B17: regular corpus lock prevented an idempotent skip: $out"
fi
if [ "$(cat "$lock_file")" != "preserve-lock-contents" ]; then
    fail "B17: opening the regular corpus lock truncated its contents"
fi

rm -f "$lock_file"
mkdir "$lock_file"
set +e
out="$(install_corpus_bundle "$CID" "$bundle" 2>&1)"
rc=$?
set -e
if [ "$rc" -eq 0 ]; then
    fail "B17: non-regular corpus lock was accepted"
fi
if ! grep -q "lock file is not a regular file" <<<"$out"; then
    fail "B17: non-regular corpus lock refusal was not surfaced"
fi
rmdir "$lock_file"

# --- B18. Legacy single-part database corruption cannot be skipped -----------
write_bundle_run "$RUN_A"
single_bundle="$sandbox/single-bundle.json"
jq 'del(.assets[1])' "$bundle" > "$single_bundle"
rm -rf "$corpus_home" "$registration"
set +e
out="$(install_corpus_bundle "$CID" "$single_bundle" 2>&1)"
rc=$?
set -e
if [ "$rc" -ne 0 ]; then
    fail "B18: legacy single-part fixture setup failed: $out"
fi
printf 'corrupt' > "$db"
set +e
out="$(install_corpus_bundle "$CID" "$single_bundle" 2>&1)"
rc=$?
set -e
if [ "$rc" -ne 0 ]; then
    fail "B18: legacy single-part repair failed: $out"
fi
if ! cmp -s "$db" "$part0"; then
    fail "B18: corrupted legacy single-part database was not repaired"
fi

# A legacy single part uses the runtime's source-prefix rule, not a numeric-
# suffix-only rule; corruption must still force repair rather than a skip.
write_bundle_run "$RUN_A"
jq --arg source "$SID" 'del(.assets[1]) | .assets[0].name = ($source + ".db.part-alpha")' \
    "$bundle" > "$single_bundle"
alpha_part="$(release_dir_for "$RUN_A")/$SID.db.part-alpha"
cp "$part0" "$alpha_part"
rm -rf "$corpus_home" "$registration"
rm -f "${registration}.lock"
set +e
out="$(install_corpus_bundle "$CID" "$single_bundle" 2>&1)"
rc=$?
set -e
if [ "$rc" -ne 0 ]; then
    fail "B18b: nonnumeric legacy-part fixture setup failed: $out"
fi
printf 'corrupt' > "$db"
set +e
out="$(install_corpus_bundle "$CID" "$single_bundle" 2>&1)"
rc=$?
set -e
if [ "$rc" -ne 0 ]; then
    fail "B18b: nonnumeric legacy-part repair failed: $out"
fi
if grep -q "already up to date" <<<"$out"; then
    fail "B18b: corrupted nonnumeric legacy part was skipped"
fi
if ! cmp -s "$db" "$part0"; then
    fail "B18b: corrupted nonnumeric legacy part was not repaired"
fi

# --- B19. Present-but-malformed database digests fail before publication ----
write_bundle_run "$RUN_A"
for malformed_json in '""' 'false' '"short"'; do
    invalid_bundle="$sandbox/invalid-digest-bundle.json"
    jq --argjson digest "$malformed_json" '.database_sha256 = $digest' \
        "$bundle" > "$invalid_bundle"
    rm -rf "$corpus_home" "$registration"
    rm -f "${registration}.lock"
    set +e
    out="$(install_corpus_bundle "$CID" "$invalid_bundle" 2>&1)"
    rc=$?
    set -e
    if [ "$rc" -eq 0 ]; then
        fail "B19: malformed database_sha256 $malformed_json was accepted"
    fi
    if [ -e "$db" ] || [ -f "$corpus_home/generation-commit.json" ]; then
        fail "B19: malformed database_sha256 $malformed_json reached publication"
    fi
    if ! grep -q "database_sha256" <<<"$out"; then
        fail "B19: malformed database_sha256 $malformed_json did not produce its named error"
    fi
done

# Absent and explicit-null digests retain the documented legacy behavior.
null_bundle="$sandbox/null-digest-bundle.json"
jq '.database_sha256 = null' "$bundle" > "$null_bundle"
rm -rf "$corpus_home" "$registration"
rm -f "${registration}.lock"
set +e
out="$(install_corpus_bundle "$CID" "$null_bundle" 2>&1)"
rc=$?
set -e
if [ "$rc" -ne 0 ]; then
    fail "B19: explicit-null legacy database digest was rejected: $out"
fi

# --- B20. Uppercase hex pins remain valid without changing receipt case -----
write_bundle_run "$RUN_A"
jq 'del(.assets[1])' "$bundle" > "$single_bundle"
uppercase_digest=$(sha256sum "$part0")
uppercase_digest="${uppercase_digest%% *}"
uppercase_digest=$(printf '%s' "$uppercase_digest" | tr 'a-f' 'A-F')
upper_bundle="$sandbox/uppercase-bundle.json"
jq --arg digest "$uppercase_digest" \
    '.database_sha256 = $digest | .assets[0].sha256 = $digest' \
    "$single_bundle" > "$upper_bundle"
rm -rf "$corpus_home" "$registration"
rm -f "${registration}.lock"
set +e
out="$(install_corpus_bundle "$CID" "$upper_bundle" 2>&1)"
rc=$?
set -e
if [ "$rc" -ne 0 ]; then
    fail "B20: uppercase digest pins were rejected: $out"
fi
set +e
out="$(install_corpus_bundle "$CID" "$upper_bundle" 2>&1)"
rc=$?
set -e
if [ "$rc" -ne 0 ] || ! grep -q "already up to date" <<<"$out"; then
    fail "B20: uppercase generation did not take the idempotent skip: $out"
fi
if [ "$(jq -r '.assets[0].sha256' "$upper_bundle")" != "$(jq -r '.asset_sha256[0]' "$corpus_home/receipt.json")" ]; then
    fail "B20: receipt asset hash case changed relative to the bundle"
fi

# --- B21. Corpus lock waits are bounded and retryable -------------------------
write_bundle_run "$RUN_A"
rm -rf "$corpus_home" "$registration"
rm -f "${registration}.lock"
set +e
out="$(install_corpus_bundle "$CID" "$bundle" 2>&1)"
rc=$?
set -e
if [ "$rc" -ne 0 ]; then
    fail "B21: lock-timeout fixture setup failed: $out"
fi
lock_file="${registration}.lock"
lock_ready="$sandbox/timeout-lock-ready"
rm -f "$lock_ready"
bash -c 'exec 9>>"$1"; flock -x 9; printf "ready\n" > "$2"; sleep 10' \
    _ "$lock_file" "$lock_ready" &
lock_holder=$!
for _ in $(seq 100); do
    [ -f "$lock_ready" ] && break
    sleep 0.05
done
if [ ! -f "$lock_ready" ]; then
    kill "$lock_holder" 2>/dev/null || true
    wait "$lock_holder" 2>/dev/null || true
    fail "B21: timeout lock fixture did not become ready"
fi
export HKASK_CORPUS_LOCK_TIMEOUT=1
set +e
out="$(install_corpus_bundle "$CID" "$bundle" 2>&1)"
rc=$?
set -e
unset HKASK_CORPUS_LOCK_TIMEOUT
kill "$lock_holder" 2>/dev/null || true
wait "$lock_holder" 2>/dev/null || true
if [ "$rc" -eq 0 ]; then
    fail "B21: publisher ignored the lock timeout"
fi
if ! grep -q "within 1s" <<<"$out"; then
    fail "B21: lock timeout did not produce its named error: $out"
fi
export HKASK_CORPUS_LOCK_TIMEOUT=5
set +e
out="$(install_corpus_bundle "$CID" "$bundle" 2>&1)"
rc=$?
set -e
unset HKASK_CORPUS_LOCK_TIMEOUT
if [ "$rc" -ne 0 ]; then
    fail "B21: publisher did not succeed after lock release: $out"
fi
export HKASK_CORPUS_LOCK_TIMEOUT=invalid
set +e
out="$(install_corpus_bundle "$CID" "$bundle" 2>&1)"
rc=$?
set -e
unset HKASK_CORPUS_LOCK_TIMEOUT
if [ "$rc" -eq 0 ] || ! grep -q "invalid HKASK_CORPUS_LOCK_TIMEOUT 'invalid'" <<<"$out"; then
    fail "B21: malformed lock timeout was not refused by name: $out"
fi

# --- B22. Generation evaluation errors abort before invalidation --------------
commit_before=$(cat "$corpus_home/generation-commit.json")
printf '{' > "$registration"
set +e
out="$(install_corpus_bundle "$CID" "$bundle" 2>&1)"
rc=$?
set -e
if [ "$rc" -eq 0 ]; then
    fail "B22: malformed registration manifest returned success"
fi
if [ ! -f "$corpus_home/generation-commit.json" ] \
    || [ "$(cat "$corpus_home/generation-commit.json")" != "$commit_before" ]; then
    fail "B22: manifest evaluation error invalidated the previous commit"
fi
if ! grep -q "could not be evaluated" <<<"$out" \
    || ! grep -q "federated-sources.json" <<<"$out"; then
    fail "B22: manifest evaluation error did not name its path and outcome: $out"
fi

# An injected read/hash failure is an evaluation error, not a stale generation.
rm -rf "$corpus_home" "$registration"
rm -f "${registration}.lock"
set +e
out="$(install_corpus_bundle "$CID" "$bundle" 2>&1)"
rc=$?
set -e
if [ "$rc" -ne 0 ]; then
    fail "B22: hash-error fixture setup failed: $out"
fi
commit_before=$(cat "$corpus_home/generation-commit.json")
hash_fail_path="$corpus_home/run-identity.json"
# shellcheck disable=SC2329
sha256sum() {
    if [ "${1:-}" = "$hash_fail_path" ]; then
        echo "injected identity hash failure" >&2
        return 1
    fi
    command sha256sum "$@"
}
set +e
out="$(install_corpus_bundle "$CID" "$bundle" 2>&1)"
rc=$?
set -e
unset -f sha256sum
if [ "$rc" -eq 0 ]; then
    fail "B22: identity hash evaluation error returned success"
fi
if [ ! -f "$corpus_home/generation-commit.json" ] \
    || [ "$(cat "$corpus_home/generation-commit.json")" != "$commit_before" ]; then
    fail "B22: hash evaluation error invalidated the previous commit"
fi
if ! grep -q "could not be evaluated" <<<"$out" \
    || ! grep -q "run-identity.json" <<<"$out"; then
    fail "B22: hash evaluation error did not name its path and outcome: $out"
fi

# --- B23. Registry enumeration failures are distinct from an empty registry ---
# shellcheck disable=SC2329
find() {
    echo "injected registry enumeration failure" >&2
    return 1
}
set +e
out="$(install_corpus_bundles 2>&1)"
rc=$?
set -e
unset -f find
if [ "$rc" -eq 0 ]; then
    fail "B23: registry enumeration failure returned success"
fi
if ! grep -q "could not enumerate corpus bundles" <<<"$out"; then
    fail "B23: registry enumeration failure was not named: $out"
fi

# shellcheck disable=SC2329
sort() {
    echo "injected registry sort failure" >&2
    return 1
}
set +e
out="$(install_corpus_bundles 2>&1)"
rc=$?
set -e
unset -f sort
if [ "$rc" -eq 0 ]; then
    fail "B23: registry sort failure returned success"
fi
if ! grep -q "could not sort corpus bundle enumeration" <<<"$out"; then
    fail "B23: registry sort failure was not named: $out"
fi

source_dir_before="$HKASK_SOURCE_DIR"
HKASK_SOURCE_DIR="$sandbox/empty-source"
mkdir -p "$HKASK_SOURCE_DIR/$CORPUS_REGISTRY_RELATIVE"
set +e
out="$(install_corpus_bundles 2>&1)"
rc=$?
set -e
HKASK_SOURCE_DIR="$source_dir_before"
if [ "$rc" -ne 0 ]; then
    fail "B23: legitimately empty registry was rejected: $out"
fi

# --- B24. A non-regular manifest is refused before publication -----------------
write_bundle_run "$RUN_A"
rm -rf "$corpus_home" "$registration"
rm -f "${registration}.lock"
mkdir -p "$registration"
set +e
out="$(install_corpus_bundle "$CID" "$bundle" 2>&1)"
rc=$?
set -e
if [ "$rc" -eq 0 ]; then
    fail "B24: directory manifest returned success"
fi
if [ ! -d "$registration" ]; then
    fail "B24: directory manifest was replaced"
fi
if [ -e "$corpus_home" ]; then
    fail "B24: directory manifest failure reached live corpus writes"
fi
if [ -n "$(find "$registration" -mindepth 1 -print -quit)" ]; then
    fail "B24: manifest temporary file was published inside the directory"
fi
if grep -q "installed and registered" <<<"$out"; then
    fail "B24: directory manifest produced a success claim: $out"
fi
if ! grep -q "not a regular file" <<<"$out"; then
    fail "B24: directory manifest refusal did not name the file type: $out"
fi
rm -rf "$registration"

# --- B25. Failed JSON publication never strands a partial live artifact ------
for failure_kind in receipt commit; do
    write_bundle_run "$RUN_A"
    rm -rf "$corpus_home" "$registration"
    rm -f "${registration}.lock"
    set +e
    out="$(install_corpus_bundle "$CID" "$bundle" 2>&1)"
    rc=$?
    set -e
    if [ "$rc" -ne 0 ]; then
        fail "B25: $failure_kind fixture setup failed: $out"
    fi
    receipt_before=$(cat "$corpus_home/receipt.json")
    printf 'partial' > "$corpus_home/representations-manifest.json"
    failure_count_file="$sandbox/json-failure-count"
    printf '0\n' > "$failure_count_file"
    # shellcheck disable=SC2329
    jq() {
        local filter="${!#}" count match=false
        if [ "$failure_kind" = "receipt" ] \
            && [[ "$filter" == *'asset_sha256: $bundle[0].assets'* ]]; then
            match=true
        fi
        if [ "$failure_kind" = "commit" ] \
            && [[ "$filter" == *'run_id: $run_id, bundle_sha256: $bundle_sha256'* ]]; then
            match=true
        fi
        if [ "$match" = true ]; then
            count=$(cat "$failure_count_file")
            count=$((count + 1))
            printf '%s\n' "$count" > "$failure_count_file"
            if [ "$count" -eq 2 ]; then
                printf '{"schema_version":'
                return 1
            fi
        fi
        command jq "$@"
    }
    set +e
    out="$(install_corpus_bundle "$CID" "$bundle" 2>&1)"
    rc=$?
    set -e
    unset -f jq
    if [ "$rc" -eq 0 ]; then
        fail "B25: injected $failure_kind write failure returned success"
    fi
    if [ "$failure_kind" = "receipt" ] \
        && [ "$(cat "$corpus_home/receipt.json")" != "$receipt_before" ]; then
        fail "B25: failed receipt write damaged the prior live receipt"
    fi
    if [ "$failure_kind" = "commit" ] && [ -f "$corpus_home/generation-commit.json" ]; then
        fail "B25: failed commit write left a partial live marker"
    fi

    set +e
    out="$(install_corpus_bundle "$CID" "$bundle" 2>&1)"
    rc=$?
    set -e
    if [ "$rc" -ne 0 ]; then
        fail "B25: retry after failed $failure_kind write did not recover: $out"
    fi
    if ! jq -e . "$corpus_home/receipt.json" >/dev/null \
        || ! jq -e . "$corpus_home/generation-commit.json" >/dev/null; then
        fail "B25: retry after failed $failure_kind write left malformed JSON"
    fi
done

# --- B26. An Ardia launcher or standalone CLI does not prove plugin/MCP readiness -------------
(
    set -euo pipefail
    fixture="$sandbox/ardia-mcp-capability"
    rm -rf "$fixture"
    mkdir -p "$fixture/home/.local/bin" "$fixture/data"
    cat > "$fixture/home/.local/bin/ardia" <<'EOF'
#!/bin/sh
exit 97
EOF
    chmod +x "$fixture/home/.local/bin/ardia"
    export HOME="$fixture/home"
    export XDG_DATA_HOME="$fixture/data"
    export PATH="$HOME/.local/bin:$PATH"
    unset ARDIA_CLI_HOME ARDIA_DATA_DIR HKASK_ARDIA_DATA_DIR HKASK_ARDIA_CLI_VERSION HKASK_ARDIA_CLI_SHA256
    # Dynamic scope: verify_external_mcp_servers reads this fixture array.
    # shellcheck disable=SC2034
    MCP_EXTERNAL_SERVERS=(ardia)

    if verify_external_mcp_servers "fixture" >"$fixture/missing.log" 2>&1; then
        fail "B26: launcher without the Command Line plugin passed verification"
        exit 1
    fi
    if ! grep -q 'Command Line plugin' "$fixture/missing.log"; then
        fail "B26: missing-plugin failure did not name the capability gap"
        exit 1
    fi

    # A legacy standalone client cannot satisfy the canonical plugin requirement.
    mkdir -p "$XDG_DATA_HOME/ardia/cli/current/bin"
    cp "$HOME/.local/bin/ardia" "$XDG_DATA_HOME/ardia/cli/current/bin/ardia"
    if verify_external_mcp_servers "fixture" >"$fixture/standalone.log" 2>&1; then
        fail "B26: standalone CLI satisfied canonical plugin verification"
        exit 1
    fi

    # Garbage stages and manually copied programs are not canonical evidence.
    export HKASK_ARDIA_DATA_DIR="$fixture/embedded"
    mkdir -p "$HKASK_ARDIA_DATA_DIR"
    printf 'fixture plugin archive\n' > "$HKASK_ARDIA_DATA_DIR/.zed-kask-cli-plugin.tar.gz"
    if verify_external_mcp_servers "fixture" >"$fixture/garbage.log" 2>&1; then
        fail "B26: garbage stage satisfied canonical artifact verification"
        exit 1
    fi

    rm -f "$HKASK_ARDIA_DATA_DIR/.zed-kask-cli-plugin.tar.gz"
    mkdir -p "$HKASK_ARDIA_DATA_DIR/ProgramsV3/cli/current/bin"
    cp "$HOME/.local/bin/ardia" "$HKASK_ARDIA_DATA_DIR/ProgramsV3/cli/current/bin/ardia"
    if verify_external_mcp_servers "fixture" >"$fixture/program.log" 2>&1; then
        fail "B26: manually copied program satisfied canonical installed-state verification"
        exit 1
    fi

    # A launcher plus a pinned stage is only artifact evidence. The matching
    # default-enable request and canonical current program are distinct states.
    rm -rf "$HKASK_ARDIA_DATA_DIR/ProgramsV3" "$HKASK_ARDIA_DATA_DIR/PluginsV3"
    mkdir -p "$fixture/package/cli/bin" "$fixture/package/cli/dist"
    cat > "$fixture/package/cli/plugin.json" <<'EOF'
{"manifest":3,"id":"cli","name":"Command Line","version":"0.0.1","official":true,"alwaysOn":true,"main":"dist/main.js","capabilities":{"programs":true},"contributes":{"programs":[{"name":"ardia","path":"bin/ardia","claim":true}]}}
EOF
    printf 'export const fixture = true;\n' > "$fixture/package/cli/dist/main.js"
    printf '#!/bin/sh\nexit 0\n' > "$fixture/package/cli/bin/ardia"
    chmod 755 "$fixture/package/cli/bin/ardia"
    (cd "$fixture/package" && tar -czf "$HKASK_ARDIA_DATA_DIR/.zed-kask-cli-plugin.tar.gz" cli)
    export ARDIA_CLI_VERSION=0.0.1
    ARDIA_CLI_SHA256_LINUX_X64=$(sha256sum "$HKASK_ARDIA_DATA_DIR/.zed-kask-cli-plugin.tar.gz" | awk '{print $1}')
    export ARDIA_CLI_SHA256_LINUX_X64
    if verify_external_mcp_servers "fixture" >"$fixture/stage-only.log" 2>&1; then
        fail "B26: a stage without its default-enable request passed verification"
        exit 1
    fi
    if ! grep -Fq 'default-enable request' "$fixture/stage-only.log"; then
        fail "B26: stage-only failure did not name the missing default-enable request"
        exit 1
    fi

    printf '0.0.1\n' > "$HKASK_ARDIA_DATA_DIR/.zed-kask-cli-plugin-enable"
    if ! verify_external_mcp_servers "fixture" >"$fixture/staged.log" 2>&1; then
        fail "B26: pinned stage plus default-enable request was rejected"
        exit 1
    fi
    if ! grep -Fq 'restart the editor' "$fixture/staged.log" \
        || ! grep -Fq 'handshake NOT RUN' "$fixture/staged.log"; then
        fail "B26: staged request did not report restart-pending and an unrun handshake"
        exit 1
    fi

    rm -f "$HKASK_ARDIA_DATA_DIR/.zed-kask-cli-plugin.tar.gz" \
        "$HKASK_ARDIA_DATA_DIR/.zed-kask-cli-plugin-enable"
    mkdir -p "$HKASK_ARDIA_DATA_DIR/PluginsV3" \
        "$HKASK_ARDIA_DATA_DIR/ProgramsV3/cli/0.0.1-fixture/bin"
    jq -n --arg version "$ARDIA_CLI_VERSION" --arg pinned "$ARDIA_CLI_SHA256_LINUX_X64" \
        '{version:1,plugins:{cli:{version:$version,sha256:$pinned,digest:"fixture"}}}' \
        > "$HKASK_ARDIA_DATA_DIR/PluginsV3/official.json"
    cp "$fixture/package/cli/bin/ardia" \
        "$HKASK_ARDIA_DATA_DIR/ProgramsV3/cli/0.0.1-fixture/bin/ardia"
    chmod 755 "$HKASK_ARDIA_DATA_DIR/ProgramsV3/cli/0.0.1-fixture/bin/ardia"
    ln -s "0.0.1-fixture" "$HKASK_ARDIA_DATA_DIR/ProgramsV3/cli/current"
    if ! verify_external_mcp_servers "fixture" >"$fixture/current.log" 2>&1; then
        fail "B26: receipt-backed current program was rejected"
        exit 1
    fi
    if ! grep -Fq 'receipt-backed current program artifact present' "$fixture/current.log" \
        || ! grep -Fq 'handshake NOT RUN' "$fixture/current.log"; then
        fail "B26: canonical current program was presented as a live MCP connection"
        exit 1
    fi
    rm -f "$HKASK_ARDIA_DATA_DIR/PluginsV3/official.json"
    if verify_external_mcp_servers "fixture" >"$fixture/no-receipt.log" 2>&1; then
        fail "B26: an unreceipted current link passed canonical verification"
        exit 1
    fi
)

if [ "$errors" -gt 0 ]; then
    echo "REGRESSION: $errors install-best-practice violation(s) detected." >&2
    exit 1
fi

echo "PASS: install/build scripts conform (static + behavioral corpus suite)."
