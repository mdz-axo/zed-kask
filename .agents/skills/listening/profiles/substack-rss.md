# Profile: Substack RSS

**Kind:** `substack_rss`

**Input config:** `feed_url` (required), `publication_url` (optional),
`window_hours` (default 168). No credential, browser automation, session
replay, or unofficial API is used.

## Feed discovery and test

1. If `feed_url` is absent and `publication_url` is present, test the
   publication's standard feed locations in order: `<publication_url>/feed`,
   then `<publication_url>/rss/`. Record each attempted URL, HTTP status,
   final URL after redirects, and result. Stop at the first valid feed.
2. Fetch and parse the feed deterministically via `hkask-listen rss`
   (SSRF-checked public `https://`, `quick-xml` parser, SHA-256 `content_hash`,
   `ETag`/`Last-Modified` conditional cache, paywall/truncation labeling):
   ```bash
   cargo run -q -p hkask-listen -- rss \
     --post-id "<post-id>" \
     --kind substack_rss \
     --feed-url "<feed_url>" \
     --window-hours <window_hours> \
     --output "$RUN_DIR/evidence-<post-id>.jsonl" \
     --cache-file "$DATA_DIR/mcp/listening/cache-<post-id>.json"
   ```
   (Fallback when `hkask-listen` is unavailable: `curl -sS -L --max-time 30` or
   `web_extract`, requiring HTTP 200 and `<rss`/`<feed` XML.) Record the final
   URL, raw-feed SHA-256, feed title, item count, and retrieval time.
3. A feed that fails discovery/test is a post error: keep the post disabled
   for rotation, record the failure in runtime state, and report it. Never
   substitute a scraped HTML page for the feed.

## Collection

1. Fix the UTC window `[end - window_hours, end]` and record both bounds.
2. Read the feed XML. For each item whose `pubDate` falls in the window,
   record:
   - `title`, `link` (URL), `guid`, `pubDate` (UTC), `dc:creator`;
   - `content_hash`: SHA-256 of the item's `content:encoded` when present,
     otherwise of `description`, over the exact UTF-8 bytes;
   - `text_excerpt`: a short excerpt, with HTML tags stripped;
   - `evidence_ref`: the feed URL plus `#<guid>` (or the item link when no
     guid exists).
3. Label the publication's paid/truncated behavior per item, with the exact
   marker that decided it:
   - `public_full`: `content:encoded` is non-empty and no paywall or
     truncation marker is present;
   - `public_truncated`: the content ends with a truncation marker (for
     example "Continue reading" or "Read more") or the post page contains
     materially more text than the feed;
   - `paid_subscriber_only`: the item carries a paid/subscriber marker (for
     example "This post is for paid subscribers", "Subscribe to continue
     reading", or "Already a paid subscriber?") or its content is empty
     behind such a marker;
   - `unknown`: the behavior cannot be determined from the feed and post
     page.
   Never bypass a paywall. A `paid_subscriber_only` item records metadata and
   the marker only; its body is not fetched or republished.
4. Write `evidence-*.jsonl`, `coverage.json`, and the session archive. Record
   the feed URL, final URL, raw-feed SHA-256, item count, per-label counts,
   window, and gaps. Label coverage `partial` when the feed is truncated by
   the publisher, when an item's date cannot be parsed, or when the feed
   omits content the publication is known to have.

## Bounds

- Read-only. No publishing, replies, reactions, zaps, follows, payments, or
  configuration changes.
- No automated Substack page crawling/scraping, browser-session replay, or
  unofficial API. RSS only; browser use is manual handoff.
- Subscriber-delivered or paid content is not republished by default.
- Stop a retrieval line after three consecutive identical tool failures and
  report the blocker.