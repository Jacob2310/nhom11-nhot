//! HOT node module
//!
//! Contains PersistentHOTNode and its related types and operations.

mod bitmask;
mod core;
mod insert;
mod search;
mod serde_compact;
mod split;
mod types;
mod utils;

// Re-export public API
pub use self::core::PersistentHOTNode;
pub use split::SplitChild;
pub use types::{
    bincode_config, low_bits_entry_mask, low_bits_pk_mask, make_raw_id, pdep_pk, pext_pk, BiNode,
    EntryMask, InsertInformation, LeafData, NodeId, NodeRef, PartialKey, SearchResult, DELTA_FLAG,
    FULL_ENTRY_MASK, INVALID_TEMP_ID, LEAF_FLAG, MAX_FANOUT, NODE_ID_SIZE,
};
pub use utils::{extract_bit, find_first_differing_bit};
