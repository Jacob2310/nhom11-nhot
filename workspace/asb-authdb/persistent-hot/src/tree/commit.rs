//! HOTTree commit related logic
//!
//! Contains deferred hashing commit, version management, and other features.

use std::sync::Arc;

use kvdb::{DBOp, DBTransaction};

#[cfg(feature = "parallel-commit")]
use rayon::prelude::*;

use crate::hash::Hasher;
use crate::node::{LeafData, NodeId, NodeRef, PersistentHOTNode, LEAF_FLAG};
use crate::store::{Result, StoreError};

use super::arena::PendingArena;
use super::core::{CommitCachePolicy, HOTTree, HashingMode};

// ============================================================================
// Commit helper types
// ============================================================================

/// Commit context, used to pass state between helper methods
struct CommitContext {
    /// Temp -> Real mapping (leaf nodes)
    temp_to_real_leaf: Vec<Option<NodeId>>,
    /// Temp -> Real mapping (internal full nodes)
    temp_to_real_node: Vec<Option<NodeId>>,
    /// Temp -> Real mapping (D1 delta pending nodes)
    #[cfg(feature = "d1")]
    temp_to_real_delta: Vec<Option<NodeId>>,
    /// Leaf DB operations
    leaf_ops: Vec<DBOp>,
    /// Node DB operations
    node_ops: Vec<DBOp>,
    /// Deferred background consolidation items (D3)
    #[cfg(feature = "d3")]
    consolidation_tasks: Vec<super::delta_store::ConsolidationTask>,
    /// Current version
    version: u64,
    /// DB column number
    col: u32,
}

impl CommitContext {
    /// Resolve TempId to Real NodeId
    #[inline]
    fn resolve_temp_to_real(&self, tid: u64) -> Option<NodeId> {
        if (tid & LEAF_FLAG) != 0 {
            let idx = (tid & !LEAF_FLAG) as usize;
            self.temp_to_real_leaf.get(idx).copied().flatten()
        } else {
            #[cfg(feature = "d1")]
            if (tid & crate::node::DELTA_FLAG) != 0 {
                let idx = (tid & !crate::node::DELTA_FLAG) as usize;
                return self.temp_to_real_delta.get(idx).copied().flatten();
            }
            let idx = tid as usize;
            self.temp_to_real_node.get(idx).copied().flatten()
        }
    }
}

/// Merge leaf and node DB operations, reusing leaf_ops buffer
///
/// Uses `append` to move node_ops' underlying storage, avoiding element-by-element copying.
/// Maintains order with leaf_ops first, node_ops second.
#[inline]
fn merge_ops(mut leaf_ops: Vec<DBOp>, mut node_ops: Vec<DBOp>) -> Vec<DBOp> {
    leaf_ops.append(&mut node_ops);
    leaf_ops
}

/// Commit precondition check result
enum CommitPreconditionResult {
    /// Early return, no further processing needed
    EarlyReturn((Option<NodeId>, bool)),
    /// Continue processing, return root_tid
    Continue(u64),
}

// ============================================================================
// Conditional compilation helper macros (kept in sync with core.rs)
// ============================================================================

/// Conditional parallel map (serial path with pre-allocation optimization)
macro_rules! maybe_parallel_map_cap {
    ($iter:expr, $threshold:expr, $f:expr) => {{
        #[cfg(feature = "parallel-commit")]
        {
            let vec = $iter;
            let len = vec.len();
            if len >= $threshold {
                // Parallel path: rayon internal allocation optimization
                vec.into_par_iter().map($f).collect::<Vec<_>>()
            } else {
                // Serial path: pre-allocate exact capacity
                let mut result = Vec::with_capacity(len);
                result.extend(vec.into_iter().map($f));
                result
            }
        }
        #[cfg(not(feature = "parallel-commit"))]
        {
            let _ = $threshold;
            let vec = $iter;
            let mut result = Vec::with_capacity(vec.len());
            result.extend(vec.into_iter().map($f));
            result
        }
    }};
}

/// Cache removal (using RefCell wrapper)
macro_rules! cache_remove {
    ($cache:expr, $key:expr) => {
        $cache.borrow_mut().remove($key)
    };
}

impl<H: Hasher> HOTTree<H> {
    // ========== Public Commit API ==========

    /// Commit pending nodes and return root node ID
    ///
    /// Executes different operations based on hashing mode:
    /// - `Immediate`: Directly returns current `root_id` (no-op)
    /// - `Deferred`: Batch computes hashes and persists all pending nodes (adaptive parallelism)
    ///
    /// # Returns
    ///
    /// - `Ok(Some(root_id))`: Success, returns root node ID
    /// - `Ok(None)`: Empty tree
    /// - `Err(_)`: Storage error
    pub fn commit_pending(&mut self) -> Result<Option<NodeId>> {
        #[cfg(feature = "immediate")]
        if self.mode() == HashingMode::Immediate {
            return Ok(self.root_id);
        }
        self.commit_deferred()
    }

    /// Commit current epoch, increment version
    ///
    /// # Semantics
    ///
    /// - After commit(N), version becomes N + 1
    /// - Does not require strictly consecutive epochs (compatible with benchmark framework)
    /// - **Deferred mode**: Automatically calls `commit_pending()` to persist all pending nodes
    /// - **Immediate mode**: Only updates version (nodes already persisted during insertion)
    ///
    /// # Returns
    ///
    /// - `Ok(())`: Commit successful
    /// - `Err(_)`: Storage error (only Deferred mode may return)
    pub fn commit(&mut self, epoch: u64) -> Result<()> {
        // Deferred mode: commit all pending nodes first
        if matches!(self.mode(), HashingMode::Deferred) {
            self.commit_pending()?;
        }

        self.version = epoch + 1;
        Ok(())
    }

    // ========== Internal Commit Implementation ==========

    /// Deferred commit common logic: process pending nodes and write to write buffer
    ///
    /// Processing order:
    /// 1. Process leaves first (fully parallel, no dependencies)
    /// 2. Then process internal nodes by height from low to high
    /// 3. Batch write to db (write_buffered)
    /// 4. Update root_id/root_ref, clean up cache
    ///
    /// **Does not execute flush**, caller decides flush strategy.
    ///
    /// # Returns
    ///
    /// - `Ok((root_id, did_write))`: Success, returns root node ID and whether actual write occurred
    fn commit_deferred_write_buffer(&mut self) -> Result<(Option<NodeId>, bool)> {
        // Step 1: Check preconditions, get root_tid
        let root_tid = match self.check_commit_preconditions()? {
            CommitPreconditionResult::EarlyReturn(result) => return Ok(result),
            CommitPreconditionResult::Continue(tid) => tid,
        };

        // Step 2: Initialize context
        let leaves_count = self.pending_leaves.len();
        let nodes_count = self.pending_nodes.len();
        #[cfg(feature = "d1")]
        let deltas_count = self.pending_deltas.len();
        let track_phases = self
            .cost_metrics
            .phase_timing_enabled
            .load(std::sync::atomic::Ordering::Relaxed);
        let mut ctx = CommitContext {
            temp_to_real_leaf: vec![None; leaves_count],
            temp_to_real_node: vec![None; nodes_count],
            #[cfg(feature = "d1")]
            temp_to_real_delta: vec![None; deltas_count],
            leaf_ops: Vec::with_capacity(leaves_count),
            node_ops: Vec::with_capacity(nodes_count + {
                #[cfg(feature = "d1")] { deltas_count }
                #[cfg(not(feature = "d1"))] { 0 }
            }),
            #[cfg(feature = "d3")]
            consolidation_tasks: Vec::new(),
            version: self.version,
            col: self.col,
        };

        // Step 3: Process leaf nodes
        let t_leaves = track_phases.then(std::time::Instant::now);
        self.process_pending_leaves(&mut ctx)?;
        if let Some(t0) = t_leaves {
            self.cost_metrics.phase_leaves_ns.fetch_add(
                t0.elapsed().as_nanos() as u64,
                std::sync::atomic::Ordering::Relaxed,
            );
        }

        // Under D1, evict superseded Base NodeIds from node_cache BEFORE processing internal nodes
        // so `Arc::try_unwrap(delta.base)` and `Arc::try_unwrap(base_cmr)` succeed with zero clone.
        #[cfg(feature = "d1")]
        {
            let t_clean = track_phases.then(std::time::Instant::now);
            self.cleanup_replaced_cache();
            if let Some(t0) = t_clean {
                self.cost_metrics.phase_cache_update_ns.fetch_add(
                    t0.elapsed().as_nanos() as u64,
                    std::sync::atomic::Ordering::Relaxed,
                );
            }
        }

        // Step 4: Process internal nodes
        self.process_pending_internal_nodes(&mut ctx)?;

        // Step 5: Write to DB and update state
        self.finalize_commit(ctx, root_tid)
    }

    /// Check commit preconditions
    ///
    /// Returns `EarlyReturn` to indicate direct return, `Continue` to indicate continued processing needed
    fn check_commit_preconditions(&self) -> Result<CommitPreconditionResult> {
        // Assert: root_ref and pending_nodes state synchronized
        debug_assert!(
            match &self.root_ref {
                Some(NodeRef::Temp(tid)) => {
                    #[cfg(feature = "d1")]
                    if self.is_temp_delta(*tid) {
                        self.pending_deltas.contains((*tid & !crate::node::DELTA_FLAG) as usize)
                    } else {
                        self.is_temp_node(*tid) && self.pending_nodes.contains((*tid) as usize)
                    }
                    #[cfg(not(feature = "d1"))]
                    {
                        self.is_temp_node(*tid) && self.pending_nodes.contains((*tid) as usize)
                    }
                }
                _ => true,
            },
            "root_ref Temp({:?}) not found in pending_nodes/pending_deltas",
            self.root_ref
        );

        #[cfg(feature = "d1")]
        let deltas_empty = self.pending_deltas.is_empty();
        #[cfg(not(feature = "d1"))]
        let deltas_empty = true;

        // If root_ref is None or Real, return directly
        match self.root_ref {
            None => {
                debug_assert!(
                    self.pending_nodes.is_empty() && deltas_empty && self.pending_leaves.is_empty(),
                    "root_ref is None but pending arenas not empty"
                );
                Ok(CommitPreconditionResult::EarlyReturn((self.root_id, false)))
            }
            Some(NodeRef::Real(id)) => {
                debug_assert!(
                    self.pending_nodes.is_empty() && deltas_empty && self.pending_leaves.is_empty(),
                    "root_ref is Real but pending arenas not empty"
                );
                Ok(CommitPreconditionResult::EarlyReturn((Some(id), false)))
            }
            Some(NodeRef::Temp(tid)) => {
                if self.pending_nodes.is_empty() && deltas_empty && self.pending_leaves.is_empty() {
                    Ok(CommitPreconditionResult::EarlyReturn((self.root_id, false)))
                } else {
                    Ok(CommitPreconditionResult::Continue(tid))
                }
            }
        }
    }

    /// Process pending leaf nodes
    fn process_pending_leaves(&mut self, ctx: &mut CommitContext) -> Result<()> {
        if self.pending_leaves.is_empty() {
            return Ok(());
        }

        let parallel_threshold = H::PARALLEL_THRESHOLD;

        // Arena drain returns (usize, LeafData), need to convert to (u64, LeafData) with LEAF_FLAG
        // Pre-allocate exact capacity to avoid realloc
        let leaves_count = self.pending_leaves.len();
        let mut leaf_entries: Vec<(u64, LeafData)> = Vec::with_capacity(leaves_count);
        leaf_entries.extend(
            self.pending_leaves
                .drain()
                .map(|(index, leaf)| (LEAF_FLAG | (index as u64), leaf)),
        );

        let leaf_results: Vec<(u64, NodeId, LeafData, Vec<u8>)> = maybe_parallel_map_cap!(
            leaf_entries,
            parallel_threshold,
            |(tid, leaf): (u64, LeafData)| {
                let (leaf_id, bytes) = leaf.compute_node_id_with_bytes::<H>(ctx.version);
                (tid, leaf_id, leaf, bytes)
            }
        );

        // Collect cache items
        let mut leaf_cache_batch: Vec<(NodeId, LeafData)> = Vec::with_capacity(leaf_results.len());

        for (tid, leaf_id, leaf, bytes) in leaf_results {
            #[cfg(feature = "node-stats")]
            self.stats.record_leaf();

            ctx.leaf_ops.push(DBOp::Insert {
                col: ctx.col,
                key: leaf_id.raw_bytes().to_vec().into(),
                value: bytes,
            });
            leaf_cache_batch.push((leaf_id, leaf));
            // Leaf TempId encoding: LEAF_FLAG | index
            let idx = (tid & !LEAF_FLAG) as usize;
            ctx.temp_to_real_leaf[idx] = Some(leaf_id);
        }

        // Batch write leaf cache
        self.batch_update_leaf_cache(leaf_cache_batch);
        Ok(())
    }

    /// Process pending internal nodes (layered by height)
    fn process_pending_internal_nodes(&mut self, ctx: &mut CommitContext) -> Result<()> {
        #[cfg(feature = "d1")]
        let deltas_empty = self.pending_deltas.is_empty();
        #[cfg(not(feature = "d1"))]
        let deltas_empty = true;

        if self.pending_nodes.is_empty() && deltas_empty {
            return Ok(());
        }

        let parallel_threshold = H::PARALLEL_THRESHOLD;
        let track_phases = self
            .cost_metrics
            .phase_timing_enabled
            .load(std::sync::atomic::Ordering::Relaxed);
        let nodes_count = self.pending_nodes.len() + {
            #[cfg(feature = "d1")] { self.pending_deltas.len() }
            #[cfg(not(feature = "d1"))] { 0 }
        };
        let mut node_cache_batch: Vec<(NodeId, super::core::CachedNodeSlot)> =
            Vec::with_capacity(nodes_count);

        let t_prep = track_phases.then(std::time::Instant::now);
        let full_layers = Self::drain_pending_nodes_by_height(&mut self.pending_nodes);

        #[cfg(feature = "d1")]
        let delta_layers = Self::drain_pending_deltas_by_height(&mut self.pending_deltas);
        #[cfg(feature = "d1")]
        let max_layers = full_layers.len().max(delta_layers.len());
        #[cfg(not(feature = "d1"))]
        let _max_layers = full_layers.len();
        if let Some(t0) = t_prep {
            self.cost_metrics.phase_prepare_levels_ns.fetch_add(
                t0.elapsed().as_nanos() as u64,
                std::sync::atomic::Ordering::Relaxed,
            );
        }

        #[cfg(feature = "d1")]
        let mut full_iter = full_layers.into_iter();
        #[cfg(feature = "d1")]
        let mut delta_iter = delta_layers.into_iter();

        #[cfg(not(feature = "d1"))]
        for layer_nodes in full_layers {
            if layer_nodes.is_empty() {
                continue;
            }
            self.process_node_layer(
                layer_nodes,
                ctx,
                &mut node_cache_batch,
                parallel_threshold,
            );
        }

        #[cfg(feature = "d1")]
        for _h in 0..max_layers {
            let full_layer = full_iter.next().unwrap_or_default();
            let delta_layer = delta_iter.next().unwrap_or_default();
            if full_layer.is_empty() && delta_layer.is_empty() {
                continue;
            }
            self.process_node_and_delta_layer(
                full_layer,
                delta_layer,
                ctx,
                &mut node_cache_batch,
                parallel_threshold,
            );
        }

        #[cfg(feature = "d1")]
        self.pending_origins.clear();

        // Batch write node cache
        let t_cache = track_phases.then(std::time::Instant::now);
        self.batch_update_node_cache(node_cache_batch);
        if let Some(t0) = t_cache {
            self.cost_metrics.phase_cache_update_ns.fetch_add(
                t0.elapsed().as_nanos() as u64,
                std::sync::atomic::Ordering::Relaxed,
            );
        }
        Ok(())
    }

    #[cfg(feature = "d1")]
    fn drain_pending_deltas_by_height(
        pending_deltas: &mut PendingArena<super::delta_arena::DeltaPendingNode>,
    ) -> Vec<Vec<(u64, super::delta_arena::DeltaPendingNode)>> {
        if pending_deltas.is_empty() {
            return Vec::new();
        }
        let mut height_counts: [usize; 64] = [0; 64];
        let mut max_height = 0u8;
        for d in pending_deltas.values() {
            let eff_h = d.effective_height();
            let h = eff_h as usize;
            height_counts[h] += 1;
            max_height = max_height.max(eff_h);
        }
        let mut layers: Vec<Vec<(u64, super::delta_arena::DeltaPendingNode)>> = (0..=max_height as usize)
            .map(|h| Vec::with_capacity(height_counts[h]))
            .collect();
        for (index, d) in pending_deltas.drain() {
            let h = d.effective_height() as usize;
            layers[h].push((crate::node::DELTA_FLAG | (index as u64), d));
        }
        layers
    }

    #[cfg(feature = "d1")]
    fn process_node_and_delta_layer(
        &mut self,
        full_layer: Vec<(u64, PersistentHOTNode)>,
        delta_layer: Vec<(u64, super::delta_arena::DeltaPendingNode)>,
        ctx: &mut CommitContext,
        node_cache_batch: &mut Vec<(NodeId, super::core::CachedNodeSlot)>,
        parallel_threshold: usize,
    ) {
        let temp_to_real_leaf = &ctx.temp_to_real_leaf;
        let temp_to_real_node = &ctx.temp_to_real_node;
        let temp_to_real_delta = &ctx.temp_to_real_delta;
        let version = ctx.version;
        #[cfg(feature = "d3")]
        let chain_l = self.delta_chain_l;
        #[cfg(feature = "d3")]
        let inline_cons = self.inline_consolidate;

        let resolve = |tid: u64| -> Option<NodeId> {
            if (tid & LEAF_FLAG) != 0 {
                let idx = (tid & !LEAF_FLAG) as usize;
                temp_to_real_leaf.get(idx).copied().flatten()
            } else if (tid & crate::node::DELTA_FLAG) != 0 {
                let idx = (tid & !crate::node::DELTA_FLAG) as usize;
                temp_to_real_delta.get(idx).copied().flatten()
            } else {
                let idx = tid as usize;
                temp_to_real_node.get(idx).copied().flatten()
            }
        };

        let track_cost = self
            .cost_metrics
            .enabled
            .load(std::sync::atomic::Ordering::Relaxed);
        let track_phases = self
            .cost_metrics
            .phase_timing_enabled
            .load(std::sync::atomic::Ordering::Relaxed);
        if track_cost {
            crate::hash::reset_keccak_perms();
            crate::hash::set_keccak_perm_counting(true);
        }

        #[cfg(feature = "d1")]
        struct LayerResult {
            tid: u64,
            node_id: NodeId,
            arc_node: Arc<PersistentHOTNode>,
            bytes: Vec<u8>,
            cost_b: u64,
            hash_ns: u64,
            enc_ns: u64,
            #[cfg(feature = "d2")]
            cmr_out: Option<Arc<super::cmr_incr::CachedCmr>>,
            #[cfg(feature = "d3")]
            new_chain: u16,
            #[cfg(feature = "d3")]
            need_cons: bool,
        }

        // 1) Process D1 delta items
        let process_delta = |(tid, mut delta): (u64, super::delta_arena::DeltaPendingNode)| -> LayerResult {
            let is_full_override = delta.full_override.is_some();
            let dirty_mask = delta.dirty_mask;
            #[cfg(feature = "d2")]
            let base_cmr_opt = delta.base_cmr.take();
            #[cfg(feature = "d3")]
            let base_chain_len = delta.base_chain_len;
            let base_id = delta.base_id;

            let t_enc0 = track_phases.then(std::time::Instant::now);
            #[cfg(feature = "d3")]
            let pre_encoded_delta = if !is_full_override {
                for e in delta.iter_entries_mut() {
                    if let NodeRef::Temp(ctid) = e.child {
                        let real = resolve(ctid);
                        debug_assert!(real.is_some(), "missing temp mapping for delta child {ctid}");
                        if let Some(real_id) = real {
                            e.child = NodeRef::Real(real_id);
                        }
                    }
                }
                let next_chain = base_chain_len.saturating_add(1);
                if !(next_chain >= chain_l && inline_cons) {
                    let (enc_bytes, e_cnt) = super::delta_store::StoredDeltaRecord::encode_direct_from_delta(
                        base_id,
                        next_chain,
                        &delta,
                    );
                    let need_c = next_chain >= chain_l;
                    let cb = crate::cost_counters::nhot_delta_commit_bytes(e_cnt);
                    Some((enc_bytes, cb, next_chain, need_c))
                } else {
                    None
                }
            } else {
                None
            };
            let pre_enc_ns = t_enc0.map_or(0, |t| t.elapsed().as_nanos() as u64);

            let node = if !is_full_override {
                #[cfg(not(feature = "d3"))]
                for e in delta.iter_entries_mut() {
                    if let NodeRef::Temp(ctid) = e.child {
                        let real = resolve(ctid);
                        debug_assert!(real.is_some(), "missing temp mapping for delta child {ctid}");
                        if let Some(real_id) = real {
                            e.child = NodeRef::Real(real_id);
                        }
                    }
                }
                delta.into_materialized()
            } else {
                let mut node = delta.into_materialized();
                let len = node.len();
                for i in 0..len {
                    if let NodeRef::Temp(ctid) = node.children[i] {
                        let real = resolve(ctid);
                        debug_assert!(real.is_some(), "missing temp mapping for delta child {ctid}");
                        if let Some(real_id) = real {
                            node.children[i] = NodeRef::Real(real_id);
                        }
                    }
                }
                node
            };
            let len = node.len();

            let t_hash0 = track_phases.then(std::time::Instant::now);
            #[cfg(feature = "d2")]
            let (content_hash, cmr_out) = {
                if !is_full_override {
                    if let Some(base_cmr_arc) = base_cmr_opt {
                        if base_cmr_arc.leaves_len == len {
                            let mut cmr = Arc::try_unwrap(base_cmr_arc).unwrap_or_else(|a| (*a).clone());
                            let (cmr_root, _) = cmr.update_incremental::<H>(&node, dirty_mask);
                            let ch = super::cmr_incr::compute_content_hash_with_cmr::<H>(&node, &cmr_root);
                            (ch, Some(Arc::new(cmr)))
                        } else {
                            let cmr = super::cmr_incr::CachedCmr::build::<H>(&node);
                            let ch = super::cmr_incr::compute_content_hash_with_cmr::<H>(&node, &cmr.root());
                            (ch, Some(Arc::new(cmr)))
                        }
                    } else {
                        let cmr = super::cmr_incr::CachedCmr::build::<H>(&node);
                        let ch = super::cmr_incr::compute_content_hash_with_cmr::<H>(&node, &cmr.root());
                        (ch, Some(Arc::new(cmr)))
                    }
                } else {
                    let cmr = super::cmr_incr::CachedCmr::build::<H>(&node);
                    let ch = super::cmr_incr::compute_content_hash_with_cmr::<H>(&node, &cmr.root());
                    (ch, Some(Arc::new(cmr)))
                }
            };
            #[cfg(not(feature = "d2"))]
            let content_hash = node.compute_content_hash::<H>();
            let hash_ns = t_hash0.map_or(0, |t| t.elapsed().as_nanos() as u64);

            let node_id = NodeId::internal_with_height(version, node.height, &content_hash);

            let t_enc1 = track_phases.then(std::time::Instant::now);
            #[cfg(not(feature = "d3"))]
            let (bytes, cost_b) = {
                let b = node.to_bytes().expect("node ser");
                let cb = if !is_full_override {
                    crate::cost_counters::d1_dirty_node_bytes(len)
                } else {
                    crate::cost_counters::mhot_dirty_node_bytes(len)
                };
                (b, cb)
            };

            #[cfg(feature = "d3")]
            let (bytes, cost_b, new_chain, need_cons) = if let Some(res) = pre_encoded_delta {
                res
            } else {
                let next_chain = base_chain_len.saturating_add(1);
                if next_chain >= chain_l && inline_cons {
                    let full_b = super::delta_store::encode_full_node(&node).expect("full encode");
                    let e_cnt = if !is_full_override {
                        (dirty_mask.count_ones() as usize).max(1)
                    } else {
                        let (_, ec) = super::delta_store::StoredDeltaRecord::build(
                            base_id,
                            next_chain,
                            None,
                            &node,
                        );
                        ec
                    };
                    let cb = crate::cost_counters::nhot_delta_commit_bytes(e_cnt)
                        + crate::cost_counters::nhot_consolidation_bytes(len);
                    (full_b, cb, 0u16, false)
                } else {
                    let (rec, e_cnt) = super::delta_store::StoredDeltaRecord::build(
                        base_id,
                        next_chain,
                        None,
                        &node,
                    );
                    let need_c = next_chain >= chain_l;
                    let cb = crate::cost_counters::nhot_delta_commit_bytes(e_cnt);
                    (rec.encode(), cb, next_chain, need_c)
                }
            };
            let enc_ns = pre_enc_ns + t_enc1.map_or(0, |t| t.elapsed().as_nanos() as u64);

            LayerResult {
                tid,
                node_id,
                arc_node: Arc::new(node),
                bytes,
                cost_b,
                hash_ns,
                enc_ns,
                #[cfg(feature = "d2")]
                cmr_out,
                #[cfg(feature = "d3")]
                new_chain,
                #[cfg(feature = "d3")]
                need_cons,
            }
        };

        let t_par = track_phases.then(std::time::Instant::now);
        let delta_results = maybe_parallel_map_cap!(delta_layer, parallel_threshold, process_delta);

        // 2) Process full/restructured items (if any)
        let process_full = |(tid, mut node): (u64, PersistentHOTNode)| -> LayerResult {
            let len = node.len();
            for i in 0..len {
                if let NodeRef::Temp(ctid) = node.children[i] {
                    let real = resolve(ctid);
                    debug_assert!(real.is_some(), "missing temp mapping for full child {ctid}");
                    if let Some(real_id) = real {
                        node.children[i] = NodeRef::Real(real_id);
                    }
                }
            }
            let t_hash0 = track_phases.then(std::time::Instant::now);
            #[cfg(feature = "d2")]
            let (content_hash, cmr_out) = {
                let cmr = super::cmr_incr::CachedCmr::build::<H>(&node);
                let ch = super::cmr_incr::compute_content_hash_with_cmr::<H>(&node, &cmr.root());
                (ch, Some(Arc::new(cmr)))
            };
            #[cfg(not(feature = "d2"))]
            let content_hash = node.compute_content_hash::<H>();
            let hash_ns = t_hash0.map_or(0, |t| t.elapsed().as_nanos() as u64);

            let node_id = NodeId::internal_with_height(version, node.height, &content_hash);
            let t_enc1 = track_phases.then(std::time::Instant::now);
            #[cfg(not(feature = "d3"))]
            let (bytes, cost_b) = (
                node.to_bytes().expect("node ser"),
                crate::cost_counters::mhot_dirty_node_bytes(len),
            );
            #[cfg(feature = "d3")]
            let (bytes, cost_b, new_chain, need_cons) = (
                super::delta_store::encode_full_node(&node).expect("full encode"),
                crate::cost_counters::nhot_delta_commit_bytes(len.min(3)),
                0u16,
                false,
            );
            let enc_ns = t_enc1.map_or(0, |t| t.elapsed().as_nanos() as u64);
            LayerResult {
                tid,
                node_id,
                arc_node: Arc::new(node),
                bytes,
                cost_b,
                hash_ns,
                enc_ns,
                #[cfg(feature = "d2")]
                cmr_out,
                #[cfg(feature = "d3")]
                new_chain,
                #[cfg(feature = "d3")]
                need_cons,
            }
        };

        let full_results = maybe_parallel_map_cap!(full_layer, parallel_threshold, process_full);
        if let Some(t0) = t_par {
            let wall_ns = t0.elapsed().as_nanos() as u64;
            let cpu_hash: u64 = delta_results.iter().chain(full_results.iter()).map(|r| r.hash_ns).sum();
            let cpu_enc: u64 = delta_results.iter().chain(full_results.iter()).map(|r| r.enc_ns).sum();
            let tot = (cpu_hash + cpu_enc).max(1);
            let h_wall = ((wall_ns as u128 * cpu_hash as u128) / tot as u128) as u64;
            let e_wall = wall_ns.saturating_sub(h_wall);
            self.cost_metrics.phase_merkle_hash_ns.fetch_add(h_wall, std::sync::atomic::Ordering::Relaxed);
            self.cost_metrics.phase_encode_ns.fetch_add(e_wall, std::sync::atomic::Ordering::Relaxed);
        }

        if track_cost {
            crate::hash::set_keccak_perm_counting(false);
            let perms = crate::hash::take_keccak_perms();
            self.cost_metrics.add_keccak_perms(perms);
        }

        let t_prep2 = track_phases.then(std::time::Instant::now);
        for item in delta_results.into_iter().chain(full_results.into_iter()) {
            let tid = item.tid;
            let node_id = item.node_id;
            let arc_node = item.arc_node;
            let bytes = item.bytes;
            let cost_b = item.cost_b;
            if track_cost {
                self.cost_metrics
                    .record_dirty_node_bytes(arc_node.height, cost_b);
            }
            ctx.node_ops.push(DBOp::Insert {
                col: ctx.col,
                key: node_id.raw_bytes().to_vec().into(),
                value: bytes,
            });
            #[cfg(feature = "d3")]
            let cache_chain = {
                if item.need_cons {
                    ctx.consolidation_tasks.push(super::delta_store::ConsolidationTask {
                        node_id,
                        node: Arc::clone(&arc_node),
                    });
                    0
                } else {
                    item.new_chain
                }
            };
            let slot = super::core::CachedNodeSlot::from_node(
                arc_node,
                #[cfg(feature = "d2")]
                item.cmr_out,
                #[cfg(feature = "d3")]
                cache_chain,
            );
            node_cache_batch.push((node_id, slot));

            if (tid & crate::node::DELTA_FLAG) != 0 {
                let idx = (tid & !crate::node::DELTA_FLAG) as usize;
                ctx.temp_to_real_delta[idx] = Some(node_id);
            } else {
                ctx.temp_to_real_node[tid as usize] = Some(node_id);
            }
        }
        if let Some(t0) = t_prep2 {
            self.cost_metrics.phase_prepare_levels_ns.fetch_add(
                t0.elapsed().as_nanos() as u64,
                std::sync::atomic::Ordering::Relaxed,
            );
        }
    }

    /// Process single layer of internal nodes
    #[cfg(not(feature = "d1"))]
    fn process_node_layer(
        &mut self,
        layer_nodes: Vec<(u64, PersistentHOTNode)>,
        ctx: &mut CommitContext,
        node_cache_batch: &mut Vec<(NodeId, super::core::CachedNodeSlot)>,
        parallel_threshold: usize,
    ) {
        let temp_to_real_leaf = &ctx.temp_to_real_leaf;
        let temp_to_real_node = &ctx.temp_to_real_node;
        let version = ctx.version;

        // Inline resolve function for closure use
        let resolve = |tid: u64| -> Option<NodeId> {
            if (tid & LEAF_FLAG) != 0 {
                let idx = (tid & !LEAF_FLAG) as usize;
                temp_to_real_leaf.get(idx).copied().flatten()
            } else {
                let idx = tid as usize;
                temp_to_real_node.get(idx).copied().flatten()
            }
        };

        let process_node =
            |(tid, mut node): (u64, PersistentHOTNode)| -> (u64, NodeId, PersistentHOTNode, Vec<u8>) {
                // Replace child node Temp references with Real (only traverse used slots)
                // Relies on HOT dense packing invariant: valid entries always at [0..len).
                let len = node.len();
                for i in 0..len {
                    if let NodeRef::Temp(ctid) = node.children[i] {
                        let real = resolve(ctid);
                        debug_assert!(real.is_some(), "missing temp mapping for used entry {ctid}");
                        if let Some(real_id) = real {
                            node.children[i] = NodeRef::Real(real_id);
                        }
                    }
                }
                let (node_id, bytes) = node.compute_node_id_with_bytes::<H>(version);
                (tid, node_id, node, bytes)
            };

        let track_cost = self
            .cost_metrics
            .enabled
            .load(std::sync::atomic::Ordering::Relaxed);
        let track_phases = self
            .cost_metrics
            .phase_timing_enabled
            .load(std::sync::atomic::Ordering::Relaxed);
        if track_cost {
            crate::hash::reset_keccak_perms();
            crate::hash::set_keccak_perm_counting(true);
        }

        let t_par = track_phases.then(std::time::Instant::now);
        let results: Vec<(u64, NodeId, PersistentHOTNode, Vec<u8>)> =
            maybe_parallel_map_cap!(layer_nodes, parallel_threshold, process_node);
        if let Some(t0) = t_par {
            self.cost_metrics.phase_merkle_hash_ns.fetch_add(
                t0.elapsed().as_nanos() as u64,
                std::sync::atomic::Ordering::Relaxed,
            );
        }

        if track_cost {
            crate::hash::set_keccak_perm_counting(false);
            let perms = crate::hash::take_keccak_perms();
            self.cost_metrics.add_keccak_perms(perms);
        }

        for (tid, node_id, node, bytes) in results {
            if track_cost {
                self.cost_metrics
                    .record_mhot_dirty_node(node.height, node.len());
            }
            #[cfg(feature = "node-stats")]
            {
                let is_lol = Self::is_lol_candidate(&node);
                self.stats
                    .record_internal_node(bytes.len(), node.height, node.len(), is_lol);
            }

            ctx.node_ops.push(DBOp::Insert {
                col: ctx.col,
                key: node_id.raw_bytes().to_vec().into(),
                value: bytes,
            });
            node_cache_batch.push((
                node_id,
                super::core::CachedNodeSlot::from_node(
                    Arc::new(node),
                    #[cfg(feature = "d2")]
                    None,
                    #[cfg(feature = "d3")]
                    0,
                ),
            ));
            // Internal node TempId without LEAF_FLAG
            let idx = tid as usize;
            ctx.temp_to_real_node[idx] = Some(node_id);
        }
    }

    /// Batch update leaf cache (only All policy caches leaves)
    #[inline]
    fn batch_update_leaf_cache(&self, batch: Vec<(NodeId, LeafData)>) {
        if batch.is_empty() || !matches!(self.commit_cache_policy, CommitCachePolicy::All) {
            return;
        }
        let mut cache = self.leaf_cache.borrow_mut();
        for (id, leaf) in batch {
            cache.insert(id, Arc::new(leaf));
        }
    }

    /// Batch update node cache (filtered by policy)
    #[inline]
    fn batch_update_node_cache(&self, batch: Vec<(NodeId, super::core::CachedNodeSlot)>) {
        if batch.is_empty() || matches!(self.commit_cache_policy, CommitCachePolicy::None) {
            return;
        }

        let to_cache: Vec<_> = match self.commit_cache_policy {
            CommitCachePolicy::MinHeight(min) => batch
                .into_iter()
                .filter(|(_, slot)| slot.node.height >= min)
                .collect(),
            _ => batch,
        };

        if to_cache.is_empty() {
            return;
        }

        let mut cache = self.node_cache.borrow_mut();
        for (id, slot) in to_cache {
            cache.insert(id, slot);
        }
    }

    /// Finalize commit: write to DB, update state, clean up cache
    fn finalize_commit(
        &mut self,
        ctx: CommitContext,
        root_tid: u64,
    ) -> Result<(Option<NodeId>, bool)> {
        // Resolve root_id first (before moving ctx fields)
        let final_root_id = ctx.resolve_temp_to_real(root_tid);

        // Merge and batch write to db (no flush)
        // Uses merge_ops to reuse leaf_ops buffer, avoiding new allocation
        let track_phases = self
            .cost_metrics
            .phase_timing_enabled
            .load(std::sync::atomic::Ordering::Relaxed);
        let did_write = !ctx.leaf_ops.is_empty() || !ctx.node_ops.is_empty();
        if did_write {
            let t_w = track_phases.then(std::time::Instant::now);
            let all_ops = merge_ops(ctx.leaf_ops, ctx.node_ops);
            self.db.write_buffered(DBTransaction { ops: all_ops });
            if let Some(t0) = t_w {
                self.cost_metrics.phase_db_write_ns.fetch_add(
                    t0.elapsed().as_nanos() as u64,
                    std::sync::atomic::Ordering::Relaxed,
                );
            }
        }

        #[cfg(feature = "d3")]
        if !ctx.consolidation_tasks.is_empty() {
            self.deferred_consolidation_tasks
                .borrow_mut()
                .extend(ctx.consolidation_tasks);
        }

        // Update root_id
        self.root_id = final_root_id;

        // Update root_ref to Real
        self.root_ref = final_root_id.map(NodeRef::Real);

        // Clean up replaced old node cache (under d1 already done before internal layer)
        #[cfg(not(feature = "d1"))]
        {
            let t_clean = track_phases.then(std::time::Instant::now);
            self.cleanup_replaced_cache();
            if let Some(t0) = t_clean {
                self.cost_metrics.phase_cache_update_ns.fetch_add(
                    t0.elapsed().as_nanos() as u64,
                    std::sync::atomic::Ordering::Relaxed,
                );
            }
        }

        // Verify pending_nodes drained empty, clean up real_to_temp
        debug_assert!(
            self.pending_nodes.is_empty(),
            "pending_nodes should be empty after drain"
        );
        self.real_to_temp.clear();

        Ok((self.root_id, did_write))
    }

    /// Clean up replaced old node cache
    #[inline]
    fn cleanup_replaced_cache(&mut self) {
        for old_id in self.real_to_temp.keys() {
            if old_id.is_internal() {
                cache_remove!(self.node_cache, old_id);
            } else {
                cache_remove!(self.leaf_cache, old_id);
            }
        }
    }

    /// Synchronous deferred commit implementation
    ///
    /// Calls `commit_deferred_write_buffer()` to process pending nodes,
    /// then executes flush based on configuration. Skips flush for empty commits (no actual writes).
    fn commit_deferred(&mut self) -> Result<Option<NodeId>> {
        let track_phases = self
            .cost_metrics
            .phase_timing_enabled
            .load(std::sync::atomic::Ordering::Relaxed);
        let (result, did_write) = self.commit_deferred_write_buffer()?;

        // Skip flush for empty commits
        if !did_write {
            return Ok(result);
        }

        // Decide whether to execute flush based on flush_interval, then enqueue D3 consolidation
        // only after flush() commits buffered delta writes so flush cannot clobber consolidated full nodes.
        #[cfg(feature = "async-flush")]
        let _did_flush = {
            self.unflushed_epochs += 1;
            if self.flush_interval == 0 || self.unflushed_epochs >= self.flush_interval {
                let t_fl = track_phases.then(std::time::Instant::now);
                self.db
                    .flush()
                    .map_err(|e| StoreError::StorageError(e.to_string()))?;
                if let Some(t0) = t_fl {
                    self.cost_metrics.phase_db_write_ns.fetch_add(
                        t0.elapsed().as_nanos() as u64,
                        std::sync::atomic::Ordering::Relaxed,
                    );
                }
                self.unflushed_epochs = 0;
                true
            } else {
                false
            }
        };
        #[cfg(not(feature = "async-flush"))]
        let _did_flush = {
            let t_fl = track_phases.then(std::time::Instant::now);
            self.db
                .flush()
                .map_err(|e| StoreError::StorageError(e.to_string()))?;
            if let Some(t0) = t_fl {
                self.cost_metrics.phase_db_write_ns.fetch_add(
                    t0.elapsed().as_nanos() as u64,
                    std::sync::atomic::Ordering::Relaxed,
                );
            }
            true
        };

        #[cfg(feature = "d3")]
        if _did_flush {
            let tasks = std::mem::take(&mut *self.deferred_consolidation_tasks.borrow_mut());
            if !tasks.is_empty() {
                let t_c = track_phases.then(std::time::Instant::now);
                if let Some(ref c) = self.consolidator {
                    c.enqueue_batch(tasks);
                }
                if let Some(t0) = t_c {
                    self.cost_metrics.phase_consolidator_enq_ns.fetch_add(
                        t0.elapsed().as_nanos() as u64,
                        std::sync::atomic::Ordering::Relaxed,
                    );
                }
            }
        }

        Ok(result)
    }

    // ========== Commit Helper Methods ==========

    /// Group pending_nodes by height
    ///
    /// Returns `Vec<Vec<u64>>` where `result[h]` contains all TempIds with height=h.
    /// Used for parallel commit: nodes in same layer have no dependencies, can be processed in parallel.
    pub fn group_pending_by_height(&self) -> Vec<Vec<u64>> {
        if self.pending_nodes.is_empty() {
            return Vec::new();
        }

        let max_height = self.pending_nodes.values().map(|n| n.height).max().unwrap_or(0);
        let mut layers: Vec<Vec<u64>> = vec![Vec::new(); (max_height + 1) as usize];

        for (index, node) in self.pending_nodes.iter() {
            // TempId without LEAF_FLAG (internal nodes)
            layers[node.height as usize].push(index as u64);
        }

        layers
    }

    /// Drain pending_nodes Arena into buckets grouped by height (two-pass with pre-allocation)
    fn drain_pending_nodes_by_height(
        pending_nodes: &mut PendingArena<PersistentHOTNode>,
    ) -> Vec<Vec<(u64, PersistentHOTNode)>> {
        if pending_nodes.is_empty() {
            return Vec::new();
        }

        // First pass: count nodes at each layer (stack array avoids heap allocation)
        // Invariant: max height < 64 (bounded by HOT design in this repo)
        let mut height_counts: [usize; 64] = [0; 64];
        let mut max_height = 0u8;
        for node in pending_nodes.values() {
            let h = node.height as usize;
            height_counts[h] += 1;
            max_height = max_height.max(node.height);
        }

        // Pre-allocate Vec for each layer (exact capacity)
        let mut layers: Vec<Vec<(u64, PersistentHOTNode)>> = (0..=max_height as usize)
            .map(|h| Vec::with_capacity(height_counts[h]))
            .collect();

        // Second pass: allocate nodes (zero realloc)
        for (index, node) in pending_nodes.drain() {
            layers[node.height as usize].push((index as u64, node));
        }

        layers
    }

    /// Create multi-layer pending nodes for benchmark
    ///
    /// Creates specified number of pending nodes, distributed to different layers by ratio:
    /// - height 1: 60%
    /// - height 2: 30%
    /// - height 3: 10%
    ///
    /// Returns root node's TempId.
    #[doc(hidden)]
    pub fn setup_pending_for_benchmark(&mut self, count: usize) -> u64 {
        let h1_count = count * 6 / 10;
        let h2_count = count * 3 / 10;
        let h3_count = count - h1_count - h2_count;

        let mut root_tid = 0u64;

        for _ in 0..h1_count {
            let node = PersistentHOTNode::empty(1);
            root_tid = self.alloc_node(node);
        }

        for _ in 0..h2_count {
            let node = PersistentHOTNode::empty(2);
            root_tid = self.alloc_node(node);
        }

        for _ in 0..h3_count {
            let node = PersistentHOTNode::empty(3);
            root_tid = self.alloc_node(node);
        }

        self.root_ref = Some(NodeRef::Temp(root_tid));

        root_tid
    }

    /// Get node by NodeRef
    ///
    /// - `Real(NodeId)`: Read from db
    /// - `Temp(u64)`: Read from pending_nodes
    #[allow(dead_code)]
    pub fn get_node_by_ref(&self, node_ref: &NodeRef) -> Result<Option<Arc<PersistentHOTNode>>> {
        match node_ref {
            NodeRef::Real(node_id) => self.get_node(node_id),
            NodeRef::Temp(tid) => Ok(self.get_pending_node(*tid).map(|n| Arc::new(n.clone()))),
        }
    }

    /// Ensure node is in pending_nodes, return its TempId
    ///
    /// - If `node_ref` is `Temp(tid)`, directly return `tid`
    /// - If `node_ref` is `Real(id)`:
    ///   - Check if `real_to_temp` already has mapping
    ///   - If not, read node from store, allocate new TempId, store in pending_nodes
    /// Ensure node is in D1 `pending_deltas` (0 full-node clones on modification/propagation).
    #[cfg(feature = "d1")]
    pub fn ensure_pending_delta(&mut self, node_ref: &NodeRef) -> Result<u64> {
        match node_ref {
            NodeRef::Temp(tid) => Ok(*tid),
            NodeRef::Real(node_id) => {
                if let Some(&tid) = self.real_to_temp.get(node_id) {
                    return Ok(tid);
                }
                let slot = self.get_cached_slot(node_id)?.ok_or(StoreError::NotFound)?;
                let delta = super::delta_arena::DeltaPendingNode::new(
                    *node_id,
                    slot.node,
                    #[cfg(feature = "d2")]
                    slot.cmr,
                    #[cfg(feature = "d3")]
                    slot.chain_len,
                );
                let tid = self.alloc_delta(delta);
                self.real_to_temp.insert(*node_id, tid);
                Ok(tid)
            }
        }
    }

    pub fn ensure_pending(&mut self, node_ref: &NodeRef) -> Result<u64> {
        match node_ref {
            NodeRef::Temp(tid) => Ok(*tid),
            NodeRef::Real(node_id) => {
                if let Some(&tid) = self.real_to_temp.get(node_id) {
                    return Ok(tid);
                }

                let node = self.get_node(node_id)?.ok_or(StoreError::NotFound)?;
                let tid = self.alloc_node((*node).clone());
                self.real_to_temp.insert(*node_id, tid);

                #[cfg(feature = "metrics")]
                self.copy_count
                    .fetch_add(1, std::sync::atomic::Ordering::Relaxed);

                Ok(tid)
            }
        }
    }

    // ========== Node Statistics Helper Methods ==========

    /// Detect whether node meets LOL (Leaf Optimized Layout) dense region conditions
    ///
    /// Conditions:
    /// 1. height == 1 (all leaf nodes)
    /// 2. Number of entries is power of 2
    /// 3. Discriminative bits are consecutive
    ///
    /// Dense region definition from paper: 2^k consecutive keys, sharing common prefix,
    /// covering all combinations of next k bits, forming perfect binary tree structure.
    #[cfg(feature = "node-stats")]
    fn is_lol_candidate(node: &PersistentHOTNode) -> bool {
        // Condition 1: Must be node containing only leaves
        if node.height != 1 {
            return false;
        }

        // Condition 2: Number of entries must be power of 2
        let len = node.len();
        if len < 2 || !len.is_power_of_two() {
            return false;
        }

        // Condition 3: Discriminative bits must be consecutive
        let bits = node.discriminative_bits();
        if bits.len() < 2 {
            // Single bit or no bits also satisfy consecutiveness
            return true;
        }

        for i in 1..bits.len() {
            if bits[i] != bits[i - 1] + 1 {
                return false;
            }
        }

        true
    }

    // ========== Flush Control Methods ==========

    /// Force flush execution, regardless of flush_interval setting
    ///
    /// Used to ensure data persistence before program exit, or force sync after critical operations.
    ///
    /// # Returns
    ///
    /// - `Ok(())`: Flush successful
    /// - `Err(_)`: Flush failed
    ///
    /// # Example
    ///
    /// ```ignore
    /// // Before program exit
    /// tree.force_flush()?;
    /// ```
    #[cfg(feature = "async-flush")]
    pub fn force_flush(&mut self) -> Result<()> {
        self.db
            .flush()
            .map_err(|e| StoreError::StorageError(e.to_string()))?;
        self.unflushed_epochs = 0;
        Ok(())
    }

    /// Force flush execution (compatibility interface for non async-flush mode)
    ///
    /// In non async-flush mode, every commit already auto-flushes,
    /// This method is only provided for API compatibility, actually a no-op.
    #[cfg(not(feature = "async-flush"))]
    pub fn force_flush(&mut self) -> Result<()> {
        // Non async-flush mode flushes on every commit, no additional operations needed
        Ok(())
    }

    // ========== Async Flush Methods ==========

    /// Enable async flush
    ///
    /// Initializes background flush thread. Must be called before using commit_async.
    ///
    /// # Example
    ///
    /// ```ignore
    /// let mut tree = HOTTree::with_mode(db, 0, HashingMode::Deferred)
    ///     .with_flush_interval(10);
    /// tree.enable_async_flush();
    ///
    /// for epoch in 0..100 {
    ///     // ... insert data ...
    ///     tree.commit_async(epoch)?;
    /// }
    ///
    /// // Wait for all flushes to complete before program exit
    /// tree.wait_all_flushes()?;
    /// ```
    #[cfg(feature = "async-flush")]
    pub fn enable_async_flush(&mut self) {
        if self.async_flush_manager.is_none() {
            self.async_flush_manager = Some(super::core::AsyncFlushManager::new(self.db.clone()));
        }
    }

    /// Async commit (does not wait for flush)
    ///
    /// Similar to commit(), but flush operations execute asynchronously in background thread.
    /// Call returns immediately, does not wait for flush completion.
    ///
    /// # Preconditions
    ///
    /// Must call `enable_async_flush()` first to enable async flush.
    ///
    /// # Consistency Guarantees
    ///
    /// - Data written to write buffer, subsequent reads visible
    /// - Flush proceeds asynchronously in background
    /// - To wait for flush completion, call `wait_all_flushes()`
    ///
    /// # Returns
    ///
    /// - `Ok(())`: Commit successful (flush request submitted to queue)
    /// - `Err(_)`: Storage error or async flush not enabled
    ///
    /// # Example
    ///
    /// ```ignore
    /// tree.enable_async_flush();
    /// tree.commit_async(epoch)?; // Returns immediately
    /// // ... continue processing next epoch ...
    /// ```
    #[cfg(feature = "async-flush")]
    pub fn commit_async(&mut self, epoch: u64) -> Result<()> {
        // Deferred mode: commit all pending nodes first (write to write buffer)
        let did_write = if matches!(self.mode(), HashingMode::Deferred) {
            let (_result, did_write) = self.commit_deferred_async()?;
            did_write
        } else {
            false
        };

        // Update version
        self.version = epoch + 1;

        // Skip flush for empty commits
        if !did_write {
            return Ok(());
        }

        // Submit async flush request
        if let Some(ref manager) = self.async_flush_manager {
            self.unflushed_epochs += 1;
            if self.flush_interval == 0 || self.unflushed_epochs >= self.flush_interval {
                if !manager.submit_flush(epoch) {
                    return Err(StoreError::StorageError(
                        "Failed to submit async flush: channel closed".to_string(),
                    ));
                }
                self.unflushed_epochs = 0;
            }
        } else {
            return Err(StoreError::InvalidState(
                "Async flush not enabled. Call enable_async_flush() first.".to_string(),
            ));
        }

        Ok(())
    }

    /// Internal method: deferred commit (does not execute flush)
    ///
    /// Reuses common logic from `commit_deferred_write_buffer()`.
    /// Used in commit_async to write data to write buffer.
    ///
    /// Returns `(root_id, did_write)` tuple.
    #[cfg(feature = "async-flush")]
    #[inline]
    fn commit_deferred_async(&mut self) -> Result<(Option<NodeId>, bool)> {
        self.commit_deferred_write_buffer()
    }

    /// Wait for all pending flushes to complete
    ///
    /// Blocks until all committed flush requests complete.
    /// Used to ensure data persistence before program exit.
    ///
    /// # Returns
    ///
    /// - `Ok(())`: All flushes completed
    /// - `Err(_)`: Async flush not enabled
    ///
    /// # Example
    ///
    /// ```ignore
    /// // Before program exit
    /// tree.wait_all_flushes()?;
    /// ```
    #[cfg(feature = "async-flush")]
    pub fn wait_all_flushes(&self) -> Result<()> {
        if let Some(ref manager) = self.async_flush_manager {
            // Use current version as wait target
            let current_epoch = if self.version > 0 { self.version - 1 } else { 0 };
            manager.wait_all_flushes(current_epoch);
            #[cfg(feature = "d3")]
            {
                let tasks = std::mem::take(&mut *self.deferred_consolidation_tasks.borrow_mut());
                if !tasks.is_empty() {
                    if let Some(ref c) = self.consolidator {
                        c.enqueue_batch(tasks);
                    }
                }
            }
            Ok(())
        } else {
            Err(StoreError::InvalidState(
                "Async flush not enabled. Call enable_async_flush() first.".to_string(),
            ))
        }
    }

    /// Synchronous commit (waits for flush completion)
    ///
    /// Same behavior as commit(). This method provided for clear contrast with commit_async().
    ///
    /// # Returns
    ///
    /// - `Ok(())`: Commit successful
    /// - `Err(_)`: Storage error
    #[cfg(feature = "async-flush")]
    pub fn commit_sync(&mut self, epoch: u64) -> Result<()> {
        self.commit(epoch)
    }

    /// Get the last successfully flushed epoch
    ///
    /// Returns the epoch of the last successfully completed flush by background thread.
    /// Returns None if async flush not enabled.
    #[cfg(feature = "async-flush")]
    pub fn last_flushed_epoch(&self) -> Option<u64> {
        self.async_flush_manager
            .as_ref()
            .map(|m| m.last_flushed_epoch())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hash::Blake3Hasher;
    use crate::node::{NodeId, PersistentHOTNode};

    #[test]
    fn resolve_temp_to_real_maps_leaf_and_node() {
        let leaf_id = NodeId::leaf(1, &[1u8; 32]);
        let node_id = NodeId::internal(1, &[2u8; 32]);

        let ctx = CommitContext {
            temp_to_real_leaf: vec![None; 1],
            temp_to_real_node: vec![None; 2],
            #[cfg(feature = "d1")]
            temp_to_real_delta: Vec::new(),
            leaf_ops: Vec::new(),
            node_ops: Vec::new(),
            #[cfg(feature = "d3")]
            consolidation_tasks: Vec::new(),
            version: 1,
            col: 0,
        };
        let mut ctx = ctx;

        ctx.temp_to_real_leaf[0] = Some(leaf_id);
        ctx.temp_to_real_node[1] = Some(node_id);

        assert_eq!(ctx.resolve_temp_to_real(LEAF_FLAG | 0), Some(leaf_id));
        assert_eq!(ctx.resolve_temp_to_real(1), Some(node_id));
    }

    #[test]
    fn process_node_layer_skips_unused_slots() {
        let db = Arc::new(kvdb_memorydb::create(1));
        let mut tree = HOTTree::<Blake3Hasher>::with_mode(db, 0, HashingMode::Deferred);

        let leaf_id_used = NodeId::leaf(1, &[3u8; 32]);
        let leaf_id_unused = NodeId::leaf(1, &[4u8; 32]);

        // Create node with only one entry
        let mut node = PersistentHOTNode::empty(1);
        node.push_entry(0, NodeRef::Temp(LEAF_FLAG | 0));
        // Unused slot contains valid temp id, must remain unchanged
        node.children[1] = NodeRef::Temp(LEAF_FLAG | 1);

        let mut ctx = CommitContext {
            temp_to_real_leaf: vec![Some(leaf_id_used), Some(leaf_id_unused)],
            temp_to_real_node: vec![None; 1],
            #[cfg(feature = "d1")]
            temp_to_real_delta: Vec::new(),
            leaf_ops: Vec::new(),
            node_ops: Vec::new(),
            #[cfg(feature = "d3")]
            consolidation_tasks: Vec::new(),
            version: 1,
            col: 0,
        };

        let mut batch = Vec::new();
        #[cfg(not(feature = "d1"))]
        tree.process_node_layer(vec![(0, node)], &mut ctx, &mut batch, usize::MAX);
        #[cfg(feature = "d1")]
        tree.process_node_and_delta_layer(vec![(0, node)], Vec::new(), &mut ctx, &mut batch, usize::MAX);

        let processed = &batch[0].1.node;
        // Used slot should be resolved to Real
        assert!(matches!(processed.children[0], NodeRef::Real(_)));
        // Unused slot should remain Temp
        assert!(matches!(processed.children[1], NodeRef::Temp(_)));
    }

    #[test]
    fn merge_ops_keeps_leaf_then_node_order() {
        let leaf = DBOp::Insert {
            col: 0,
            key: vec![1u8].into(),
            value: vec![10u8],
        };
        let node = DBOp::Insert {
            col: 0,
            key: vec![2u8].into(),
            value: vec![20u8],
        };

        let merged = merge_ops(vec![leaf], vec![node]);

        assert_eq!(merged.len(), 2);
        if let DBOp::Insert { key, .. } = &merged[0] {
            assert_eq!(key.as_slice(), &[1u8]);
        } else {
            panic!("expected insert");
        }
        if let DBOp::Insert { key, .. } = &merged[1] {
            assert_eq!(key.as_slice(), &[2u8]);
        } else {
            panic!("expected insert");
        }
    }
}
