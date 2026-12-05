use crate::metrics::{Aggregate, Row};
use std::fs::{File, OpenOptions};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

#[derive(Debug, thiserror::Error)]
pub enum ReporterError {
    #[error("io {path}: {source}")]
    Io { path: PathBuf, source: std::io::Error },
    #[error("json {0}")]
    Json(#[from] serde_json::Error),
}

pub struct CsvReporter {
    path: PathBuf,
    writer: BufWriter<File>,
}

const CSV_HEADER: &str =
    "block_n,tx_count,warmup_ms,exec_ms,commit_ms,gas_used,mainnet_gas_used,tx_failures,gets,sets,kvdb_reads,kvdb_writes";

impl CsvReporter {
    pub fn create(path: impl Into<PathBuf>) -> Result<Self, ReporterError> {
        let path = path.into();
        let f = OpenOptions::new().create(true).write(true).truncate(true).open(&path)
            .map_err(|source| ReporterError::Io { path: path.clone(), source })?;
        let mut w = BufWriter::new(f);
        writeln!(w, "{CSV_HEADER}").map_err(|source| ReporterError::Io { path: path.clone(), source })?;
        w.flush().map_err(|source| ReporterError::Io { path: path.clone(), source })?;
        Ok(Self { path, writer: w })
    }

    pub fn write_row(&mut self, row: &Row) -> Result<(), ReporterError> {
        writeln!(self.writer,
            "{},{},{:.3},{:.3},{:.3},{},{},{},{},{},{},{}",
            row.block_n, row.tx_count, row.warmup_ms, row.exec_ms, row.commit_ms,
            row.gas_used, row.mainnet_gas_used, row.tx_failures,
            row.gets, row.sets, row.kvdb_reads, row.kvdb_writes,
        ).map_err(|source| ReporterError::Io { path: self.path.clone(), source })?;
        self.writer.flush().map_err(|source| ReporterError::Io { path: self.path.clone(), source })?;
        Ok(())
    }
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct Summary<'a> {
    pub run: RunMetadata<'a>,
    pub aggregate: Aggregate,
    pub hot_specific: Option<HotSpecific>,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct RunMetadata<'a> {
    pub backend: &'a str,
    pub hash_algo: &'a str,
    pub start_block: u64,
    pub end_block: u64,
    pub duration_s: f64,
    pub git_commit: &'a str,
    pub dataset: DatasetMeta<'a>,
    pub host: HostMeta,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct DatasetMeta<'a> {
    pub schema_version: u32,
    pub extractor_git_commit: &'a str,
    pub chain_id: u64,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct HostMeta {
    pub cpu_model: String,
    pub ram_gb: u64,
    pub kernel: String,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct HotSpecific {
    pub tree_height: Option<u32>,
}

pub fn write_summary(path: &Path, summary: &Summary) -> Result<(), ReporterError> {
    let json = serde_json::to_vec_pretty(summary)?;
    std::fs::write(path, json).map_err(|source| ReporterError::Io { path: path.to_path_buf(), source })?;
    Ok(())
}

pub fn read_host_meta() -> HostMeta {
    let cpu_model = std::fs::read_to_string("/proc/cpuinfo").ok()
        .and_then(|s| s.lines().find(|l| l.starts_with("model name")).map(|l| l.to_string()))
        .unwrap_or_else(|| "unknown".into());
    let kernel = std::fs::read_to_string("/proc/version").unwrap_or_else(|_| "unknown".into());
    let ram_gb = std::fs::read_to_string("/proc/meminfo").ok()
        .and_then(|s| s.lines().find(|l| l.starts_with("MemTotal:")).and_then(|l| {
            l.split_whitespace().nth(1).and_then(|x| x.parse::<u64>().ok()).map(|kb| kb / 1024 / 1024)
        }))
        .unwrap_or(0);
    HostMeta { cpu_model, ram_gb, kernel }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metrics::{Metrics, Row};
    use tempdir::TempDir;

    fn sample_row(n: u64) -> Row {
        Row {
            block_n: n, tx_count: 10,
            warmup_ms: 1.5, exec_ms: 50.25, commit_ms: 12.125,
            gas_used: 1_000_000, mainnet_gas_used: 1_000_000, tx_failures: 0,
            gets: 100, sets: 10, kvdb_reads: 200, kvdb_writes: 20,
        }
    }

    #[test]
    fn csv_writes_header_and_row() {
        let td = TempDir::new("rep").unwrap();
        let p = td.path().join("r.csv");
        let mut rep = CsvReporter::create(&p).unwrap();
        rep.write_row(&sample_row(1)).unwrap();
        rep.write_row(&sample_row(2)).unwrap();
        drop(rep);
        let content = std::fs::read_to_string(&p).unwrap();
        assert!(content.starts_with(CSV_HEADER));
        assert_eq!(content.lines().count(), 3);  // header + 2 rows
        assert!(content.contains("50.250"));  // exec_ms formatted to 3 decimals
    }

    #[test]
    fn summary_writes_valid_json() {
        let td = TempDir::new("rep").unwrap();
        let p = td.path().join("s.json");
        let mut m = Metrics::new();
        m.push(sample_row(1));
        let summary = Summary {
            run: RunMetadata {
                backend: "HOT", hash_algo: "blake3",
                start_block: 1, end_block: 1, duration_s: 0.5,
                git_commit: "abc",
                dataset: DatasetMeta { schema_version: 1, extractor_git_commit: "a0ee262", chain_id: 1 },
                host: HostMeta { cpu_model: "x".into(), ram_gb: 32, kernel: "linux".into() },
            },
            aggregate: Aggregate::compute(&m),
            hot_specific: Some(HotSpecific { tree_height: Some(5) }),
        };
        write_summary(&p, &summary).unwrap();
        let parsed: serde_json::Value = serde_json::from_slice(&std::fs::read(&p).unwrap()).unwrap();
        assert_eq!(parsed["run"]["backend"], "HOT");
        assert_eq!(parsed["aggregate"]["total_tx"], 10);
    }
}
