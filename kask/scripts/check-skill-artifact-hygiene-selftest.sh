#!/usr/bin/env bash
# Selftest for check-skill-artifact-hygiene.sh: the real tree passes, while
# unreferenced companions, runtime residue, and misplaced templates fail.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
CHECK="$SCRIPT_DIR/check-skill-artifact-hygiene.sh"

TMP="$(mktemp -d "${TMPDIR:-/tmp}/skill-artifact-hygiene-selftest.XXXXXX")"
trap 'rm -rf "$TMP"' EXIT

failures=0

expect() {
    local name="$1" want_rc="$2" want_text="$3"
    shift 3
    local out rc
    set +e
    out="$("$@" 2>&1)"
    rc=$?
    set -e
    if [ "$rc" -ne "$want_rc" ]; then
        echo "FAIL: $name exited $rc, expected $want_rc" >&2
        printf '%s\n' "$out" >&2
        failures=$((failures + 1))
        return
    fi
    if [ -n "$want_text" ] && ! printf '%s' "$out" | grep -Fq -- "$want_text"; then
        echo "FAIL: $name output lacks: $want_text" >&2
        printf '%s\n' "$out" >&2
        failures=$((failures + 1))
        return
    fi
    echo "ok: $name"
}

expect "real project skill tree" 0 "OK:" bash "$CHECK"

fixture="$TMP/tree"
skills="$fixture/.agents/skills"
mkdir -p "$skills/demo"
printf 'Use [guide.md](guide.md) for the durable procedure.\n' > "$skills/demo/SKILL.md"
printf 'Durable companion.\n' > "$skills/demo/guide.md"
expect "referenced companion" 0 "OK:" \
    env SKILLS_DIR="$skills" REFERENCE_ROOT="$fixture" bash "$CHECK"

printf 'Unreferenced.\n' > "$skills/demo/orphan.md"
expect "unreferenced companion" 1 "unreferenced companion: demo/orphan.md" \
    env SKILLS_DIR="$skills" REFERENCE_ROOT="$fixture" bash "$CHECK"
rm "$skills/demo/orphan.md"

mkdir -p "$skills/demo/target/release"
printf 'build output\n' > "$skills/demo/target/release/blob"
expect "runtime directory" 1 "runtime directory artifact: demo/target/release/blob" \
    env SKILLS_DIR="$skills" REFERENCE_ROOT="$fixture" bash "$CHECK"
rm -rf "$skills/demo/target"

printf 'log\n' > "$skills/demo/run.log"
expect "runtime file" 1 "runtime file artifact: demo/run.log" \
    env SKILLS_DIR="$skills" REFERENCE_ROOT="$fixture" bash "$CHECK"
rm "$skills/demo/run.log"

mkdir -p "$skills/demo/templates"
printf '{# goal: misplaced #}\n' > "$skills/demo/templates/misplaced.j2"
expect "misplaced registry template" 1 "registry template under skill source: demo/templates/misplaced.j2" \
    env SKILLS_DIR="$skills" REFERENCE_ROOT="$fixture" bash "$CHECK"
rm -rf "$skills/demo/templates"

expect "missing skills directory" 2 "skills directory missing" \
    env SKILLS_DIR="$TMP/missing" REFERENCE_ROOT="$fixture" bash "$CHECK"

collision="$TMP/collision/.agents/skills"
mkdir -p "$collision/a" "$collision/b"
printf 'See guide.md for the procedure.\n' > "$collision/a/SKILL.md"
printf 'a\n' > "$collision/a/guide.md"
printf 'Nothing to see here.\n' > "$collision/b/SKILL.md"
printf 'b\n' > "$collision/b/guide.md"
expect "cross-skill basename collision" 1 "unreferenced companion: b/guide.md" \
    env SKILLS_DIR="$collision" REFERENCE_ROOT="$TMP/collision" bash "$CHECK"

git_fixture="$TMP/git-tree"
mkdir -p "$git_fixture/.agents/skills/demo"
git -C "$git_fixture" init -q
printf 'See [guide.md](guide.md).\n' > "$git_fixture/.agents/skills/demo/SKILL.md"
printf 'Durable.\n' > "$git_fixture/.agents/skills/demo/guide.md"
expect "untracked git-tree references" 0 "OK:" \
    env SKILLS_DIR="$git_fixture/.agents/skills" REFERENCE_ROOT="$git_fixture" bash "$CHECK"

ln -s "$skills/demo/guide.md" "$skills/demo/linked.md"
expect "symlink residue" 1 "symlink in skill source: demo/linked.md" \
    env SKILLS_DIR="$skills" REFERENCE_ROOT="$fixture" bash "$CHECK"
rm "$skills/demo/linked.md"

ln -s "$skills" "$TMP/linked-skills"
expect "symlinked skills root" 0 "OK:" \
    env SKILLS_DIR="$TMP/linked-skills" REFERENCE_ROOT="$fixture" bash "$CHECK"

mkdir -p "$TMP/failbin"
printf '#!/usr/bin/env bash\nexit 2\n' > "$TMP/failbin/find"
chmod +x "$TMP/failbin/find"
expect "scan failure propagates" 2 "could not scan skill source" \
    env PATH="$TMP/failbin:$PATH" SKILLS_DIR="$skills" REFERENCE_ROOT="$fixture" bash "$CHECK"
mkdir -p "$TMP/grepbin"
printf '#!/usr/bin/env bash\nexit 2\n' > "$TMP/grepbin/grep"
chmod +x "$TMP/grepbin/grep"
expect "reference search failure propagates" 2 "reference search error" \
    env PATH="$TMP/grepbin:$PATH" SKILLS_DIR="$skills" REFERENCE_ROOT="$fixture" bash "$CHECK"

same="$TMP/same/.agents/skills"
mkdir -p "$same/demo/sub"
printf 'See sub/guide.md.\n' > "$same/demo/SKILL.md"
printf 'top\n' > "$same/demo/guide.md"
printf 'sub\n' > "$same/demo/sub/guide.md"
expect "same-skill path collision" 1 "unreferenced companion: demo/guide.md" \
    env SKILLS_DIR="$same" REFERENCE_ROOT="$TMP/same" bash "$CHECK"

dead="$TMP/dead/.agents/skills"
mkdir -p "$dead/demo" "$dead/other"
printf 'See other.md.\n' > "$dead/demo/SKILL.md"
printf 'guide.md\n' > "$dead/demo/other.md"
printf 'demo\n' > "$dead/demo/guide.md"
printf 'nothing\n' > "$dead/other/SKILL.md"
printf 'other\n' > "$dead/other/guide.md"
expect "dead companion does not vouch" 1 "unreferenced companion: demo/guide.md" \
    env SKILLS_DIR="$dead" REFERENCE_ROOT="$TMP/dead" bash "$CHECK"

if [ "$failures" -ne 0 ]; then
    echo "check-skill-artifact-hygiene-selftest: $failures failure(s)" >&2
    exit 1
fi

echo "check-skill-artifact-hygiene-selftest: OK"
