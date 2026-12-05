//! Real-trace data loading utilities
//!
//! Shared trace loading logic for MPT real-trace analysis.

use std::collections::VecDeque;
use std::path::Path;

use serde::{Deserialize, Serialize};

/// Experiment task - represents a single operation
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum ExperimentTask {
    Read([u8; 32]),
    Write([u8; 32], Vec<u8>),
}

/// Init tasks for warmup
pub type InitTasks = Vec<([u8; 32], Vec<u8>)>;

/// Load data from postcard file
pub fn read_from_file<T, S: AsRef<Path>>(path: S) -> T
where
    for<'a> T: Deserialize<'a>,
{
    let loaded = std::fs::read(path.as_ref()).unwrap();
    postcard::from_bytes(&loaded).unwrap()
}

/// Real-trace data loader
pub struct RealTraceLoader {
    path: String,
    group_size: usize,
    max_epoch: usize,
}

impl RealTraceLoader {
    pub fn new(path: &str, group_size: usize, max_epoch: usize) -> Self {
        Self {
            path: path.to_string(),
            group_size,
            max_epoch,
        }
    }

    /// Load warmup data
    pub fn load_warmup(&self) -> InitTasks {
        let init_path = Path::new(&self.path).join("real_trace.init");
        if init_path.exists() {
            read_from_file(&init_path)
        } else {
            vec![]
        }
    }

    /// Iterate grouped blocks, each group contains group_size blocks
    pub fn iter_grouped_blocks(&self) -> RealTraceBlockIterator {
        RealTraceBlockIterator::new(&self.path, self.group_size, self.max_epoch)
    }
}

/// Block iterator
pub struct RealTraceBlockIterator {
    path: String,
    group_size: usize,
    max_epoch: usize,
    current_file_idx: usize,
    current_blocks: VecDeque<Vec<ExperimentTask>>,
    epochs_yielded: usize,
}

impl RealTraceBlockIterator {
    fn new(path: &str, group_size: usize, max_epoch: usize) -> Self {
        Self {
            path: path.to_string(),
            group_size,
            max_epoch,
            current_file_idx: 0,
            current_blocks: VecDeque::new(),
            epochs_yielded: 0,
        }
    }

    fn load_next_file(&mut self) -> bool {
        let file_path = Path::new(&self.path)
            .join(format!("real_trace.{}.data", self.current_file_idx));

        if !file_path.exists() {
            return false;
        }

        let block_group: Vec<Vec<ExperimentTask>> = read_from_file(&file_path);
        self.current_blocks = block_group.into_iter().collect();
        self.current_file_idx += 1;
        true
    }
}

impl Iterator for RealTraceBlockIterator {
    type Item = Vec<ExperimentTask>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.epochs_yielded >= self.max_epoch {
            return None;
        }

        let mut grouped = Vec::with_capacity(100_000);

        for _ in 0..self.group_size {
            // If current blocks empty, try to load next file
            if self.current_blocks.is_empty() {
                if !self.load_next_file() {
                    break;
                }
            }

            if let Some(block) = self.current_blocks.pop_front() {
                grouped.extend(block);
            }
        }

        if grouped.is_empty() {
            return None;
        }

        self.epochs_yielded += 1;
        Some(grouped)
    }
}
