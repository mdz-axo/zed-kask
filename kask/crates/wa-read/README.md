# `wa-read` offline CLI contract

Use an immutable, trusted offline directory copy. `wa-read` does not locate profiles, open a live database, write to the input, or offer a key or decryption interface. It reads regular `.log` candidates first in ascending filename order, then regular `.ldb` and `.sst` candidates in descending filename order, so first-seen tie-breaking keeps the newest version of a repeated record (the write-ahead log holds the newest writes and table file numbers grow with time). The scan is **historical/best-effort**: it checks consumed data/index/WAL checksums, but does not apply `CURRENT`, MANIFEST membership, sequence visibility, or tombstones to produce a logical LevelDB snapshot. Old, deleted, or superseded records may be present. The IndexedDB/V8 and plaintext-body extraction is heuristic, not a full schema decoder; no result proves a chat is absent or that a body was reproduced exactly.

## Commands and stdout

`wa-read selftest` checks SHA-256 and prints `SHA-256 SELFTEST PASSED` on exit `0`; hash failure exits `1`. Bad commands or argument counts exit `2` with usage on stderr, without a scan receipt.

`wa-read chats <idb_dir>` emits headerless TSV, ordered by descending unique message count, then chat ID:

1. `chat_id`
2. `name`
3. `unique_messages`
4. `last_timestamp_utc`
5. `readable_messages`

`wa-read thread <idb_dir> <chat_id>` matches the chat component exactly and emits headerless TSV, ordered by timestamp (missing first), then source message ID:

1. `evidence_id`
2. `timestamp_utc`
3. `direction` (`incoming` or `outgoing`)
4. `sender`
5. `body_state` (`readable`, `encrypted`, or `metadata_only`)
6. `type`
7. `filename`
8. `text` (nonempty heuristic plaintext, `[encrypted]`, or empty, respectively)

Timestamps have UTC minute precision (`YYYY-MM-DD HH:MM`); missing values are empty fields. Both commands escape backslash, tab, LF, CR and other control characters as `\\`, `\t`, `\n`, `\r`, and `\u{hex}` respectively. Empty optional fields remain empty; preserve trailing TSV fields.

`evidence_id` is `wa-msg-v1:` and lowercase SHA-256 of the ASCII domain separator `wa-read/message/v1` plus NUL plus the UTF-8 decoded full source message ID. It is an identity pointer, not a content hash or anonymization. For repeated IDs the scanner prefers readable over encrypted over metadata-only; ties retain the first physical occurrence. Chat and thread counts use the same deduplication. A readable message has nonempty extracted text; encrypted placeholders, filename-only rows and metadata-only rows never count as readable.

## stderr receipt and exits

The final stderr line for each scan is tab-separated and begins `wa-read/v1`, followed by these `key=value` fields in order:

- `mode` (`chats` or `thread`), `coverage=historical_best_effort`, `status`
- `files_seen` (supported candidates after enumeration), `files_scanned` (candidates fully scanned), `records_scanned` (physical entries accepted, including deletions and non-message records), `scan_issues`
- `message_records` (identified matching physical message rows, before deduplication), `message_issues` (recognized candidates with unrecognized ID/shape, or matching rows with an unreadable/unsupported envelope; an unknown chat cannot be filtered out), `unique_messages`, `duplicate_records`
- `readable_messages`, `encrypted_messages`, `metadata_only_messages`, `emitted_rows` (completed stdout row writes), `output_issues` (`0` or `1`, including final flush failure)

| `status` | Exit | Meaning |
|---|---:|---|
| `unreadable` | 1 | No supported file was fully scanned and no physical row was accepted. A directory with no supported data candidates is not a valid empty scan. |
| `partial` | 3 | At least one file or row was accepted, but a scan, message, or output issue was reported. Do not treat the output as complete. |
| `empty` | 0 | Scan completed without a reported issue and produced no rows for the selected mode, e.g. a zero-byte WAL or no matching thread. |
| `success` | 0 | Scan completed without a reported issue and produced rows. This may still mean zero readable messages, and never means a logical snapshot. |

Storage issues include a preceding `wa-read issue:` diagnostic. Fixed budgets cap directory enumeration at 4,096 entries, each file at 64 MiB, input at 512 MiB total, and scan work at 512 MiB (charged for inspected table block bytes, decompression and reconstructed entry bytes). Limits also cap blocks and assembled WAL batches at 8 MiB, keys at 64 KiB, values at 4 MiB, and physical entries at 250,000. The input reader can stop one byte early at the total cap to require EOF evidence. Limits and parse failures stop the affected file and are reflected in the receipt. Do not scan directories concurrently changed by another process; these limits do not enforce immutability or a wall-clock timeout.
