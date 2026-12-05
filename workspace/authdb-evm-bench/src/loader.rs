//! MainnetBinLoader: read 4-way bincode artefacts (header, txs, raw_txs, state
//! snapshot) per block from the mainnet-exporter dataset on disk.

use crate::types::{BlockBin, BlockHeaderBin, CacheSnapshotOnDisk, RawTxsBin};
use std::path::{Path, PathBuf};

pub struct BlockData {
    pub header: BlockHeaderBin,
    pub txs: BlockBin,
    pub raw_txs: RawTxsBin,
    pub snapshot: CacheSnapshotOnDisk,
}

pub struct MainnetBinLoader {
    bench_dir: PathBuf,
}

#[derive(Debug, thiserror::Error)]
pub enum LoaderError {
    #[error("io error {0}: {1}")]
    Io(PathBuf, std::io::Error),
    #[error("bincode error {0}: {1}")]
    Bincode(PathBuf, bincode::Error),
}

impl MainnetBinLoader {
    pub fn new(bench_dir: impl Into<PathBuf>) -> Self {
        Self { bench_dir: bench_dir.into() }
    }

    pub fn load_block(&self, block_n: u64) -> Result<BlockData, LoaderError> {
        let header = self.read_bin::<BlockHeaderBin>("headers", block_n)?;
        let txs = self.read_bin::<BlockBin>("txs", block_n)?;
        let raw_txs = self.read_bin::<RawTxsBin>("raw_txs", block_n)?;
        let snapshot = self.read_bin::<CacheSnapshotOnDisk>("states", block_n)?;
        Ok(BlockData { header, txs, raw_txs, snapshot })
    }

    fn read_bin<T: serde::de::DeserializeOwned>(
        &self,
        subdir: &str,
        block_n: u64,
    ) -> Result<T, LoaderError> {
        let p = self.bench_dir.join(subdir).join(format!("{block_n}.bin"));
        let bytes = std::fs::read(&p).map_err(|e| LoaderError::Io(p.clone(), e))?;
        bincode::deserialize(&bytes).map_err(|e| LoaderError::Bincode(p, e))
    }

    pub fn verify_files_exist(&self, block_n: u64) -> Result<(), LoaderError> {
        for subdir in ["states", "txs", "headers", "raw_txs"] {
            let p = self.bench_dir.join(subdir).join(format!("{block_n}.bin"));
            if !p.exists() {
                return Err(LoaderError::Io(
                    p.clone(),
                    std::io::Error::new(std::io::ErrorKind::NotFound, "not found"),
                ));
            }
        }
        Ok(())
    }

    pub fn bench_dir(&self) -> &Path {
        &self.bench_dir
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore]
    fn loads_real_block_13000000() {
        let bd = std::env::var("AUTHDB_BENCH_DIR")
            .unwrap_or_else(|_| "/home/ubuntu/sipeng/bench_mainnet_13m_data".into());
        let loader = MainnetBinLoader::new(&bd);
        let blk = loader.load_block(13000000).unwrap();
        assert_eq!(blk.header.block_number, 13000000);
        assert_eq!(blk.txs.block_number, 13000000);
        assert_eq!(blk.raw_txs.block_number, 13000000);
        assert_eq!(blk.snapshot.block_number, 13000000);
        assert!(blk.snapshot.has_state_clear);
        assert_eq!(
            blk.txs.txs.len(),
            blk.raw_txs.enveloped.len(),
            "tx count must match between BlockBin and RawTxsBin"
        );
    }

    #[test]
    fn verify_files_missing_returns_error() {
        let loader = MainnetBinLoader::new("/nonexistent_bench_dir");
        assert!(loader.verify_files_exist(13000000).is_err());
    }
}
