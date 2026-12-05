use crate::types::B256;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;

/// Magic u64 at offset 0 of a v2 `block_meta_aux.bin`. Lets us cleanly
/// reject older v1 files (which started with the bincode length of a plain
/// `Vec<(u64, BlockMetaAuxV1)>`) and guide the user to regenerate. Value
/// chosen so it is far larger than any plausible Vec length, preventing a
/// collision when we mistake a v1 file for v2.
pub const AUX_MAGIC_V2: u64 = 0x4255_4D41_0000_0002; // "BUMA" + v2

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UncleInfo {
    /// The uncle header's miner address.
    pub miner: [u8; 20],
    /// Depth = canonical_block_n - uncle_block_n. Valid range 1..=6 per
    /// Ethereum consensus; depth 0 or >6 rejected by the fetcher.
    pub depth: u8,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlockMetaAux {
    pub hash: B256,
    pub gas_used: u64,
    /// Uncles included in this canonical block. Empty for blocks that
    /// referenced no uncles. Pre-Merge blocks only — the Paris fork
    /// eliminated uncles, so 13M-range data always has `Vec::new()` or
    /// a short list.
    pub uncles: Vec<UncleInfo>,
}

/// File-level envelope that carries the magic and the entry list. Bincode
/// serialization of this struct produces a self-describing file.
#[derive(Serialize, Deserialize)]
struct BlockMetaAuxFile {
    magic: u64,
    entries: Vec<(u64, BlockMetaAux)>,
}

#[derive(Debug)]
pub struct BlockMetaAuxIndex {
    by_block: HashMap<u64, BlockMetaAux>,
    min_block: u64,
    max_block: u64,
}

#[derive(Debug, thiserror::Error)]
pub enum AuxError {
    #[error("{0}")]
    Io(String),
    #[error("{0}")]
    Bincode(#[from] bincode::Error),
    #[error("block_meta_aux.bin has legacy or corrupt header (magic 0x{found:016x}, expected 0x{expected:016x}) — regenerate with `cargo run --release --features aux -p authdb-evm-bench --bin block-meta-aux -- ...`")]
    VersionMismatch { found: u64, expected: u64 },
    #[error("block_meta_aux range mismatch: need [{need_min}..={need_max}], have [{have_min}..={have_max}] — rerun block-meta-aux")]
    RangeMismatch { need_min: u64, need_max: u64, have_min: u64, have_max: u64 },
    #[error("block_meta_aux interior gap: missing block {missing} in [{need_min}..={need_max}] — rerun block-meta-aux")]
    InteriorGap { need_min: u64, need_max: u64, missing: u64 },
}

impl BlockMetaAuxIndex {
    pub fn load(path: &Path) -> Result<Self, AuxError> {
        let bytes = std::fs::read(path).map_err(|e| AuxError::Io(format!("{}: {e}", path.display())))?;
        let file: BlockMetaAuxFile = bincode::deserialize(&bytes).map_err(|e| {
            // A v1 file deserialized as BlockMetaAuxFile likely errors out;
            // surface a friendlier VersionMismatch when we can peek enough
            // bytes to know it was v1-shaped.
            if bytes.len() >= 8 {
                let mut m = [0u8; 8];
                m.copy_from_slice(&bytes[..8]);
                let found = u64::from_le_bytes(m);
                AuxError::VersionMismatch { found, expected: AUX_MAGIC_V2 }
            } else {
                AuxError::Bincode(e)
            }
        })?;
        if file.magic != AUX_MAGIC_V2 {
            return Err(AuxError::VersionMismatch { found: file.magic, expected: AUX_MAGIC_V2 });
        }
        let mut by_block = HashMap::with_capacity(file.entries.len());
        let mut min_block = u64::MAX;
        let mut max_block = 0u64;
        for (n, aux) in file.entries {
            min_block = min_block.min(n);
            max_block = max_block.max(n);
            by_block.insert(n, aux);
        }
        Ok(Self { by_block, min_block, max_block })
    }

    pub fn verify_covers(&self, need_min: u64, need_max: u64) -> Result<(), AuxError> {
        if self.min_block > need_min || self.max_block < need_max {
            return Err(AuxError::RangeMismatch {
                need_min, need_max,
                have_min: self.min_block, have_max: self.max_block,
            });
        }
        for n in need_min..=need_max {
            if !self.by_block.contains_key(&n) {
                return Err(AuxError::InteriorGap { need_min, need_max, missing: n });
            }
        }
        Ok(())
    }

    pub fn get_hash(&self, block_n: u64) -> Option<&B256> {
        self.by_block.get(&block_n).map(|a| &a.hash)
    }

    pub fn get_gas_used(&self, block_n: u64) -> Option<u64> {
        self.by_block.get(&block_n).map(|a| a.gas_used)
    }

    pub fn get_uncles(&self, block_n: u64) -> Option<&[UncleInfo]> {
        self.by_block.get(&block_n).map(|a| a.uncles.as_slice())
    }

    pub fn len(&self) -> usize { self.by_block.len() }
}

/// Serialize a v2 file envelope. Callers pass the sorted entry list.
pub fn serialize_file(entries: &[(u64, BlockMetaAux)]) -> Result<Vec<u8>, bincode::Error> {
    let file = BlockMetaAuxFile { magic: AUX_MAGIC_V2, entries: entries.to_vec() };
    bincode::serialize(&file)
}

/// Deserialize a v2 file envelope back into the entry list. Used by the aux
/// fetcher to resume from a partial file.
pub fn deserialize_file(bytes: &[u8]) -> Result<Vec<(u64, BlockMetaAux)>, AuxError> {
    let file: BlockMetaAuxFile = bincode::deserialize(bytes)?;
    if file.magic != AUX_MAGIC_V2 {
        return Err(AuxError::VersionMismatch { found: file.magic, expected: AUX_MAGIC_V2 });
    }
    Ok(file.entries)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempdir::TempDir;

    fn aux(n: u8) -> BlockMetaAux {
        BlockMetaAux { hash: [n; 32], gas_used: n as u64, uncles: Vec::new() }
    }

    fn write_aux(td: &TempDir, entries: Vec<(u64, BlockMetaAux)>) -> std::path::PathBuf {
        let p = td.path().join("block_meta_aux.bin");
        std::fs::write(&p, serialize_file(&entries).unwrap()).unwrap();
        p
    }

    #[test]
    fn load_and_get() {
        let td = TempDir::new("bma").unwrap();
        let p = write_aux(&td, vec![
            (10, aux(1)),
            (11, BlockMetaAux { hash: [2u8; 32], gas_used: 42000, uncles: vec![
                UncleInfo { miner: [0xAB; 20], depth: 1 },
            ] }),
        ]);
        let idx = BlockMetaAuxIndex::load(&p).unwrap();
        assert_eq!(idx.len(), 2);
        assert_eq!(idx.get_hash(10), Some(&[1u8; 32]));
        assert_eq!(idx.get_gas_used(11), Some(42000));
        assert_eq!(idx.get_uncles(10), Some(&[] as &[UncleInfo]));
        let u = idx.get_uncles(11).unwrap();
        assert_eq!(u.len(), 1);
        assert_eq!(u[0].miner, [0xAB; 20]);
        assert_eq!(u[0].depth, 1);
        assert_eq!(idx.get_hash(12), None);
    }

    #[test]
    fn verify_covers_range() {
        let td = TempDir::new("bma").unwrap();
        let entries: Vec<(u64, BlockMetaAux)> = (10u64..=20)
            .map(|n| (n, BlockMetaAux { hash: [n as u8; 32], gas_used: n, uncles: Vec::new() }))
            .collect();
        let p = write_aux(&td, entries);
        let idx = BlockMetaAuxIndex::load(&p).unwrap();
        idx.verify_covers(10, 20).unwrap();
        idx.verify_covers(15, 18).unwrap();
        assert!(idx.verify_covers(9, 20).is_err());
        assert!(idx.verify_covers(10, 21).is_err());
    }

    #[test]
    fn load_missing_file_errors() {
        assert!(BlockMetaAuxIndex::load(Path::new("/nonexistent/block_meta_aux.bin")).is_err());
    }

    #[test]
    fn verify_covers_rejects_interior_gap() {
        let td = TempDir::new("bma").unwrap();
        let p = write_aux(&td, vec![(10, aux(1)), (12, aux(3))]);
        let idx = BlockMetaAuxIndex::load(&p).unwrap();
        let err = idx.verify_covers(10, 12).expect_err("interior gap must fail");
        match err {
            AuxError::InteriorGap { need_min, need_max, missing } => {
                assert_eq!(need_min, 10);
                assert_eq!(need_max, 12);
                assert_eq!(missing, 11);
            }
            other => panic!("expected InteriorGap, got {other:?}"),
        }
    }

    #[test]
    fn rejects_v1_file_shape() {
        // V1 files were bincode-serialized `Vec<(u64, BlockMetaAuxV1)>` with
        // BlockMetaAuxV1 = (hash, gas_used). The leading 8 bytes are the Vec
        // length (LE). Any Vec length u64 less than AUX_MAGIC_V2 (~7e18) — i.e.
        // any realistic length — will look like a tiny magic and trip the
        // VersionMismatch arm. Test with an empty Vec = length 0.
        let td = TempDir::new("bma").unwrap();
        let p = td.path().join("block_meta_aux.bin");
        // V1 shape, length 0: just 8 bytes of zeros.
        std::fs::write(&p, [0u8; 8]).unwrap();
        let err = BlockMetaAuxIndex::load(&p).expect_err("v1-shaped file must fail");
        match err {
            AuxError::VersionMismatch { found, expected } => {
                assert_eq!(found, 0);
                assert_eq!(expected, AUX_MAGIC_V2);
            }
            other => panic!("expected VersionMismatch, got {other:?}"),
        }
    }

    #[test]
    fn roundtrip_via_serialize_deserialize() {
        let entries = vec![
            (10u64, aux(1)),
            (11u64, BlockMetaAux { hash: [2u8; 32], gas_used: 42, uncles: vec![
                UncleInfo { miner: [0xCD; 20], depth: 2 },
                UncleInfo { miner: [0xEF; 20], depth: 4 },
            ] }),
        ];
        let bytes = serialize_file(&entries).unwrap();
        let round = deserialize_file(&bytes).unwrap();
        assert_eq!(round, entries);
    }
}
