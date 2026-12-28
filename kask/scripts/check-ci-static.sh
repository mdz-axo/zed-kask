#!/usr/bin/env bash
# Canonical kask-invariants static gate battery AND local CI guidance runner.
#
# Single source of truth shared between:
#   - CI (.github/workflows/kask-invariants.yml `check` job via `--ci`)
#   - Local pre-flight & diff-aware guidance (`--fast`, `--plan`, `--run-plan`)
#
# Why this exists (2026-12-25 CI error-pattern audit):
#   Keeping 55 static gates inline in kask-invariants.yml meant local sessions
#   had no single command matching CI's check job and no diff-aware guidance for
#   which heavier CI jobs (license-check, kask-tests, panel-tests, zed-check,
#   lean-spec-pins) their edits could redden. As a result, cheap local-catchable
#   failures (duplication ratchet, stale license attribution, compile breaks
#   across kask_bridge/zed) repeatedly reddened 35-65 minute GitHub runs.
#
# Usage:
#   bash kask/scripts/check-ci-static.sh                 # Full CI check battery locally
#   bash kask/scripts/check-ci-static.sh --ci            # Full CI mode (with git fetch + GHA annotations)
#   bash kask/scripts/check-ci-static.sh --fast          # Fast local battery (~25s; skips 90s uninstall + slow corpus shell tests)
#   bash kask/scripts/check-ci-static.sh --plan [BASE]   # Print diff-aware local CI checklist & commands vs BASE
#   bash kask/scripts/check-ci-static.sh --run-plan [BASE] # Run the fast/targeted commands recommended by --plan
#   bash kask/scripts/check-ci-static.sh --list          # Print gate names and commands
#   bash kask/scripts/check-ci-static.sh --help
#
# Test/selftest overrides:
#   CHECK_CI_CHANGED_FILES  newline-separated repo-relative paths for --plan
#   CHECK_CI_GATE_LIST      override tab-separated `tier\tname\tcmd` manifest
#   KASK_GATE_RESULTS       JSONL output path passed through to gate-result.sh
#
# Exit codes: 0 = pass, 1 = one or more gates/checks failed, 2 = usage error.
set -uo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/../.." && pwd)"
cd "$REPO_ROOT" || exit 2

MODE="full"
BASE_REF=""
CI_MODE=0
ALLOW_FETCH=0

usage() {
  cat <<'EOF'
Usage: bash kask/scripts/check-ci-static.sh [OPTIONS]

Modes:
  (default)           Run the full static/hygiene/citation/duplication/installer/corpus gate battery.
  --ci                CI mode: emit GitHub Actions groups/errors and fetch missing scan-base refs.
  --fast              Run the fast local static battery (~25s; skips slow uninstall & corpus shell suites).
  --plan [BASE_REF]   Inspect changed files vs BASE_REF (default: origin/main or HEAD~1) + working tree
                      and print the exact local commands covering every affected kask-invariants.yml job.
  --run-plan [BASE]   Execute the fast/targeted local commands recommended by --plan (non-masking).
  --list              Print the canonical gate manifest (tier, name, command).
  --fetch             Allow git fetch for missing upstream/main or duplication-scan-base pin.
  --help, -h          Show this help.
EOF
}

while [ "$#" -gt 0 ]; do
  case "$1" in
    --ci)
      MODE="full"
      CI_MODE=1
      ALLOW_FETCH=1
      ;;
    --fast)
      MODE="fast"
      ;;
    --full)
      MODE="full"
      ;;
    --fetch)
      ALLOW_FETCH=1
      ;;
    --plan)
      MODE="plan"
      if [ "$#" -ge 2 ] && [[ "$2" != --* ]]; then
        BASE_REF="$2"
        shift
      fi
      ;;
    --run-plan)
      MODE="run-plan"
      if [ "$#" -ge 2 ] && [[ "$2" != --* ]]; then
        BASE_REF="$2"
        shift
      fi
      ;;
    --list)
      MODE="list"
      ;;
    --help|-h)
      usage
      exit 0
      ;;
    *)
      echo "check-ci-static.sh: unknown argument: $1" >&2
      usage >&2
      exit 2
      ;;
  esac
  shift
done

# Actionable local repair guidance keyed by gate name substring.
repair_hint_for() {
  local gate="$1"
  case "$gate" in
    *"Duplication ratchet"*)
      printf '%s' "Deduplicate new clones, or justify and bump baseline: bash kask/scripts/check-duplication-ratchet.sh --refresh"
      ;;
    *"Duplication scan-base pin"*)
      printf '%s' "Refresh kask/scripts/duplication-scan-base.txt to the upstream/main merge-base"
      ;;
    *"Formatting"*)
      printf '%s' "Run cargo fmt over the modified workspace crates, then re-run bash kask/scripts/check-rustfmt.sh"
      ;;
    *"Citation gate — citation drift"*)
      printf '%s' "Run bash kask/scripts/reanchor-doc-citations.sh, inspect diff, and commit re-anchored docs"
      ;;
    *"Citation gate"*)
      printf '%s' "Update broken file:line or doc paths reported above, then re-run the citation gate"
      ;;
    *"Dead-code allows"*)
      printf '%s' "Remove net-new #[allow(dead_code)] or refresh kask/scripts/dead-code-allow-baseline.txt"
      ;;
    *"Test expectation contracts"*)
      printf '%s' "Re-read the expectation contract beside the test and refresh its contract-sha256 after review"
      ;;
    *"Structural traps"*)
      printf '%s' "Replace net-new production .unwrap() with ?/expect/typed error, or justify baseline update"
      ;;
    *"String errors"*)
      printf '%s' "Return a typed error enum (thiserror) instead of Result<_, String> in hkask library code"
      ;;
    *"Zero Python"*)
      printf '%s' "Remove Python files/invocations (binding .rules prohibition: Rust, bash, Jinja2, lisp only)"
      ;;
    *"Unified license verification"*)
      printf '%s' "Run bash script/generate-licenses (or clarify multi-license crates in script/licenses/zed-licenses.toml) and verify via bash kask/scripts/build/license-workflow-step.sh"
      ;;
    *"Supply chain — cargo-deny re-review"*)
      printf '%s' "Re-review overdue advisory ignores in kask/deny.toml and update their re-review YYYY-MM-DD dates"
      ;;
    *"CI actions"*)
      printf '%s' "Pin every uses: reference in .github/workflows/*.yml to a full 40-hex commit SHA"
      ;;
    *"MCP packaging"*|*"MCP registration"*|*"MCP config_env"*)
      printf '%s' "Sync BUILT_IN_MCP_SERVERS (catalog.rs), kask/scripts/build/mcp-servers.txt, tool_surface_pin!, and env allowlists"
      ;;
    *"Installer uninstall"*)
      printf '%s' "Run bash kask/scripts/build/check-uninstall-paths.sh and inspect install-common.sh ownership/uninstall paths"
      ;;
    *)
      printf '%s' "Re-run the failing gate command locally and fix the reported findings before pushing"
      ;;
  esac
}

# Canonical static gate manifest: tier<TAB>display_name<TAB>command
# Tiers:
#   fast — runs in both --fast and --full/--ci (<10s each; total ~25s)
#   slow — runs in --full/--ci (90s uninstall suite, 20s corpus calibration, etc.)
emit_default_gates() {
  cat <<'EOF'
fast	§13.1 — no hKask crate depends on a zed-kask crate	bash kask/scripts/check-hkask-no-zed-deps.sh
fast	Zed isolation — upstream packaging/updater surfaces stay deleted	bash kask/scripts/build/check-zed-isolation.sh
fast	Banned upstream crates — deleted Zed crates stay absent (D124)	bash kask/scripts/check-banned-crates.sh
fast	Installer publication — staged atomic publish	bash kask/scripts/build/check-publish-paths.sh
fast	Ardia installed runtime — matching engine and host	bash kask/scripts/build/check-ardia-runtime.sh
slow	Installer uninstall + jq locality	bash kask/scripts/build/check-uninstall-paths.sh
fast	License workflow — status preservation and target containment	bash kask/scripts/build/check-license-workflow.sh
slow	Build monitor — tree-attributed interval sampling	bash kask/scripts/build/check-build-monitor.sh
fast	Build profile seam — MCP servers build cheap	bash kask/scripts/build/check-build-profile.sh
fast	Lean dependency — pinned toolchain install	bash kask/scripts/build/check-lean-toolchain.sh
fast	Formatting — zed-kask workspace members (vendored Ardia excluded)	bash kask/scripts/check-rustfmt.sh
fast	Citation gate — docs citations	bash kask/scripts/check-docs-citations.sh
fast	Citation gate — citation drift	bash kask/scripts/check-docs-citation-drift.sh
fast	Citation gate — code->docs citations	bash kask/scripts/check-code-docs-citations.sh
fast	Dead-code allows — baseline ratchet	bash kask/scripts/check-no-new-dead-code-allows.sh
fast	Test expectation contracts — freshness	bash kask/scripts/check-test-contract-freshness.sh
fast	String errors — no Result<_, String> in hkask library code	bash kask/scripts/check-string-errors.sh
fast	Zero Python — no interpreter surface under kask/ or workflows	bash kask/scripts/check-no-python.sh
fast	Structural traps — no net-new unwrap() beyond baseline	bash kask/scripts/check-structural-traps.sh
fast	MCP tool-behavior contract tests — Parameters seam coverage	bash kask/scripts/check-mcp-tool-tests.sh
fast	Kanban list views stay compact-by-default (pinned in source)	bash kask/scripts/check-kanban-list-defaults.sh
fast	MCP packaging — installer inventory matches runtime	bash kask/scripts/check-mcp-servers.sh
fast	MCP registration pins — every server carries tool_surface_pin!	bash kask/scripts/check-mcp-registration.sh
fast	MCP config_env delivery — every src/config.rs HKASK_* var is allowlisted in catalog.rs	bash kask/scripts/check-mcp-config-env.sh
fast	Untrusted-content trust labels — research/corpus external-content responses carry content_trust	bash kask/scripts/check-untrusted-content-label.sh
fast	Regulation namespaces — reg.* spans are canonical	bash kask/scripts/check-reg-canonical.sh
fast	Provider profiles — every adopted vendor has a registry profile	bash kask/scripts/check-provider-profiles.sh
fast	Crate hygiene — unsafe gated	bash kask/scripts/check-unsafe-forbid.sh
fast	Crate hygiene — versions in sync	bash kask/scripts/check-version-sync.sh
fast	http_client manifest — serde derive self-declared (D99)	bash kask/scripts/check-http-client-derive.sh
fast	Fork layout — no mod.rs	bash kask/scripts/check-no-mod-rs.sh
fast	GPUI-side timers — no smol::Timer	bash kask/scripts/check-no-smol-timer.sh
fast	Duplication scan-base pin — current with upstream base	bash kask/scripts/check-duplication-pin.sh
fast	Agent image URL policy — https/public-literal + byte cap	bash kask/scripts/check-agent-image-url-policy.sh
fast	No source-shipped DB passphrase	bash kask/scripts/check-no-default-passphrase.sh
fast	Security boundaries — unique P2.9 source seams	bash kask/scripts/check-security-boundaries.sh
fast	Security ratchet — Nostr relay guarded transport (R-01)	bash kask/scripts/check-nostr-relay-connect-guard.sh
fast	Security ratchet — Nostr supported dependency pair (R-02)	bash kask/scripts/check-nostr-dependency-support.sh
fast	Production-readiness ratchet — HTTP client connect/total timeouts and bounded body reads	bash kask/scripts/check-http-client-bounds.sh
fast	Transcript timing bounds — total u128 interpolation (BH-001/R-06)	bash kask/scripts/check-transcript-timing-bounds.sh
fast	Curator prune scope — no full-store MCP prune	bash kask/scripts/check-curator-prune-scope.sh
fast	Memory invariants — single write gate, schema, canonical keys, decay clock	bash kask/scripts/check-memory-invariants.sh
fast	CI actions — every uses: is SHA-pinned	bash kask/scripts/check-actions-pinned.sh
fast	zstd-safe floor — RUSTSEC-2026-0395..0406 stay patched (R6)	bash kask/scripts/check-zstd-safe-version.sh
fast	Supply chain — cargo-deny re-review dates current	bash kask/scripts/check-deny-review-freshness.sh
fast	Duplication ratchet — no net-new clone clusters beyond baseline	bash kask/scripts/check-duplication-ratchet.sh
slow	Installer best practices — shellcheck, corpus stage, registry	bash kask/scripts/build/check-install-best-practices.sh
slow	Corpus regression — chunk retrieval calibration	bash kask/scripts/test-calibrate-chunk-retrieval.sh
fast	Corpus regression — host tool-call timeout/reap	bash kask/scripts/test-call-corpus-tool-via-host.sh
fast	Corpus regression — chunk retrieval evaluation	bash kask/scripts/test-evaluate-chunk-retrieval.sh
fast	Corpus regression — calibration-run inspection	bash kask/scripts/test-inspect-chunk-calibration-run.sh
fast	Corpus regression — classification queue lifecycle	bash kask/scripts/test-run-corpus-classification-queue.sh
fast	Corpus regression — conversion queue lifecycle	bash kask/scripts/test-run-corpus-conversion-queue.sh
fast	Corpus regression — position-diverse selection	bash kask/scripts/audit/test-select-position-diverse-chunks.sh
fast	Corpus regression — zk-ref license gate	bash kask/scripts/audit/test-zk-ref-license-gate.sh
fast	Skill corpus regression — cross-namespace callsite audit	bash kask/scripts/audit/skill-corpus-callsite-audit-selftest.sh
EOF
}

load_gates() {
  if [ -n "${CHECK_CI_GATE_LIST:-}" ]; then
    printf '%s\n' "$CHECK_CI_GATE_LIST"
  else
    emit_default_gates
  fi
}

if [ "$MODE" = "list" ]; then
  load_gates
  exit 0
fi

failed_gates=()

run_one_gate() {
  local name="$1"
  shift
  if [ "$CI_MODE" -eq 1 ]; then
    echo "::group::$name"
  else
    printf '==> %s\n' "$name"
  fi
  bash kask/scripts/gate-result.sh "$name" "$@"
  local rc=$?
  if [ "$CI_MODE" -eq 1 ]; then
    echo "::endgroup::"
  fi
  if [ "$rc" -ne 0 ]; then
    if [ "$CI_MODE" -eq 1 ]; then
      echo "::error::gate FAILED ($rc): $name"
    else
      printf 'FAIL (%d): %s\n' "$rc" "$name" >&2
    fi
    failed_gates+=("$name")
  fi
  return 0
}

print_failure_summary() {
  local label="$1"
  if [ "${#failed_gates[@]}" -gt 0 ]; then
    echo "----"
    echo "FAILED $label (${#failed_gates[@]}):"
    local g hint
    for g in "${failed_gates[@]}"; do
      hint="$(repair_hint_for "$g")"
      printf '  - %s\n' "$g"
      printf '      fix: %s\n' "$hint"
    done
    return 1
  fi
  return 0
}

run_static_battery() {
  local filter_tier="$1" # "all" or "fast"
  local tier name cmd
  local total=0 skipped=0

  while IFS=$'\t' read -r tier name cmd; do
    [ -n "$tier" ] || continue
    if [ "$filter_tier" = "fast" ] && [ "$tier" != "fast" ]; then
      skipped=$((skipped + 1))
      continue
    fi

    # CI prerequisites before duplication gates (only when refs/commits are absent).
    if [ "$ALLOW_FETCH" -eq 1 ] && [ "$name" = "Duplication scan-base pin — current with upstream base" ]; then
      if ! git show-ref --verify --quiet refs/remotes/upstream/main; then
        run_one_gate "Duplication scan-base prerequisite — fetch upstream/main" \
          git fetch --no-tags https://github.com/zed-industries/zed.git main:refs/remotes/upstream/main
      fi
    fi
    if [ "$ALLOW_FETCH" -eq 1 ] && [ "$name" = "Duplication ratchet — no net-new clone clusters beyond baseline" ]; then
      local pin
      pin="$(head -n1 kask/scripts/duplication-scan-base.txt 2>/dev/null | tr -d '[:space:]')"
      if [ -n "$pin" ] && ! git cat-file -e "$pin^{commit}" 2>/dev/null; then
        git fetch origin "$pin" --depth=1 || true
      fi
    fi

    total=$((total + 1))
    # shellcheck disable=SC2086
    run_one_gate "$name" $cmd
  done < <(load_gates)

  if ! print_failure_summary "gates"; then
    exit 1
  fi
  if [ "$filter_tier" = "fast" ]; then
    echo "All $total fast static gates passed ($skipped slow installer/corpus gates deferred to full CI or --full)."
  else
    echo "All $total static, hygiene, citation, duplication, and installer gates passed."
  fi
}

# Resolve the crate package name owning a repo-relative path by walking up to Cargo.toml.
owning_crate_for_path() {
  local rel="$1" dir manifest pkg
  dir="$(dirname "$rel")"
  while [ "$dir" != "." ] && [ "$dir" != "/" ]; do
    manifest="$REPO_ROOT/$dir/Cargo.toml"
    if [ -f "$manifest" ]; then
      pkg="$(awk '
        /^\[package\]/ { in_pkg = 1; next }
        /^\[/ { in_pkg = 0 }
        in_pkg && /^[[:space:]]*name[[:space:]]*=/ {
          gsub(/^[^"]*"/, ""); gsub(/".*$/, ""); print; exit
        }
      ' "$manifest")"
      if [ -n "$pkg" ]; then
        printf '%s\n' "$pkg"
        return 0
      fi
    fi
    dir="$(dirname "$dir")"
  done
  return 1
}

collect_changed_files() {
  if [ -n "${CHECK_CI_CHANGED_FILES:-}" ]; then
    printf '%s\n' "$CHECK_CI_CHANGED_FILES" | sed '/^$/d' | sort -u
    return 0
  fi

  local base="$BASE_REF"
  if [ -z "$base" ]; then
    if git rev-parse --verify --quiet origin/main >/dev/null 2>&1; then
      base="origin/main"
    elif git rev-parse --verify --quiet HEAD~1 >/dev/null 2>&1; then
      base="HEAD~1"
    fi
  fi

  {
    if [ -n "$base" ] && git rev-parse --verify --quiet "$base" >/dev/null 2>&1; then
      git diff --name-only "$base...HEAD" 2>/dev/null || true
    fi
    git diff --name-only 2>/dev/null || true
    git diff --cached --name-only 2>/dev/null || true
    git ls-files --others --exclude-standard 2>/dev/null || true
  } | sed '/^$/d' | sort -u
}

run_plan_mode() {
  local execute="$1"
  mapfile -t changed < <(collect_changed_files)

  local need_installer=0 need_license=0 need_lean=0 need_kask_rust=0
  local need_panel=0 need_gpui=0 need_ardia=0 need_zed_check=0
  local -a touched_selftests=()
  local -a touched_kask_pkgs=()
  local -a touched_panel_pkgs=()
  local -a touched_seam_pkgs=()
  local -a plan_cmds=()
  local -a plan_labels=()

  local f pkg selftest
  for f in "${changed[@]}"; do
    case "$f" in
      kask/scripts/build/*|install*.sh)
        need_installer=1
        ;;
    esac
    case "$f" in
      Cargo.toml|Cargo.lock|*/Cargo.toml|*/Cargo.lock|assets/licenses.md|script/generate-licenses|script/licenses/*|kask/deny.toml|kask/registry/licenses/*|tooling/xtask/*)
        need_license=1
        ;;
    esac
    case "$f" in
      kask/lean/*|kask/scripts/check-lean-spec-pins.sh)
        need_lean=1
        ;;
    esac
    case "$f" in
      kask/scripts/check-*.sh)
        if [[ "$f" == *-selftest.sh ]]; then
          touched_selftests+=("$f")
        else
          selftest="${f%.sh}-selftest.sh"
          if [ -f "$REPO_ROOT/$selftest" ]; then
            touched_selftests+=("$selftest")
          fi
        fi
        ;;
      kask/githooks/pre-push)
        touched_selftests+=("kask/scripts/check-pre-push-selftest.sh")
        ;;
      .github/workflows/kask-invariants.yml)
        touched_selftests+=("kask/scripts/check-actions-pinned-selftest.sh")
        ;;
    esac
    case "$f" in
      vendor/ardia/*|crates/ardia_browser/*)
        need_ardia=1
        ;;
    esac
    case "$f" in
      kask/crates/*|kask/mcp-servers/*|crates/hkask-*)
        if [[ "$f" == *.rs || "$f" == *Cargo.toml ]]; then
          need_kask_rust=1
          if pkg="$(owning_crate_for_path "$f")"; then
            touched_kask_pkgs+=("$pkg")
          fi
        fi
        ;;
    esac
    case "$f" in
      crates/kanban_panel/*|crates/scenarios_panel/*|crates/media_panel/*|crates/nostr_panel/*|crates/hkask-tool-invoker/*|crates/hkask-panel-ui/*)
        need_panel=1
        if pkg="$(owning_crate_for_path "$f")"; then
          touched_panel_pkgs+=("$pkg")
        fi
        ;;
      crates/gpui/*)
        need_gpui=1
        ;;
    esac
    case "$f" in
      crates/*|kask/crates/kask_bridge/*)
        if [[ "$f" == *.rs || "$f" == *Cargo.toml ]]; then
          need_zed_check=1
          if pkg="$(owning_crate_for_path "$f")"; then
            case "$pkg" in
              agent|agent_skills|settings_ui|media_panel|acp_thread|language_model_core|open_router|settings)
                touched_seam_pkgs+=("$pkg")
                ;;
            esac
          fi
        fi
        ;;
    esac
  done

  # Deduplicate arrays cleanly.
  mapfile -t touched_selftests < <(printf '%s\n' "${touched_selftests[@]:-}" | sed '/^$/d' | sort -u)
  mapfile -t touched_kask_pkgs < <(printf '%s\n' "${touched_kask_pkgs[@]:-}" | sed '/^$/d' | sort -u)
  mapfile -t touched_panel_pkgs < <(printf '%s\n' "${touched_panel_pkgs[@]:-}" | sed '/^$/d' | sort -u)
  mapfile -t touched_seam_pkgs < <(printf '%s\n' "${touched_seam_pkgs[@]:-}" | sed '/^$/d' | sort -u)

  echo "=== Local CI Guidance Plan (kask-invariants.yml parity) ==="
  echo "Changed files analyzed: ${#changed[@]}"
  echo ""

  plan_labels+=("check (fast static, hygiene, citations, duplication)")
  plan_cmds+=("bash kask/scripts/check-ci-static.sh --fast")

  if [ "$need_installer" -eq 1 ]; then
    plan_labels+=("check (installer uninstall + best practices)")
    plan_cmds+=("bash kask/scripts/build/check-uninstall-paths.sh && bash kask/scripts/build/check-install-best-practices.sh")
  fi

  if [ "${#touched_selftests[@]}" -gt 0 ]; then
    for selftest in "${touched_selftests[@]}"; do
      plan_labels+=("gate-selftests ($selftest)")
      plan_cmds+=("bash $selftest")
    done
  fi

  if [ "$need_license" -eq 1 ]; then
    plan_labels+=("license-check (unified cargo-deny + generate-licenses attribution)")
    plan_cmds+=("bash kask/scripts/build/license-workflow-step.sh")
  fi

  if [ "$need_lean" -eq 1 ]; then
    plan_labels+=("lean-spec-pins")
    plan_cmds+=("bash kask/scripts/check-lean-spec-pins.sh")
  fi

  if [ "$need_kask_rust" -eq 1 ]; then
    plan_labels+=("kask-tests (workspace deny-lint clippy)")
    plan_cmds+=("bash kask/scripts/check-clippy.sh")
    if [ "${#touched_kask_pkgs[@]}" -gt 0 ]; then
      local kask_flags=""
      for pkg in "${touched_kask_pkgs[@]}"; do
        kask_flags="$kask_flags -p $pkg"
      done
      plan_labels+=("kask-tests (targeted crates:${kask_flags})")
      plan_cmds+=("bash kask/scripts/test${kask_flags}")
    fi
  fi

  if [ "$need_panel" -eq 1 ]; then
    local panel_flags=""
    for pkg in "${touched_panel_pkgs[@]}"; do
      panel_flags="$panel_flags -p $pkg"
    done
    plan_labels+=("panel-tests (targeted:${panel_flags})")
    plan_cmds+=("ZED_HEADLESS=1 cargo nextest run${panel_flags} --lib --all-features --no-fail-fast --no-tests auto")
  fi

  if [ "$need_gpui" -eq 1 ]; then
    plan_labels+=("panel-tests (gpui)")
    plan_cmds+=("ZED_HEADLESS=1 cargo nextest run -p gpui --lib --all-features --no-fail-fast --no-tests auto")
  fi

  if [ "$need_ardia" -eq 1 ]; then
    plan_labels+=("kask-tests (Ardia focused regressions)")
    plan_cmds+=("ZED_HEADLESS=1 bash kask/scripts/cargo-test-nonzero.sh -p ardia_browser --lib")
  fi

  if [ "$need_zed_check" -eq 1 ]; then
    plan_labels+=("zed-check (full workspace compile)")
    plan_cmds+=("cargo check -p zed")
    if [ "${#touched_seam_pkgs[@]}" -gt 0 ]; then
      local seam_flags=""
      for pkg in "${touched_seam_pkgs[@]}"; do
        seam_flags="$seam_flags -p $pkg"
      done
      plan_labels+=("zed-check (touched seam crates:${seam_flags})")
      plan_cmds+=("cargo nextest run${seam_flags} --lib --no-fail-fast --no-tests auto")
    fi
  fi

  local i
  for i in "${!plan_labels[@]}"; do
    printf '%d. [%s]\n   %s\n' "$((i + 1))" "${plan_labels[$i]}" "${plan_cmds[$i]}"
  done

  echo ""
  echo "Run the steps above automatically with: bash kask/scripts/check-ci-static.sh --run-plan"
  echo "Full CI static parity (including slow installer/corpus checks): bash kask/scripts/check-ci-static.sh --full"

  if [ "$execute" -eq 0 ]; then
    return 0
  fi

  echo ""
  echo "=== Executing Local CI Guidance Plan ==="
  for i in "${!plan_labels[@]}"; do
    run_one_gate "${plan_labels[$i]}" bash -c "${plan_cmds[$i]}"
  done
  if ! print_failure_summary "plan steps"; then
    exit 1
  fi
  echo "All ${#plan_labels[@]} planned local CI checks passed."
}

case "$MODE" in
  full)
    run_static_battery all
    ;;
  fast)
    run_static_battery fast
    ;;
  plan)
    run_plan_mode 0
    ;;
  run-plan)
    run_plan_mode 1
    ;;
esac
