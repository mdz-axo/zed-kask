#!/usr/bin/env bash
# Run canonical zed-kask validation as a CTest Nightly client. Submission is
# disabled unless ALMOST_GREEN_SUBMIT_URL explicitly names an HTTPS project.
set -euo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo_root="$(cd "$script_dir/../.." && pwd -P)"

fail() {
  printf 'FAIL: %s\n' "$*" >&2
  exit 2
}

command -v ctest >/dev/null 2>&1 || fail "ctest is required"
command -v realpath >/dev/null 2>&1 || fail "realpath is required"

submit_url="${ALMOST_GREEN_SUBMIT_URL:-}"
if [[ -n "$submit_url" ]]; then
  [[ "$submit_url" =~ ^https://[^[:space:]]+$ ]] \
    || fail "ALMOST_GREEN_SUBMIT_URL must be an HTTPS URL without whitespace"

  authority="${submit_url#https://}"
  authority="${authority%%[/?#]*}"
  [[ -n "$authority" ]] || fail "ALMOST_GREEN_SUBMIT_URL must include a host"
  [[ "$authority" != *@* ]] \
    || fail "ALMOST_GREEN_SUBMIT_URL must not contain URL credentials"

  # Validate the host separately from its optional port. Bracketed IPv6 is
  # accepted only as a complete bracketed authority; an empty host is never
  # valid, including forms such as :443 and []:443.
  if [[ "$authority" == \[* ]]; then
    [[ "$authority" =~ ^\[[0-9A-Fa-f:.]+\](:[0-9]+)?$ ]] \
      || fail "ALMOST_GREEN_SUBMIT_URL has an invalid bracketed host or port"
  else
    [[ "$authority" != *[\[\]]* ]] \
      || fail "ALMOST_GREEN_SUBMIT_URL has an invalid bracketed host"
    [[ "$authority" =~ ^[^:]+(:[0-9]+)?$ ]] \
      || fail "ALMOST_GREEN_SUBMIT_URL must include a nonempty host and valid port"
  fi

  url_without_fragment="${submit_url%%#*}"
  query=''
  if [[ "$url_without_fragment" == *\?* ]]; then
    query="${url_without_fragment#*\?}"
  fi
  project_found=0
  IFS='&' read -r -a query_parts <<< "$query"
  for part in "${query_parts[@]}"; do
    if [[ "$part" == project=* && -n "${part#project=}" ]]; then
      project_found=1
      break
    fi
  done
  (( project_found == 1 )) \
    || fail "ALMOST_GREEN_SUBMIT_URL must contain a nonempty project query parameter"

  if [[ ${ALMOST_GREEN_BEARER_TOKEN+x} ]]; then
    token="$ALMOST_GREEN_BEARER_TOKEN"
    [[ -n "$token" ]] || fail "ALMOST_GREEN_BEARER_TOKEN must not be empty when set"
    [[ "$token" =~ ^[A-Za-z0-9._~+/=-]+$ ]] \
      || fail "ALMOST_GREEN_BEARER_TOKEN contains characters unsafe for a bearer header"
  fi
fi

# These are complete operator-controlled shell commands, not a replacement
# test harness. The defaults are the canonical validation entry points.
build_command="${KASK_CTEST_BUILD_COMMAND:-bash kask/scripts/check-clippy.sh && cargo check -p zed}"
test_command="${KASK_CTEST_TEST_COMMAND:-bash kask/scripts/test}"

owned_scratch=0
if [[ -n "${KASK_CTEST_BINARY_DIR:-}" ]]; then
  [[ "$KASK_CTEST_BINARY_DIR" == /* ]] \
    || fail "KASK_CTEST_BINARY_DIR must be an absolute path"
  binary_dir="$(realpath -m -- "$KASK_CTEST_BINARY_DIR")"
else
  scratch_root="${TMPDIR:-/tmp}"
  [[ "$scratch_root" == /* ]] || fail "TMPDIR must be an absolute path"
  binary_dir="$(mktemp -d "$scratch_root/kask-almost-green.XXXXXX")"
  owned_scratch=1
fi

[[ "$binary_dir" != "$repo_root" && "$binary_dir" != "$repo_root"/* ]] \
  || fail "the CTest binary directory must be outside the repository"

if (( owned_scratch )); then
  trap 'rm -rf -- "$binary_dir"' EXIT
fi
mkdir -p -- "$binary_dir"

export KASK_CTEST_SOURCE_DIR="$repo_root"
export KASK_CTEST_BINARY_DIR="$binary_dir"
export KASK_CTEST_BUILD_COMMAND="$build_command"
export KASK_CTEST_TEST_COMMAND="$test_command"
export CARGO_TARGET_DIR="$binary_dir/cargo-target"
export ALMOST_GREEN_SUBMIT_URL="$submit_url"
if [[ -n "$submit_url" ]]; then
  export ALMOST_GREEN_BEARER_TOKEN="${ALMOST_GREEN_BEARER_TOKEN:-}"
else
  unset ALMOST_GREEN_BEARER_TOKEN
fi

# The token is exported only for an enabled submission and is never placed in
# argv or printed by this wrapper. ctest-nightly.cmake captures it for submit
# headers and removes it before local operations.
ctest --script "$script_dir/ctest-nightly.cmake"
