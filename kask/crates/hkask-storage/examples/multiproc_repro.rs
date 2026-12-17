//! Temporary multi-process reproduction for the curator.db page-1 corruption.
//!
//! Usage:
//!   multiproc_repro setup <path>
//!   multiproc_repro writer <path> <writer-id> <iterations>
//!   multiproc_repro check <path>

use std::sync::Arc;
use std::time::Duration;

use hkask_storage::{
    Database, EmbeddingStore, EntityRef, HMem, HMemStore, RegulationArchive, SqliteDriver,
};
use hkask_types::WebID;
use hkask_types::event::{CyclePhase, RegulationRecord, RegulationSink, Span, SpanNamespace};
use rusqlite::{TransactionBehavior, params};
use serde_json::json;

fn open(path: &str) -> Database {
    let passphrase =
        std::env::var("REPRO_PASSPHRASE").unwrap_or_else(|_| "test-passphrase".to_string());
    Database::open(path, &passphrase).expect("open database")
}

fn setup(path: &str) {
    for suffix in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{path}{suffix}"));
    }
    let db = open(path);
    let pool = db.sqlite_pool().expect("pool");
    let conn = pool.get().expect("connection");
    conn.execute_batch(
        "PRAGMA auto_vacuum = INCREMENTAL;
         CREATE TABLE t(id INTEGER PRIMARY KEY, payload TEXT);",
    )
    .expect("schema");
}

fn writer(path: &str, writer_id: usize, iterations: usize) {
    let db = open(path);
    let pool = db.sqlite_pool().expect("pool");
    let mut conn = pool.get().expect("held connection");
    for i in 0..iterations {
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .expect("begin immediate");
        {
            let mut stmt = tx
                .prepare_cached("INSERT INTO t(payload) VALUES (?1)")
                .expect("prepare insert");
            for j in 0..20 {
                let payload = format!("{writer_id}-{i}-{j}-{}", "x".repeat(2000));
                stmt.execute(params![payload]).expect("insert");
            }
        }
        tx.commit().expect("commit");
        if i % 10 == 0 {
            let _ = db.checkpoint();
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn stale_writer(path: &str, writer_id: usize, iterations: usize) {
    let db = open(path);
    let pool = db.sqlite_pool().expect("pool");
    let mut conn = pool.get().expect("held connection");
    for i in 0..iterations {
        // Cache page 1, then let the other process extend the database before
        // this connection writes again.
        let _: i64 = conn
            .query_row("PRAGMA page_count", [], |row| row.get(0))
            .expect("page_count");
        std::thread::sleep(Duration::from_millis(50));
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .expect("begin immediate");
        tx.execute(
            "INSERT INTO t(payload) VALUES (?1)",
            params![format!("stale-{writer_id}-{i}")],
        )
        .expect("stale insert");
        tx.commit().expect("stale commit");
        if i % 10 == 0 {
            let _ = db.checkpoint();
        }
    }
}

fn store_writer(path: &str, writer_id: usize, iterations: usize) {
    let db = open(path);
    let pool = db.sqlite_pool().expect("pool");
    let driver = Arc::new(SqliteDriver::new_labeled(pool, path));
    let _hmem_store = HMemStore::from_driver(driver.clone());
    let embedding_store = EmbeddingStore::from_driver(driver, 1024).expect("embedding store");
    let owner = WebID::from_persona(b"curator");
    let vector = vec![0.001_f32; 1024];
    for i in 0..iterations {
        let entity = format!("curator:thread:stress-{writer_id}");
        let h_mem = HMem::new(
            entity,
            &format!("chunk:{i}"),
            json!({"text": "x".repeat(500), "writer": writer_id, "i": i}),
            owner,
        )
        .with_ontology(hkask_types::HMemOntology::process(
            "stress-repro",
            "chunk",
            "multiproc_repro",
        ));
        // Re-publishing the same passage deletes the prior vector rows and
        // inserts new ones, exercising vec0 free-page reuse.
        embedding_store
            .publish_h_mem(
                &h_mem,
                None,
                &vector,
                "stress-model",
                "stress passage",
                |_, _, _| None,
            )
            .expect("publish h_mem");
        if i % 10 == 0 {
            let _ = db.checkpoint();
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn dual_pool_writer(path: &str, writer_id: usize, iterations: usize) {
    // The editor opens curator.db once for memory and again for the
    // regulation archive. Keep both pools live in this process.
    let db_memory = open(path);
    let memory_pool = db_memory.sqlite_pool().expect("memory pool");
    let memory_driver = Arc::new(SqliteDriver::new_labeled(memory_pool, path));
    let hmem_store = HMemStore::from_driver(memory_driver.clone());
    let embedding_store =
        EmbeddingStore::from_driver(memory_driver.clone(), 1024).expect("embedding store");
    let memory_ledger = RegulationArchive::from_driver(memory_driver).expect("memory-pool ledger");
    let memory_ledger_namespace =
        SpanNamespace::new("reg.memory").expect("memory ledger namespace");

    let db_regulation = open(path);
    let regulation_pool = db_regulation.sqlite_pool().expect("regulation pool");
    let regulation_driver = Arc::new(SqliteDriver::new_labeled(regulation_pool, path));
    let regulation_archive =
        RegulationArchive::from_driver(regulation_driver).expect("regulation archive");
    let regulation_namespace = SpanNamespace::new("reg.tool").expect("regulation namespace");

    let no_checkpoint = std::env::var_os("REPRO_NO_CHECKPOINT").is_some();
    let no_ledger = std::env::var_os("REPRO_NO_LEDGER").is_some();
    let append_only = std::env::var_os("REPRO_APPEND").is_some();
    let no_regulation = std::env::var_os("REPRO_NO_REGULATION").is_some();
    let owner = WebID::from_persona(b"curator");
    let vector = vec![0.001_f32; 1024];
    for i in 0..iterations {
        let entity = format!("curator:thread:dual-{writer_id}");
        let h_mem = HMem::new(
            entity.clone(),
            &format!("chunk:{i}"),
            json!({"text": "y".repeat(500), "writer": writer_id, "i": i}),
            owner,
        )
        .with_ontology(hkask_types::HMemOntology::process(
            "stress-repro",
            "chunk",
            "multiproc_repro",
        ));
        if append_only {
            hmem_store.insert(&h_mem).expect("hmem insert");
            embedding_store
                .store(
                    &EntityRef::new(entity),
                    &vector,
                    "stress-model",
                    Some(&format!("dual-pool passage {i}")),
                )
                .expect("embedding store");
        } else {
            embedding_store
                .publish_h_mem(
                    &h_mem,
                    None,
                    &vector,
                    "stress-model",
                    "dual-pool passage",
                    |_, _, _| None,
                )
                .expect("publish h_mem");
        }
        if !no_ledger {
            let ledger_event = RegulationRecord::new(
                owner,
                Span::new(memory_ledger_namespace.clone(), "encode"),
                CyclePhase::Sense,
                json!({"writer": writer_id, "i": i}),
                0,
            );
            memory_ledger
                .persist(&ledger_event)
                .expect("memory ledger persist");
        }

        if !no_regulation {
            let event = RegulationRecord::new(
                owner,
                Span::new(regulation_namespace.clone(), "completed"),
                CyclePhase::Sense,
                json!({"writer": writer_id, "i": i, "payload": "z".repeat(1000)}),
                0,
            );
            regulation_archive
                .persist(&event)
                .expect("regulation persist");
        }

        if !no_checkpoint && i % 10 == 0 {
            let _ = db_regulation.checkpoint();
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn stale_once(path: &str, ready_file: &str, go_file: &str) {
    let db = open(path);
    let pool = db.sqlite_pool().expect("pool");
    let mut conn = pool.get().expect("held connection");
    let before: i64 = conn
        .query_row("PRAGMA page_count", [], |row| row.get(0))
        .expect("page_count before");
    std::fs::write(ready_file, b"ready").expect("ready file");
    while !std::path::Path::new(go_file).exists() {
        std::thread::sleep(Duration::from_millis(10));
    }
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .expect("stale begin");
    tx.execute("INSERT INTO t(payload) VALUES ('stale-once')", [])
        .expect("stale insert");
    tx.commit().expect("stale commit");
    let after: i64 = conn
        .query_row("PRAGMA page_count", [], |row| row.get(0))
        .expect("page_count after");
    let _ = db.checkpoint();
    println!("stale_once before={before} after={after}");
}

fn bulk_extend(path: &str, rows: usize) {
    let db = open(path);
    let pool = db.sqlite_pool().expect("pool");
    let mut conn = pool.get().expect("connection");
    conn.execute_batch("CREATE TABLE IF NOT EXISTS t(id INTEGER PRIMARY KEY, payload TEXT);")
        .expect("ensure t");
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .expect("bulk begin");
    {
        let mut stmt = tx
            .prepare("INSERT INTO t(payload) VALUES (?1)")
            .expect("bulk prepare");
        for i in 0..rows {
            stmt.execute(params![format!("bulk-{i}-{}", "q".repeat(2000))])
                .expect("bulk insert");
        }
    }
    tx.commit().expect("bulk commit");
    let pages: i64 = conn
        .query_row("PRAGMA page_count", [], |row| row.get(0))
        .expect("bulk page_count");
    let _ = db.checkpoint();
    println!("bulk_extend pages={pages}");
}

fn stale_checkpoint_once(path: &str, ready_file: &str, go_file: &str) {
    let db = open(path);
    let pool = db.sqlite_pool().expect("pool");
    let conn = pool.get().expect("held connection");
    let before: i64 = conn
        .query_row("PRAGMA page_count", [], |row| row.get(0))
        .expect("page_count before");
    std::fs::write(ready_file, b"ready").expect("ready file");
    while !std::path::Path::new(go_file).exists() {
        std::thread::sleep(Duration::from_millis(10));
    }
    conn.execute_batch("PRAGMA wal_checkpoint(PASSIVE);")
        .expect("checkpoint");
    let after: i64 = conn
        .query_row("PRAGMA page_count", [], |row| row.get(0))
        .expect("page_count after");
    println!("stale_checkpoint_once before={before} after={after}");
}

fn bulk_extend_no_checkpoint(path: &str, rows: usize) {
    let db = open(path);
    let pool = db.sqlite_pool().expect("pool");
    let mut conn = pool.get().expect("connection");
    conn.execute_batch("CREATE TABLE IF NOT EXISTS t(id INTEGER PRIMARY KEY, payload TEXT);")
        .expect("ensure t");
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .expect("bulk begin");
    {
        let mut stmt = tx
            .prepare("INSERT INTO t(payload) VALUES (?1)")
            .expect("bulk prepare");
        for i in 0..rows {
            stmt.execute(params![format!("bulk-{i}-{}", "q".repeat(2000))])
                .expect("bulk insert");
        }
    }
    tx.commit().expect("bulk commit");
    let pages: i64 = conn
        .query_row("PRAGMA page_count", [], |row| row.get(0))
        .expect("bulk page_count");
    println!("bulk_extend_no_checkpoint pages={pages}");
}

fn stale_txn_once(path: &str, ready_file: &str, go_file: &str) {
    let db = open(path);
    let pool = db.sqlite_pool().expect("pool");
    let mut conn = pool.get().expect("held connection");
    let tx = conn.transaction().expect("deferred transaction");
    let _: i64 = tx
        .query_row("SELECT count(*) FROM t", [], |row| row.get(0))
        .expect("read in deferred tx");
    std::fs::write(ready_file, b"ready").expect("ready file");
    while !std::path::Path::new(go_file).exists() {
        std::thread::sleep(Duration::from_millis(10));
    }
    let write_result = tx.execute("INSERT INTO t(payload) VALUES ('stale-txn')", []);
    println!("stale_txn write_result={write_result:?}");
    let commit_result = tx.commit();
    println!("stale_txn commit_result={commit_result:?}");
    let _ = db.checkpoint();
}

fn stale_optimize_once(path: &str, ready_file: &str, go_file: &str) {
    let db = open(path);
    let pool = db.sqlite_pool().expect("pool");
    let conn = pool.get().expect("held connection");
    let before: i64 = conn
        .query_row("PRAGMA page_count", [], |row| row.get(0))
        .expect("page_count before");
    std::fs::write(ready_file, b"ready").expect("ready file");
    while !std::path::Path::new(go_file).exists() {
        std::thread::sleep(Duration::from_millis(10));
    }
    conn.execute_batch("PRAGMA optimize;").expect("optimize");
    let after: i64 = conn
        .query_row("PRAGMA page_count", [], |row| row.get(0))
        .expect("page_count after");
    let _ = db.checkpoint();
    println!("stale_optimize_once before={before} after={after}");
}

fn delete_half(path: &str) {
    let db = open(path);
    let pool = db.sqlite_pool().expect("pool");
    let conn = pool.get().expect("connection");
    let deleted = conn
        .execute("DELETE FROM t WHERE id % 2 = 0", [])
        .expect("delete half");
    let freelist: i64 = conn
        .query_row("PRAGMA freelist_count", [], |row| row.get(0))
        .expect("freelist");
    let _ = db.checkpoint();
    println!("delete_half deleted={deleted} freelist={freelist}");
}

fn clean_orphans(path: &str) {
    let db = open(path);
    let pool = db.sqlite_pool().expect("pool");
    let driver = Arc::new(SqliteDriver::new_labeled(pool, path));
    let embeddings = EmbeddingStore::from_driver(driver, 1024).expect("embedding store");
    let removed = embeddings.delete_orphaned_vectors().expect("orphan sweep");
    println!("clean_orphans removed={removed}");
}

fn check(path: &str) {
    let db = open(path);
    let pool = db.sqlite_pool().expect("pool");
    let conn = pool.get().expect("connection");
    let result: String = conn
        .query_row("PRAGMA integrity_check", [], |row| row.get(0))
        .expect("integrity_check");
    println!("{result}");
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("setup") => setup(&args[2]),
        Some("writer") => writer(
            &args[2],
            args[3].parse().expect("writer id"),
            args[4].parse().expect("iterations"),
        ),
        Some("stale-writer") => stale_writer(
            &args[2],
            args[3].parse().expect("writer id"),
            args[4].parse().expect("iterations"),
        ),
        Some("store-writer") => store_writer(
            &args[2],
            args[3].parse().expect("writer id"),
            args[4].parse().expect("iterations"),
        ),
        Some("dual-pool-writer") => dual_pool_writer(
            &args[2],
            args[3].parse().expect("writer id"),
            args[4].parse().expect("iterations"),
        ),
        Some("stale-once") => stale_once(&args[2], &args[3], &args[4]),
        Some("stale-optimize-once") => stale_optimize_once(&args[2], &args[3], &args[4]),
        Some("stale-checkpoint-once") => stale_checkpoint_once(&args[2], &args[3], &args[4]),
        Some("stale-txn-once") => stale_txn_once(&args[2], &args[3], &args[4]),
        Some("bulk-extend") => bulk_extend(&args[2], args[3].parse().expect("rows")),
        Some("bulk-extend-no-checkpoint") => {
            bulk_extend_no_checkpoint(&args[2], args[3].parse().expect("rows"))
        }
        Some("delete-half") => delete_half(&args[2]),
        Some("clean-orphans") => clean_orphans(&args[2]),
        Some("check") => check(&args[2]),
        _ => panic!("usage: setup|writer|check <path> [args]"),
    }
}
