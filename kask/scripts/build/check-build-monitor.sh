#!/bin/bash
# Regression test: build-monitor.sh attribution and units.
#
# Pins the monitor's four contracts:
#   1. ATTRIBUTION: only the build-owned tree (descendants of the monitor's
#      parent shell) is sampled. A CPU-burning decoy named `rust-analyzer`
#      OUTSIDE the tree — the exact process class the former name-matching
#      sampler misattributed — must not be counted.
#   2. UNITS: total_cpu_pct is interval utilization (per-pid cputime delta
#      over elapsed wall time), so CPU-burning children yield > 0 on every
#      row.
#   3. SILENCE: a tree pid that vanishes between the listing and its
#      /proc/<pid>/stat read (constant under cargo — short-lived children)
#      is skipped without stderr noise. The sampler's stderr is inherited
#      by the install shell, so a leaked ENOENT interleaves with cargo's
#      compile output (observed live 2026-10-06).
#   4. FAILURE VISIBILITY: trace-write failures terminate the sampler and
#      propagate through install.sh instead of printing a false success.
#
# The stop protocol mirrors install.sh's: the monitor is SIGTERMed first,
# then the build shell — so no race row can be emitted after the kill.
# Runtime: ~9s plus the bounded failure fixtures.

set -euo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
errors=0
fail() { echo "FAIL: $1" >&2; errors=$((errors + 1)); }

sandbox="$(mktemp -d)"
trap 'rm -rf "$sandbox"' EXIT
trace="$sandbox/trace.csv"

# The "install shell": starts the monitor (as install.sh does), then runs two
# CPU burners as its own children (the "build"), recording pids for
# deterministic cleanup.
parent_script="$sandbox/parent.sh"
cat > "$parent_script" <<EOF
#!/bin/bash
bash "$script_dir/build-monitor.sh" "$trace" 1 &
echo \$! > "$sandbox/monitor.pid"
while [ \$SECONDS -lt 30 ]; do :; done &
echo \$! > "$sandbox/burner1.pid"
while [ \$SECONDS -lt 30 ]; do :; done &
echo \$! > "$sandbox/burner2.pid"
wait
EOF
bash "$parent_script" &
parent_pid=$!

# The decoy: a CPU burner named rust-analyzer, a SIBLING of the install
# shell (a child of this test), not a descendant — the editor's language
# server is never part of the build's process tree.
decoy="$sandbox/rust-analyzer"
printf '#!/bin/bash\nwhile [ $SECONDS -lt 30 ]; do :; done\n' > "$decoy"
chmod +x "$decoy"
"$decoy" &
decoy_pid=$!

sleep 4

# install.sh's stop protocol: monitor first, then the build shell.
kill "$(cat "$sandbox/monitor.pid")" 2>/dev/null || true
sleep 0.3
kill "$parent_pid" "$decoy_pid" 2>/dev/null || true
wait "$parent_pid" "$decoy_pid" 2>/dev/null || true
for f in "$sandbox"/burner*.pid; do
    [ -f "$f" ] && kill "$(cat "$f")" 2>/dev/null || true
done

# --- assertions ------------------------------------------------------------
[ -s "$trace" ] || { echo "FAIL: no trace rows emitted"; exit 1; }
[ "$(head -1 "$trace")" = "timestamp,n_build_procs,total_cpu_pct,total_rss_mb,busiest_proc" ] \
    || fail "unexpected CSV header: $(head -1 "$trace")"

rows=$(($(wc -l < "$trace") - 1))
[ "$rows" -ge 2 ] || fail "expected >= 2 sample rows, got $rows"

# The tree is exactly: the install shell + 2 burners (the monitor's own
# subtree is excluded). The out-of-tree decoy must never appear — if it
# did, n_build_procs would read 4.
while IFS=, read -r _ts n cpu _rss busiest; do
    [ "$n" = "3" ] || fail "expected 3 build-tree procs (install shell + 2 burners), got $n"
    awk -v v="$cpu" 'BEGIN { exit !(v > 50) }' || fail "interval CPU% not positive under burn: $cpu"
    [ "$busiest" != "-" ] || fail "busiest_proc missing under burn"
done < <(tail -n +2 "$trace")

# --- contract 3: a vanished pid is skipped silently -------------------------
#
# The listing→read race, constructed rather than hoped for: the tree is
# padded with 800 sleepers so the monitor's per-sample window (ps scan ~23ms
# + awk + read loop ~25ms) is tens of ms wide. The 24 sacrificial members
# are spawned last (highest pids → listed and read last), and a row-synced
# sweep of kills at ~6ms spacing covers the window: each kill lands between
# a sacrificial pid's listing and its read, so its /proc/<pid>/stat is gone
# at read time — the exact race a real build hits constantly (short-lived
# rustc/cc children; observed live 2026-10-06). The monitor's stderr is
# captured to a file; it must stay empty. A kill that misses the window is a
# harmless no-op (the pid is either not listed or already read), so this
# check can never false-fail.
race_trace="$sandbox/race-trace.csv"
race_parent_script="$sandbox/race-parent.sh"
cat > "$race_parent_script" <<EOF
#!/bin/bash
trap 'kill \$(jobs -p) 2>/dev/null' EXIT
bash "$script_dir/build-monitor.sh" "$race_trace" 1 2> "$sandbox/race.stderr" &
echo \$! > "$sandbox/race-monitor.pid"
for i in \$(seq 800); do sleep 12 & done
for i in \$(seq 24); do sleep 12 & echo \$! >> "$sandbox/race-sac.pid"; done
wait
EOF
bash "$race_parent_script" &
race_parent_pid=$!

# Row-sync to the monitor: after the 2nd row lands, the next sample's ps
# starts ~1s later. Sweep the kills across that sample's window.
sleep 1.9
for _ in $(seq 200); do
    [ "$(wc -l < "$race_trace")" -ge 3 ] && break
    sleep 0.005
done
sleep 1.0
for spid in $(cat "$sandbox/race-sac.pid"); do
    kill "$spid" 2>/dev/null || true
    sleep 0.005
done
sleep 1

kill "$(cat "$sandbox/race-monitor.pid")" 2>/dev/null || true
sleep 0.3
kill "$race_parent_pid" 2>/dev/null || true
wait "$race_parent_pid" 2>/dev/null || true

[ -s "$race_trace" ] || fail "race scenario: no trace rows emitted"
if [ -s "$sandbox/race.stderr" ]; then
    fail "monitor leaked stderr when a listed pid vanished before its read (first line: $(head -1 "$sandbox/race.stderr"))"
fi

# --- contract 4: trace-write failures are fatal and visible -----------------
fixture="$sandbox/install-fixture"
mkdir -p "$fixture/repo" "$fixture/bin" "$fixture/elan/bin" "$fixture/home" "$fixture/trace-dir"
printf 'version = "0.42.3"\n' > "$fixture/repo/Cargo.toml"
cat > "$fixture/bin/cargo" <<'EOF'
#!/bin/bash
sleep 1
exit 0
EOF
cat > "$fixture/elan/bin/elan" <<'EOF'
#!/bin/bash
case "${1:-} ${2:-} ${3:-}" in
    "toolchain install leanprover/lean4:v4.34.0") exit 0 ;;
    "run leanprover/lean4:v4.34.0 lean") echo "Lean (version 4.34.0, commit fixture)"; exit 0 ;;
    "run leanprover/lean4:v4.34.0 lake") echo "Lake version 4.34.0"; exit 0 ;;
    *) echo "unexpected elan args: $*" >&2; exit 1 ;;
esac
EOF
printf '#!/bin/bash\nexit 0\n' > "$fixture/bin/ps"
chmod 700 "$fixture/bin/cargo" "$fixture/bin/ps" "$fixture/elan/bin/elan"

set +e
timeout 5 bash "$script_dir/build-monitor.sh" "$fixture/trace-dir" 1 >"$fixture/monitor-write.log" 2>&1
monitor_rc=$?
set -e
if [ "$monitor_rc" -eq 0 ] || [ "$monitor_rc" -eq 124 ]; then
    fail "monitor did not exit nonzero on a trace-write failure (rc=$monitor_rc)"
fi
grep -q "cannot write trace file" "$fixture/monitor-write.log" \
    || fail "monitor trace-write failure was not named in stderr"

# Allow the header write, then fail the first sample append through an
# exported shell-function boundary. This exercises the append branch itself.
append_trace="$fixture/append-trace.csv"
echo() {
    case "${1:-}" in
        "timestamp,n_build_procs,total_cpu_pct,total_rss_mb,busiest_proc" | build-monitor:*)
            builtin echo "$@"
            ;;
        *)
            return 1
            ;;
    esac
}
export -f echo
# APPEND_MONITOR_SCRIPT lets this same fixture run against a baseline monitor.
set +e
timeout 5 bash "${APPEND_MONITOR_SCRIPT:-$script_dir/build-monitor.sh}" "$append_trace" 1 >"$fixture/append-write.log" 2>&1
append_rc=$?
set -e
unset -f echo
if [ "$append_rc" -eq 0 ] || [ "$append_rc" -eq 124 ]; then
    fail "monitor did not exit nonzero on an append-write failure (rc=$append_rc)"
fi
grep -q "cannot write trace file" "$fixture/append-write.log" \
    || fail "monitor append-write failure was not named in stderr"
[ "$(head -1 "$append_trace")" = "timestamp,n_build_procs,total_cpu_pct,total_rss_mb,busiest_proc" ] \
    || fail "append-failure fixture did not successfully write the header first"

set +e
env PATH="$fixture/bin:$PATH" HOME="$fixture/home" ELAN_HOME="$fixture/elan" LD_LIBRARY_PATH= \
    HKASK_SOURCE_DIR="$fixture/repo" HKASK_SKIP_CHECKS=true \
    HKASK_BUILD_TRACE="$fixture/trace-dir" HKASK_SCCACHE_DIR="$fixture/no-sccache" \
    bash "$script_dir/install.sh" --build-only --skip-deps --skip-rust \
    >"$fixture/install.log" 2>&1
install_rc=$?
set -e
if [ "$install_rc" -eq 0 ]; then
    fail "build-only succeeded despite a monitor trace-write failure"
fi
if ! grep -q "Build monitor" "$fixture/install.log"; then
    fail "build-only did not surface the monitor failure"
    cat "$fixture/install.log" >&2
fi
if grep -q "CPU/RSS trace written" "$fixture/install.log"; then
    fail "build-only printed a false trace-success line after monitor failure"
fi

# Positive control: the same stubbed build succeeds with a writable trace.
set +e
env PATH="$fixture/bin:$PATH" HOME="$fixture/home" ELAN_HOME="$fixture/elan" LD_LIBRARY_PATH= \
    HKASK_SOURCE_DIR="$fixture/repo" HKASK_SKIP_CHECKS=true \
    HKASK_BUILD_TRACE="$fixture/trace.csv" HKASK_SCCACHE_DIR="$fixture/no-sccache" \
    bash "$script_dir/install.sh" --build-only --skip-deps --skip-rust \
    >"$fixture/install-success.log" 2>&1
success_rc=$?
set -e
if [ "$success_rc" -ne 0 ]; then
    fail "build-only failed with a writable monitor trace (rc=$success_rc)"
    cat "$fixture/install-success.log" >&2
fi
grep -q "CPU/RSS trace written" "$fixture/install-success.log" \
    || fail "successful build did not report its writable trace"
grep -q "Build complete" "$fixture/install-success.log" \
    || fail "successful build did not reach Build complete"

if [ "$errors" -gt 0 ]; then
    echo "REGRESSION: $errors build-monitor failure(s) detected." >&2
    exit 1
fi

echo "PASS: build-monitor attribution, units, silence, and trace-failure propagation pins hold."
