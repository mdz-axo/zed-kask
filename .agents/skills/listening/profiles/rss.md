# Profile: Generic RSS / Atom

**Kind:** `rss`

**Input config:** `feed_url` (required, public `https://` only), `window_hours`
(default 168). Uses `hkask-listen rss` (`quick-xml` + SSRF guard + `ETag`/
`Last-Modified` conditional cache) so raw XML never enters LLM context.

## Procedure

1. Fetch and parse via `hkask-listen rss`:
   ```bash
   cargo run -q -p hkask-listen -- rss \
     --post-id "<post-id>" \
     --kind rss \
     --feed-url "<feed_url>" \
     --window-hours <window_hours> \
     --output "$RUN_DIR/evidence-<post-id>.jsonl" \
     --cache-file "$DATA_DIR/mcp/listening/cache-<post-id>.json"
   ```
2. Record the JSON receipt (`status`, `title`, `final_url`, `raw_sha256`,
   `raw_items`, `in_window_items`, `unparsed_dates`). A `not_modified` (`304`)
   receipt means zero new items since the cached `ETag`/`Last-Modified`.

## Bounds

- Read-only. Public `https://` only (loopback/private/link-local IPs and
  embedded credentials refused on every redirect hop).
- No paywall bypass; `paid_subscriber_only` items record metadata only.
