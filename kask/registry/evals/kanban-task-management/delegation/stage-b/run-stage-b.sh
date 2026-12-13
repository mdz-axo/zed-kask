#!/usr/bin/env bash
set -euo pipefail

ROOT="$(realpath "$(dirname "${BASH_SOURCE[0]}")/..")"
BUILD="$(mktemp -d)"
trap 'rm -rf "$BUILD"' EXIT

rustc --edition=2021 "$ROOT/stage-b/stage_b.rs" -o "$BUILD/stage-b"
"$BUILD/stage-b"

rustc --edition=2021 --test "$ROOT/stage-b/stage_b.rs" -o "$BUILD/stage-b-tests"
"$BUILD/stage-b-tests"
