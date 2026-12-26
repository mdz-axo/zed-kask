## Merge & rebase protocol

### Fetch & merge strategy

The project convention is **merge, not rebase** (`DIVERGENCE.md` "Upstream-sync runbook" step 1: `git fetch upstream && git merge upstream/main`). A long-lived fork tracking
upstream `main` merges — rebasing would rewrite fork history and force-push,
breaking collaborator branches. Preserve upstream history; do not squash.

#### Upstream history rewrite (verified 2026-10-27)

If `git fetch upstream` reports a **forced update** of `upstream/main`, do NOT
merge yet. Check the merge base: `git merge-base main upstream/main`. When it
resolves to something far older than the last recorded sync's upstream tip
(read DIVERGENCE.md's Upstream-sync history), the upstream history was
rewritten and a plain merge computes against a years-old tree. Verify content
faithfulness before re-linking: find the new-history commit corresponding to
the previously merged upstream tip (match by commit subject, then compare
`git rev-parse <old-tip>^{tree}` with `git rev-parse <new-equivalent>^{tree}` —
they must be byte-identical). Re-link in two steps, committing both as
ordinary merge commits: first `git merge -s ours <new-equivalent>` — a
tree-unchanged ancestry adoption that loses nothing precisely BECAUSE the
trees are identical (never use `-s ours` against a non-identical point); then
the normal `git merge upstream/main`, whose merge base is now the content point
and whose delta is the real upstream development. Name the recovery in the
re-link commit message. Observed live 2026-10-27: base collapsed to a 2021
commit; trees matched at `93d7456688` (≡ `d140451094`); 31 conflicts after the
re-link instead of a catastrophic full-tree merge.

### Post-resolution sweeps (before the gates)

Three sweeps close failure classes the unmerged-path list cannot see. First, the
manifest-and-deletion invariant sweep: clean auto-merges can replace
fork-pinned git dependencies with registry versions, drop fork-required
dependency features, remove `[patch.crates-io]` entries, and restore
fork-deleted action modules without any conflict marker. Before compiling,
assert the fork's manifest invariants (git deps and revs, dependency features,
patch entries, workspace members) and the D-row deletion surface against the
merged tree; a script that encodes these invariants is the enforcement point.
Then the two sweeps below (both observed live 2026-10-27):

1. **Tree-wide marker grep.** `git add` accepts files that still contain
   conflict markers — a staged-while-conflicted file drops off the unmerged
   list and the first symptom is a `mismatched closing delimiter` compile
   error. After resolving the last unmerged path, grep the WHOLE tree, not
   the status list:
   `grep -rln '^<<<<<<< HEAD$' --include='*' . | grep -v './target\|./.git'`.
2. **Sibling symbol census.** The auto-merge can graft a fork body onto
   upstream's deleted/renamed structure, or drop a fork block that lived
   between two conflict hunks in the same file (observed: the fork's
   `KeychainCredentialsProvider` impl attached to upstream's deleted
   `DevelopmentCredentialsProvider`; a two-field construction silently
   reduced to upstream's single-arg form; an entire v1 trait impl vanished
   with no conflict marker). After resolving each conflicted file, census
   the symbols its resolution depended on — `grep -n 'fn <name>\|struct <name>'`
   over the file and its callers — and confirm every fork symbol that existed
   at the fork parent still exists. The compiler eventually catches the class,
   but late and in red-loop fragments; the census catches it reading.

### Conflict classes

The `DIVERGENCE.md` Upstream-sync runbook (step 2) names the conflict
surfaces: D-seam files, workspace `Cargo.toml` arrays, `Cargo.lock`
(regenerate from the merged manifests — do not hand-merge),
`kask/deny.toml` `allow-git` (add upstream's new git sources),
`typos.toml` (deleted under D46 — resolve by re-deleting), and
modify/delete conflicts (upstream restoring D7/D16 deletions). The table
below adds the resolution detail per class — cite the runbook's step, not
line numbers, when the doc evolves:

| Class | Resolution |
| --- | --- |
| **D-seam modify/modify** | Follow the decision rule (`SKILL.md` decision rule + Step 1 scope note). Git-merge if well-marked; mapped re-application if under-marked. |
| **Kask-additive no-conflict** | No action (runbook step 3: everything under `kask/` is additive). |
| **Workspace `Cargo.toml` arrays** | Hand-merge: keep both sides' kask members; take upstream's crate renames (a stale old-name member fails loudly at the next cargo run). Covers root `Cargo.toml` and `crates/zed/Cargo.toml`. Never drop a kask member. |
| **`Cargo.lock`** | Regenerate from the merged manifests (`cargo check --workspace` rewrites it) — never hand-merge. |
| **`kask/deny.toml` `allow-git`** | Add upstream's new git source URLs; verify with `cargo deny --config kask/deny.toml check`. |
| **`typos.toml`** | Deleted under D46 — resolve delete/modify conflicts by re-deleting. |
| **Modify/delete — upstream restores** | Run Step 8 (`check-zed-isolation.sh`); re-delete every path it names; re-run until pass. |
| **Modify/delete — upstream deletes a file zed-kask modifies** | Default (Hypothesis-tier, no instance yet): if the kask wiring is still load-bearing, re-add the file as a new D-seam row (move under `kask/` if possible). If obsolete, accept the deletion and remove the `DIV` row. Either way, add/update the pinning test in the same commit. |

### Commit hygiene

Follow `.rules` "Pull request hygiene": imperative PR title, no conventional-commit
prefix, `Release Notes:` as the final section with a blank line after the heading.
For a pure upstream sync: `- N/A`. Merge commit message: `Merge upstream/main
<upstream-sha> into zed-kask`. Do not squash — upstream's commit log is the audit
trail for what changed.

### Branch & PR strategy

**Convention (merge, not rebase):** upstream syncs land directly on `main` as
merge commits with the message `Merge upstream/main <sha> into zed-kask` —
`DIVERGENCE.md`'s "Upstream-sync runbook" grounds the practice; cite only
merge commits reachable in current history (`git log --merges`). The
2026-10-12 instance is orphaned by the 2026-10-27 upstream history rewrite
documented in this skill's "Upstream history rewrite" section — no
pre-rewrite merge hash is reachable, so never cite one as evidence. Do not
create a per-sync branch or PR unless the operator asks for reviewability.

### Verification gate ordering (merge-level, before pushing the PR)

The skill's per-file gate (above) is for a single re-applied D-seam file. The
merge-level gate below runs over the whole tree. Order: cheap Prohibition-class
invariants first, then compile, then tests.

1. `bash kask/scripts/build/check-zed-isolation.sh` — Zed-isolation + desktop
   no-collision (one script).
2. `bash kask/scripts/check-hkask-no-zed-deps.sh` — §13.1 invariant (DIVERGENCE.md's
   Governing invariant (§13.1) section; the rule itself is architecture plan
   §13.1).
3. `./script/clippy` — `.rules` build guidelines: "Use `./script/clippy` instead
   of `cargo clippy`." Runs under `--deny warnings` with `--all-targets
   --all-features`. When scoping, include every non-deleted both-changed crate
   reported by `bash kask/scripts/upstream-rebase-preflight.sh` (so upstream
   test-only regressions like D90 `title_bar` test helpers are caught before
   commit).
4. `cargo check -p kask_bridge -p hkask-types -p hkask-mcp-server` — `DIV`
   runbook step 5 (intent is
   "verify the bridge + foundation still compile").
5. `cargo deny --manifest-path Cargo.toml --config kask/deny.toml check` —
   verify upstream's new git sources, licenses, and newly published advisories
   before commit (C20).
6. `bash kask/scripts/check-docs-citation-drift.sh` — re-anchor any `@sym`
   citations in `kask/docs/` shifted by upstream edits before pushing (the
   pre-push hook enforces 0 `@sym` mismatches).
7. `cargo test -p <affected-crates>` — derive the crate set from the merge,
   never memorize it: the crates of every file in
   `git diff --name-only <base> <upstream-sha>` plus every seam file,
   deduplicated. Run their full suites, not only the Step 6 pins.

### Recovery

Before committing a long-running merge, re-check `git log` for commits that
landed on the branch while the merge was in progress. The merge commit's first
parent is the branch tip at commit time, so a concurrent commit can become a
parent without its changes being in the merge result. Verify each concurrent
commit's files are present in the merge tree (`git diff <concurrent> HEAD --
<its files>` is empty) before committing.

A resolved but uncommitted merge exists only in the index and worktree;
`git merge --abort` and `git reset --hard` destroy it. Before any of them:

1. Check who owns the in-flight work (`git status`, `git worktree list`). Do
   not abort or reset work you did not create.
2. Snapshot it with both parents: `git commit-tree $(git write-tree) -p HEAD -p MERGE_HEAD`
   (`git stash create` drops `MERGE_HEAD`) and pin the result under `refs/recovery/<date>/…`.
3. If it is already lost, search Zed's automatic `Checkpoint` commits and
   `git fsck --no-reflogs --unreachable` for commits whose tree differs from
   both parents, and pin any candidate before reporting what is and is not
   recoverable. A new merge is not a restoration.

- **Mid-merge, uncommitted:** `git merge --abort` only after `git rev-parse refs/recovery/<date>/…` shows the snapshot exists.
- **Merge committed, not pushed:** `git revert -m 1 <merge-sha>` — the same
  forward-restore used for `main` below. `git reset --hard` is prohibited in
  this shared tree: it has no pathspec form and sweeps every concurrent
  stream's in-flight work.
- **Mapped re-application in progress, merge already committed:** `git checkout
  -- <file>` discards one file's in-progress re-application; `git restore
  --source upstream/main -- <file>` restarts from clean upstream.
- **Merged to `main`:** do not force-push `main`. Revert with
  `git revert -m 1 <merge-sha>` and open a follow-up PR.
