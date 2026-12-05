//! Statistics utility module
//!
//! Provides proof size and depth statistics functionality.

use std::collections::BTreeMap;

/// Size statistics grouped by depth
#[derive(Default)]
pub struct SizeStats {
    pub by_depth: BTreeMap<usize, Vec<usize>>,
}

impl SizeStats {
    pub fn new() -> Self {
        Self::default()
    }

    /// Add a sample
    pub fn add(&mut self, depth: usize, size: usize) {
        self.by_depth.entry(depth).or_default().push(size);
    }

    /// Print statistics table
    pub fn print_table(&self, name: &str) {
        println!("\n=== {} Proof Size by Depth ===", name);
        println!("| Depth | Count | Avg (bytes) | Min | Max |");
        println!("|-------|-------|-------------|-----|-----|");
        for (depth, sizes) in &self.by_depth {
            let avg = sizes.iter().sum::<usize>() / sizes.len();
            let min = *sizes.iter().min().unwrap();
            let max = *sizes.iter().max().unwrap();
            println!(
                "| {:>5} | {:>5} | {:>11} | {:>3} | {:>3} |",
                depth,
                sizes.len(),
                avg,
                min,
                max
            );
        }
    }

    /// Get average size across all depths
    pub fn overall_avg(&self) -> usize {
        let total: usize = self.by_depth.values().flatten().sum();
        let count: usize = self.by_depth.values().map(|v| v.len()).sum();
        if count == 0 {
            0
        } else {
            total / count
        }
    }
}

/// Proof size statistics (not grouped by depth)
#[derive(Default)]
pub struct ProofSizeStats {
    pub sizes: Vec<usize>,
}

impl ProofSizeStats {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add(&mut self, size: usize) {
        self.sizes.push(size);
    }

    pub fn count(&self) -> usize {
        self.sizes.len()
    }

    pub fn avg(&self) -> usize {
        if self.sizes.is_empty() {
            return 0;
        }
        self.sizes.iter().sum::<usize>() / self.sizes.len()
    }

    pub fn min(&self) -> usize {
        *self.sizes.iter().min().unwrap_or(&0)
    }

    pub fn max(&self) -> usize {
        *self.sizes.iter().max().unwrap_or(&0)
    }

    pub fn median(&self) -> usize {
        if self.sizes.is_empty() {
            return 0;
        }
        let mut sorted = self.sizes.clone();
        sorted.sort();
        sorted[sorted.len() / 2]
    }

    pub fn std_dev(&self) -> usize {
        if self.sizes.len() < 2 {
            return 0;
        }
        let avg = self.avg() as f64;
        let variance: f64 = self
            .sizes
            .iter()
            .map(|&s| {
                let diff = s as f64 - avg;
                diff * diff
            })
            .sum::<f64>()
            / self.sizes.len() as f64;
        variance.sqrt() as usize
    }
}

/// Print proof size statistics table
pub fn print_proof_size_table(title: &str, stats: &BTreeMap<&str, ProofSizeStats>) {
    println!("\n=== {} ===", title);
    println!(
        "| {:16} | {:>5} | {:>9} | {:>7} | {:>7} | {:>7} | {:>6} |",
        "Proof Type", "Count", "Avg (B)", "Min", "Max", "Median", "Std"
    );
    println!("|------------------|-------|-----------|---------|---------|---------|--------|");
    for (name, stat) in stats {
        println!(
            "| {:16} | {:>5} | {:>9} | {:>7} | {:>7} | {:>7} | {:>6} |",
            name,
            stat.count(),
            stat.avg(),
            stat.min(),
            stat.max(),
            stat.median(),
            stat.std_dev()
        );
    }
}
