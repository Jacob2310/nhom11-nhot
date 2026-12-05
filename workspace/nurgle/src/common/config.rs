//! Block capacity configuration for Nurgle experiments
//!
//! Defines gas limits and insertion costs to calculate realistic attack budgets.

/// Default block gas limit (300M gas)
pub const DEFAULT_BLOCK_GAS_LIMIT: u64 = 300_000_000;

/// Gas cost per storage insertion (approximately 20k gas)
pub const GAS_PER_INSERT: u64 = 20_000;

/// Block capacity configuration
#[derive(Debug, Clone, Copy)]
pub struct BlockConfig {
    /// Block gas limit in gas units
    pub block_gas_limit: u64,
    /// Gas cost per storage insertion
    pub gas_per_insert: u64,
}

impl Default for BlockConfig {
    fn default() -> Self {
        Self {
            block_gas_limit: DEFAULT_BLOCK_GAS_LIMIT,
            gas_per_insert: GAS_PER_INSERT,
        }
    }
}

impl BlockConfig {
    /// Create a new block config with custom gas limit
    pub fn with_gas_limit(block_gas_limit: u64) -> Self {
        Self {
            block_gas_limit,
            gas_per_insert: GAS_PER_INSERT,
        }
    }

    /// Calculate maximum insertions allowed per block
    ///
    /// Returns block_gas_limit / gas_per_insert
    pub fn max_inserts_per_block(&self) -> usize {
        (self.block_gas_limit / self.gas_per_insert) as usize
    }

    /// Calculate how many blocks needed for given number of insertions
    pub fn blocks_needed(&self, insertions: usize) -> usize {
        let max_per_block = self.max_inserts_per_block();
        if max_per_block == 0 {
            return 0;
        }
        (insertions + max_per_block - 1) / max_per_block
    }

    /// Calculate total gas cost for given number of insertions
    pub fn total_gas_cost(&self, insertions: usize) -> u64 {
        insertions as u64 * self.gas_per_insert
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_default_config() {
        let config = BlockConfig::default();
        assert_eq!(config.block_gas_limit, 300_000_000);
        assert_eq!(config.gas_per_insert, 20_000);
        assert_eq!(config.max_inserts_per_block(), 15000);
    }

    #[test]
    fn test_blocks_needed() {
        let config = BlockConfig::default();
        assert_eq!(config.blocks_needed(15000), 1);
        assert_eq!(config.blocks_needed(15001), 2);
        assert_eq!(config.blocks_needed(30000), 2);
        assert_eq!(config.blocks_needed(30001), 3);
    }

    #[test]
    fn test_custom_gas_limit() {
        let config = BlockConfig::with_gas_limit(60_000_000); // 60M
        assert_eq!(config.max_inserts_per_block(), 3000);
    }
}
