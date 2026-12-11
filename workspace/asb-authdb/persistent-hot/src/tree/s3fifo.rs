//! D4: S3-FIFO scan-resistant slab node cache (replaces LruCache under `feature = "d4"`).
//!
//! Dense `Vec` slab indexed by `u32` handles with three FIFO queues:
//! - `small` (~10% probationary queue, saturating freq in `0..=3`)
//! - `main` (~90% protected queue; elements accessed >= 1 time in `small` promote to `main`)
//! - `ghost` (capacity `main_cap`; re-insertions hitting `ghost` admit directly to `main`)

use rustc_hash::FxHashMap;
use std::collections::VecDeque;
use std::hash::Hash;

struct SlabSlot<K, V> {
    key: K,
    val: Option<V>,
    freq: u8,
    in_main: bool,
}

pub struct S3FifoSlabCache<K: Eq + Hash + Clone, V> {
    capacity: usize,
    small_cap: usize,
    main_cap: usize,
    ghost_cap: usize,
    slab: Vec<SlabSlot<K, V>>,
    free_list: Vec<u32>,
    index: FxHashMap<K, u32>,
    small: VecDeque<u32>,
    main: VecDeque<u32>,
    ghost: VecDeque<K>,
    ghost_set: FxHashMap<K, ()>,
    live_small: usize,
    live_main: usize,
}

impl<K: Eq + Hash + Clone, V> S3FifoSlabCache<K, V> {
    pub fn new(capacity: usize) -> Self {
        let cap = capacity.max(16);
        let small_cap = (cap / 10).max(2);
        let main_cap = (cap - small_cap).max(2);
        let ghost_cap = main_cap;
        Self {
            capacity: cap,
            small_cap,
            main_cap,
            ghost_cap,
            slab: Vec::with_capacity(cap.min(65_536)),
            free_list: Vec::new(),
            index: FxHashMap::with_capacity_and_hasher(cap.min(65_536), Default::default()),
            small: VecDeque::with_capacity(small_cap.min(65_536)),
            main: VecDeque::with_capacity(main_cap.min(65_536)),
            ghost: VecDeque::with_capacity(ghost_cap.min(65_536)),
            ghost_set: FxHashMap::with_capacity_and_hasher(
                ghost_cap.min(65_536),
                Default::default(),
            ),
            live_small: 0,
            live_main: 0,
        }
    }

    #[inline]
    pub fn capacity(&self) -> usize {
        self.capacity
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.index.len()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.index.is_empty()
    }

    #[inline]
    pub fn get(&mut self, key: &K) -> Option<&V> {
        let &handle = self.index.get(key)?;
        let slot = &mut self.slab[handle as usize];
        slot.freq = (slot.freq + 1).min(3);
        slot.val.as_ref()
    }

    #[inline]
    pub fn peek(&self, key: &K) -> Option<&V> {
        let &handle = self.index.get(key)?;
        self.slab[handle as usize].val.as_ref()
    }

    pub fn values(&self) -> impl Iterator<Item = &V> {
        self.slab.iter().filter_map(|s| s.val.as_ref())
    }

    #[inline]
    pub fn remove(&mut self, key: &K) -> Option<V> {
        let handle = self.index.remove(key)?;
        let slot = &mut self.slab[handle as usize];
        let old = slot.val.take();
        if old.is_some() {
            if slot.in_main {
                self.live_main = self.live_main.saturating_sub(1);
            } else {
                self.live_small = self.live_small.saturating_sub(1);
            }
        }
        old
    }

    pub fn clear(&mut self) {
        self.slab.clear();
        self.free_list.clear();
        self.index.clear();
        self.small.clear();
        self.main.clear();
        self.ghost.clear();
        self.ghost_set.clear();
        self.live_small = 0;
        self.live_main = 0;
    }

    pub fn insert(&mut self, key: K, val: V) -> Option<V> {
        if let Some(&handle) = self.index.get(&key) {
            let slot = &mut self.slab[handle as usize];
            slot.freq = (slot.freq + 1).min(3);
            return slot.val.replace(val);
        }

        while self.index.len() >= self.capacity {
            if !self.evict_one() {
                break;
            }
        }

        let in_ghost = self.ghost_set.remove(&key).is_some();
        let handle = self.alloc_slot(SlabSlot {
            key: key.clone(),
            val: Some(val),
            freq: 0,
            in_main: in_ghost,
        });
        self.index.insert(key, handle);

        if in_ghost {
            while self.live_main >= self.main_cap {
                if !self.evict_main() {
                    break;
                }
            }
            self.main.push_back(handle);
            self.live_main += 1;
        } else {
            while self.live_small >= self.small_cap && self.live_small + self.live_main >= self.capacity {
                if !self.evict_small() {
                    break;
                }
            }
            self.small.push_back(handle);
            self.live_small += 1;
        }
        None
    }

    #[inline]
    fn alloc_slot(&mut self, slot: SlabSlot<K, V>) -> u32 {
        if let Some(idx) = self.free_list.pop() {
            self.slab[idx as usize] = slot;
            idx
        } else {
            let idx = self.slab.len() as u32;
            self.slab.push(slot);
            idx
        }
    }

    #[inline]
    fn evict_one(&mut self) -> bool {
        if self.live_small >= self.small_cap || self.live_main == 0 {
            if self.evict_small() {
                return true;
            }
        }
        if self.evict_main() {
            return true;
        }
        self.evict_small()
    }

    fn push_ghost(&mut self, key: K) {
        if self.ghost_set.contains_key(&key) {
            return;
        }
        while self.ghost.len() >= self.ghost_cap {
            if let Some(old_k) = self.ghost.pop_front() {
                self.ghost_set.remove(&old_k);
            } else {
                break;
            }
        }
        self.ghost_set.insert(key.clone(), ());
        self.ghost.push_back(key);
    }

    fn evict_small(&mut self) -> bool {
        while let Some(handle) = self.small.pop_front() {
            let slot = &mut self.slab[handle as usize];
            if slot.val.is_none() || slot.in_main {
                // Lazy tombstone cleanup
                if slot.val.is_none() {
                    self.free_list.push(handle);
                }
                continue;
            }
            if slot.freq > 0 {
                slot.freq = 0;
                slot.in_main = true;
                self.live_small = self.live_small.saturating_sub(1);
                let mut evicted_from_main = false;
                while self.live_main >= self.main_cap {
                    if self.evict_main() {
                        evicted_from_main = true;
                    } else {
                        break;
                    }
                }
                self.main.push_back(handle);
                self.live_main += 1;
                if evicted_from_main {
                    return true;
                }
            } else {
                let evicted_key = slot.key.clone();
                slot.val = None;
                self.live_small = self.live_small.saturating_sub(1);
                self.index.remove(&evicted_key);
                self.free_list.push(handle);
                self.push_ghost(evicted_key);
                return true;
            }
        }
        false
    }

    fn evict_main(&mut self) -> bool {
        while let Some(handle) = self.main.pop_front() {
            let slot = &mut self.slab[handle as usize];
            if slot.val.is_none() || !slot.in_main {
                if slot.val.is_none() {
                    self.free_list.push(handle);
                }
                continue;
            }
            if slot.freq > 0 {
                slot.freq -= 1;
                self.main.push_back(handle);
            } else {
                let evicted_key = slot.key.clone();
                slot.val = None;
                self.live_main = self.live_main.saturating_sub(1);
                self.index.remove(&evicted_key);
                self.free_list.push(handle);
                return true;
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_s3fifo_scan_resistance() {
        let mut cache: S3FifoSlabCache<u64, u64> = S3FifoSlabCache::new(100);
        // Insert hot working set 0..50 and access each twice so they promote on small eviction
        for k in 0..50u64 {
            cache.insert(k, k * 10);
            let _ = cache.get(&k);
        }
        // Scan 500 cold one-touch keys
        for scan in 1000..1500u64 {
            cache.insert(scan, scan);
        }
        // Most hot keys (unlike LRU which loses 100% of 0..50!) must remain in Main
        let retained = (0..50u64).filter(|k| cache.peek(k).is_some()).count();
        assert!(retained >= 40, "S3-FIFO retained only {}/50 hot keys after 500-key scan", retained);
    }

    #[test]
    fn test_s3fifo_scan_protects_main() {
        let mut cache: S3FifoSlabCache<u64, u64> = S3FifoSlabCache::new(1000);
        // Fill main with 500 hot benign keys (accessed >= 2 times) while small churns
        for k in 0..500u64 {
            cache.insert(k, k * 10);
            let _ = cache.get(&k);
            let _ = cache.get(&k);
        }
        // Push benign keys out of small so they promote into main cleanly
        for pad in 500..700u64 {
            cache.insert(pad, pad);
        }
        for k in 0..500u64 {
            let _ = cache.get(&k);
        }
        let before_scan = (0..500u64).filter(|k| cache.peek(k).is_some()).count();
        assert!(before_scan >= 480, "expected >=480 warm keys before scan, got {}", before_scan);

        // Stream 10,000 one-touch cold scan/attack keys
        for scan in 10_000..20_000u64 {
            cache.insert(scan, scan);
        }

        let after_scan = (0..500u64).filter(|k| cache.peek(k).is_some()).count();
        assert!(
            after_scan >= 475,
            "S3-FIFO main queue leaked under 10k one-touch scan: {}/500 retained (before={})",
            after_scan,
            before_scan
        );
    }
}
