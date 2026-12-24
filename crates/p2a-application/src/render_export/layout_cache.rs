//! Instance-owned bounded LRU cache for deterministic architecture page layouts (`S2-3`).
//!
//! Replaces the process-global `static OnceLock<Mutex<LruLayoutCache>>` so each `AppContainer` /
//! `AppServices` instance owns an isolated layout cache with deterministic eviction.

use std::sync::Mutex;

use p2a_layout::LayoutResult;

const DEFAULT_LAYOUT_CACHE_CAPACITY: usize = 48;

pub(crate) type LayoutCacheKey = (String, String, String, String);

/// Thread-safe, instance-scoped bounded LRU layout cache (`capacity = 48` by default).
#[derive(Debug)]
pub struct LruLayoutCache {
    capacity: usize,
    entries: Mutex<Vec<(LayoutCacheKey, LayoutResult)>>,
}

impl Default for LruLayoutCache {
    fn default() -> Self {
        Self::new()
    }
}

impl LruLayoutCache {
    /// Creates an empty bounded LRU layout cache with default capacity (`48` entries).
    pub fn new() -> Self {
        Self::with_capacity(DEFAULT_LAYOUT_CACHE_CAPACITY)
    }

    /// Creates an empty bounded LRU layout cache with explicit capacity (`>= 1`).
    pub fn with_capacity(capacity: usize) -> Self {
        let cap = capacity.max(1);
        Self {
            capacity: cap,
            entries: Mutex::new(Vec::with_capacity(cap)),
        }
    }

    pub(crate) fn get(&self, key: &LayoutCacheKey) -> Option<LayoutResult> {
        let mut guard = self
            .entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let idx = guard.iter().position(|(k, _)| k == key)?;
        let entry = guard.remove(idx);
        guard.push(entry);
        guard.last().map(|(_, res)| res.clone())
    }

    pub(crate) fn put(&self, key: LayoutCacheKey, val: LayoutResult) {
        let mut guard = self
            .entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(idx) = guard.iter().position(|(k, _)| k == &key) {
            guard.remove(idx);
        } else if guard.len() >= self.capacity {
            guard.remove(0);
        }
        guard.push((key, val));
    }

    /// Returns the number of cached layouts currently held in this instance.
    pub fn len(&self) -> usize {
        self.entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .len()
    }

    /// Returns `true` when this cache instance holds zero entries.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Clears all cached entries in this instance.
    pub fn clear(&self) {
        self.entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clear();
    }
}
