#!/usr/bin/env bash
# Read-only Git Nostr Tools workflows. No signing keys are inherited, and no
# NIP-34 event is published by this wrapper.
set -euo pipefail

fail() {
  printf 'FAIL: %s\n' "$*" >&2
  exit 2
}

usage() {
  cat >&2 <<'EOF'
Usage:
  git-nostr-readonly.sh clone <nostr://repository> [directory]
  git-nostr-readonly.sh fetch <nostr://repository> [refspec]
  git-nostr-readonly.sh pr-checkout <nevent> [branch]
  git-nostr-readonly.sh fetch-derived <https-clone-url> <commit-id>
EOF
  exit 2
}

command -v git >/dev/null 2>&1 || fail "git is required"
command -v git-remote-nostr >/dev/null 2>&1 \
  || fail "git-remote-nostr is required on PATH (install Git Nostr Tools)"

run_read_only() {
  env -u NOSTR_SECRET_KEY -u NOSTR_CLIENT_KEY -u GIT_PROTOCOL_FROM_USER "$@"
}

run_derived_read_only() {
  env -u NOSTR_SECRET_KEY -u NOSTR_CLIENT_KEY GIT_PROTOCOL_FROM_USER=0 "$@"
}

operation="${1:-}"
[[ -n "$operation" ]] || usage
shift

case "$operation" in
  clone)
    (( $# >= 1 && $# <= 2 )) || usage
    [[ "$1" == nostr://* ]] || fail "clone requires a nostr:// repository URL"
    run_read_only git clone -- "$@"
    ;;
  fetch)
    (( $# >= 1 && $# <= 2 )) || usage
    [[ "$1" == nostr://* ]] || fail "fetch requires a nostr:// repository URL"
    run_read_only git fetch -- "$@"
    ;;
  pr-checkout)
    (( $# >= 1 && $# <= 2 )) || usage
    [[ "$1" =~ ^nevent1[02-9ac-hj-np-z]{8,}$ ]] \
      || fail "pr-checkout requires the original pull-request nevent"
    command -v git-nostr >/dev/null 2>&1 \
      || fail "git-nostr is required on PATH for pr-checkout (install Git Nostr Tools)"
    if (( $# == 2 )); then
      run_read_only git nostr pr checkout "$1" --branch "$2"
    else
      run_read_only git nostr pr checkout "$1"
    fi
    ;;
  fetch-derived)
    (( $# == 2 )) || usage
    [[ "$1" == https://* ]] \
      || fail "a network-derived object-store URL must use HTTPS"
    [[ "$2" =~ ^[0-9a-f]{40}$ || "$2" =~ ^[0-9a-f]{64}$ ]] \
      || fail "fetch-derived requires a 40- or 64-character lowercase commit id"
    # The URL came from a NIP-34 announcement, not directly from the operator.
    # Git must not invoke an unapproved transport helper for it.
    run_derived_read_only git fetch -- "$1" "$2"
    ;;
  *)
    usage
    ;;
esac
