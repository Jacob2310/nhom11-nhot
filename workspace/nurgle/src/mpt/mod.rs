//! MPT (Merkle Patricia Trie) Nurgle analysis
//!
//! Vulnerability analysis for Merkle Patricia Tries.

pub mod analysis;
pub mod decoder;
pub mod dynamic_attack;
pub mod experiment;
pub mod real_trace;
pub mod traverser;
pub mod wrapper;

pub use analysis::{NurgleAnalysisResult, VulnerableNode, COST_THRESHOLD};
pub use decoder::{MPTNode, ChildRef, decode_node, decode_hp_path};
pub use dynamic_attack::{
    MptAttackTarget, MptAttackType, MptDepthCollector, MptNodeType, MptPathNode,
    construct_attack_key, get_nibble, set_nibble,
};
pub use experiment::{
    MptDepthSnapshot, MptEpochStats, MptExperimentConfig, MptExperimentResult,
    MptRealTraceExperimentConfig,
    run_mpt_experiment, run_mpt_real_trace_experiment,
};
pub use real_trace::run_mpt_real_trace;
pub use traverser::MptTraverser;
pub use wrapper::{MptCheckpoint, MptExperimentWrapper};
