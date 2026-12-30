# Profile: GitHub Follows (Transport + Adaptive Lisp Filter)

**Kind:** `github_follows`

**Architecture (D vs P):** Rust (`hkask-listen github-raw`) owns only the
authenticated `gh api` transport and compact JSON projection; filtering policy
lives in `.agents/skills/listening/filters/github.lisp` and runs via `lisp_eval`
so you can evolve rules across PDCA cycles without recompiling Rust.

## Procedure

1. Fetch compact projected JSON via `hkask-listen github-raw`:
   ```bash
   cargo run -q -p hkask-listen -- github-raw \
     --window-hours 48 \
     --output "$RUN_DIR/gh-raw.json"
   ```
2. Run the adaptive Lisp filter via `lisp_eval` (`form_path` must point to the
   installed global skills path `~/.agents/skills/listening/filters/github.lisp`
   or a scratch copy under `/tmp/*.lisp`; set `max_steps: 500000, max_depth: 4096`
   for 300-event batches):
   - `form_path`: `~/.agents/skills/listening/filters/github.lisp` (or `/tmp/github.lisp`)
   - `env_path`: `"$RUN_DIR/gh-raw.json"`
   - `max_steps`: `500000`, `max_depth`: `4096`
3. Surface `capped_300: true` as a coverage gap in `coverage.json` (recommend
   `daily` cadence or direct `rss` `releases.atom` posts for critical repos).

## Bounds

- Read-only. No starring, forking, commenting, or follow changes.
- Never pass a GitHub token on the command line or print it to stdout.
