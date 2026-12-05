//! MPT Nurgle Vulnerability Analysis
//!
//! Analysis structures and reporting for MPT Nurgle attack vulnerability.

use std::collections::BTreeMap;

/// Cost threshold in nibbles for collision attack
pub const COST_THRESHOLD: usize = 13;

/// Represents a vulnerable node in MPT
#[derive(Debug, Clone)]
pub struct VulnerableNode {
    pub path_length: usize,
    pub suffix_or_ext_length: usize,
    pub collision_cost: usize,
}

/// MPT Nurgle vulnerability analysis result
#[derive(Debug, Default)]
pub struct NurgleAnalysisResult {
    pub total_leaf_nodes: usize,
    pub total_extension_nodes: usize,
    pub total_branch_nodes: usize,

    /// S1: Leaf Pushdown (depth +1) - collision cost = path_length nibbles
    pub s1_vulnerable: Vec<VulnerableNode>,
    /// S2: Leaf Internal Split (depth +2) - collision cost = path_length + 1 nibbles
    pub s2_vulnerable: Vec<VulnerableNode>,
    /// S3: Extension Split (depth +1) - collision cost = path_length + 1 nibbles
    pub s3_vulnerable: Vec<VulnerableNode>,
}

impl NurgleAnalysisResult {
    /// Print the analysis report
    pub fn print_report(&self) {
        println!("=== Nurgle Vulnerability Analysis ===\n");

        println!("Total Nodes:");
        println!("  - Leaf Nodes: {}", self.total_leaf_nodes);
        println!("  - Extension Nodes: {}", self.total_extension_nodes);
        println!("  - Branch Nodes: {}", self.total_branch_nodes);
        println!();

        self.print_strategy_report("S1", "Leaf Pushdown, +1 depth",
            &self.s1_vulnerable, self.total_leaf_nodes);

        self.print_strategy_report("S2", "Leaf Internal Split, +2 depth",
            &self.s2_vulnerable, self.total_leaf_nodes);

        self.print_strategy_report("S3", "Extension Split, +1 depth",
            &self.s3_vulnerable, self.total_extension_nodes);
    }

    fn print_strategy_report(&self, name: &str, desc: &str,
        vulnerable: &[VulnerableNode], total: usize)
    {
        println!("{} ({}):", name, desc);

        if total == 0 {
            println!("  - No applicable nodes\n");
            return;
        }

        let count = vulnerable.len();
        let pct = count as f64 / total as f64 * 100.0;
        println!("  - Vulnerable: {} / {} ({:.2}%)", count, total, pct);

        if count > 0 {
            println!("  - Cost distribution:");
            let mut cost_dist: BTreeMap<usize, usize> = BTreeMap::new();
            for v in vulnerable {
                *cost_dist.entry(v.collision_cost).or_insert(0) += 1;
            }
            for (cost, cnt) in &cost_dist {
                let cost_pct = *cnt as f64 / count as f64 * 100.0;
                println!("    - {} nibbles: {} ({:.2}%)", cost, cnt, cost_pct);
            }
        }
        println!();
    }

    /// Print collision cost reference table
    pub fn print_cost_reference() {
        println!("=== Collision Cost Reference (RTX 3080) ===");
        println!("  9 nibbles: 53 seconds");
        println!(" 10 nibbles: 21.68 minutes");
        println!(" 11 nibbles: 2.8 hours");
        println!(" 12 nibbles: 12.57 hours");
        println!(" 13 nibbles: 24.58 hours");
    }
}
