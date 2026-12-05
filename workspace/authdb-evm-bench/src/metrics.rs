use std::time::Duration;

#[derive(Debug, Clone, serde::Serialize)]
pub struct Row {
    pub block_n: u64,
    pub tx_count: u32,
    pub warmup_ms: f64,
    pub exec_ms: f64,
    pub commit_ms: f64,
    pub gas_used: u64,
    pub mainnet_gas_used: u64,
    pub tx_failures: u32,
    /// AuthDB-level read count for this block. When the cache path is in use,
    /// this is the number of reads that fell through to AuthDB (cache misses).
    /// Under the no-cache path this equals every revm read.
    pub gets: u64,
    /// AuthDB-level write count for this block (always flushed via
    /// `flush_account_to_authdb`). Zero only if nothing was committed.
    pub sets: u64,
    pub kvdb_reads: u64,
    pub kvdb_writes: u64,
}

pub struct Metrics {
    pub rows: Vec<Row>,
}

impl Metrics {
    pub fn new() -> Self { Self { rows: Vec::new() } }
    pub fn push(&mut self, row: Row) { self.rows.push(row); }
    pub fn len(&self) -> usize { self.rows.len() }
    pub fn is_empty(&self) -> bool { self.rows.is_empty() }
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct Aggregate {
    pub total_tx: u64,
    pub total_gas: u64,
    pub total_gets: u64,
    pub total_sets: u64,
    pub total_kvdb_reads: u64,
    pub total_kvdb_writes: u64,
    pub mean_exec_ms: f64,
    pub p50_exec_ms: f64,
    pub p90_exec_ms: f64,
    pub p99_exec_ms: f64,
    pub mean_commit_ms: f64,
    pub p50_commit_ms: f64,
    pub p90_commit_ms: f64,
    pub p99_commit_ms: f64,
    pub mgas_per_sec: f64,
    pub read_amplification: f64,
    pub write_amplification: f64,
}

impl Aggregate {
    pub fn compute(metrics: &Metrics) -> Self {
        let rows = &metrics.rows;
        let total_tx: u64 = rows.iter().map(|r| r.tx_count as u64).sum();
        let total_gas: u64 = rows.iter().map(|r| r.gas_used).sum();
        let total_gets: u64 = rows.iter().map(|r| r.gets).sum();
        let total_sets: u64 = rows.iter().map(|r| r.sets).sum();
        let total_kvdb_reads: u64 = rows.iter().map(|r| r.kvdb_reads).sum();
        let total_kvdb_writes: u64 = rows.iter().map(|r| r.kvdb_writes).sum();
        let total_exec_ms: f64 = rows.iter().map(|r| r.exec_ms).sum();

        let mean_exec_ms = if rows.is_empty() { 0.0 } else { total_exec_ms / rows.len() as f64 };
        let mean_commit_ms = if rows.is_empty() { 0.0 } else {
            rows.iter().map(|r| r.commit_ms).sum::<f64>() / rows.len() as f64
        };

        let (p50_exec, p90_exec, p99_exec) = percentiles(&rows.iter().map(|r| r.exec_ms).collect::<Vec<_>>());
        let (p50_commit, p90_commit, p99_commit) = percentiles(&rows.iter().map(|r| r.commit_ms).collect::<Vec<_>>());

        let mgas_per_sec = if total_exec_ms > 0.0 { (total_gas as f64 / 1e6) / (total_exec_ms / 1000.0) } else { 0.0 };
        let read_amp = if total_gets > 0 { total_kvdb_reads as f64 / total_gets as f64 } else { 0.0 };
        let write_amp = if total_sets > 0 { total_kvdb_writes as f64 / total_sets as f64 } else { 0.0 };

        Self {
            total_tx, total_gas, total_gets, total_sets,
            total_kvdb_reads, total_kvdb_writes,
            mean_exec_ms, p50_exec_ms: p50_exec, p90_exec_ms: p90_exec, p99_exec_ms: p99_exec,
            mean_commit_ms, p50_commit_ms: p50_commit, p90_commit_ms: p90_commit, p99_commit_ms: p99_commit,
            mgas_per_sec, read_amplification: read_amp, write_amplification: write_amp,
        }
    }
}

fn percentiles(values: &[f64]) -> (f64, f64, f64) {
    if values.is_empty() { return (0.0, 0.0, 0.0); }
    let mut sorted: Vec<f64> = values.to_vec();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let p = |q: f64| -> f64 {
        let idx = ((sorted.len() as f64 - 1.0) * q).floor() as usize;
        sorted[idx.min(sorted.len() - 1)]
    };
    (p(0.50), p(0.90), p(0.99))
}

pub fn duration_ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk(exec: f64, commit: f64, gas: u64, gets: u64, sets: u64, kr: u64, kw: u64) -> Row {
        Row {
            block_n: 0, tx_count: 1,
            warmup_ms: 0.0, exec_ms: exec, commit_ms: commit,
            gas_used: gas, mainnet_gas_used: gas, tx_failures: 0,
            gets, sets, kvdb_reads: kr, kvdb_writes: kw,
        }
    }

    #[test]
    fn aggregate_empty_metrics() {
        let agg = Aggregate::compute(&Metrics::new());
        assert_eq!(agg.total_gas, 0);
        assert_eq!(agg.mean_exec_ms, 0.0);
    }

    #[test]
    fn aggregate_single_row() {
        let mut m = Metrics::new();
        m.push(mk(50.0, 10.0, 1_000_000, 100, 10, 200, 20));
        let agg = Aggregate::compute(&m);
        assert_eq!(agg.mean_exec_ms, 50.0);
        assert_eq!(agg.p50_exec_ms, 50.0);
        assert_eq!(agg.total_gas, 1_000_000);
        assert_eq!(agg.mgas_per_sec, 20.0);  // 1 Mgas / 0.05 s
        assert_eq!(agg.read_amplification, 2.0);
        assert_eq!(agg.write_amplification, 2.0);
    }

    #[test]
    fn percentiles_simple() {
        let v: Vec<f64> = (1..=100).map(|i| i as f64).collect();
        let (p50, p90, p99) = percentiles(&v);
        assert_eq!(p50, 50.0);
        assert_eq!(p90, 90.0);
        assert_eq!(p99, 99.0);
    }

    #[test]
    fn duration_ms_converts_correctly() {
        assert_eq!(duration_ms(Duration::from_millis(123)), 123.0);
        assert!((duration_ms(Duration::from_micros(1500)) - 1.5).abs() < 1e-9);
    }
}
