//! On-disk dataset types mirrored from `tools/mainnet-exporter/src/types.rs`.
//!
//! These structs form the B↔A contract: mainnet-exporter serializes blocks,
//! states, headers, and raw tx envelopes with bincode using exactly these
//! field layouts; authdb-evm-bench deserializes the same bytes. Any drift
//! here implies a `schema_version` bump in `manifest.json`.

use serde::{Deserialize, Serialize};

pub type Address = [u8; 20];
pub type B256 = [u8; 32];
pub type U256Bytes = [u8; 32];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountInfo {
    pub balance: U256Bytes,
    pub nonce: u64,
    pub code_hash: B256,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountSnapshotOnDisk {
    pub info: Option<AccountInfo>,
    pub storage: Vec<(U256Bytes, U256Bytes)>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CacheSnapshotOnDisk {
    pub block_number: u64,
    pub has_state_clear: bool,
    pub accounts: Vec<(Address, AccountSnapshotOnDisk)>,
    pub codes: Vec<(B256, Vec<u8>)>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccessListItemBin {
    pub address: Address,
    pub storage_keys: Vec<B256>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TxBin {
    pub tx_type: u8,
    pub caller: Address,
    pub gas_limit: u64,
    pub gas_price: u128,
    pub to: Option<Address>,
    pub value: U256Bytes,
    pub data: Vec<u8>,
    pub nonce: u64,
    pub chain_id: Option<u64>,
    pub access_list: Vec<AccessListItemBin>,
    pub gas_priority_fee: Option<u128>,
    pub max_fee_per_blob_gas: u128,
    pub source_hash: Option<B256>,
    pub mint: Option<B256>,
    pub is_system_tx: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlockBin {
    pub block_number: u64,
    pub txs: Vec<TxBin>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlockHeaderBin {
    pub block_number: u64,
    pub beneficiary: Address,
    pub base_fee_per_gas: u128,
    pub timestamp: u64,
    pub gas_limit: u64,
    pub prevrandao: B256,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RawTxsBin {
    pub block_number: u64,
    pub enveloped: Vec<Option<Vec<u8>>>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn account_info_roundtrip() {
        let ai = AccountInfo {
            balance: [1u8; 32],
            nonce: 42,
            code_hash: [0xABu8; 32],
        };
        let bytes = bincode::serialize(&ai).unwrap();
        let decoded: AccountInfo = bincode::deserialize(&bytes).unwrap();
        assert_eq!(ai, decoded);
    }

    #[test]
    fn tx_bin_pre_merge_mainnet_shape() {
        // Legacy tx (type=0) shape check: OP-specific fields must be None/false
        let tx = TxBin {
            tx_type: 0,
            caller: [1u8; 20],
            gas_limit: 21000,
            gas_price: 1_000,
            to: Some([2u8; 20]),
            value: [0u8; 32],
            data: vec![],
            nonce: 0,
            chain_id: Some(1),
            access_list: vec![],
            gas_priority_fee: None,
            max_fee_per_blob_gas: 0,
            source_hash: None,
            mint: None,
            is_system_tx: false,
        };
        assert_eq!(tx.gas_priority_fee, None);
        assert_eq!(tx.source_hash, None);
        assert_eq!(tx.mint, None);
        assert!(!tx.is_system_tx);

        let bytes = bincode::serialize(&tx).unwrap();
        let decoded: TxBin = bincode::deserialize(&bytes).unwrap();
        assert_eq!(tx, decoded);
    }

    #[test]
    #[ignore] // Run with: cargo test -- --ignored
    fn deserialize_real_dataset_block() {
        let path = std::env::var("AUTHDB_BENCH_DIR")
            .unwrap_or_else(|_| "/home/ubuntu/sipeng/bench_mainnet_13m_data".into());
        let file = format!("{path}/states/13000000.bin");
        let bytes = match std::fs::read(&file) {
            Ok(b) => b,
            Err(e) => {
                eprintln!("skip: dataset fixture {file} not readable: {e}");
                return;
            }
        };
        let snap: CacheSnapshotOnDisk = bincode::deserialize(&bytes).unwrap();
        assert_eq!(snap.block_number, 13000000);
        assert!(snap.has_state_clear, "EIP-158 must be active at block 13M");
    }
}
