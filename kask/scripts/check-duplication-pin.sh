#!/usr/bin/env bash
# CI gate: the duplication scan-base pin must name the second parent of the
# most recent upstream merge that postdates it.
#
# The pin (kask/scripts/duplication-scan-base.txt) defines the fork-diverged
# scan set the duplication ratchet measures against. A stale pin silently
# widens that set — upstream files enter the baseline — and the ratchet then
# fails with an unexplained overage (observed 2026-11-09: the pin named the
# 2026-10-12 merge while the 2026-11-08 merge was the last one; the scan set
# widened from 263 to 723 paths and the count read 6344 against a 5666
# baseline).
#
# The ratchet's own doctrine (check-duplication-ratchet.sh): "Refresh the
# pin in the upstream-merge commit". This gate makes that doctrine
# mechanical: it fails the moment a merge lands without refreshing the pin.
#
# Only a merge that postdates the pin can make it stale. A merge already in
# the pin's ancestry is upstream's own history (or a sync the pin has
# already recorded) and must not dictate the scan base. This matters after
# a rebase-based upstream sync: the fork's history is linear, but a full
# clone still carries upstream's old merge commits, so the most recent
# merge can be years old (observed 2026-12-09: a 2024-02 upstream PR merge
# whose second parent is a PR branch). Treating that as the sync point
# would force the pin to a meaningless commit and widen the scan set to
# nearly the whole tree. `--ancestry-path "$PIN"..HEAD` restricts the
# search to merges that descend from the pin; when there are none, the
# linear-history branch below verifies the pin directly.
#
# A pull_request checkout is itself a synthetic trial merge
# ("Merge <head-sha> into <base-sha>", both full 40-hex SHAs). It is a CI
# artifact, not an upstream sync, so it is skipped. Fork-local merges are
# classified by topology, not subject: a second parent outside
# refs/remotes/upstream/main is not upstream history and is skipped even when
# the merge has a custom subject. A post-pin merge without that ref fails
# closed with a fetch instruction; linear history without a post-pin merge
# still verifies the pin directly.
#
# Exit codes: 0 = pin current, 1 = pin stale/missing/unverifiable.
set -uo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
REPO_ROOT="$(git -C "$SCRIPT_DIR" rev-parse --show-toplevel 2>/dev/null)" || {
  echo "FAIL: $SCRIPT_DIR is not inside a git repository."
  exit 1
}
cd "$REPO_ROOT" || exit 1

PIN_FILE="$SCRIPT_DIR/duplication-scan-base.txt"
[ -f "$PIN_FILE" ] || {
  echo "FAIL: $PIN_FILE missing — pin the upstream merge-base commit and commit it with the gate."
  exit 1
}
PIN="$(head -n1 "$PIN_FILE" | tr -d '[:space:]')"
[ -n "$PIN" ] || {
  echo "FAIL: $PIN_FILE is empty."
  exit 1
}

if ! MERGE_CANDIDATES="$(git log --merges --format=%H --ancestry-path "$PIN"..HEAD 2>/dev/null)"; then
  echo "FAIL: cannot enumerate post-pin merges; fetch complete upstream history."
  exit 1
fi
MERGE=""
while IFS= read -r candidate; do
  [ -n "$candidate" ] || continue
  subject="$(git log -1 --format=%s "$candidate" 2>/dev/null)"
  if [[ "$subject" =~ ^Merge\ [0-9a-f]{40}\ into\ [0-9a-f]{40}$ ]]; then
    continue
  fi
  if ! git show-ref --verify --quiet refs/remotes/upstream/main; then
    echo "FAIL: cannot classify post-pin merge $candidate without refs/remotes/upstream/main."
    echo "  Fetch upstream/main so fork-local merges can be distinguished from upstream merges."
    exit 1
  fi
  if git merge-base --is-ancestor "${candidate}^2" refs/remotes/upstream/main 2>/dev/null; then
    MERGE="$candidate"
    break
  else
    status=$?
    if [ "$status" -eq 1 ]; then
      # Fork-local topic branches are not upstream history and must not
      # redefine the upstream scan base, regardless of the merge subject.
      continue
    fi
    echo "FAIL: cannot verify second-parent ancestry for $candidate (git merge-base exited $status)."
    echo "  Fetch complete upstream history and retry."
    exit 1
  fi
done <<< "$MERGE_CANDIDATES"
if [ -n "$MERGE" ]; then
  SECOND="$(git rev-parse --verify -q "${MERGE}^2" 2>/dev/null)"
  [ -n "$SECOND" ] || {
    echo "FAIL: the most recent merge $MERGE has no second parent."
    exit 1
  }

  if [ "$PIN" != "$SECOND" ]; then
    echo "FAIL: duplication scan-base pin is stale."
    echo "  pin:      $PIN"
    echo "  expected: $SECOND (second parent of $MERGE, the most recent merge after the pin)"
    echo "  Refresh it in the upstream-merge commit, together with duplication-ratchet-baseline.txt."
    exit 1
  fi

  echo "OK: duplication scan-base pin is current ($PIN)."
  exit 0
fi

# Linear (rebased) history with no merge commits: verify the pin is a reachable
# ancestor of HEAD and, when upstream/main is present locally, matches its
# merge-base with HEAD.
if ! git merge-base --is-ancestor "$PIN" HEAD 2>/dev/null; then
  echo "FAIL: duplication scan-base pin $PIN is not an ancestor of HEAD."
  exit 1
fi
if git show-ref --verify --quiet refs/remotes/upstream/main; then
  if ! UPSTREAM_BASE="$(git merge-base HEAD refs/remotes/upstream/main 2>/dev/null)"; then
    echo "FAIL: cannot compute the merge-base with upstream/main; fetch complete upstream history."
    exit 1
  fi
  if [ -z "$UPSTREAM_BASE" ]; then
    echo "FAIL: upstream/main and HEAD have no verifiable merge-base."
    exit 1
  fi
  if [ "$PIN" != "$UPSTREAM_BASE" ]; then
    echo "FAIL: duplication scan-base pin is stale."
    echo "  pin:      $PIN"
    echo "  expected: $UPSTREAM_BASE (merge-base with upstream/main)"
    echo "  Refresh it together with duplication-ratchet-baseline.txt."
    exit 1
  fi
fi

echo "OK: duplication scan-base pin is current ($PIN; no upstream merge after the pin)."