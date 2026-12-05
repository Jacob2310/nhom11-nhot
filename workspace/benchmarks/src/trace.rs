//! Trace data loading module
//!
//! Provides streaming trace data loading functionality, supporting large trace files.

use postcard::from_bytes;
use serde::Deserialize;
use std::path::Path;
use std::sync::mpsc::{sync_channel, Receiver};
use std::thread;
use std::time::Duration;

/// Trace task type
#[derive(Clone, Debug, Deserialize)]
pub enum ExperimentTask {
    Read([u8; 32]),
    Write([u8; 32], Vec<u8>),
}

/// Trace loading configuration
pub struct TraceConfig {
    pub trace_dir: String,
    pub group_size: usize,
    pub warmup_epochs: usize,
}

impl Default for TraceConfig {
    fn default() -> Self {
        Self {
            trace_dir: crate::DEFAULT_TRACE_DIR.to_string(),
            group_size: crate::DEFAULT_GROUP_SIZE,
            warmup_epochs: crate::DEFAULT_WARMUP_EPOCHS,
        }
    }
}

impl TraceConfig {
    pub fn new(trace_dir: &str, warmup_epochs: usize) -> Self {
        Self {
            trace_dir: trace_dir.to_string(),
            group_size: crate::DEFAULT_GROUP_SIZE,
            warmup_epochs,
        }
    }

    pub fn from_env() -> Self {
        let trace_dir =
            std::env::var("TRACE_DIR").unwrap_or_else(|_| crate::DEFAULT_TRACE_DIR.to_string());
        let warmup_epochs = std::env::var("WARMUP_EPOCHS")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(crate::DEFAULT_WARMUP_EPOCHS);

        Self::new(&trace_dir, warmup_epochs)
    }
}

/// Streaming trace data loader
///
/// Uses background thread to asynchronously load trace files, avoiding blocking the main thread.
pub struct TraceBlockLoader {
    receiver: Receiver<Vec<Vec<ExperimentTask>>>,
}

impl TraceBlockLoader {
    /// Create new TraceBlockLoader
    ///
    /// # Arguments
    /// * `trace_dir` - trace data directory path
    pub fn new(trace_dir: &str) -> Self {
        let trace_dir = trace_dir.to_string();
        let (sender, receiver) = sync_channel(1);

        thread::spawn(move || {
            let trace_path = Path::new(&trace_dir);
            let mut idx = 0usize;
            let mut next_file = trace_path.join(format!("real_trace.{}.data", idx));

            while next_file.exists() {
                if let Ok(loaded) = std::fs::read(&next_file) {
                    if let Ok(block_groups) = from_bytes::<Vec<Vec<ExperimentTask>>>(&loaded) {
                        if sender.send(block_groups).is_err() {
                            break; // Receiver dropped
                        }
                    }
                }
                idx += 1;
                next_file = trace_path.join(format!("real_trace.{}.data", idx));
            }
        });

        Self { receiver }
    }

    /// Get next batch of block groups
    ///
    /// Returns None indicating all data has been loaded or timeout
    pub fn next_batch(&mut self) -> Option<Vec<Vec<ExperimentTask>>> {
        self.receiver.recv_timeout(Duration::from_secs(300)).ok()
    }
}

/// Load keys from trace data (for warmup)
///
/// # Returns
/// * `Some(keys)` - Successfully loaded keys
/// * `None` - Loading failed
pub fn load_keys_from_trace(config: &TraceConfig) -> Option<Vec<[u8; 32]>> {
    use std::collections::HashSet;

    let mut loader = TraceBlockLoader::new(&config.trace_dir);
    let mut keys_set = HashSet::new();
    let mut keys = Vec::new();

    // Get first batch of data
    let all_blocks = loader.next_batch()?;

    // Process blocks
    let mut block_iter = all_blocks.into_iter().peekable();
    let mut epoch_count = 0;

    while block_iter.peek().is_some() && epoch_count < config.warmup_epochs {
        // Process group_size blocks per epoch
        for _ in 0..config.group_size {
            if let Some(block) = block_iter.next() {
                for task in block {
                    if let ExperimentTask::Write(key, _) = task {
                        if keys_set.insert(key) {
                            keys.push(key);
                        }
                    }
                }
            } else {
                break;
            }
        }
        epoch_count += 1;
    }

    if keys.is_empty() {
        None
    } else {
        Some(keys)
    }
}
