#!/usr/bin/env bash
# Local-only conformance checks for the CTest/almost.green adapter. No case
# contacts a dashboard: configuration and process-failure cases use a fake
# ctest process, while real CTest cases always omit ALMOST_GREEN_SUBMIT_URL
# and run cheap commands. A separate CMake harness tests submit_part directly
# through a controlled ctest_submit function seam, not a network transport.
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
entrypoint="$repo_root/kask/scripts/dogfood-almost-green.sh"
ctest_script="$repo_root/kask/scripts/ctest-nightly.cmake"

fail() {
  echo "FAIL: $*" >&2
  exit 1
}

assert_eq() {
  local expected=$1 actual=$2 label=$3
  [[ "$actual" == "$expected" ]] || fail "$label (expected '$expected', got '$actual')"
}

assert_part() {
  local binary_dir=$1 part=$2
  find "$binary_dir/Testing" -name "$part.xml" -print -quit | grep -q . \
    || fail "$part.xml was not generated under $binary_dir/Testing"
}

[[ -f "$entrypoint" ]] || fail "entrypoint not found: $entrypoint"
[[ -f "$ctest_script" ]] || fail "CTest script not found: $ctest_script"
command -v ctest >/dev/null 2>&1 || fail "ctest is required for the local selftest"

fixture="$(mktemp -d)"
trap 'rm -rf "$fixture"' EXIT
fake_bin="$fixture/fake-bin"
mkdir -p "$fake_bin"

# This process boundary records non-secret configuration only. It never opens
# a socket and records just whether a token was present, never its value.
cat > "$fake_bin/ctest" <<'EOF'
#!/usr/bin/env bash
printf '%s\n' "$@" > "$FAKE_CTEST_RECORD_DIR/args"
printf '%s' "$KASK_CTEST_BUILD_COMMAND" > "$FAKE_CTEST_RECORD_DIR/build-command"
printf '%s' "$KASK_CTEST_TEST_COMMAND" > "$FAKE_CTEST_RECORD_DIR/test-command"
printf '%s' "$KASK_CTEST_BINARY_DIR" > "$FAKE_CTEST_RECORD_DIR/binary-dir"
printf '%s' "$CARGO_TARGET_DIR" > "$FAKE_CTEST_RECORD_DIR/cargo-target"
printf '%s' "${ALMOST_GREEN_SUBMIT_URL:-}" > "$FAKE_CTEST_RECORD_DIR/submit-url"
printf '%s' "${ALMOST_GREEN_BEARER_TOKEN:+present}" > "$FAKE_CTEST_RECORD_DIR/token-state"
exit "${FAKE_CTEST_EXIT:-0}"
EOF
chmod +x "$fake_bin/ctest"

run_fake() {
  local name=$1
  shift
  local record="$fixture/$name"
  mkdir -p "$record"
  set +e
  env -u ALMOST_GREEN_SUBMIT_URL -u ALMOST_GREEN_BEARER_TOKEN \
    -u KASK_CTEST_BINARY_DIR -u KASK_CTEST_BUILD_COMMAND \
    -u KASK_CTEST_TEST_COMMAND -u CARGO_TARGET_DIR \
    PATH="$fake_bin:$PATH" FAKE_CTEST_RECORD_DIR="$record" \
    "$@" bash "$entrypoint" > "$record/log" 2>&1
  RUN_EXIT=$?
  set -e
}

# Default construction: canonical commands, no URL, external scratch, and no
# credential or submission option on the CTest command line.
run_fake default
assert_eq 0 "$RUN_EXIT" "default fake CTest run"
assert_eq "--script
$ctest_script" "$(cat "$fixture/default/args")" "CTest script invocation"
assert_eq 'bash kask/scripts/check-clippy.sh && cargo check -p zed' \
  "$(cat "$fixture/default/build-command")" "default Build command"
assert_eq 'bash kask/scripts/test' \
  "$(cat "$fixture/default/test-command")" "default Test command"
assert_eq '' "$(cat "$fixture/default/submit-url")" "default submission URL"
assert_eq '' "$(cat "$fixture/default/token-state")" "default token state"
default_binary="$(cat "$fixture/default/binary-dir")"
[[ "$default_binary" == /* ]] || fail "default scratch directory is not absolute"
[[ "$default_binary" != "$repo_root" && "$default_binary" != "$repo_root"/* ]] \
  || fail "default scratch directory is inside the repository"
assert_eq "$default_binary/cargo-target" "$(cat "$fixture/default/cargo-target")" \
  "scratch Cargo target"
[[ ! -e "$default_binary" ]] || fail "default scratch directory was not removed"
echo "OK: canonical command construction, no-submit default, and scratch cleanup"

# A token alone does not opt in to submission.
secret='selftest-token-DO-NOT-USE'
run_fake token-only ALMOST_GREEN_BEARER_TOKEN="$secret"
assert_eq 0 "$RUN_EXIT" "token-only run"
assert_eq '' "$(cat "$fixture/token-only/submit-url")" "token-only submission URL"
assert_eq '' "$(cat "$fixture/token-only/token-state")" "token-only bearer forwarding"
! grep -Fq "$secret" "$fixture/token-only/log" "$fixture/token-only/args" \
  || fail "token-only secret appeared in output or argv"

# Explicit valid submission configuration reaches the fake CTest environment;
# neither the wrapper nor the fake process logs the bearer value.
submit_url='https://almost.green/api/submit?project=selftest&channel=nightly'
run_fake valid-submit ALMOST_GREEN_SUBMIT_URL="$submit_url" \
  ALMOST_GREEN_BEARER_TOKEN="$secret"
assert_eq 0 "$RUN_EXIT" "valid submission configuration"
assert_eq "$submit_url" "$(cat "$fixture/valid-submit/submit-url")" "submission URL forwarding"
assert_eq present "$(cat "$fixture/valid-submit/token-state")" "bearer forwarding"
! grep -Fq "$secret" "$fixture/valid-submit/log" "$fixture/valid-submit/args" \
  || fail "bearer token appeared in output or argv"
echo "OK: explicit URL/token forwarding without credential disclosure"

# Bracketed IPv6 authorities are valid when their host and optional port are
# nonempty; the fake process ensures this remains a local configuration check.
ipv6_url='https://[2001:db8::1]:443/api/submit?project=selftest'
run_fake valid-ipv6 ALMOST_GREEN_SUBMIT_URL="$ipv6_url"
assert_eq 0 "$RUN_EXIT" "bracketed IPv6 submission configuration"
assert_eq "$ipv6_url" "$(cat "$fixture/valid-ipv6/submit-url")" "IPv6 submission URL forwarding"

# Invalid configuration must fail before even the fake CTest process runs.
invalid_urls=(
  'http://almost.green/api/submit?project=selftest'
  'https://almost.green/api/submit'
  'https://almost.green/api/submit?project='
  'https://almost.green/api/submit?project=#fragment'
  'https://almost.green/api/submit?other=value'
  'https://user:password@almost.green/api/submit?project=selftest'
  'https://:443/api/submit?project=selftest'
  'https://[]:443/api/submit?project=selftest'
  'https://[2001:db8::1/api/submit?project=selftest'
  'https://[2001:db8::1]bogus/api/submit?project=selftest'
  'https://2001:db8::1/api/submit?project=selftest'
  'https://almost.green/api/submit?project=self test'
)
index=0
for url in "${invalid_urls[@]}"; do
  index=$((index + 1))
  name="invalid-url-$index"
  run_fake "$name" ALMOST_GREEN_SUBMIT_URL="$url"
  (( RUN_EXIT != 0 )) || fail "invalid URL was accepted: $url"
  [[ ! -e "$fixture/$name/args" ]] || fail "CTest ran for invalid URL: $url"
done

invalid_tokens=('' 'bad token' $'bad\rreturn' $'bad\nnewline')
index=0
for token in "${invalid_tokens[@]}"; do
  index=$((index + 1))
  name="invalid-token-$index"
  run_fake "$name" ALMOST_GREEN_SUBMIT_URL="$submit_url" \
    ALMOST_GREEN_BEARER_TOKEN="$token"
  (( RUN_EXIT != 0 )) || fail "invalid bearer token $index was accepted"
  [[ ! -e "$fixture/$name/args" ]] || fail "CTest ran for an invalid bearer token"
done
! grep -Fq 'newline' "$fixture/invalid-token-4/log" \
  || fail "rejected bearer token appeared in the log"
echo "OK: HTTPS/project URL and bearer validation rejects before CTest"

# This fake process checks only entrypoint failure propagation. It does not
# exercise ctest_submit or claim to be a controlled submission transport.
run_fake fake-ctest-failure ALMOST_GREEN_SUBMIT_URL="$submit_url" \
  ALMOST_GREEN_BEARER_TOKEN="$secret" FAKE_CTEST_EXIT=19
assert_eq 19 "$RUN_EXIT" "fake CTest process failure"
echo "OK: fake CTest process failure propagates (not a submission transport test)"

# Exercise the actual submit_part/header/failure logic in CMake. The harness
# overrides only the ctest_submit command boundary, so no socket is opened.
cat > "$fixture/submit-helpers.cmake" <<'EOF'
cmake_minimum_required(VERSION 3.20)

set(KASK_CTEST_HELPERS_ONLY TRUE)
set(ENV{ALMOST_GREEN_SUBMIT_URL} "https://almost.green/api/submit?project=selftest")
set(ENV{ALMOST_GREEN_BEARER_TOKEN} "selftest-token-DO-NOT-USE")
set(KASK_TEST_RESULT 0)
set(KASK_TEST_ERROR 0)
set_property(GLOBAL PROPERTY KASK_TEST_CALL_COUNT 0)
set_property(GLOBAL PROPERTY KASK_TEST_LAST_ARGS "")

function(ctest_submit)
  get_property(count GLOBAL PROPERTY KASK_TEST_CALL_COUNT)
  math(EXPR count "${count} + 1")
  set_property(GLOBAL PROPERTY KASK_TEST_CALL_COUNT "${count}")
  set_property(GLOBAL PROPERTY KASK_TEST_LAST_ARGS "${ARGV}")
  set(result "${KASK_TEST_RESULT}" PARENT_SCOPE)
  set(error "${KASK_TEST_ERROR}" PARENT_SCOPE)
endfunction()

include("$ENV{KASK_CTEST_SCRIPT}")

get_property(failed GLOBAL PROPERTY KASK_NIGHTLY_FAILED)
if(failed)
  message(FATAL_ERROR "helper inclusion started in a failed state")
endif()
if(NOT "$ENV{ALMOST_GREEN_BEARER_TOKEN}" STREQUAL "")
  message(FATAL_ERROR "helper inclusion left the bearer token in the environment")
endif()

# No URL means no submit call, even when a token and a failing result exist.
set(ENV{ALMOST_GREEN_SUBMIT_URL} "")
set(KASK_CTEST_BEARER_TOKEN "must-not-be-used")
set(KASK_TEST_RESULT 19)
submit_part(Update)
get_property(count GLOBAL PROPERTY KASK_TEST_CALL_COUNT)
if(NOT count EQUAL 0)
  message(FATAL_ERROR "no-submit submit_part invoked ctest_submit")
endif()
get_property(failed GLOBAL PROPERTY KASK_NIGHTLY_FAILED)
if(failed)
  message(FATAL_ERROR "no-submit submit_part marked the run failed")
endif()

# A configured token becomes exactly one Authorization header.
set(ENV{ALMOST_GREEN_SUBMIT_URL} "https://almost.green/api/submit?project=selftest")
set(KASK_CTEST_BEARER_TOKEN "selftest-token-DO-NOT-USE")
set(KASK_TEST_RESULT 0)
set(KASK_TEST_ERROR 0)
submit_part(Build)
get_property(arguments GLOBAL PROPERTY KASK_TEST_LAST_ARGS)
set(expected "PARTS;Build;RETURN_VALUE;result;CAPTURE_CMAKE_ERROR;error;HTTPHEADER;Authorization: Bearer selftest-token-DO-NOT-USE")
if(NOT "${arguments}" STREQUAL "${expected}")
  message(FATAL_ERROR "unexpected token submit arguments: ${arguments}")
endif()
get_property(failed GLOBAL PROPERTY KASK_NIGHTLY_FAILED)
if(failed)
  message(FATAL_ERROR "successful submit_part marked the run failed")
endif()

# An empty token omits HTTPHEADER rather than emitting an empty credential.
set(KASK_CTEST_BEARER_TOKEN "")
submit_part(Test)
get_property(arguments GLOBAL PROPERTY KASK_TEST_LAST_ARGS)
set(expected "PARTS;Test;RETURN_VALUE;result;CAPTURE_CMAKE_ERROR;error")
if(NOT "${arguments}" STREQUAL "${expected}")
  message(FATAL_ERROR "unexpected unauthenticated submit arguments: ${arguments}")
endif()

# Both a nonzero submit result and a captured CMake error mark failure.
set(KASK_TEST_RESULT 19)
set(KASK_TEST_ERROR 0)
submit_part(Done)
get_property(failed GLOBAL PROPERTY KASK_NIGHTLY_FAILED)
if(NOT failed)
  message(FATAL_ERROR "nonzero submit result was not propagated")
endif()
set_property(GLOBAL PROPERTY KASK_NIGHTLY_FAILED FALSE)
set(KASK_TEST_RESULT 0)
set(KASK_TEST_ERROR -1)
submit_part(Update)
get_property(failed GLOBAL PROPERTY KASK_NIGHTLY_FAILED)
if(NOT failed)
  message(FATAL_ERROR "captured CMake submit error was not propagated")
endif()

message("SUBMIT_HELPERS_OK")
EOF
set +e
KASK_CTEST_SCRIPT="$ctest_script" cmake -P "$fixture/submit-helpers.cmake" \
  > "$fixture/submit-helpers.log" 2>&1
helpers_exit=$?
set -e
assert_eq 0 "$helpers_exit" "direct CMake submit helper checks (see $fixture/submit-helpers.log)"
grep -Fq SUBMIT_HELPERS_OK "$fixture/submit-helpers.log" \
  || fail "CMake submit helper success marker is missing"
echo "OK: direct CMake submit_part/header/failure checks use a local controlled seam"

# Real CTest smoke: no URL, no expensive validation, no dashboard request.
git -C "$repo_root" --no-optional-locks status --porcelain=v1 > "$fixture/status.before"
smoke_binary="$fixture/real-smoke"
set +e
env -u ALMOST_GREEN_SUBMIT_URL -u ALMOST_GREEN_BEARER_TOKEN \
  KASK_CTEST_BINARY_DIR="$smoke_binary" \
  KASK_CTEST_BUILD_COMMAND='bash -n kask/scripts/check-clippy.sh' \
  KASK_CTEST_TEST_COMMAND='bash -n kask/scripts/test' \
  bash "$entrypoint" > "$fixture/real-smoke.log" 2>&1
smoke_exit=$?
set -e
assert_eq 0 "$smoke_exit" "real no-submit CTest smoke (see $fixture/real-smoke.log on failure)"
for part in Update Build Test; do
  assert_part "$smoke_binary" "$part"
done
if find "$smoke_binary/Testing" -name Submit.xml -print -quit | grep -q .; then
  fail "no-submit smoke produced Submit.xml"
fi
echo "OK: real Nightly Update/Build/Test smoke with no submission"

# Invoke CTest directly so this regression cannot pass merely because the
# shell wrapper unset the token first. These probes record only present/absent,
# never the token value.
token_binary="$fixture/real-token-only"
token_build_probe="$fixture/token-build-probe"
token_test_probe="$fixture/token-test-probe"
set +e
env -u ALMOST_GREEN_SUBMIT_URL ALMOST_GREEN_BEARER_TOKEN="$secret" \
  KASK_TEST_TOKEN_BUILD_PROBE="$token_build_probe" \
  KASK_TEST_TOKEN_TEST_PROBE="$token_test_probe" \
  KASK_CTEST_SOURCE_DIR="$repo_root" \
  KASK_CTEST_BINARY_DIR="$token_binary" \
  KASK_CTEST_BUILD_COMMAND='if [ "${ALMOST_GREEN_BEARER_TOKEN+x}" = x ]; then printf present > "$KASK_TEST_TOKEN_BUILD_PROBE"; else printf absent > "$KASK_TEST_TOKEN_BUILD_PROBE"; fi' \
  KASK_CTEST_TEST_COMMAND='if [ "${ALMOST_GREEN_BEARER_TOKEN+x}" = x ]; then printf present > "$KASK_TEST_TOKEN_TEST_PROBE"; else printf absent > "$KASK_TEST_TOKEN_TEST_PROBE"; fi' \
  ctest --script "$ctest_script" > "$fixture/real-token-only.log" 2>&1
token_exit=$?
set -e
assert_eq 0 "$token_exit" "real token-only CTest run (see $fixture/real-token-only.log)"
assert_eq absent "$(cat "$token_build_probe")" "Build driver bearer-token inheritance"
assert_eq absent "$(cat "$token_test_probe")" "Test driver bearer-token inheritance"
for driver in kask-build-driver.cmake kask-test-driver.cmake; do
  grep -Fq 'unset(ENV{ALMOST_GREEN_BEARER_TOKEN})' "$token_binary/$driver" \
    || fail "$driver does not explicitly unset the bearer token"
done
if find "$token_binary/Testing" -name Submit.xml -print -quit | grep -q .; then
  fail "token-only run produced Submit.xml"
fi
echo "OK: real Build/Test drivers do not inherit a token in a no-URL run"

# Both commands fail independently; the adapter must still produce Test.xml
# and return nonzero rather than stopping after the Build failure.
failure_binary="$fixture/real-failure"
set +e
env -u ALMOST_GREEN_SUBMIT_URL -u ALMOST_GREEN_BEARER_TOKEN \
  KASK_CTEST_BINARY_DIR="$failure_binary" \
  KASK_CTEST_BUILD_COMMAND='exit 23' \
  KASK_CTEST_TEST_COMMAND='exit 17' \
  bash "$entrypoint" > "$fixture/real-failure.log" 2>&1
failure_exit=$?
set -e
(( failure_exit != 0 )) || fail "failing Build/Test commands returned success"
assert_part "$failure_binary" Build
assert_part "$failure_binary" Test
grep -Fq 'kask-canonical-validation' "$failure_binary"/Testing/*/Test.xml \
  || fail "canonical CTest test did not run after the Build failure"
echo "OK: real Build/Test failures propagate and retain both result parts"

git -C "$repo_root" --no-optional-locks status --porcelain=v1 > "$fixture/status.after"
cmp -s "$fixture/status.before" "$fixture/status.after" \
  || fail "source-tree status changed during the no-submit CTest runs"
echo "OK: source-tree status unchanged"

# Keep the final claim explicit: these are local adapter checks, not a live
# almost.green result and not the full canonical validation suite.
echo "SELFTEST OK: local only; no dashboard request or live result, and no full validation suite was run."
