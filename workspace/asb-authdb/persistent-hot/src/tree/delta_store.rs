//! D3: Delta-chain persistence + deferred background FIFO consolidator (`I0.4`, Check C5).
//!
//! Storage value tag byte (collision-free with untagged MHOT nodes whose byte[0] is `height in 1..128`):
//! - `TAG_FULL  = 0x00`: `[0x00 || PersistentHOTNode::to_bytes()]`
//! - `TAG_DELTA = 0xFF`: `[0xFF || base_id(40) || chain_len(2) || flags(1) || header? || dirty_count(1) || entries...]`
//! - Legacy untagged (`bytes[0] in 1..128`): `PersistentHOTNode::from_bytes(bytes)` with `chain_len = 0`

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};

use kvdb::{DBOp, DBTransaction, KeyValueDB};

use crate::cost_counters::CommitCostMetrics;
use crate::node::{
    make_raw_id, EntryMask, NodeId, NodeRef, PartialKey, PersistentHOTNode, MAX_FANOUT,
    NODE_ID_SIZE,
};
use crate::store::{Result, StoreError};

pub const TAG_FULL: u8 = 0x00;
pub const TAG_DELTA: u8 = 0xFF;
pub const DEFAULT_CHAIN_L: u16 = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeltaPatchEntry {
    pub index: u8,
    pub spk: PartialKey,
    pub child: NodeId,
    pub leaf_count: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredDeltaRecord {
    pub base_id: NodeId,
    pub chain_len: u16,
    pub is_restructured: bool,
    pub height: u8,
    pub first_disc_bit: u16,
    pub used_entries_mask: EntryMask,
    pub extraction_masks: [u64; 4],
    pub entries: Vec<DeltaPatchEntry>,
}

pub enum DecodedStoredNode {
    Full { node: PersistentHOTNode, chain_len: u16 },
    Delta(StoredDeltaRecord),
}

#[inline]
pub fn encode_full_node(node: &PersistentHOTNode) -> Result<Vec<u8>> {
    let raw = node
        .to_bytes()
        .map_err(|e| StoreError::SerializationError(e.to_string()))?;
    let mut out = Vec::with_capacity(1 + raw.len());
    out.push(TAG_FULL);
    out.extend_from_slice(&raw);
    Ok(out)
}

impl StoredDeltaRecord {
    pub fn build(
        base_id: NodeId,
        chain_len: u16,
        base_opt: Option<&PersistentHOTNode>,
        new_node: &PersistentHOTNode,
    ) -> (Self, usize) {
        let len = new_node.len();
        let mut entries = Vec::with_capacity(4);
        let is_restructured = match base_opt {
            Some(base) => {
                let hdr_changed = new_node.height != base.height
                    || new_node.first_disc_bit != base.first_disc_bit
                    || new_node.used_entries_mask != base.used_entries_mask
                    || new_node.extraction_masks != base.extraction_masks;
                let base_len = base.len();
                for i in 0..len {
                    let changed = i >= base_len
                        || new_node.children[i] != base.children[i]
                        || new_node.sparse_partial_keys[i] != base.sparse_partial_keys[i]
                        || new_node.child_leaf_count[i] != base.child_leaf_count[i];
                    if changed {
                        let cid = match new_node.children[i] {
                            NodeRef::Real(id) => id,
                            NodeRef::Temp(_) => panic!("Temp child in StoredDeltaRecord::build"),
                        };
                        entries.push(DeltaPatchEntry {
                            index: i as u8,
                            spk: new_node.sparse_partial_keys[i],
                            child: cid,
                            leaf_count: new_node.child_leaf_count[i],
                        });
                    }
                }
                hdr_changed
            }
            None => {
                for i in 0..len {
                    let cid = match new_node.children[i] {
                        NodeRef::Real(id) => id,
                        NodeRef::Temp(_) => panic!("Temp child in StoredDeltaRecord::build"),
                    };
                    entries.push(DeltaPatchEntry {
                        index: i as u8,
                        spk: new_node.sparse_partial_keys[i],
                        child: cid,
                        leaf_count: new_node.child_leaf_count[i],
                    });
                }
                true
            }
        };

        let e_cnt = entries.len().max(1);
        let rec = Self {
            base_id,
            chain_len,
            is_restructured,
            height: new_node.height,
            first_disc_bit: new_node.first_disc_bit,
            used_entries_mask: new_node.used_entries_mask,
            extraction_masks: new_node.extraction_masks,
            entries,
        };
        (rec, e_cnt)
    }

    pub fn encode(&self) -> Vec<u8> {
        let uem_bytes = std::mem::size_of::<EntryMask>();
        let spk_bytes = std::mem::size_of::<PartialKey>();
        let entry_bytes = 1 + spk_bytes + NODE_ID_SIZE + 4;
        let extra = if self.is_restructured { 1 + 2 + uem_bytes + 32 } else { 0 };
        let mut out = Vec::with_capacity(1 + NODE_ID_SIZE + 2 + 1 + extra + 1 + self.entries.len() * entry_bytes);
        out.push(TAG_DELTA);
        out.extend_from_slice(self.base_id.raw_bytes());
        out.extend_from_slice(&self.chain_len.to_le_bytes());
        out.push(if self.is_restructured { 1 } else { 0 });
        if self.is_restructured {
            out.push(self.height);
            out.extend_from_slice(&self.first_disc_bit.to_le_bytes());
            out.extend_from_slice(&self.used_entries_mask.to_le_bytes());
            for &m in &self.extraction_masks {
                out.extend_from_slice(&m.to_le_bytes());
            }
        }
        out.push(self.entries.len() as u8);
        for e in &self.entries {
            out.push(e.index);
            out.extend_from_slice(&e.spk.to_le_bytes());
            out.extend_from_slice(e.child.raw_bytes());
            out.extend_from_slice(&e.leaf_count.to_le_bytes());
        }
        out
    }

    pub fn encode_direct_from_mask(
        base_id: NodeId,
        chain_len: u16,
        base: &PersistentHOTNode,
        new_node: &PersistentHOTNode,
        dirty_mask: EntryMask,
    ) -> (Vec<u8>, usize) {
        let uem_bytes = std::mem::size_of::<EntryMask>();
        let spk_bytes = std::mem::size_of::<PartialKey>();
        let entry_bytes = 1 + spk_bytes + NODE_ID_SIZE + 4;
        let is_restructured = new_node.height != base.height;
        let extra = if is_restructured { 1 + 2 + uem_bytes + 32 } else { 0 };
        let dirty_cnt = dirty_mask.count_ones() as usize;
        let mut out = Vec::with_capacity(1 + NODE_ID_SIZE + 2 + 1 + extra + 1 + dirty_cnt * entry_bytes);
        out.push(TAG_DELTA);
        out.extend_from_slice(base_id.raw_bytes());
        out.extend_from_slice(&chain_len.to_le_bytes());
        out.push(if is_restructured { 1 } else { 0 });
        if is_restructured {
            out.push(new_node.height);
            out.extend_from_slice(&new_node.first_disc_bit.to_le_bytes());
            out.extend_from_slice(&new_node.used_entries_mask.to_le_bytes());
            for &m in &new_node.extraction_masks {
                out.extend_from_slice(&m.to_le_bytes());
            }
        }
        let count_pos = out.len();
        out.push(0);
        let mut count = 0usize;
        let mut mask = dirty_mask;
        let len = new_node.len();
        while mask != 0 {
            let i = mask.trailing_zeros() as usize;
            mask &= mask - 1;
            if i >= len {
                continue;
            }
            if new_node.children[i] != base.children[i]
                || new_node.child_leaf_count[i] != base.child_leaf_count[i]
                || new_node.sparse_partial_keys[i] != base.sparse_partial_keys[i]
            {
                let cid = match new_node.children[i] {
                    NodeRef::Real(id) => id,
                    NodeRef::Temp(_) => panic!("Temp child in StoredDeltaRecord::encode_direct_from_mask"),
                };
                out.push(i as u8);
                out.extend_from_slice(&new_node.sparse_partial_keys[i].to_le_bytes());
                out.extend_from_slice(cid.raw_bytes());
                out.extend_from_slice(&new_node.child_leaf_count[i].to_le_bytes());
                count += 1;
            }
        }
        out[count_pos] = count as u8;
        (out, count.max(1))
    }

    /// Encode a D3 delta directly from a resolved `DeltaPendingNode` (without cloning `base`).
    #[cfg(feature = "d1")]
    pub fn encode_direct_from_delta(
        base_id: NodeId,
        chain_len: u16,
        delta: &super::delta_arena::DeltaPendingNode,
    ) -> (Vec<u8>, usize) {
        let base = &*delta.base;
        let uem_bytes = std::mem::size_of::<EntryMask>();
        let spk_bytes = std::mem::size_of::<PartialKey>();
        let entry_bytes = 1 + spk_bytes + NODE_ID_SIZE + 4;
        let is_restructured = delta.height != base.height;
        let extra = if is_restructured { 1 + 2 + uem_bytes + 32 } else { 0 };
        let dirty_cnt = delta.dirty_mask.count_ones() as usize;
        let mut out = Vec::with_capacity(1 + NODE_ID_SIZE + 2 + 1 + extra + 1 + dirty_cnt * entry_bytes);
        out.push(TAG_DELTA);
        out.extend_from_slice(base_id.raw_bytes());
        out.extend_from_slice(&chain_len.to_le_bytes());
        out.push(if is_restructured { 1 } else { 0 });
        if is_restructured {
            out.push(delta.height);
            out.extend_from_slice(&base.first_disc_bit.to_le_bytes());
            out.extend_from_slice(&base.used_entries_mask.to_le_bytes());
            for &m in &base.extraction_masks {
                out.extend_from_slice(&m.to_le_bytes());
            }
        }
        let count_pos = out.len();
        out.push(0);
        let mut count = 0usize;
        let mut mask = delta.dirty_mask;
        let len = base.len();
        while mask != 0 {
            let i = mask.trailing_zeros() as usize;
            mask &= mask - 1;
            if i >= len {
                continue;
            }
            let new_child = delta.child(i);
            let new_lc = delta.child_leaf_count(i);
            if new_child != base.children[i] || new_lc != base.child_leaf_count[i] {
                let cid = match new_child {
                    NodeRef::Real(id) => id,
                    NodeRef::Temp(_) => panic!("Temp child in StoredDeltaRecord::encode_direct_from_delta"),
                };
                out.push(i as u8);
                out.extend_from_slice(&base.sparse_partial_keys[i].to_le_bytes());
                out.extend_from_slice(cid.raw_bytes());
                out.extend_from_slice(&new_lc.to_le_bytes());
                count += 1;
            }
        }
        out[count_pos] = count as u8;
        (out, count.max(1))
    }

    pub fn decode(bytes: &[u8]) -> Result<Self> {
        let uem_bytes = std::mem::size_of::<EntryMask>();
        let spk_bytes = std::mem::size_of::<PartialKey>();
        let entry_bytes = 1 + spk_bytes + NODE_ID_SIZE + 4;
        if bytes.len() < 1 + NODE_ID_SIZE + 4 || bytes[0] != TAG_DELTA {
            return Err(StoreError::DeserializationError("Invalid D3 delta header".into()));
        }
        let mut pos = 1usize;
        let prefix = u64::from_be_bytes(bytes[pos..pos + 8].try_into().unwrap());
        let mut ch = [0u8; 32];
        ch.copy_from_slice(&bytes[pos + 8..pos + 40]);
        let base_id = NodeId::from_raw(make_raw_id(prefix, &ch));
        pos += 40;

        let chain_len = u16::from_le_bytes([bytes[pos], bytes[pos + 1]]);
        pos += 2;
        let is_restructured = bytes[pos] != 0;
        pos += 1;

        let (height, first_disc_bit, used_entries_mask, extraction_masks) = if is_restructured {
            if bytes.len() < pos + 1 + 2 + uem_bytes + 32 + 1 {
                return Err(StoreError::DeserializationError("Truncated D3 restructured header".into()));
            }
            let h = bytes[pos];
            pos += 1;
            let fdb = u16::from_le_bytes([bytes[pos], bytes[pos + 1]]);
            pos += 2;
            let uem = EntryMask::from_le_bytes(bytes[pos..pos + uem_bytes].try_into().unwrap());
            pos += uem_bytes;
            let mut em = [0u64; 4];
            for item in &mut em {
                *item = u64::from_le_bytes(bytes[pos..pos + 8].try_into().unwrap());
                pos += 8;
            }
            (h, fdb, uem, em)
        } else {
            (0, u16::MAX, 0, [0u64; 4])
        };

        let cnt = bytes[pos] as usize;
        pos += 1;
        if bytes.len() < pos + cnt * entry_bytes {
            return Err(StoreError::DeserializationError("Truncated D3 delta entries".into()));
        }
        let mut entries = Vec::with_capacity(cnt);
        for _ in 0..cnt {
            let index = bytes[pos];
            pos += 1;
            let spk = PartialKey::from_le_bytes(bytes[pos..pos + spk_bytes].try_into().unwrap());
            pos += spk_bytes;
            let cp = u64::from_be_bytes(bytes[pos..pos + 8].try_into().unwrap());
            let mut cch = [0u8; 32];
            cch.copy_from_slice(&bytes[pos + 8..pos + 40]);
            let child = NodeId::from_raw(make_raw_id(cp, &cch));
            pos += 40;
            let leaf_count = u32::from_le_bytes(bytes[pos..pos + 4].try_into().unwrap());
            pos += 4;
            entries.push(DeltaPatchEntry { index, spk, child, leaf_count });
        }

        Ok(Self {
            base_id,
            chain_len,
            is_restructured,
            height,
            first_disc_bit,
            used_entries_mask,
            extraction_masks,
            entries,
        })
    }

    pub fn apply(&self, node: &mut PersistentHOTNode) {
        if self.is_restructured {
            let old_len = node.len();
            let new_len = self.used_entries_mask.count_ones() as usize;
            node.height = self.height;
            node.first_disc_bit = self.first_disc_bit;
            node.used_entries_mask = self.used_entries_mask;
            node.extraction_masks = self.extraction_masks;
            for i in new_len..old_len.max(new_len) {
                if i < MAX_FANOUT {
                    node.sparse_partial_keys[i] = 0;
                    node.children[i] = NodeRef::default();
                    node.child_leaf_count[i] = 0;
                }
            }
        }
        for e in &self.entries {
            let idx = e.index as usize;
            node.sparse_partial_keys[idx] = e.spk;
            node.children[idx] = NodeRef::Real(e.child);
            node.child_leaf_count[idx] = e.leaf_count;
        }
    }
}

pub fn decode_stored_node(bytes: &[u8]) -> Result<DecodedStoredNode> {
    if bytes.is_empty() {
        return Err(StoreError::DeserializationError("Empty stored node value".into()));
    }
    match bytes[0] {
        TAG_FULL => {
            let node = PersistentHOTNode::from_bytes(&bytes[1..])
                .map_err(|e| StoreError::DeserializationError(e.to_string()))?;
            Ok(DecodedStoredNode::Full { node, chain_len: 0 })
        }
        TAG_DELTA => Ok(DecodedStoredNode::Delta(StoredDeltaRecord::decode(bytes)?)),
        _ => {
            // Untagged legacy MHOT checkpoint node (height >= 1)
            let node = PersistentHOTNode::from_bytes(bytes)
                .map_err(|e| StoreError::DeserializationError(e.to_string()))?;
            Ok(DecodedStoredNode::Full { node, chain_len: 0 })
        }
    }
}

// ============================================================================
// Background FIFO Consolidator
// ============================================================================

pub struct ConsolidationTask {
    pub node_id: NodeId,
    pub node: Arc<PersistentHOTNode>,
}

struct SharedQueue {
    queue: Mutex<VecDeque<ConsolidationTask>>,
    cv: Condvar,
    pending_count: AtomicUsize,
    active: AtomicBool,
    paused: AtomicBool,
    shutdown: AtomicBool,
}

#[cfg(target_os = "linux")]
pub fn pin_current_thread_to_core(core_id: usize) {
    // 1024-bit cpu_set_t (16 x u64) matches glibc sizeof(cpu_set_t) == 128 on x86_64
    extern "C" {
        fn sched_setaffinity(pid: i32, cpusetsize: usize, mask: *const u64) -> i32;
    }
    let mut mask = [0u64; 16];
    let word = core_id / 64;
    let bit = core_id % 64;
    if word < mask.len() {
        mask[word] = 1u64 << bit;
        unsafe {
            let _ = sched_setaffinity(0, std::mem::size_of_val(&mask), mask.as_ptr());
        }
    }
}

#[cfg(not(target_os = "linux"))]
pub fn pin_current_thread_to_core(_core_id: usize) {}

pub struct BackgroundConsolidator {
    shared: Arc<SharedQueue>,
    worker: Option<JoinHandle<()>>,
    pub total_consolidated: Arc<AtomicU64>,
}

impl BackgroundConsolidator {
    pub fn new(db: Arc<dyn KeyValueDB>, col: u32, metrics: Arc<CommitCostMetrics>) -> Self {
        Self::new_with_core(db, col, metrics, None)
    }

    pub fn new_with_core(
        db: Arc<dyn KeyValueDB>,
        col: u32,
        metrics: Arc<CommitCostMetrics>,
        pin_core: Option<usize>,
    ) -> Self {
        let shared = Arc::new(SharedQueue {
            queue: Mutex::new(VecDeque::with_capacity(16_384)),
            cv: Condvar::new(),
            pending_count: AtomicUsize::new(0),
            active: AtomicBool::new(false),
            paused: AtomicBool::new(false),
            shutdown: AtomicBool::new(false),
        });
        let total_consolidated = Arc::new(AtomicU64::new(0));
        let s_clone = Arc::clone(&shared);
        let t_clone = Arc::clone(&total_consolidated);

        let worker = thread::spawn(move || {
            if let Some(c) = pin_core {
                pin_current_thread_to_core(c);
            }
            loop {
                let mut batch = Vec::with_capacity(512);
                {
                    let mut q = s_clone.queue.lock().unwrap();
                    while (q.is_empty() || s_clone.paused.load(Ordering::Acquire))
                        && !s_clone.shutdown.load(Ordering::Acquire)
                    {
                        s_clone.active.store(false, Ordering::Release);
                        s_clone.cv.notify_all();
                        q = s_clone.cv.wait(q).unwrap();
                    }
                    if s_clone.shutdown.load(Ordering::Acquire)
                        && (q.is_empty() || s_clone.paused.load(Ordering::Acquire))
                    {
                        s_clone.active.store(false, Ordering::Release);
                        s_clone.cv.notify_all();
                        break;
                    }
                    s_clone.active.store(true, Ordering::Release);
                    for _ in 0..512 {
                        if let Some(item) = q.pop_front() {
                            batch.push(item);
                        } else {
                            break;
                        }
                    }
                }

                if batch.is_empty() {
                    continue;
                }
                let mut ops = Vec::with_capacity(batch.len());
                for item in &batch {
                    if let Ok(full_bytes) = encode_full_node(&item.node) {
                        ops.push(DBOp::Insert {
                            col,
                            key: item.node_id.raw_bytes().to_vec().into(),
                            value: full_bytes,
                        });
                    }
                    metrics.record_bg_consolidation(item.node.len());
                }
                if !ops.is_empty() {
                    let _ = db.write(DBTransaction { ops });
                }
                let done = batch.len();
                t_clone.fetch_add(done as u64, Ordering::Relaxed);
                s_clone.pending_count.fetch_sub(done, Ordering::Release);
                if s_clone.pending_count.load(Ordering::Acquire) == 0 {
                    s_clone.cv.notify_all();
                }
            }
        });

        Self {
            shared,
            worker: Some(worker),
            total_consolidated,
        }
    }

    pub fn set_paused(&self, paused: bool) {
        let _q = self.shared.queue.lock().unwrap();
        self.shared.paused.store(paused, Ordering::Release);
        self.shared.cv.notify_all();
    }

    pub fn enqueue_batch(&self, items: Vec<ConsolidationTask>) {
        if items.is_empty() {
            return;
        }
        let n = items.len();
        self.shared.pending_count.fetch_add(n, Ordering::Release);
        {
            let mut q = self.shared.queue.lock().unwrap();
            for item in items {
                q.push_back(item);
            }
        }
        if !self.shared.paused.load(Ordering::Acquire) {
            self.shared.cv.notify_one();
        }
    }

    pub fn wait_idle(&self) {
        let mut q = self.shared.queue.lock().unwrap();
        if self.shared.paused.load(Ordering::Acquire) {
            return;
        }
        while !q.is_empty() || self.shared.pending_count.load(Ordering::Acquire) > 0 || self.shared.active.load(Ordering::Acquire) {
            q = self.shared.cv.wait(q).unwrap();
        }
    }

    pub fn pending(&self) -> usize {
        self.shared.pending_count.load(Ordering::Acquire)
    }
}

impl Drop for BackgroundConsolidator {
    fn drop(&mut self) {
        {
            let _q = self.shared.queue.lock().unwrap();
            self.shared.shutdown.store(true, Ordering::Release);
            self.shared.cv.notify_all();
        }
        if let Some(h) = self.worker.take() {
            let _ = h.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_d3_delta_chain_check_c5_byte_exact() {
        let mut base = PersistentHOTNode::empty(1);
        for i in 0..MAX_FANOUT {
            base.push_entry(i as PartialKey, NodeRef::Real(NodeId::leaf(1, &[i as u8; 32])));
        }
        let full_raw = encode_full_node(&base).unwrap();
        let DecodedStoredNode::Full { node: base_dec, .. } = decode_stored_node(&full_raw).unwrap() else {
            panic!("expected Full");
        };
        assert_eq!(base_dec.to_bytes().unwrap(), base.to_bytes().unwrap());

        let mut prev_node = base.clone();
        let mut prev_id = NodeId::internal_with_height(1, 1, &[1u8; 32]);
        let mut chain_records = Vec::new();

        for step in 1..=16u16 {
            let mut next = prev_node.clone();
            let idx = (step as usize * 3) % MAX_FANOUT;
            next.children[idx] = NodeRef::Real(NodeId::leaf(1 + step as u64, &[step as u8; 32]));
            let next_id = NodeId::internal_with_height(1 + step as u64, 1, &[step as u8; 32]);
            let (rec, _e) = StoredDeltaRecord::build(prev_id, step, Some(&prev_node), &next);
            let encoded = rec.encode();
            let DecodedStoredNode::Delta(decoded) = decode_stored_node(&encoded).unwrap() else {
                panic!("expected Delta at step {}", step);
            };
            chain_records.push((decoded, next.clone()));
            prev_node = next;
            prev_id = next_id;
        }

        // Reconstruct step-by-step from base_dec
        let mut recon = base_dec;
        for (idx, (rec, expected)) in chain_records.iter().enumerate() {
            rec.apply(&mut recon);
            assert_eq!(
                recon.to_bytes().unwrap(),
                expected.to_bytes().unwrap(),
                "C5 byte-for-byte reconstruction mismatch at chain len {}",
                idx + 1
            );
        }
    }

    #[test]
    fn test_encode_direct_from_mask_matches_build() {
        let mut base = PersistentHOTNode::empty(1);
        for i in 0..MAX_FANOUT {
            base.push_entry(i as PartialKey, NodeRef::Real(NodeId::leaf(1, &[i as u8; 32])));
        }
        let mut next = base.clone();
        let idx2 = MAX_FANOUT - 1;
        next.children[2] = NodeRef::Real(NodeId::leaf(2, &[0x22u8; 32]));
        next.child_leaf_count[2] = 5;
        next.children[idx2] = NodeRef::Real(NodeId::leaf(2, &[0x99u8; 32]));
        let dirty_mask = ((1 as EntryMask) << 2) | ((1 as EntryMask) << idx2);
        let base_id = NodeId::internal_with_height(1, 1, &[1u8; 32]);

        let (rec, expected_cnt) = StoredDeltaRecord::build(base_id, 4, Some(&base), &next);
        let (direct_bytes, direct_cnt) =
            StoredDeltaRecord::encode_direct_from_mask(base_id, 4, &base, &next, dirty_mask);
        assert_eq!(direct_cnt, expected_cnt);
        assert_eq!(direct_bytes, rec.encode());
    }

    #[cfg(feature = "d1")]
    #[test]
    fn test_encode_direct_from_delta_matches_build() {
        let mut base = PersistentHOTNode::empty(1);
        for i in 0..MAX_FANOUT {
            base.push_entry(i as PartialKey, NodeRef::Real(NodeId::leaf(1, &[i as u8; 32])));
        }
        let base_arc = Arc::new(base.clone());
        let base_id = NodeId::internal_with_height(1, 1, &[1u8; 32]);
        let idx2 = MAX_FANOUT - 1;
        let leaf_a = NodeRef::Real(NodeId::leaf(2, &[0x22u8; 32]));
        let leaf_b = NodeRef::Real(NodeId::leaf(2, &[0x99u8; 32]));

        let mut next = base.clone();
        next.children[2] = leaf_a;
        next.child_leaf_count[2] = 5;
        next.children[idx2] = leaf_b;

        let mut delta = super::super::delta_arena::DeltaPendingNode::new(
            base_id,
            base_arc,
            #[cfg(feature = "d2")]
            None,
            #[cfg(feature = "d3")]
            3,
        );
        delta.set_child(2, leaf_a, Some(5), Some(0));
        delta.set_child(idx2, leaf_b, None, Some(0));

        let (rec, expected_cnt) = StoredDeltaRecord::build(base_id, 4, Some(&base), &next);
        let (delta_bytes, delta_cnt) = StoredDeltaRecord::encode_direct_from_delta(base_id, 4, &delta);
        assert_eq!(delta_cnt, expected_cnt);
        assert_eq!(delta_bytes, rec.encode());
    }

    #[cfg(all(feature = "d1", feature = "d3"))]
    #[test]
    fn test_d3_consolidation_not_clobbered_by_buffered_flush() {
        use std::io;
        use kvdb::DBValue;
        use crate::hash::Blake3Hasher;
        use crate::tree::core::{CommitCachePolicy, HashingMode, HOTTree};

        struct BufferedTestDb {
            inner: kvdb_memorydb::InMemory,
            buffered: Mutex<Vec<DBOp>>,
        }

        impl BufferedTestDb {
            fn new() -> Self {
                Self {
                    inner: kvdb_memorydb::create(1),
                    buffered: Mutex::new(Vec::new()),
                }
            }
        }

        impl parity_util_mem::MallocSizeOf for BufferedTestDb {
            fn size_of(&self, _ops: &mut parity_util_mem::MallocSizeOfOps) -> usize {
                0
            }
        }

        impl KeyValueDB for BufferedTestDb {
            fn get(&self, col: u32, key: &[u8]) -> io::Result<Option<DBValue>> {
                self.inner.get(col, key)
            }
            fn get_by_prefix(&self, col: u32, prefix: &[u8]) -> Option<Box<[u8]>> {
                self.inner.get_by_prefix(col, prefix)
            }
            fn write_buffered(&self, transaction: DBTransaction) {
                self.buffered.lock().unwrap().extend(transaction.ops);
            }
            fn flush(&self) -> io::Result<()> {
                // Simulate RocksDB write batch flush delay so an early consolidator write would be overwritten.
                std::thread::sleep(std::time::Duration::from_millis(5));
                let ops = std::mem::take(&mut *self.buffered.lock().unwrap());
                if !ops.is_empty() {
                    self.inner.write_buffered(DBTransaction { ops });
                }
                self.inner.flush()
            }
            fn write(&self, transaction: DBTransaction) -> io::Result<()> {
                // BackgroundConsolidator uses synchronous db.write(); commit directly to backing store.
                self.inner.write_buffered(transaction);
                self.inner.flush()
            }
            fn iter<'a>(&'a self, col: u32) -> Box<dyn Iterator<Item = (Box<[u8]>, Box<[u8]>)> + 'a> {
                self.inner.iter(col)
            }
            fn iter_from_prefix<'a>(
                &'a self,
                col: u32,
                prefix: &'a [u8],
            ) -> Box<dyn Iterator<Item = (Box<[u8]>, Box<[u8]>)> + 'a> {
                self.inner.iter_from_prefix(col, prefix)
            }
            fn restore(&self, new_db: &str) -> io::Result<()> {
                self.inner.restore(new_db)
            }
        }

        let db: Arc<dyn KeyValueDB> = Arc::new(BufferedTestDb::new());
        let mut tree = HOTTree::<Blake3Hasher>::with_mode(db, 0, HashingMode::Deferred)
            .with_commit_cache_policy(CommitCachePolicy::All)
            .with_chain_limit(8);
        tree.cost_metrics.enabled.store(true, Ordering::Relaxed);

        let initial_keys = MAX_FANOUT + 8;
        for i in 0..initial_keys {
            let mut k = [0u8; 32];
            k[0..8].copy_from_slice(&(i as u64).to_be_bytes());
            tree.insert(&k, vec![0x11u8; 32]).unwrap();
        }
        tree.commit(1).unwrap();

        let hot_key = [0u8; 32];
        let mut last_val = Vec::new();
        for ep in 2..=20u64 {
            last_val = vec![ep as u8; 32];
            tree.insert(&hot_key, last_val.clone()).unwrap();
            tree.commit(ep).unwrap();
        }
        tree.wait_consolidation();

        tree.node_cache.borrow_mut().clear();
        let got = tree.lookup(&hot_key).unwrap();
        assert_eq!(got.as_deref(), Some(last_val.as_slice()));

        let snap = tree.cost_metrics.snapshot();
        assert!(
            snap.max_chain_seen <= 8,
            "D3 delta chain exceeded L=8 (max_chain_seen={}): flush clobbered consolidated Full node!",
            snap.max_chain_seen
        );
    }
}
