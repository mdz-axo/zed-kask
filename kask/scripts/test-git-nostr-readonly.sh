#!/usr/bin/env bash
# Local-only checks for git-nostr-readonly.sh. Fake Git executables record
# arguments and environment; no repository, relay, or dashboard is touched.
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
wrapper="$repo_root/kask/scripts/git-nostr-readonly.sh"
[[ -f "$wrapper" ]] || { echo "missing wrapper: $wrapper" >&2; exit 1; }

fixture="$(mktemp -d)"
trap 'rm -rf "$fixture"' EXIT
fake_bin="$fixture/bin"
mkdir -p "$fake_bin"

cat > "$fake_bin/git" <<'EOF'
#!/usr/bin/env bash
printf '%s\n' "$@" > "$FAKE_LOG/git-args"
printf '%s' "${NOSTR_SECRET_KEY:-}" > "$FAKE_LOG/secret"
printf '%s' "${NOSTR_CLIENT_KEY:-}" > "$FAKE_LOG/client"
printf '%s' "${GIT_PROTOCOL_FROM_USER:-}" > "$FAKE_LOG/protocol"
printf '%s' "${GIT_PROTOCOL_FROM_USER+x}" > "$FAKE_LOG/protocol-set"
exit "${FAKE_GIT_EXIT:-0}"
EOF
cat > "$fake_bin/git-remote-nostr" <<'EOF'
#!/usr/bin/env bash
exit 0
EOF
cat > "$fake_bin/git-nostr" <<'EOF'
#!/usr/bin/env bash
exit 0
EOF
chmod +x "$fake_bin/git" "$fake_bin/git-remote-nostr" "$fake_bin/git-nostr"

run_case() {
  local name=$1
  shift
  local record="$fixture/$name"
  mkdir -p "$record"
  local env_args=()
  while (( $# > 0 )) && [[ "$1" == *=* ]]; do
    env_args+=("$1")
    shift
  done
  local operation=$1
  shift
  set +e
  env -u NOSTR_SECRET_KEY -u NOSTR_CLIENT_KEY \
    PATH="$fake_bin:$PATH" FAKE_LOG="$record" \
    "${env_args[@]}" bash "$wrapper" "$operation" "$@" > "$record/log" 2>&1
  RUN_EXIT=$?
  set -e
  RUN_RECORD="$record"
}

assert_empty_file() {
  [[ ! -s "$1" ]] || { echo "expected empty file: $1" >&2; exit 1; }
}

assert_no_secrets() {
  assert_empty_file "$RUN_RECORD/secret"
  assert_empty_file "$RUN_RECORD/client"
}

original_path="$PATH"
secret='selftest-secret-DO-NOT-USE'
client='selftest-client-DO-NOT-USE'

run_case clone NOSTR_SECRET_KEY="$secret" NOSTR_CLIENT_KEY="$client" \
  clone nostr://purplekarrot.net/git-nostr
(( RUN_EXIT == 0 )) || { cat "$RUN_RECORD/log" >&2; exit 1; }
assert_no_secrets
[[ "$(cat "$RUN_RECORD/git-args")" == $'clone\n--\nnostr://purplekarrot.net/git-nostr' ]] \
  || { echo "unexpected clone args" >&2; exit 1; }
[[ ! -s "$RUN_RECORD/protocol" ]] || { echo "user nostr URL was incorrectly marked network-derived" >&2; exit 1; }
[[ ! -s "$RUN_RECORD/protocol-set" ]] || { echo "clone inherited GIT_PROTOCOL_FROM_USER" >&2; exit 1; }
echo "OK: clone preserves nostr:// identity and scrubs signing secrets"

run_case fetch NOSTR_SECRET_KEY="$secret" NOSTR_CLIENT_KEY="$client" \
  fetch nostr://purplekarrot.net/git-nostr refs/heads/main
(( RUN_EXIT == 0 )) || { cat "$RUN_RECORD/log" >&2; exit 1; }
assert_no_secrets
[[ "$(cat "$RUN_RECORD/git-args")" == $'fetch\n--\nnostr://purplekarrot.net/git-nostr\nrefs/heads/main' ]] \
  || { echo "unexpected fetch args" >&2; exit 1; }
[[ ! -s "$RUN_RECORD/protocol-set" ]] || { echo "fetch inherited GIT_PROTOCOL_FROM_USER" >&2; exit 1; }
echo "OK: fetch uses the external helper without signing secrets"

run_case clone-option NOSTR_SECRET_KEY="$secret" NOSTR_CLIENT_KEY="$client" \
  clone nostr://purplekarrot.net/git-nostr '--upload-pack=not-an-option'
(( RUN_EXIT == 0 )) || { cat "$RUN_RECORD/log" >&2; exit 1; }
[[ "$(cat "$RUN_RECORD/git-args")" == $'clone\n--\nnostr://purplekarrot.net/git-nostr\n--upload-pack=not-an-option' ]] \
  || { echo "clone option-like directory was not kept positional" >&2; exit 1; }

run_case fetch-option NOSTR_SECRET_KEY="$secret" NOSTR_CLIENT_KEY="$client" \
  fetch nostr://purplekarrot.net/git-nostr '--prune'
(( RUN_EXIT == 0 )) || { cat "$RUN_RECORD/log" >&2; exit 1; }
[[ "$(cat "$RUN_RECORD/git-args")" == $'fetch\n--\nnostr://purplekarrot.net/git-nostr\n--prune' ]] \
  || { echo "fetch option-like refspec was not kept positional" >&2; exit 1; }
echo "OK: clone/fetch option terminators preserve option-like positional arguments"

pr_event='nevent1qqs2skg4a2fj7x5l32n0prtcxw4qjm43u664ue3n6zchn3azznkvehcpp4mhxue69uhkummn9ekx7mqpzemhxue69uhhyetvv9ujuurjd9kkzmpwdejhgq3qv25jqj332n630klwtqeqxgyrjl4alw4phmluhu2x6lcxzwy9m03sxpqqqqqqz5ndcyp'
run_case pr NOSTR_SECRET_KEY="$secret" NOSTR_CLIENT_KEY="$client" \
  GIT_PROTOCOL_FROM_USER=1 pr-checkout "$pr_event" review-feature
(( RUN_EXIT == 0 )) || { cat "$RUN_RECORD/log" >&2; exit 1; }
assert_no_secrets
[[ ! -s "$RUN_RECORD/protocol-set" ]] || { echo "PR checkout inherited GIT_PROTOCOL_FROM_USER" >&2; exit 1; }
[[ "$(cat "$RUN_RECORD/git-args")" == "nostr
pr
checkout
$pr_event
--branch
review-feature" ]] \
  || { echo "PR checkout did not pass the original nevent to the helper" >&2; exit 1; }
echo "OK: PR checkout delegates latest-eligible-revision selection to git nostr pr checkout"

commit='0123456789abcdef0123456789abcdef01234567'
run_case derived NOSTR_SECRET_KEY="$secret" NOSTR_CLIENT_KEY="$client" \
  fetch-derived https://github.com/org/repo.git "$commit"
(( RUN_EXIT == 0 )) || { cat "$RUN_RECORD/log" >&2; exit 1; }
assert_no_secrets
[[ "$(cat "$RUN_RECORD/git-args")" == "fetch
--
https://github.com/org/repo.git
$commit" ]] || { echo "unexpected derived fetch args" >&2; exit 1; }
[[ "$(cat "$RUN_RECORD/protocol")" == 0 ]] \
  || { echo "network-derived URL did not use GIT_PROTOCOL_FROM_USER=0" >&2; exit 1; }
[[ "$(cat "$RUN_RECORD/protocol-set")" == x ]] \
  || { echo "network-derived URL did not explicitly set GIT_PROTOCOL_FROM_USER" >&2; exit 1; }
echo "OK: network-derived object-store fetch uses GIT_PROTOCOL_FROM_USER=0"

for inherited in 0 1; do
  run_case "protocol-clone-$inherited" GIT_PROTOCOL_FROM_USER="$inherited" \
    clone nostr://purplekarrot.net/git-nostr
  (( RUN_EXIT == 0 )) || { cat "$RUN_RECORD/log" >&2; exit 1; }
  [[ ! -s "$RUN_RECORD/protocol-set" ]] \
    || { echo "clone retained inherited protocol value $inherited" >&2; exit 1; }

  run_case "protocol-fetch-$inherited" GIT_PROTOCOL_FROM_USER="$inherited" \
    fetch nostr://purplekarrot.net/git-nostr refs/heads/main
  (( RUN_EXIT == 0 )) || { cat "$RUN_RECORD/log" >&2; exit 1; }
  [[ ! -s "$RUN_RECORD/protocol-set" ]] \
    || { echo "fetch retained inherited protocol value $inherited" >&2; exit 1; }

  run_case "protocol-derived-$inherited" GIT_PROTOCOL_FROM_USER="$inherited" \
    fetch-derived https://github.com/org/repo.git "$commit"
  (( RUN_EXIT == 0 )) || { cat "$RUN_RECORD/log" >&2; exit 1; }
  [[ "$(cat "$RUN_RECORD/protocol")" == 0 && "$(cat "$RUN_RECORD/protocol-set")" == x ]] \
    || { echo "derived fetch did not override inherited protocol value $inherited" >&2; exit 1; }
done
echo "OK: inherited protocol values 0/1 are cleared for user operations and forced to 0 only for derived fetch"

run_case bad-event pr-checkout not-an-event
(( RUN_EXIT != 0 )) || { echo "malformed PR event was accepted" >&2; exit 1; }
[[ ! -e "$RUN_RECORD/git-args" ]] || { echo "malformed PR event reached git" >&2; exit 1; }
echo "OK: malformed PR event is refused before Git execution"

run_case bad-derived fetch-derived http://github.com/org/repo.git "$commit"
(( RUN_EXIT != 0 )) || { echo "non-HTTPS derived URL was accepted" >&2; exit 1; }
[[ ! -e "$RUN_RECORD/git-args" ]] || { echo "non-HTTPS derived URL reached git" >&2; exit 1; }
echo "OK: non-HTTPS derived URL is refused before Git execution"

run_case bad-remote clone https://github.com/org/repo.git
(( RUN_EXIT != 0 )) || { echo "ordinary URL was accepted by the Nostr wrapper" >&2; exit 1; }
[[ ! -e "$RUN_RECORD/git-args" ]] || { echo "ordinary URL reached the Nostr wrapper" >&2; exit 1; }
echo "OK: non-Nostr clone URL is refused before Git execution"

run_case helper-failure FAKE_GIT_EXIT=17 pr-checkout "$pr_event"
(( RUN_EXIT == 17 )) || { echo "helper failure did not propagate: $RUN_EXIT" >&2; exit 1; }
echo "OK: helper-reported ineligible revision fails without wrapper mutation"

missing_bin="$fixture/missing-bin"
mkdir -p "$missing_bin"
cat > "$missing_bin/git" <<'EOF'
#!/usr/bin/env bash
touch "$FAKE_LOG/git-ran"
exit 0
EOF
chmod +x "$missing_bin/git"
record="$fixture/missing-helper"
mkdir -p "$record"
set +e
PATH="$missing_bin:/usr/bin:/bin" FAKE_LOG="$record" bash "$wrapper" clone nostr://purplekarrot.net/git-nostr > "$record/log" 2>&1
missing_exit=$?
set -e
(( missing_exit != 0 )) || { echo "missing helper was accepted" >&2; exit 1; }
[[ ! -e "$record/git-ran" ]] || { echo "clone ran without git-remote-nostr" >&2; exit 1; }
grep -Fq 'git-remote-nostr is required' "$record/log" \
  || { echo "missing-helper error is not actionable" >&2; exit 1; }
echo "OK: missing helper is refused before clone execution"

PATH="$original_path"
echo "SELFTEST OK: local fake-helper checks only; no live helper, clone, PR checkout, or publication was executed."
