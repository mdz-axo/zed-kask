---
title: "almost.green Nightly Dogfood Adapter"
audience: [developers, operators, agents]
last_updated: 2026-12-13
version: "0.1.0"
status: "Active"
domain: "Composition"
mds_categories: [domain, composition, trust, lifecycle]
---

# almost.green Nightly dogfood adapter

`kask/scripts/dogfood-almost-green.sh` runs the existing zed-kask validation
commands through an independent CTest script-mode **Nightly** client. It can
submit standard CTest `Update`, `Build`, `Test`, and `Done` parts to an
explicitly configured almost.green project.

The dashboard is **advisory evidence only**. It is not a merge gate, an
approval, or a substitute for the canonical command exit statuses and human
review. No almost.green project id or credential is shipped in this repository.

## Default: local Nightly, no submission

From the repository root:

```bash
bash kask/scripts/dogfood-almost-green.sh
```

With no `ALMOST_GREEN_SUBMIT_URL`, the adapter makes no dashboard submission.
Its production defaults are exactly:

- CTest `Build`: `bash kask/scripts/check-clippy.sh && cargo check -p zed`
- CTest `Test`: `bash kask/scripts/test`

These commands can be expensive. The adapter wraps them; it does not replace
or reimplement their package selection, lint profile, or test runner.

The CTest `Update` part records the currently checked-out Git revision with
`CTEST_UPDATE_VERSION_ONLY=TRUE`; it does not pull, checkout, or update the
source to another revision. Generated CTest drivers and state, and
`CARGO_TARGET_DIR`, are placed in a scratch binary directory outside the
repository. The adapter does not create a second clone, worktree, or source
copy.

By default, that scratch directory is a fresh
`${TMPDIR:-/tmp}/kask-almost-green.XXXXXX` directory and is removed on exit.
Set `KASK_CTEST_BINARY_DIR` to retain the local XML and logs for inspection.

## Cheap no-submit smoke

Select cheaper commands only for a smoke run; this does not change the
production defaults. Unsetting the submission variables guarantees that this
example makes no dashboard request:

```bash
env -u ALMOST_GREEN_SUBMIT_URL -u ALMOST_GREEN_BEARER_TOKEN \
  KASK_CTEST_BUILD_COMMAND='bash -n kask/scripts/check-clippy.sh' \
  KASK_CTEST_TEST_COMMAND='bash -n kask/scripts/test' \
  bash kask/scripts/dogfood-almost-green.sh
```

A successful smoke is evidence for the adapter path only, not evidence that
the full clippy, Zed check, or canonical test suite passed.

## Explicit live submission

Live submission requires an operator-provisioned almost.green project and
operator authorization to send build metadata and logs to that service. The
operator must supply the full HTTPS submission URL, including a nonempty
`project` query parameter:

```bash
ALMOST_GREEN_SUBMIT_URL='https://almost.green/api/submit?project=OPERATOR_PROJECT' \
  bash kask/scripts/dogfood-almost-green.sh
```

`OPERATOR_PROJECT` is a placeholder, not a bundled project id. Replace it with
the separately provisioned value only when authorizing a live run.

If the provisioned project requires a bearer token, provide it through the
environment. For example, to avoid putting the token in the command history:

```bash
read -rsp 'almost.green bearer token: ' ALMOST_GREEN_BEARER_TOKEN; echo
export ALMOST_GREEN_BEARER_TOKEN
ALMOST_GREEN_SUBMIT_URL='https://almost.green/api/submit?project=OPERATOR_PROJECT' \
  bash kask/scripts/dogfood-almost-green.sh
```

The token is optional when the server policy permits unauthenticated
submission. A token by itself does **not** enable submission. When enabled,
the adapter submits `Update`, `Build`, `Test`, and `Done` in that order using
`CTEST_SUBMIT_URL` and, when present, an `Authorization: Bearer …` header.
The wrapper exports the token only for an enabled submission. The CTest script
captures it for that header and removes it from the environment before local
operations; the generated Build and Test drivers also explicitly unset it.
The token is never placed in the `ctest` process command line or printed by the wrapper.

Provisioning, project selection, token custody, and authorization for the
network request and disclosed source revision/platform/build logs remain
operator responsibilities. The local selftest does not establish that any
project or credential exists or that a live submission would be accepted.

## Environment inputs

| Variable | Default and behavior |
|---|---|
| `ALMOST_GREEN_SUBMIT_URL` | Empty: no dashboard submission. To opt in, require an HTTPS URL with a nonempty host, no whitespace or URL credentials, and a nonempty `project` query value. A port must be numeric; bracketed IPv6 authorities such as `[2001:db8::1]:443` are accepted. |
| `ALMOST_GREEN_BEARER_TOKEN` | Empty/unset: no authorization header. Used only with a submission URL; a token-only run does not submit and does not pass the token to Build/Test drivers. When submission is enabled, an explicitly empty token or characters outside the bearer-token set are rejected. Never logged by the adapter. |
| `KASK_CTEST_BUILD_COMMAND` | `bash kask/scripts/check-clippy.sh && cargo check -p zed`. An operator-supplied shell command override intended for local smoke/selftests. |
| `KASK_CTEST_TEST_COMMAND` | `bash kask/scripts/test`. An operator-supplied shell command override intended for local smoke/selftests. |
| `KASK_CTEST_BINARY_DIR` | A fresh external directory under `TMPDIR`, removed on exit. An override must be absolute and outside the repository; an explicitly supplied directory is retained. Use a dedicated directory. |
| `TMPDIR` | `/tmp`. Selects the parent for the default scratch directory and must be absolute. |
| `CARGO_TARGET_DIR` | Forced by the adapter to `<scratch>/cargo-target` so Cargo build artifacts do not land in the repository; a caller-provided value is overridden. |

The wrapper also exports `KASK_CTEST_SOURCE_DIR` and the command/scratch
settings to `kask/scripts/ctest-nightly.cmake`. These are internal adapter
inputs, not additional operator configuration.

## Results and failures

CTest writes local `Update.xml`, `Build.xml`, and `Test.xml` under the scratch
directory's `Testing/` tree. With no submission URL, the adapter does not call
`ctest_submit`. With submission enabled, it also submits `Done` after the
other parts.

Update, Build, Test, and enabled submission failures are surfaced. Build and
Test are both attempted so a Build failure does not hide Test evidence; the
final client exit is nonzero if any step or enabled submission failed. A
nonzero result is never reported as a successful dashboard dogfood.

## Local selftest

```bash
bash kask/scripts/test-ctest-almost-green.sh
```

The selftest uses a fake `ctest` process for submission configuration and
process-failure propagation, and real CTest only with no submission URL and
cheap command overrides. The fake process is not a controlled submission
transport. A separate local CMake harness includes the actual `submit_part`
helper and overrides only the `ctest_submit` command boundary to check header
construction, no-submit behavior, and result/error failure marking without a
socket. Real CTest also probes that Build and Test do not inherit a token when
one is set without a URL.

The selftest checks canonical command construction, the no-submit default,
URL/token validation (including empty hosts and bracketed IPv6), credential
non-disclosure, failure propagation, external scratch/Cargo paths, local CTest
result parts, and unchanged source status. It makes no live dashboard request,
produces no live dashboard result, and does not run the full canonical
validation suite.
