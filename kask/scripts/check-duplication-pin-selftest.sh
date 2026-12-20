#!/usr/bin/env bash
# Self-test for the duplication scan-base pin gate
# (check-duplication-pin.sh).
#
# Institutionalizes the "a CI gate must be shown to fail before its status:
# enforced is trusted" discipline for the pin-freshness gate. Pins the
# gate's behavior on a synthetic repo whose merge topology is exactly
# known:
#   1. The pin naming the merge's second parent PASSES.
#   2. A stale pin (an older commit) FAILS — the RED proof.
#   3. The pin naming the merge's first parent FAILS.
#   4. A merge that predates the pin does not dictate it (the linear-history
#      regression: after a rebase-based sync a full clone still carries
#      upstream's ancient merges).
#   5. A synthetic pull_request trial merge does not dictate the pin.
#   6. A pin that is not an ancestor of HEAD FAILS.
#   7. A missing pin file FAILS.
#   8. A GitHub PR merged into the fork does not dictate the pin.
#   9. A custom-message fork merge still FAILS (fail-closed preserved).
#
# Runs in CI via the kask/scripts/check-*-selftest.sh glob.
# Exit codes: 0 = all cases behaved as expected, 1 = the gate is vacuous
# or broken.

set -uo pipefail

# Shared synthetic-repo setup and pass/fail accounting (one implementation
# for every check-*-selftest.sh gate).
# shellcheck disable=SC1091  # the harness path is CWD-independent by design
. "$(cd "$(dirname "$0")" && pwd)/selftest-harness.sh"

selftest_init check-duplication-pin.sh

# A synthetic repo whose merge topology is exactly known. The initial
# branch is pinned with `git init -b main` — a bare `git init` names it
# from init.defaultBranch ("main" on the dev machine, "master" on the CI
# runner), and the `git checkout -q main` below then failed on the runner
# ("pathspec 'main' did not match", observed run 43536862391) — the merge
# never formed and case 1 read a one-parent commit as the merge tip.
git init -q -b main "$WORK"
git -C "$WORK" config user.email selftest@local
git -C "$WORK" config user.name selftest
mkdir -p "$WORK/scripts"
cp "$GATE" "$WORK/scripts/check-duplication-pin.sh"

# Base commit on main.
printf 'base\n' > "$WORK/base.txt"
git -C "$WORK" add -A
git -C "$WORK" commit -qm base
BASE="$(git -C "$WORK" rev-parse HEAD)"

# An upstream commit on a side branch, then merge it into main: the merge
# commit's second parent is the upstream tip.
git -C "$WORK" checkout -qb upstream HEAD~0
printf 'upstream\n' > "$WORK/upstream.txt"
git -C "$WORK" add -A
git -C "$WORK" commit -qm upstream
git -C "$WORK" checkout -q main
printf 'fork\n' > "$WORK/fork.txt"
git -C "$WORK" add -A
git -C "$WORK" commit -qm fork
MERGE="$(git -C "$WORK" merge --no-ff -q upstream -m merge 2>/dev/null; git -C "$WORK" rev-parse HEAD)"
SECOND="$(git -C "$WORK" rev-parse "${MERGE}^2")"
FIRST="$(git -C "$WORK" rev-parse "${MERGE}^1")"

# Case 1: the pin names the merge's second parent — passes.
printf '%s\n' "$SECOND" > "$WORK/scripts/duplication-scan-base.txt"
bash "$WORK/scripts/check-duplication-pin.sh" >/dev/null 2>&1
expect $? 0 "pin naming the merge's second parent passes"

# Case 2: a stale pin — fails (RED proof).
printf '%s\n' "$BASE" > "$WORK/scripts/duplication-scan-base.txt"
bash "$WORK/scripts/check-duplication-pin.sh" >/dev/null 2>&1
expect $? 1 "a stale pin fails"

# Case 3: the pin naming the merge's first parent — fails.
printf '%s\n' "$FIRST" > "$WORK/scripts/duplication-scan-base.txt"
bash "$WORK/scripts/check-duplication-pin.sh" >/dev/null 2>&1
expect $? 1 "a pin naming the first parent fails"

# Case 4: a merge that predates the pin does not dictate it. The pin is a
# post-merge commit, so the merge is in its ancestry; the pre-fix gate
# demanded the merge's second parent and failed here (the 2026-12-09
# linear-history regression).
git -C "$WORK" checkout -q main
printf 'post-merge\n' > "$WORK/post.txt"
git -C "$WORK" add -A
git -C "$WORK" commit -qm post-merge
POST="$(git -C "$WORK" rev-parse HEAD)"
printf '%s\n' "$POST" > "$WORK/scripts/duplication-scan-base.txt"
bash "$WORK/scripts/check-duplication-pin.sh" >/dev/null 2>&1
expect $? 0 "a merge that predates the pin does not dictate it"

# Case 5: a GitHub pull_request checkout is a synthetic trial merge
# ("Merge <head> into <base>", full SHAs). It is a CI artifact, not an
# upstream sync, so it must not dictate the pin.
git -C "$WORK" checkout -qb pr-branch "$POST"
printf 'pr\n' > "$WORK/pr.txt"
git -C "$WORK" add -A
git -C "$WORK" commit -qm pr
PR_HEAD="$(git -C "$WORK" rev-parse HEAD)"
git -C "$WORK" checkout -q main
git -C "$WORK" merge --no-ff -q -m "Merge $PR_HEAD into $POST" pr-branch
printf '%s\n' "$POST" > "$WORK/scripts/duplication-scan-base.txt"
bash "$WORK/scripts/check-duplication-pin.sh" >/dev/null 2>&1
expect $? 0 "a synthetic pull_request trial merge does not dictate the pin"

# Case 6: a pin that is not an ancestor of HEAD — fails.
UNRELATED="$(git -C "$WORK" commit-tree -m unrelated "$(git -C "$WORK" mktree </dev/null)")"
printf '%s\n' "$UNRELATED" > "$WORK/scripts/duplication-scan-base.txt"
bash "$WORK/scripts/check-duplication-pin.sh" >/dev/null 2>&1
expect $? 1 "a pin that is not an ancestor of HEAD fails"

# Case 7: a missing pin file — fails.
rm "$WORK/scripts/duplication-scan-base.txt"
bash "$WORK/scripts/check-duplication-pin.sh" >/dev/null 2>&1
expect $? 1 "a missing pin file fails"

# Case 8: a GitHub PR merged into the fork is fork-local — its first
# parent is an ancestor of its second — and must not dictate the pin.
git -C "$WORK" checkout -q main
git -C "$WORK" checkout -qb fork-pr
printf 'fork pr\n' > "$WORK/fork-pr.txt"
git -C "$WORK" add -A
git -C "$WORK" commit -qm fork-pr
git -C "$WORK" checkout -q main
git -C "$WORK" merge --no-ff -q -m "Merge pull request #9 from mdz-axo/fork-pr" fork-pr
printf '%s\n' "$POST" > "$WORK/scripts/duplication-scan-base.txt"
bash "$WORK/scripts/check-duplication-pin.sh" >/dev/null 2>&1
expect $? 0 "a fork-local GitHub PR merge does not dictate the pin"

# Case 9: a custom-message fork merge is not recognized as a PR merge and
# stays fail-closed, proving the skip is narrow.
git -C "$WORK" checkout -qb custom-merge
printf 'custom\n' > "$WORK/custom.txt"
git -C "$WORK" add -A
git -C "$WORK" commit -qm custom
git -C "$WORK" checkout -q main
git -C "$WORK" merge --no-ff -q -m "Merge branch 'custom-merge'" custom-merge
printf '%s\n' "$POST" > "$WORK/scripts/duplication-scan-base.txt"
bash "$WORK/scripts/check-duplication-pin.sh" >/dev/null 2>&1
expect $? 1 "a custom-message fork merge still fails closed"

selftest_finish "duplication scan-base pin gate is alive (current/post-merge/PR-trial/fork-PR pass; stale/first-parent/non-ancestor/missing/custom-merge fail)"