#!/usr/bin/env bash
# Gate: the zed-kask workspace is rustfmt-clean. Path dependencies under
# vendor/ are excluded from the root workspace and are not part of this
# check — D144 keeps unmodified Ardia sources byte-faithful; recorded
# adaptations use focused workflow checks rather than reformatting here.
#
# This is the CI check job's Formatting step
# (.github/workflows/kask-invariants.yml) moved to the pre-push point: fmt
# drift was the one invariant enforced only AFTER the push, so 18
# consecutive pushes went red on GitHub while every local gate stayed
# green (2026-10-29/30). The command is CI's exact command — a local
# variant would recreate the divergence class it exists to close.
#
# Check-only by design: it never mutates the working tree. A bare
# `cargo fmt --all` reformats every parallel stream's fmt-dirty in-flight
# files (the shared-tree trap, .rules) — format ONLY the files this gate
# names, never the whole tree.
#
# Self-tested via the pre-push hook selftest's fixture crate
# (kask/scripts/check-pre-push-selftest.sh, case 7c).

set -euo pipefail

# REPO_ROOT override: export-based gating (pre-push runs this gate inside
# a `git archive` export of the pushed commit, which has no .git — cargo
# fmt needs no git; verified 2026-10-31) passes REPO_ROOT explicitly.
if [ -z "${REPO_ROOT:-}" ]; then
  REPO_ROOT="$(git rev-parse --show-toplevel 2>/dev/null)" || {
    echo "rustfmt gate: no git repo and no REPO_ROOT — cannot locate the workspace" >&2
    exit 1
  }
fi
cd "$REPO_ROOT"

if ! command -v cargo >/dev/null 2>&1; then
  echo "rustfmt gate: cargo not found on PATH — cannot check formatting (never a silent pass)" >&2
  exit 1
fi

# `cargo fmt --all` follows local path dependencies, including the
# vendored Ardia workspace. Format the root workspace members instead:
# `cargo metadata --no-deps` lists exactly those members, so the check
# never touches vendor/ardia.
mapfile -t packages < <(
  cargo metadata --no-deps --format-version 1 \
    | jq -r '.packages[].name'
)
fmt_args=()
for package in "${packages[@]}"; do
  fmt_args+=(-p "$package")
done
out="$(cargo fmt "${fmt_args[@]}" -- --check 2>&1)" || {
  printf '%s\n' "$out" >&2
  echo "rustfmt gate: the files above are not rustfmt-clean." >&2
  echo "Format ONLY the listed files — a bare 'cargo fmt --all' reformats every parallel stream's in-flight files and the vendored Ardia sources (.rules shared-tree trap; D144)." >&2
  exit 1
}

echo "rustfmt gate: all zed-kask workspace members clean (vendored Ardia sources excluded)"