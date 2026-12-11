use pprof::{protos::Message, ProfilerGuard, Report};
use std::collections::HashMap;
use std::fs::File;
use std::io::Write;

#[derive(Debug, Clone, Default)]
pub struct CommitProfileBreakdown {
    pub total_samples: u64,
    pub commit_samples: u64,
    pub clone_move_samples: u64,
    pub lru_samples: u64,
    pub search_samples: u64,
    pub hash_samples: u64,
    pub rocksdb_samples: u64,
    pub other_samples: u64,
}

pub struct Profiler {
    inner: Option<ProfilerGuard<'static>>,
    frequency: i32,
    reports: Vec<Report>,
}

impl Profiler {
    pub fn new(frequency: i32) -> Self {
        if frequency > 0 {
            Self {
                inner: Some(pprof::ProfilerGuard::new(frequency).unwrap()),
                frequency,
                reports: Vec::new(),
            }
        } else {
            Self {
                inner: None,
                frequency,
                reports: Vec::new(),
            }
        }
    }

    pub fn tick(&mut self) {
        if self.frequency <= 0 {
            return;
        }
        let profiler = std::mem::take(&mut self.inner).unwrap();
        let report = profiler.report().build().unwrap();
        self.reports.push(report);
        std::mem::drop(profiler);
        self.inner = Some(pprof::ProfilerGuard::new(self.frequency).unwrap())
    }

    pub fn report_to_file(self, prefix: &str) {
        if self.frequency <= 0 {
            return;
        }
        print!("Writing profiles... ");

        for (index, report) in self.reports.into_iter().enumerate() {
            let path = format!("{}_{:02}.pb", prefix, index);
            let mut file = File::create(path).unwrap();
            let profile = report.pprof().unwrap();

            let mut content = Vec::new();
            profile.encode(&mut content).unwrap();
            file.write_all(&content).unwrap();
        }
        println!("Done");
    }
}

pub fn profile_commit_closure<F: FnOnce()>(
    frequency: i32,
    pb_out: Option<&std::path::Path>,
    f: F,
) -> CommitProfileBreakdown {
    let guard = pprof::ProfilerGuard::new(frequency).expect("pprof ProfilerGuard");
    f();
    let report = guard.report().build().expect("pprof build report");
    let profile = report.pprof().expect("pprof proto");

    if let Some(path) = pb_out {
        if let Some(p) = path.parent() {
            let _ = std::fs::create_dir_all(p);
        }
        let mut content = Vec::new();
        profile.encode(&mut content).expect("encode pb");
        let mut file = File::create(path).expect("create pb");
        file.write_all(&content).expect("write pb");
    }

    let mut func_names: HashMap<u64, &str> = HashMap::with_capacity(profile.function.len());
    for func in &profile.function {
        let name = profile
            .string_table
            .get(func.name as usize)
            .map(String::as_str)
            .unwrap_or("");
        func_names.insert(func.id, name);
    }

    let mut loc_names: HashMap<u64, Vec<&str>> = HashMap::with_capacity(profile.location.len());
    for loc in &profile.location {
        let mut names = Vec::with_capacity(loc.line.len());
        for line in &loc.line {
            if let Some(&n) = func_names.get(&line.function_id) {
                names.push(n);
            }
        }
        loc_names.insert(loc.id, names);
    }

    let mut out = CommitProfileBreakdown::default();
    for sample in &profile.sample {
        let count = sample.value.first().copied().unwrap_or(1).max(0) as u64;
        out.total_samples += count;

        let mut stack_names: Vec<&str> = Vec::with_capacity(sample.location_id.len() * 2);
        for lid in &sample.location_id {
            if let Some(names) = loc_names.get(lid) {
                stack_names.extend_from_slice(names);
            }
        }

        // Only consider stacks containing a HOT insert/commit operation (supp S6)
        let in_commit_or_hot = stack_names.iter().any(|n| {
            n.contains("commit")
                || n.contains("process_node")
                || n.contains("process_pending")
                || n.contains("HOTTree")
        });
        if !in_commit_or_hot {
            continue;
        }
        out.commit_samples += count;

        // Classify from innermost frame outward (leaf-most operation takes precedence).
        // Do NOT break early on generic `std::*` helper frames so outer `hashlink`/`S3Fifo`
        // or `persistent_hot` operations classify accurately; record RocksDB I/O explicitly.
        let mut bucket = "other";
        let mut saw_rocksdb = false;
        'outer: for name in &stack_names {
            if name.starts_with("rocksdb::")
                || name.contains("crocksdb")
                || name.contains("cfx_kvdb_rocksdb")
                || *name == "pread64"
                || *name == "__write"
                || *name == "__read"
                || *name == "pwrite64"
            {
                saw_rocksdb = true;
            }
            if name.contains("keccak")
                || name.contains("Keccak")
                || name.contains("compute_content_hash")
                || name.contains("compute_children_merkle_root")
                || name.contains("build_merkle_root")
                || name.contains("blake3")
                || name.contains("update_incremental")
            {
                bucket = "hash";
                break 'outer;
            }
            if name.contains("hashlink")
                || name.contains("LruCache")
                || name.contains("S3Fifo")
                || name.contains("batch_update_node_cache")
                || name.contains("cleanup_replaced_cache")
                || name.contains("node_cache")
                || name.contains("leaf_cache")
                || name.contains("get_cached_slot")
            {
                bucket = "lru";
                break 'outer;
            }
            if name.contains("simd_search")
                || name.contains("PersistentHOTNode::search")
                || name.contains("HOTNode::search")
                || name.contains("find_first_differing_bit")
            {
                bucket = "search";
                break 'outer;
            }
            if name.contains("clone")
                || name.contains("Clone")
                || name.contains("memcpy")
                || name.contains("memmove")
                || name.contains("copy_nonoverlapping")
                || name.contains("drain_pending")
                || name.contains("to_bytes")
                || name.contains("bincode")
                || name.contains("alloc::alloc")
                || name.contains("materialize")
            {
                bucket = "clone";
                break 'outer;
            }
        }
        if bucket == "other" && saw_rocksdb {
            bucket = "rocksdb";
        }
        match bucket {
            "clone" => out.clone_move_samples += count,
            "lru" => out.lru_samples += count,
            "search" => out.search_samples += count,
            "hash" => out.hash_samples += count,
            "rocksdb" => out.rocksdb_samples += count,
            _ => out.other_samples += count,
        }
    }
    out
}
