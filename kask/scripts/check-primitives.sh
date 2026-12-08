#!/usr/bin/env bash
# Validate the primitive and composition registries — inventory only by default.
#
# Usage: check-primitives.sh [--run-checks] [--primitives PATH] [--composition PATH]
#   --run-checks        ADDITIONALLY EXECUTE each runtime_enforced/test_pinned
#                       entry's check.command from the repo root, one at a time,
#                       per-check timeout (PRIMITIVES_CHECK_TIMEOUT_SECS, default 900).
#                       ci_enforced entries are skipped (the named workflow runs them).
#                       Opt-in only: the default invocation validates inventory only.
#   --max-gaps N        override PRIMITIVES_MAX_GAPS (default 4)
#   --primitives PATH   override the primitives registry (default: kask/registry/primitives.yaml)
#   --composition PATH  override the composition registry (default: kask/registry/composition.yaml)
#
# The gap ratchet: PRIMITIVES_MAX_GAPS (default 4) fails the gate if the
# declared gap count exceeds it. Lower the default as gaps close; raising it
# is an explicit, reviewable edit to this script — never automatic.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
PRIMITIVES="$ROOT/kask/registry/primitives.yaml"
COMPOSITION="$ROOT/kask/registry/composition.yaml"
MAX_GAPS="${PRIMITIVES_MAX_GAPS:-4}"
RUN_CHECKS=0
while [ $# -gt 0 ]; do
  case "$1" in
    --run-checks) RUN_CHECKS=1 ;;
    --max-gaps) MAX_GAPS="$2"; shift ;;
    --primitives) PRIMITIVES="$2"; shift ;;
    --composition) COMPOSITION="$2"; shift ;;
    *) PRIMITIVES="$1" ;; # back-compat: positional arg = primitives path
  esac
  shift
done
ARGS=("$ROOT" "$PRIMITIVES")
if [ -f "$COMPOSITION" ]; then
  ARGS+=("$COMPOSITION")
fi
if [ "$RUN_CHECKS" = 1 ]; then
  ARGS+=(--run-checks)
fi
ARGS+=(--max-gaps "$MAX_GAPS")
exec cargo run --locked --quiet --manifest-path "$ROOT/Cargo.toml" \
  -p hkask-regulation --bin check_primitives -- "${ARGS[@]}"
