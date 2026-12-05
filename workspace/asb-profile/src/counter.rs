use super::profiler::Profiler;
use asb_options::Options;
use authdb::AuthDB;
use cfx_kvdb_rocksdb::{Database as RocksDBDatabase, StorageLayerStats};

use kvdb::IoStatsKind;
use lazy_static::lazy_static;
use num_format::{Locale, WriteFormatted};
#[cfg(any(target_os = "linux", target_os = "windows"))]
use simple_process_stats::ProcessStats;
use std::fs;
use std::fs::File;
use std::io::Write;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::runtime::Runtime;

lazy_static! {
    pub static ref RUNTIME: Mutex<Runtime> = Mutex::new(Runtime::new().unwrap());
}

pub struct Reporter<'a> {
    pub start_time: Instant,
    total_read_count: usize,
    total_write_count: usize,
    log_file: Option<File>,

    round_start_time: Instant,
    round_start_read_count: usize,
    round_start_write_count: usize,

    empty_reads: usize,

    opts: &'a Options,
    counter: Box<dyn CounterTrait>,

    // New fields for commit_only mode
    commit_only: bool,
    round_commit_time_ns: u64,

    // Storage layer write amplification tracking
    storage_wa_enabled: bool,
    cumulative_storage_stats: StorageLayerStats,
    rocksdb_database: Option<Arc<RocksDBDatabase>>,
}

impl<'a> Reporter<'a> {
    pub fn new(opts: &'a Options) -> Self {
        let log_file = if let Some(ref path) = opts.report_dir {
            let file = fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path.to_string() + "/timing.log")
                .unwrap();
            Some(file)
        } else {
            None
        };

        Reporter {
            start_time: Instant::now(),
            round_start_time: Instant::now(),
            log_file,
            opts,
            counter: Box::new(Counter::default()),
            empty_reads: 0,
            total_read_count: 0,
            total_write_count: 0,
            round_start_read_count: 0,
            round_start_write_count: 0,
            commit_only: opts.commit_only,
            round_commit_time_ns: 0,
            storage_wa_enabled: opts.storage_wa,
            cumulative_storage_stats: StorageLayerStats::default(),
            rocksdb_database: None,
        }
    }

    pub fn set_counter(&mut self, counter: Box<dyn CounterTrait>) {
        self.counter = counter;
    }

    /// Set RocksDB database reference for storage layer stats
    pub fn set_rocksdb_database(&mut self, db: Option<Arc<RocksDBDatabase>>) {
        self.rocksdb_database = db;
    }

    /// Reset storage layer stats (call after warmup to exclude warmup data)
    pub fn reset_storage_stats(&mut self) {
        if let Some(ref rocksdb) = self.rocksdb_database {
            rocksdb.reset_storage_layer_stats();
        }
        self.cumulative_storage_stats = StorageLayerStats::default();
    }

    pub fn start(&mut self) {
        self.start_time = Instant::now();
        self.round_start_time = Instant::now();
        self.counter.reset();
        self.round_commit_time_ns = 0;
        self.cumulative_storage_stats = StorageLayerStats::default();
    }

    pub fn notify_empty_read(&mut self) {
        self.empty_reads += 1;
    }

    #[cfg(any(target_os = "linux", target_os = "windows"))]
    pub async fn report_mem() {
        let process_stats = ProcessStats::get().await.unwrap();
        println!(
            "Memory {:>3.3} bytes",
            (process_stats.memory_usage_bytes as f64) / ((1 << 30) as f64)
        );
    }

    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    pub async fn report_mem() {}

    pub fn notify_epoch(
        &mut self,
        epoch: usize,
        read_count: usize,
        write_count: usize,
        commit_elapsed: Duration,
        db: &dyn AuthDB,
        opts: &Options,
    ) {
        fn c(n: u64) -> String {
            let mut ans = String::new();
            ans.write_formatted(&n, &Locale::en).unwrap();
            ans
        }

        self.total_read_count += read_count;
        self.total_write_count += write_count;
        self.round_commit_time_ns += commit_elapsed.as_nanos() as u64;

        if (epoch + 1) % self.opts.report_epoch != 0 {
            return;
        }

        let read_count = self.total_read_count - self.round_start_read_count;
        let write_count = self.total_write_count - self.round_start_write_count;

        let last = self.round_start_time.elapsed();

        if opts.stat_mem {
            RUNTIME.lock().unwrap().block_on(Self::report_mem());
        }

        // commit_only mode: output round time and throughput
        if self.commit_only {
            let round_time_ms = last.as_secs_f64() * 1000.0;
            let round_time_per_epoch_ms = round_time_ms / self.opts.report_epoch as f64;
            let write_throughput = if round_time_ms > 0.0 {
                write_count as f64 / (round_time_ms / 1000.0)  // ops/s
            } else {
                f64::INFINITY
            };

            let common = format!(
                "{:>6}: {:>7.3} s > {:>7} writes, round: {:>8.1} ms/epoch, write_tput: {:>9} ops/s >",
                epoch + 1,
                self.start_time.elapsed().as_secs_f64(),
                c(write_count as u64),
                round_time_per_epoch_ms,
                c(write_throughput as u64),
            );

            let (stdout, fileout) = {
                if let Some(backend) = db.backend() {
                    let stats = backend.io_stats(IoStatsKind::SincePrevious);
                    let app_wa = stats.writes as f64 / (write_count as f64);

                    // Storage layer WA (RocksDB only, when --storage-wa enabled)
                    let storage_wa_str = if self.storage_wa_enabled {
                        if let Some(ref rocksdb) = self.rocksdb_database {
                            if rocksdb.statistics_enabled() {
                                let epoch_stats = rocksdb.get_and_reset_storage_layer_stats();
                                self.cumulative_storage_stats.accumulate(&epoch_stats);

                                let epoch_wa = epoch_stats.write_amplification();
                                let cumul_wa = self.cumulative_storage_stats.write_amplification();
                                let wal_mb = self.cumulative_storage_stats.wal_file_bytes as f64 / (1024.0 * 1024.0);

                                format!("Storage WA {:>6.3} (cumul {:>6.3}) | WAL {:>6.1}MB > ",
                                        epoch_wa, cumul_wa, wal_mb)
                            } else {
                                String::new()
                            }
                        } else {
                            String::new()
                        }
                    } else {
                        String::new()
                    };

                    (
                        format!("App WA {:>6.3} > {}", app_wa, storage_wa_str),
                        format!("{:.3},{:.1},{}", app_wa, round_time_per_epoch_ms, write_throughput as u64),
                    )
                } else {
                    (
                        "".into(),
                        format!("{:.1},{}", round_time_per_epoch_ms, write_throughput as u64),
                    )
                }
            };
            let customized = self.counter.report();
            println!("{} {} {}", common, stdout, customized);

            if let Some(file) = &mut self.log_file {
                let _ = writeln!(
                    file,
                    "{},{},{}",
                    self.opts.settings(),
                    (epoch + 1) / self.opts.report_epoch,
                    fileout
                );
            }
        } else {
            // Original mode
            let avg_time = last.as_secs_f64() / (read_count + write_count) as f64;

            let common = format!(
                "{:>6?}: {:>7.3?} s > {:>7} ops, {:>7.3?} us/op, {:>5} empty reads >",
                epoch + 1,
                self.start_time.elapsed().as_secs_f64(),
                c((1f64 / avg_time) as u64),
                avg_time * 1e6,
                self.empty_reads,
            );

            let (stdout, fileout) = {
                if let Some(backend) = db.backend() {
                    let stats = backend.io_stats(IoStatsKind::SincePrevious);
                    let ra = stats.reads as f64 / (read_count as f64);
                    let wa = stats.writes as f64 / (write_count as f64);
                    (
                        format!("Read amp {:>6.3}, Write amp {:>6.3} > ", ra, wa),
                        format!("{},{}", ra, wa),
                    )
                } else {
                    ("".into(), "".into())
                }
            };
            let customized = self.counter.report();
            println!("{} {} {}", common, stdout, customized);

            if let Some(file) = &mut self.log_file {
                let _ = writeln!(
                    file,
                    "{},{},{:.3?},{}",
                    self.opts.settings(),
                    (epoch + 1) / self.opts.report_epoch,
                    avg_time * 1e6,
                    fileout
                );
            }
        }

        self.empty_reads = 0;
        self.round_start_time = Instant::now();
        self.round_start_read_count = self.total_read_count;
        self.round_start_write_count = self.total_write_count;
        self.round_commit_time_ns = 0;
    }

    pub fn collect_profiling(&self, profiler: Profiler) {
        if self.opts.report_dir.is_none() {
            return;
        }

        let profile_prefix = self.opts.report_dir.as_ref().unwrap().clone()
            + "/"
            + &str::replace(&self.opts.settings(), ",", "_");
        profiler.report_to_file(&profile_prefix)
    }
}

pub trait CounterTrait {
    fn reset(&mut self) {}
    fn report(&mut self) -> String {
        "".to_string()
    }
}

#[derive(Default)]
pub struct Counter;

impl CounterTrait for Counter {}
