//! E1 recall-ordering latency benchmark — measurement, not efficacy evidence.
//!
//! Pre-declared acceptance threshold (Safety Net Map, plan §4.3):
//! - p95 <= 50 µs per `rank_by_relevance` call at the largest
//!   production-shaped candidate set (220 candidates, limit 20), bench profile.
//! - at most 4 allocations per call. The input `Vec` is sorted in place and
//!   truncated, so the only expected allocation is the stable-sort scratch
//!   buffer.
//!
//! Production shape: `RealMemoryPort::recall_from_blocking` assembles at most
//! `limit` semantic-KNN candidates plus `max(limit × 10, 50)` keyword
//! candidates before ranking (`kask/crates/kask_bridge/src/memory.rs`), so the
//! benchmark measures limits 5, 10, and 20 (55, 110, and 220 candidates).
//! Candidate text/entity/score shapes are deterministic. The timed region is
//! the rank call only: input cloning, output retention, and drops are outside
//! it. Outputs are retained in a pre-allocated sink so the optimizer cannot
//! elide the work being measured.
//!
//! Run:   cargo bench -p hkask-memory --bench ranking_bench
//! Smoke: cargo bench -p hkask-memory --bench ranking_bench -- --smoke

use std::hint::black_box;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use hkask_memory::rank_by_relevance;
use hkask_storage::HMemId;
use hkask_types::MemorySnippet;

/// The bridge's pre-ordering candidate: the recalled passage and the row it
/// came from. Ordering reads `snippet.relevance_score` and nothing else; the
/// `h_mem_id` keeps the benchmark's moves/clones production-shaped.
#[derive(Clone)]
struct Candidate {
    snippet: MemorySnippet,
    h_mem_id: HMemId,
}

// Local, bench-only allocation counter. The zed-side `bench_metrics` crate
// provides the same measurement for zed benchmarks, but an hKask crate may
// not depend on a zed-side crate (§13.1), so the bench carries its own
// minimal counter. It measures the same quantities the pre-declared
// allocation ceiling reads: allocations served and bytes requested.
static ALLOCATIONS: AtomicU64 = AtomicU64::new(0);
static ALLOCATED_BYTES: AtomicU64 = AtomicU64::new(0);

struct CountingAllocator {
    inner: std::alloc::System,
}

impl CountingAllocator {
    const fn new(inner: std::alloc::System) -> Self {
        Self { inner }
    }
}

// SAFETY: every method forwards to the system allocator with the caller's
// arguments and returns its result unchanged; the counters never touch the
// allocated memory.
unsafe impl std::alloc::GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: std::alloc::Layout) -> *mut u8 {
        // SAFETY: the caller upholds `GlobalAlloc::alloc`'s contract.
        let pointer = unsafe { self.inner.alloc(layout) };
        if !pointer.is_null() {
            ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
            ALLOCATED_BYTES.fetch_add(layout.size() as u64, Ordering::Relaxed);
        }
        pointer
    }

    unsafe fn alloc_zeroed(&self, layout: std::alloc::Layout) -> *mut u8 {
        // SAFETY: the caller upholds `GlobalAlloc::alloc_zeroed`'s contract.
        let pointer = unsafe { self.inner.alloc_zeroed(layout) };
        if !pointer.is_null() {
            ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
            ALLOCATED_BYTES.fetch_add(layout.size() as u64, Ordering::Relaxed);
        }
        pointer
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: std::alloc::Layout) {
        // SAFETY: the caller upholds `GlobalAlloc::dealloc`'s contract.
        unsafe { self.inner.dealloc(pointer, layout) };
    }

    unsafe fn realloc(
        &self,
        pointer: *mut u8,
        layout: std::alloc::Layout,
        new_size: usize,
    ) -> *mut u8 {
        // SAFETY: the caller upholds `GlobalAlloc::realloc`'s contract.
        let new_pointer = unsafe { self.inner.realloc(pointer, layout, new_size) };
        // A reallocation is counted as a new allocation, matching the
        // dhat/heaptrack convention the ceiling was declared against.
        if !new_pointer.is_null() {
            ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
            ALLOCATED_BYTES.fetch_add(new_size as u64, Ordering::Relaxed);
        }
        new_pointer
    }
}

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator::new(std::alloc::System);

#[derive(Clone, Copy)]
struct AllocationStats {
    allocations: u64,
    allocated_bytes: u64,
}

fn allocation_stats() -> Option<AllocationStats> {
    Some(AllocationStats {
        allocations: ALLOCATIONS.load(Ordering::Relaxed),
        allocated_bytes: ALLOCATED_BYTES.load(Ordering::Relaxed),
    })
}

/// Pre-declared in the Safety Net Map before this benchmark was run.
const P95_THRESHOLD_NS: u128 = 50_000;
const MAX_ALLOCATIONS_PER_CALL: u64 = 4;

const WARMUP_CALLS: usize = 1_000;
const LATENCY_SAMPLES: usize = 10_000;
const ALLOCATION_SAMPLES: u64 = 1_000;

fn candidate(index: usize) -> Candidate {
    Candidate {
        snippet: MemorySnippet {
            text: format!(
                "memory passage {index}: the orchard harvest was recorded after the first frost"
            ),
            entity: format!("entity:{}", index % 32),
            confidence: 0.5 + ((index * 7) % 50) as f64 / 100.0,
            relevance_score: ((index * 13) % 100) as f64 / 100.0,
        },
        h_mem_id: HMemId::new(),
    }
}

/// The bridge's pre-ordering candidate budget for one recall call.
fn production_candidates(limit: usize) -> Vec<Candidate> {
    let keyword_budget = limit.saturating_mul(10).max(50);
    (0..limit + keyword_budget).map(candidate).collect()
}

fn percentile(sorted: &[u128], pct: usize) -> u128 {
    sorted[(sorted.len() * pct / 100).min(sorted.len() - 1)]
}

fn main() {
    let smoke = std::env::args().any(|arg| arg == "--smoke");
    let latency_samples = if smoke { 500 } else { LATENCY_SAMPLES };
    let allocation_samples = if smoke { 100 } else { ALLOCATION_SAMPLES };
    let mut failed = false;

    for limit in [5usize, 10, 20] {
        let input = production_candidates(limit);

        // Correctness fixture, asserted outside the timed region.
        let ranked = rank_by_relevance(input.clone(), limit, |c: &Candidate| {
            c.snippet.relevance_score
        });
        assert_eq!(ranked.len(), limit, "ordering must truncate to limit");
        black_box(&ranked[0].h_mem_id);
        assert!(
            ranked
                .windows(2)
                .all(|pair| pair[0].snippet.relevance_score >= pair[1].snippet.relevance_score),
            "ordering must return descending relevance order"
        );

        for _ in 0..WARMUP_CALLS {
            black_box(rank_by_relevance(input.clone(), limit, |c: &Candidate| {
                c.snippet.relevance_score
            }));
        }

        // Retain outputs so the optimizer cannot elide the measured work.
        let mut latency_sink = Vec::with_capacity(latency_samples);
        let mut nanos = Vec::with_capacity(latency_samples);
        for _ in 0..latency_samples {
            let prepared = input.clone();
            let started = Instant::now();
            let output =
                rank_by_relevance(prepared, limit, |c: &Candidate| c.snippet.relevance_score);
            nanos.push(started.elapsed().as_nanos());
            black_box(&output[0].h_mem_id);
            latency_sink.push(output);
        }
        black_box(&latency_sink);
        nanos.sort_unstable();
        let p50 = percentile(&nanos, 50);
        let p95 = percentile(&nanos, 95);
        let p99 = percentile(&nanos, 99);
        let mean = nanos.iter().sum::<u128>() / nanos.len() as u128;
        let max = *nanos.last().expect("non-empty samples");

        // Allocation measurement: inputs and the retention sink are built
        // outside the counted region; only rank calls run between snapshots.
        let inputs: Vec<Vec<Candidate>> = (0..allocation_samples).map(|_| input.clone()).collect();
        let mut allocation_sink = Vec::with_capacity(allocation_samples as usize);
        let before = allocation_stats().expect("CountingAllocator is installed");
        for prepared in inputs {
            let ranked =
                rank_by_relevance(prepared, limit, |c: &Candidate| c.snippet.relevance_score);
            black_box(&ranked[0].h_mem_id);
            allocation_sink.push(ranked);
        }
        let after = allocation_stats().expect("CountingAllocator is installed");
        black_box(&allocation_sink);
        let allocations_per_call = (after.allocations - before.allocations) / allocation_samples;
        let bytes_per_call = (after.allocated_bytes - before.allocated_bytes) / allocation_samples;

        println!(
            r#"{{"candidates":{candidates},"limit":{limit},"samples":{samples},"p50_ns":{p50},"p95_ns":{p95},"p99_ns":{p99},"mean_ns":{mean},"max_ns":{max},"allocations_per_call":{allocations_per_call},"allocated_bytes_per_call":{bytes_per_call}}}"#,
            candidates = input.len(),
            samples = nanos.len(),
        );

        if limit == 20 {
            if p95 > P95_THRESHOLD_NS {
                eprintln!(
                    "FAIL: p95 {p95} ns exceeds the pre-declared {P95_THRESHOLD_NS} ns threshold"
                );
                failed = true;
            }
            if allocations_per_call > MAX_ALLOCATIONS_PER_CALL {
                eprintln!(
                    "FAIL: {allocations_per_call} allocations/call exceeds the pre-declared {MAX_ALLOCATIONS_PER_CALL} ceiling"
                );
                failed = true;
            }
        }
    }

    if failed {
        std::process::exit(1);
    }
}
