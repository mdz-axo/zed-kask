---
title: "Keyring Respawn Runbook — Secret Service Portal Wedge"
audience: [operators, agents, developers]
last_updated: 2026-12-07
version: "1.0.0"
status: "Active"
domain: "Core"
mds_categories: [trust, lifecycle]
---

# Keyring respawn after a gnome-keyring crash

## Purpose

Restore keychain reads after the Secret Service portal wedges — for example
the 2026-12-06 incident, when a startup credential burst tripped a
NULL-client assertion inside gnome-keyring, core-dumping the daemon; the
crash left a stale `/run/user/1000/keyring/control` socket that wedged every
systemd respawn at init, and all keychain reads timed out portal-wide for
~2h (kata-kanban, curator and experimentation failed startup; the algedonic
board and the regulation archive were unreachable).

Use this runbook when keychain reads time out portal-wide, MCP servers fail
startup on missing credentials, or the gnome-keyring daemon has crashed.

## Procedure

1. Stop the daemon gracefully:

   ```
   systemctl --user stop gnome-keyring-daemon.service
   ```

2. Remove the stale control socket — a crash can leave
   `/run/user/1000/keyring/control` behind, and a stale socket wedges every
   respawn at init:

   ```
   rm -f /run/user/1000/keyring/control
   ```

3. Start the daemon:

   ```
   systemctl --user start gnome-keyring-daemon.service
   ```

4. Unlock the login keyring: seahorse → Login → Unlock. No prompt appears
   on its own.

5. Restart zed-kask. The editor's in-process keychain session does not
   survive the daemon it was bound to.

   **Open question (unverified):** whether the per-boot keyring session
   epoch with poison-on-timeout (commit `57d811ff`) now makes this step
   unnecessary is UNVERIFIED. Record the observation the next time this
   runbook runs; do not claim either way.

## Confound caveat — read before "simplifying" the sequence

The successful 2026-12-06 repair used graceful-stop + socket-removal
TOGETHER, after a SIGKILL + restart attempt had failed. Clean-stop vs
socket-removal was confounded — the runbook performs both deliberately.

## Verification after recovery

The 2026-12-06 repair was confirmed by a clean editor restart bringing all
11 MCP servers up in one pass with 0 critical alerts.

## Related records

- `DIVERGENCE.md` D5 — keychain access, the startup credential-recovery
  sweep, and the per-boot keyring session epoch.
- Postmortem hardening: `f43b1aa3` (binary-path hint only on spawn
  failures; stringified directive JSON accepted), `8cebb744`
  (five-minute ongoing recovery watch, caller-deadline-bounded keychain
  ops, failed-restart backoff), `57d811ff` (session epoch),
  `67365106` (memory-writability probe), `5721d1f0`, `90b4e239`.
- Observability follow-up: on the next cold start after a keyring daemon
  crash, check `~/.local/share/zed-kask/logs/Zed-Kask.log` for a repeat of
  "Keychain read did not answer — the secret portal may be wedged" before
  assuming recovery; cross-process cold-start session concurrency is
  paced by the epoch and restart backoff but not proven eliminated.
