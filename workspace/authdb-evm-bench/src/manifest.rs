use serde::Deserialize;
use std::path::Path;

pub const EXPECTED_SCHEMA: u32 = 1;
pub const EXPECTED_CHAIN_ID: u64 = 1;  // ETH mainnet

#[derive(Debug, Clone, Deserialize)]
pub struct Manifest {
    pub schema_version: u32,
    pub chain_id: u64,
    pub start_block: u64,
    pub end_block: u64,
    pub last_completed: u64,
    pub extractor_git_commit: String,
    pub generated_at: String,
}

#[derive(Debug, thiserror::Error)]
pub enum ManifestError {
    #[error("manifest.json not found at {0}")]
    NotFound(String),
    #[error("manifest.json parse error: {0}")]
    Parse(#[from] serde_json::Error),
    #[error("schema_version mismatch: got {got}, expected {expected} — rerun mainnet-exporter")]
    SchemaMismatch { got: u32, expected: u32 },
    #[error("chain_id mismatch: got {got}, expected {expected}")]
    ChainIdMismatch { got: u64, expected: u64 },
}

pub fn load(bench_dir: &Path) -> Result<Manifest, ManifestError> {
    let path = bench_dir.join("manifest.json");
    let bytes = std::fs::read(&path)
        .map_err(|_| ManifestError::NotFound(path.display().to_string()))?;
    let m: Manifest = serde_json::from_slice(&bytes)?;
    if m.schema_version != EXPECTED_SCHEMA {
        return Err(ManifestError::SchemaMismatch {
            got: m.schema_version,
            expected: EXPECTED_SCHEMA,
        });
    }
    if m.chain_id != EXPECTED_CHAIN_ID {
        return Err(ManifestError::ChainIdMismatch {
            got: m.chain_id,
            expected: EXPECTED_CHAIN_ID,
        });
    }
    Ok(m)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempdir::TempDir;

    fn write_manifest(dir: &Path, body: &str) {
        std::fs::write(dir.join("manifest.json"), body).unwrap();
    }

    #[test]
    fn accepts_valid_manifest() {
        let td = TempDir::new("mf").unwrap();
        write_manifest(td.path(), r#"{
            "schema_version": 1, "chain_id": 1,
            "start_block": 13000000, "end_block": 13009999,
            "last_completed": 13009999,
            "extractor_git_commit": "a0ee262",
            "generated_at": "2026-04-21T10:00:00Z"
        }"#);
        let m = load(td.path()).unwrap();
        assert_eq!(m.schema_version, 1);
    }

    #[test]
    fn rejects_schema_version_2() {
        let td = TempDir::new("mf").unwrap();
        write_manifest(td.path(), r#"{
            "schema_version": 2, "chain_id": 1,
            "start_block": 0, "end_block": 0, "last_completed": 0,
            "extractor_git_commit": "", "generated_at": ""
        }"#);
        let err = load(td.path()).unwrap_err();
        assert!(matches!(err, ManifestError::SchemaMismatch { got: 2, expected: 1 }));
    }

    #[test]
    fn rejects_wrong_chain_id() {
        let td = TempDir::new("mf").unwrap();
        write_manifest(td.path(), r#"{
            "schema_version": 1, "chain_id": 10,
            "start_block": 0, "end_block": 0, "last_completed": 0,
            "extractor_git_commit": "", "generated_at": ""
        }"#);
        let err = load(td.path()).unwrap_err();
        assert!(matches!(err, ManifestError::ChainIdMismatch { got: 10, expected: 1 }));
    }

    #[test]
    fn rejects_missing_file() {
        let td = TempDir::new("mf").unwrap();
        let err = load(td.path()).unwrap_err();
        assert!(matches!(err, ManifestError::NotFound(_)));
    }
}
