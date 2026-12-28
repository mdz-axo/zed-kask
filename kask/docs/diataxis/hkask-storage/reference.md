---
title: "hkask-storage — Reference"
audience: [architects, developers]
last_updated: 2026-12-28
version: "2.7.0"
status: "Active"
domain: "Persistence"
mds_categories: [domain, trust, lifecycle]
---

# hkask-storage — Reference

`hkask-storage` is the SQLite persistence crate. File-backed `Database` pools use
SQLCipher page encryption and sqlite-vec; in-memory and `SqliteDriver::file_pool`
paths are unencrypted SQLite
(`kask/crates/hkask-storage/src/core/connection.rs:638-663,701-815,876-990`;
`kask/crates/hkask-storage/src/database/sqlite.rs:119-167`). `DbValue` supplies SQL
binding types; SQLCipher-backed connections supply encryption.[^sqlcipher]
SQLite vector search is supplied by sqlite-vec.[^sqlite-vec]

A process-wide `DatabaseRegistry` keys pools by canonical path and access mode,
so every opener of one SQLCipher file in a process shares one `SqlitePool`. The
first open builds the pool; a cache hit verifies the caller's passphrase against
the file before lending it (`kask/crates/hkask-storage/src/core/connection.rs:283-330,817-874`).

| Topic | Section |
| --- | --- |
| Public modules and exports | [Module inventory and exports](#module-inventory-and-exports) |
| `Database`, `DatabaseRegistry`, and `DatabaseDriver` | [Connection and driver surfaces](#connection-and-driver-surfaces) |
| Managed catalog, preview, and confirmation | [Maintenance inventory](#maintenance-inventory) |
| Core tables and `vec_embeddings` | [Core schema](#core-schema) |
| Single-DB re-encryption | [Passphrase rotation](#passphrase-rotation) |
| Adding a store / running inventory confirmation | [Procedures](#procedures) |

## Module inventory and exports

The crate root declares and exports the current modules at
`kask/crates/hkask-storage/src/hkask_storage.rs:33-75`.

| Module | Public surface | Evidence |
|---|---|---|
| `core` | `Database`, `DatabaseDriverTrait`, `DatabaseError`, `DatabaseRegistry`, `PooledSqliteConnection`, `SqlitePool`, `SqlitePoolBuilder`, `SqlitePoolError`, `embedding_dim`, `open_database`, `open_database_quiesced`, `open_database_with_registry`, `pragma_key_sql`, `sanitize_path` | `kask/crates/hkask-storage/src/hkask_storage.rs:43-49` |
| `database` | `DatabaseDriver` (with `transaction` and `is_durable`), `TransactionOps`, `SqliteDriver`, `WAL_PRAGMA_BATCH`, `init_wal_pragmas`; typed SQL values | `kask/crates/hkask-storage/src/database.rs:8-15`; `kask/crates/hkask-storage/src/database/driver.rs:19-92` |
| `maintenance_inventory` | catalog configuration/read, previews, confirmations, entries, and typed errors | `kask/crates/hkask-storage/src/hkask_storage.rs:37-41` |
| `rotation` | `rotate_passphrase`, `verify_database_key`, `export_database_keyed`, `strip_producer_tables`, `RotationError` | `kask/crates/hkask-storage/src/hkask_storage.rs:52-55` |
| `embeddings` | `CorpusPassageBatchEntry`, `EmbeddingStore`, `PassageRow`, `SearchOutcome`, `SimilarityResult`, `StoredEmbedding`, `EmbeddingError` | `kask/crates/hkask-storage/src/hkask_storage.rs:62-65` |
| `vec0` | `Vec0MigrationOutcome`, `Vec0MigrationError`, `migrate_vec0_to_int8`, `decode_int8_blob` (INT8-quantized `sqlite-vec` table management) | `kask/crates/hkask-storage/src/hkask_storage.rs:67-68`; `kask/crates/hkask-storage/src/vec0.rs:14,24,79,238` |
| `entity_ref` | `EntityRef`, `is_canonical_entity_key` | `kask/crates/hkask-storage/src/hkask_storage.rs:70-71` |
| `hmem` | `HMem`, `HMemStore`, `HMemError`, `Provenance`, `TxnReads` (with `hmem/ontology_queries.rs` and `hmem/retention.rs` submodules) | `kask/crates/hkask-storage/src/hkask_storage.rs:74`; `kask/crates/hkask-storage/src/hmem.rs` |
| `regulation_store` | `RegulationArchive` | `kask/crates/hkask-storage/src/hkask_storage.rs:75` |

## Connection and driver surfaces

| Item | Contract | Evidence |
|---|---|---|
| `Database::open` | validates path/passphrase and returns a handle without opening SQLite | `kask/crates/hkask-storage/src/core/connection.rs:483-485` |
| `Database::with_registry` | routes this handle's pool through the process-wide `DatabaseRegistry` | `kask/crates/hkask-storage/src/core/connection.rs:478-481` |
| `Database::sqlite_pool` | lazily creates and caches the SQLCipher/in-memory `SqlitePool`; file pools go through the registry when present | `kask/crates/hkask-storage/src/core/connection.rs:638-663,817-827` |
| `DatabaseRegistry::pool_for` | one pool per canonical path + access mode; a cache hit verifies the caller's passphrase before lending the pool | `kask/crates/hkask-storage/src/core/connection.rs:283-330,831-874` |
| `open_database_with_registry` | opens through the registry and forces pool creation; `:memory:` bypasses file pooling | `kask/crates/hkask-storage/src/core/connection.rs:1244-1255` |
| `open_database_quiesced` | acquires the exclusive maintenance lease before opening; fails with `MaintenanceLease` if a consumer is active | `kask/crates/hkask-storage/src/core/connection.rs:1232-1240` |
| Core schema & int8 migration | loaded from `core/sql/schema.sql`; legacy float32 `vec_embeddings` triggers quiesced int8 migration | `kask/crates/hkask-storage/src/core/connection.rs:567-627` |
| Managed inventory registration | file-backed managed opens record the canonical path before file creation and pool build | `kask/crates/hkask-storage/src/core/connection.rs:893-896` |
| `DatabaseDriver` | provider-neutral execute/query boundary with connection-pinned `transaction(&self, ...)` over `TransactionOps` and `is_durable()` | `kask/crates/hkask-storage/src/database/driver.rs:19-92` |
| `SqliteDriver` | current `SqlitePool`-backed driver implementation (`new`, `new_labeled`, `with_durability`) | `kask/crates/hkask-storage/src/database/sqlite.rs:41-167` |
| `DbValue` / `DbRow` | typed SQL parameter and row values; not encryption | `kask/crates/hkask-storage/src/database/value.rs:7-150` |

```mermaid
classDiagram
    class Database {
        +open(path, passphrase) Database
        +open_existing(path, passphrase) Database
        +open_read_only(path, passphrase) Database
        +open_read_only_live(path, passphrase) Database
        +with_registry(registry) Database
        +sqlite_pool() SqlitePool
        +checkpoint()
    }
    class DatabaseRegistry {
        +pool_for(canonical_path, access) SqlitePool
    }
    class DatabaseDriver {
        <<trait>>
        +execute()
        +execute_batch()
        +query()
        +query_optional()
        +transaction()
        +is_durable()
        +sqlite_pool()
    }
    class TransactionOps {
        <<trait>>
        +execute()
        +execute_batch()
        +query()
        +query_optional()
    }
    class SqliteDriver
    class DatabaseInventory {
        +preview() DatabaseInventory
        +confirm() ConfirmedInventory
    }
    class ConfirmedInventory {
        +rotate_paths()
        +exclusions()
    }
    class HMemStore
    class EmbeddingStore
    class RegulationArchive
    class SqlitePool {
        <<core::pool::SqlitePool>>
    }

    SqliteDriver ..|> DatabaseDriver
    DatabaseDriver ..> TransactionOps : pins one connection
    Database --> DatabaseRegistry : one pool per canonical path
    DatabaseRegistry --> SqlitePool : owns process-lifetime pool
    Database --> SqliteDriver : supplies pool
    Database --> DatabaseInventory : records managed path
    DatabaseInventory --> ConfirmedInventory
    HMemStore --> DatabaseDriver
    EmbeddingStore --> DatabaseDriver
    RegulationArchive --> DatabaseDriver
```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-STOR-003
verified_date: 2026-12-28
verified_against: kask/crates/hkask-storage/src/core/connection.rs:283-330,478-539,567-663,701-874,876-990,1214-1255; kask/crates/hkask-storage/src/database/driver.rs:19-92; kask/crates/hkask-storage/src/database/sqlite.rs:41-167; kask/crates/hkask-storage/src/maintenance_inventory.rs:169-205,294-370; kask/crates/hkask-storage/src/hkask_storage.rs:43-75
status: VERIFIED
-->

## Maintenance inventory

| Item | Fields or behavior | Evidence |
|---|---|---|
| `DATABASE_CATALOG_ENV` | `HKASK_DB_INVENTORY_PATH` | `kask/crates/hkask-storage/src/maintenance_inventory.rs:13` |
| `DATABASE_CATALOG_RELATIVE_PATH` | `maintenance/database-inventory.jsonl` | `kask/crates/hkask-storage/src/maintenance_inventory.rs:14` |
| `InventoryEntry` | path, configured, exists, recovery artifact, private file identity | `kask/crates/hkask-storage/src/maintenance_inventory.rs:169-175` |
| `DatabaseInventory` | entries and search roots | `kask/crates/hkask-storage/src/maintenance_inventory.rs:178-181` |
| `ConfirmedInventory` | confirmed preview, selected rotation paths, reasoned exclusions | `kask/crates/hkask-storage/src/maintenance_inventory.rs:186-205` |
| `preview` | bounded read-only discovery; no DB opens or file creation | `kask/crates/hkask-storage/src/maintenance_inventory.rs:206-293` |
| `confirm` | freshness, scope attestation, exclusions, recovery, hard-link, and non-empty checks | `kask/crates/hkask-storage/src/maintenance_inventory.rs:294-375` |

A confirmation is an inventory receipt only. Quiescence and key publication are
separate responsibilities.

## Core schema

```mermaid
erDiagram
    hmems ||--o{ embeddings : entity_ref
    hmems {
        TEXT id PK
        TEXT entity
        TEXT attribute
        TEXT value
        TEXT valid_from
        TEXT recalled_at
        REAL confidence
        TEXT perspective
        TEXT visibility
        TEXT owner_webid
        TEXT ontology
        TEXT provenance
        TEXT inference_provenance
    }
    embeddings {
        TEXT id PK
        TEXT entity_ref
        INTEGER dimensions
        TEXT model
        TEXT passage_text
        TEXT created_at
    }
    vec_embeddings {
        INTEGER rowid PK
        INT8_VECTOR embedding
    }
    audit_log {
        TEXT id PK
        TEXT timestamp
        TEXT actor_webid
        TEXT action
        TEXT resource
        TEXT outcome
        TEXT details
        TEXT ip_address
        TEXT created_at
    }
    reg_variety_checkpoint {
        TEXT domain PK
        INTEGER variety_count
        TEXT last_updated
        INTEGER threshold
    }
    agent_registry {
        TEXT name PK
        TEXT agent_kind
        TEXT definition_json
        TEXT token_hash
        TEXT registered_at
        TEXT source_yaml
    }
    loop_cursors {
        TEXT key PK
        INTEGER value
        TEXT updated_at
    }
```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-STOR-008
verified_date: 2026-12-26
verified_against: kask/crates/hkask-storage/src/core/sql/schema.sql:1-15
status: VERIFIED
-->

`embeddings` stores the metadata and passage text; the vector itself lives in
the `vec_embeddings` virtual table declared as
`embedding int8[$DIM] distance_metric=cosine`
(`kask/crates/hkask-storage/src/core/sql/schema.sql:6-8`). `INT8_VECTOR` in the
diagram denotes that declared column type.

Store-owned schemas add `reg_records` and `reg_cursors` outside the core
schema (`kask/crates/hkask-storage/src/regulation_store.rs:73-105`). The gallery
lifecycle tables moved with the gallery store to the media server (2026-10-13,
commit `c85b1e4896`) — see
[Media MCP Server Reference](../../reference/mcp-servers/media.md). Escalation alerts do not
persist as storage rows: they reconcile into kanban board review cards through
`BoardAlertEscalationSink` (`kask/crates/kask_bridge/src/gemba_walk_board.rs:227`).

## Passphrase rotation

`rotate_passphrase` re-encrypts one quiesced database through SQLCipher export,
validates the exported database, and replaces the source while retaining recovery
artifacts on failures that require operator action
(`kask/crates/hkask-storage/src/rotation.rs:139-320`). The maintenance inventory
identifies and confirms scope; it does not itself quiesce databases or make a
multi-database/keychain operation crash-atomic.

## Procedures

Use Procedure A to add a table-backed store. Use Procedure B to preview and
confirm the database path set before an already-designed maintenance operation.
The store pattern follows Fowler's Repository separation: callers use domain
methods while the store uses the database port.[^fowler-poeaa]

### Procedure A: Add a store

```mermaid
flowchart TD
    A[Choose core or store-owned schema] --> B[Add idempotent schema]
    B --> C[Define store with driver-store macro]
    C --> D[Add typed CRUD methods]
    D --> E[Use DatabaseDriver::transaction or one connection]
    E --> F[Add in-memory behavior tests]
    F --> G[Run crate tests and project clippy]
```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-STOR-002
verified_date: 2026-12-28
verified_against: kask/crates/hkask-storage/src/core/store_macros.rs:51-122; kask/crates/hkask-storage/src/core/connection.rs:567-627; kask/crates/hkask-storage/src/database/driver.rs:19-143; kask/crates/hkask-storage/src/hmem.rs:778,1431; kask/crates/hkask-storage/src/hmem/tests.rs:663
status: VERIFIED
-->

#### 1. Choose schema ownership

Put foundational tables used across stores in
`kask/crates/hkask-storage/src/core/sql/schema.sql:1-15`. Put a domain-specific
table in that store's `init_schema`, following Regulation or gallery
(`kask/crates/hkask-storage/src/regulation_store.rs:73-105`;
`kask/mcp-servers/hkask-mcp-media/src/gallery/store.rs:328-385`).

`CREATE TABLE IF NOT EXISTS` does not add columns to an existing table or alter a
virtual-table declaration. For an in-place schema upgrade on existing files,
inspect `sqlite_master` or `PRAGMA table_info` and run an explicit quiesced
migration, as `migrate_legacy_vec_embeddings` does for float32-to-int8
`vec_embeddings` (`kask/crates/hkask-storage/src/core/connection.rs:577-627`).

#### 2. Define the store

Use `define_driver_store!(MyStore)` to generate the driver-backed struct,
`from_driver`, and `driver()` accessor. Use the two-argument form for a domain
error, and the three-argument form for store-owned state beside the driver
(extra fields with per-construction initializers — `RegulationArchive`'s rolling
write-stats window is the reference user). `impl_from_db_error!` handles error
conversion (`kask/crates/hkask-storage/src/core/store_macros.rs:51-122`).
Construction runs `init_schema` and propagates failure.

#### 3. Add operations through `DatabaseDriver`

Use `execute`, `execute_batch`, `query`, and `query_optional` from
`DatabaseDriver`, plus `query_map` and `query_row` for typed mapping
(`kask/crates/hkask-storage/src/database/driver.rs:38-143`). Do not present
`DbValue` as encrypted data; it is the typed SQL parameter/result representation
(`kask/crates/hkask-storage/src/database/value.rs:7-46`). File encryption is
provided at the SQLCipher connection layer.

For an atomic multi-statement operation through the trait, call
`DatabaseDriver::transaction`, which pins one pooled connection and passes a
connection-scoped `TransactionOps` handle to the closure (`Ok` commits, `Err`
rolls back — `kask/crates/hkask-storage/src/database/driver.rs:19-31,78-81`).
In-crate call sites with direct pool access may alternatively hold one pooled
connection and one RAII `rusqlite::Transaction`, as `HMemStore::insert_batch_atomic`
and `HMemStore::update` do
(`kask/crates/hkask-storage/src/hmem.rs:778,1431`). Separate driver calls may
use separate pooled connections and therefore do not form one transaction; never
issue standalone `BEGIN`/`COMMIT` statements across separate driver calls.
Connection ownership and rollback-on-drop are supplied by rusqlite's concrete
transaction type.[^rusqlite-transaction]

`atomic_batch_commit_failure_is_rolled_back_before_reuse_and_reopen` in
`kask/crates/hkask-storage/src/hmem/tests.rs:663`
uses a real file, a multi-connection pool, and a deferred foreign-key failure to
check rollback at COMMIT, subsequent successful reuse, and reopen visibility.
This is transaction/reopen evidence, not power-loss or multi-resource atomicity.

#### 4. Test the behavior

Use `SqliteDriver::in_memory_pool()` or `SqliteDriver::in_memory_driver()` for
store tests (`kask/crates/hkask-storage/src/database/sqlite.rs:119-135`). Verify
CRUD behavior, constraint failures, transaction rollback, and corrupted-row error
propagation. The in-memory pool has `max_size(1)` so tests preserve
read-your-writes semantics (`kask/crates/hkask-storage/src/core/connection.rs:701-723`).
For concurrent-writer tests that need real WAL contention over the canonical
schema, use `SqliteDriver::file_pool_with_schema`
(`kask/crates/hkask-storage/src/database/sqlite.rs:161-167`).

Run from the repository root:

```sh
cargo test -p hkask-storage
./script/clippy
```

### Procedure B: Preview and confirm maintenance inventory

Inventory confirmation records scope; it does not quiesce consumers, rotate files,
or publish a key.

```mermaid
flowchart TD
    A[Read managed catalog] --> B[Preview configured, discovered, and explicit paths]
    B --> C{Inventory complete and current?}
    C -->|no| D[Stop and repair scope or catalog]
    C -->|yes| E[Record reasoned exclusions]
    E --> F[Preview again]
    F --> G{Preview unchanged?}
    G -->|no| B
    G -->|yes| H[Confirm inventory receipt]
    H --> I[Validate receipt immediately before maintenance]
```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-STOR-007
verified_date: 2026-12-28
verified_against: kask/crates/hkask-storage/src/maintenance_inventory.rs:57-101,169-212,214-289,294-370
status: VERIFIED
-->

#### 1. Read the managed catalog

The canonical catalog location is configured through
`DATABASE_CATALOG_ENV` and `DATABASE_CATALOG_RELATIVE_PATH`; both constants and
the configuration/read functions are public
(`kask/crates/hkask-storage/src/maintenance_inventory.rs:13-20,37-48,96-101`).
Treat a missing or malformed catalog as an error, not as an empty known set.

#### 2. Build a bounded preview

Call `DatabaseInventory::preview(configured, roots, additional)`. It combines
configured paths, explicit historical/external paths, and database paths inferred
from maintenance markers below bounded search roots. It does not traverse directory
symlinks and fails rather than returning a partial inventory when the scan cap is
reached (`kask/crates/hkask-storage/src/maintenance_inventory.rs:206-293`).

#### 3. Confirm against a fresh preview

Call `preview` again and pass both snapshots to `DatabaseInventory::confirm` with:

- explicit confirmation that historical/external inventory is complete;
- a non-empty reason for each excluded independent database; and
- no exclusion for a configured shared-key database.

Confirmation rejects changed snapshots, unresolved recovery artifacts, ambiguous
hard links, and an empty rotation set
(`kask/crates/hkask-storage/src/maintenance_inventory.rs:294-375`).

#### 4. Rotate the confirmed paths

The receipt's `rotate_paths()` are recorded with the pending rotation and applied
at the next startup, which classifies each database by key with
`verify_database_key` before rotating it
(`kask/crates/kask_bridge/src/passphrase_rotation.rs`). Establish quiescence
separately; the inventory receipt is not a maintenance lease.
Single-database rotation itself is implemented by `rotate_passphrase`
(`kask/crates/hkask-storage/src/rotation.rs:139-320`).

## Design rationale

`hkask-storage` separates connection infrastructure (`Database`, `DatabaseRegistry`), the provider-neutral `DatabaseDriver` port (`SqliteDriver`), and domain stores — Repository and Data Mapper separation so domain stores never embed connection management (`kask/crates/hkask-storage/src/core/connection.rs:283-330,478-539,638-663,876-990`; `kask/crates/hkask-storage/src/database/driver.rs:19-92`; `kask/crates/hkask-storage/src/database/sqlite.rs:41-167`).[^fowler-poeaa]

### Why database encryption is a connection concern

File-backed `Database` pools apply SQLCipher page encryption via `PRAGMA key` (`connection.rs:908-913,1271-1275`) while `DbValue` stays a typed SQL binding (`value.rs:7-46`).[^sqlcipher] A standalone probe verifies the passphrase before the `SqlitePool` is built (`connection.rs:915-929`), and `DatabaseRegistry` keys pools by canonical path and access mode while re-verifying passphrases before lending a cached pool (`connection.rs:307-329,817-874`). In-memory pools are unencrypted and use `max_size(1)` (`connection.rs:701-723`).

```mermaid
sequenceDiagram
    participant Caller
    participant DB as Database
    participant Registry as DatabaseRegistry
    participant Lease as Maintenance lease
    participant Inventory as Managed inventory
    participant Probe as SQLCipher probe
    participant Cache as Cached pool probe
    participant Pool as SqlitePool
    Caller->>DB: open(path, passphrase).with_registry(registry)
    DB-->>Caller: validated handle
    Caller->>DB: sqlite_pool()
    DB->>Registry: pool_for(canonical path, access)
    alt pool already cached
        Registry->>Cache: PRAGMA key + sqlite_master query
        Cache-->>Registry: accepted, or PassphraseMismatch (no pool lent)
        Registry-->>Caller: shared pool clone on acceptance
    else first open of this canonical path
        DB->>Lease: acquire shared database lease
        DB->>Inventory: record canonical managed path
        DB->>Probe: PRAGMA key + sqlite_master query
        alt key rejected
            Probe-->>DB: PassphraseMismatch
            DB-->>Caller: error - source retained
        else key accepted
            DB->>Pool: create initialized leased SqlitePool
            Registry->>Pool: cache pool under canonical path
            Pool-->>Caller: cached pool
        end
    end
```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-STOR-005
verified_date: 2026-12-28
verified_against: kask/crates/hkask-storage/src/core/connection.rs:283-330,478-485,638-663,817-874,876-990; kask/crates/hkask-storage/src/maintenance_inventory.rs:41-48,103-152
status: VERIFIED
-->

### Why maintenance inventory is an attestation and schemas remain store-owned

- `ConfirmedInventory` (`maintenance_inventory.rs:186-205,294-375`) is a receipt for the selected rotation path set, not a quiescence grant: knowing which files exist does not prove every process has released them.
- Core tables initialize from `core/sql/schema.sql`, legacy float32 `vec_embeddings` tables migrate to int8 under an exclusive maintenance lease (`connection.rs:567-627`), and domain stores own their own schemas via `define_driver_store!` (`core/store_macros.rs:51-122`; `regulation_store.rs:73-105`).

## See also

- [Standardized artifact storage](../../architecture/standardized-artifact-storage.md)

---

[^fowler-poeaa]: Fowler, M. (2002). *Patterns of Enterprise Application Architecture.* Addison-Wesley. <https://martinfowler.com/books/eaa.html>.
[^sqlcipher]: Zetetic LLC. (2024). *SQLCipher — Transparent SQLite Encryption.* <https://www.zetetic.net/sqlcipher/>.
[^sqlite-vec]: Garcia, A. (2024). *sqlite-vec: A vector search extension for SQLite.* <https://github.com/asg017/sqlite-vec>.
[^rusqlite-transaction]: rusqlite contributors. *Transaction*. https://docs.rs/rusqlite/latest/rusqlite/struct.Transaction.html. The transaction borrows one connection and rolls back on drop unless committed.