//! hKask MCP Web — In-memory TTL cache with LRU eviction
//!
//! Cache keys include a provider availability fingerprint so that results
//! reflect the current provider topology (not a stale snapshot from when
//! a different set of providers was available).

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tokio::sync::RwLock;

use super::types::MAX_CACHE_VALUE_BYTES;

struct CacheEntry {
    data: serde_json::Value,
    inserted_at: std::time::Instant,
    /// Monotonic milliseconds since `ResponseCache::epoch`, updated atomically
    /// under a shared read lock so concurrent `get` calls never serialize on
    /// `RwLock::write()` (EFF-04).
    last_accessed_ms: AtomicU64,
    ttl: Duration,
}

impl CacheEntry {
    fn is_expired(&self) -> bool {
        self.inserted_at.elapsed() > self.ttl
    }
}

#[derive(Debug, Clone, Hash, PartialEq, Eq)]
pub struct CacheKey(pub String);

pub struct ResponseCache {
    entries: RwLock<HashMap<CacheKey, CacheEntry>>,
    epoch: std::time::Instant,
    max_entries: usize,
    default_ttl: Duration,
}

// N8 (2026-07-20): Eviction is O(n) — `insert` scans all entries to find
// the least-recently-accessed one. This is acceptable because `max_entries`
// is capped at MAX_CACHE_MAX_ENTRIES (200) via the constructor, so the scan
// is bounded at 200 iterations. A true O(1) LRU would require a
// LinkedHashMap or a doubly-linked-list + HashMap composite, which is not
// in std and would add a dependency. The current design is the path of
// least action for the bounded-size use case. If `max_entries` grows beyond
// ~1000, revisit this trade-off.

impl ResponseCache {
    pub fn new(max_entries: usize, default_ttl: Duration) -> Self {
        Self {
            entries: RwLock::new(HashMap::new()),
            epoch: std::time::Instant::now(),
            max_entries,
            default_ttl,
        }
    }

    fn elapsed_ms(&self) -> u64 {
        u64::try_from(self.epoch.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    /// Get a cached value under a shared read lock, updating its last-accessed
    /// timestamp atomically for LRU eviction (EFF-04).
    pub async fn get(&self, key: &CacheKey) -> Option<serde_json::Value> {
        let entries = self.entries.read().await;
        let entry = entries.get(key)?;
        if entry.is_expired() {
            return None;
        }
        entry
            .last_accessed_ms
            .store(self.elapsed_ms(), Ordering::Relaxed);
        Some(entry.data.clone())
    }

    pub async fn insert(&self, key: CacheKey, data: serde_json::Value) {
        // A zero-capacity cache is disabled: storing one entry would make
        // `HKASK_WEB_CACHE_MAX_ENTRIES=0` behave as capacity 1.
        if self.max_entries == 0 {
            return;
        }
        // Max-value-size guard: don't cache entries larger than MAX_CACHE_VALUE_BYTES
        // to prevent a single large response from dominating cache memory.
        if let Ok(bytes) = serde_json::to_string(&data)
            && bytes.len() > MAX_CACHE_VALUE_BYTES
        {
            tracing::warn!(
                size = bytes.len(),
                max = MAX_CACHE_VALUE_BYTES,
                "Cache value exceeds max size, skipping cache insert"
            );
            return;
        }

        let mut entries = self.entries.write().await;
        // Evict least recently accessed entry when at capacity
        if entries.len() >= self.max_entries
            && let Some(oldest_key) = entries
                .iter()
                .min_by_key(|(_, v)| v.last_accessed_ms.load(Ordering::Relaxed))
                .map(|(k, _)| k.clone())
        {
            entries.remove(&oldest_key);
        }
        let now = std::time::Instant::now();
        let now_ms = self.elapsed_ms();
        entries.insert(
            key,
            CacheEntry {
                data,
                inserted_at: now,
                last_accessed_ms: AtomicU64::new(now_ms),
                ttl: self.default_ttl,
            },
        );
    }
}

/// Build a cache key that includes the provider fingerprint.
///
/// This ensures that cached results reflect the current provider topology.
/// If providers are added or removed, the cache key changes and a fresh
/// result is computed rather than serving a stale result from when a
/// different set of providers was available.
pub fn cache_key(
    strategy: &str,
    query: &str,
    params: &serde_json::Value,
    provider_fingerprint: &str,
) -> CacheKey {
    let hash = blake3::hash(
        format!(
            "{strategy}:{query}:{}:{provider_fingerprint}",
            serde_json::to_string(params).unwrap_or_default()
        )
        .as_bytes(),
    );
    CacheKey(hash.to_hex().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// expect: a zero-capacity cache stores nothing — the eviction branch
    /// cannot find an oldest entry on an empty map, so without the guard the
    /// first insert would survive and capacity 0 would behave as capacity 1.
    #[tokio::test]
    async fn zero_capacity_cache_stores_nothing() {
        let cache = ResponseCache::new(0, Duration::from_secs(60));
        cache
            .insert(CacheKey("a".to_string()), serde_json::json!({"v": 1}))
            .await;
        cache
            .insert(CacheKey("b".to_string()), serde_json::json!({"v": 2}))
            .await;
        assert!(cache.get(&CacheKey("a".to_string())).await.is_none());
        assert!(cache.get(&CacheKey("b".to_string())).await.is_none());
    }
}
