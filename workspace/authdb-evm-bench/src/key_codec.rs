//! blake3 domain-separated keys + flat 73-byte account codec.
//!
//! Keys are always `[u8; 32]`. Values for account records are fixed-length
//! 73 bytes: `tag(1) || nonce_le(8) || balance_be(32) || code_hash(32)`.
//! Tombstones reuse the same length but flip the tag to `0xFF` (remaining
//! bytes arbitrary). See `.planning/design.md` §key / §value layout.

#[allow(unused_imports)]
use crate::types::{AccountInfo, Address, B256, U256Bytes};
use revm::primitives::{B256 as RevmB256, KECCAK_EMPTY};

const DOMAIN_ACCOUNT: &[u8] = b"A:";
const DOMAIN_SLOT: &[u8] = b"S:";

pub const ACCOUNT_VALUE_LEN: usize = 1 + 8 + 32 + 32;
pub const TAG_NORMAL: u8 = 0x00;
pub const TAG_TOMBSTONE: u8 = 0xFF;

pub fn account_key(addr: &Address) -> [u8; 32] {
    let mut h = blake3::Hasher::new();
    h.update(DOMAIN_ACCOUNT);
    h.update(addr);
    *h.finalize().as_bytes()
}

pub fn slot_key(addr: &Address, slot_be: &U256Bytes) -> [u8; 32] {
    let mut h = blake3::Hasher::new();
    h.update(DOMAIN_SLOT);
    h.update(addr);
    h.update(slot_be);
    *h.finalize().as_bytes()
}

pub fn code_key(code_hash: &B256) -> [u8; 32] {
    *code_hash
}

/// Encode an account's basic info (from `AccountInfo` or equivalent fields)
/// into the 73-byte flat layout.
pub fn encode_account(
    nonce: u64,
    balance_be: &U256Bytes,
    code_hash: &B256,
) -> [u8; ACCOUNT_VALUE_LEN] {
    let mut out = [0u8; ACCOUNT_VALUE_LEN];
    out[0] = TAG_NORMAL;
    out[1..9].copy_from_slice(&nonce.to_le_bytes());
    out[9..41].copy_from_slice(balance_be);
    out[41..73].copy_from_slice(code_hash);
    out
}

pub fn tombstone_bytes() -> [u8; ACCOUNT_VALUE_LEN] {
    let mut out = [0u8; ACCOUNT_VALUE_LEN];
    out[0] = TAG_TOMBSTONE;
    out
}

pub enum DecodedAccount {
    Normal {
        nonce: u64,
        balance_be: U256Bytes,
        code_hash: B256,
    },
    Tombstone,
}

/// mainnet-exporter writes EOAs with `code_hash = [0; 32]`. revm 3.1.1's
/// EIP-3607 rejects any caller with `code_hash != KECCAK_EMPTY`, so every
/// on-disk → revm boundary must normalize the all-zero sentinel to the
/// canonical empty-code hash.
pub fn normalize_code_hash(h: RevmB256) -> RevmB256 {
    if h == RevmB256::zero() {
        KECCAK_EMPTY
    } else {
        h
    }
}

pub fn decode_account(bytes: &[u8]) -> DecodedAccount {
    assert_eq!(bytes.len(), ACCOUNT_VALUE_LEN, "corrupted account value (len)");
    match bytes[0] {
        TAG_TOMBSTONE => DecodedAccount::Tombstone,
        TAG_NORMAL => {
            let mut nonce_bytes = [0u8; 8];
            nonce_bytes.copy_from_slice(&bytes[1..9]);
            let nonce = u64::from_le_bytes(nonce_bytes);
            let mut balance_be = [0u8; 32];
            balance_be.copy_from_slice(&bytes[9..41]);
            let mut code_hash = [0u8; 32];
            code_hash.copy_from_slice(&bytes[41..73]);
            DecodedAccount::Normal {
                nonce,
                balance_be,
                code_hash,
            }
        }
        other => panic!("corrupted account value tag: 0x{:02X}", other),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn account_key_differs_from_slot_key_same_addr() {
        let addr = [7u8; 20];
        let slot = [0u8; 32];
        assert_ne!(account_key(&addr), slot_key(&addr, &slot));
    }

    #[test]
    fn slot_keys_differ_for_different_slots() {
        let addr = [7u8; 20];
        let mut slot_a = [0u8; 32];
        let mut slot_b = [0u8; 32];
        slot_a[31] = 1;
        slot_b[31] = 2;
        assert_ne!(slot_key(&addr, &slot_a), slot_key(&addr, &slot_b));
    }

    #[test]
    fn account_key_differs_for_different_addrs() {
        let addr_a = [7u8; 20];
        let addr_b = [8u8; 20];
        assert_ne!(account_key(&addr_a), account_key(&addr_b));
    }

    #[test]
    fn account_value_roundtrip() {
        let nonce = 42u64;
        let balance = [0xAB; 32];
        let ch = [0xCD; 32];
        let encoded = encode_account(nonce, &balance, &ch);
        match decode_account(&encoded) {
            DecodedAccount::Normal {
                nonce: n,
                balance_be: b,
                code_hash: c,
            } => {
                assert_eq!(n, nonce);
                assert_eq!(b, balance);
                assert_eq!(c, ch);
            }
            _ => panic!("expected Normal"),
        }
    }

    #[test]
    fn tombstone_detected() {
        let t = tombstone_bytes();
        assert!(matches!(decode_account(&t), DecodedAccount::Tombstone));
    }

    #[test]
    #[should_panic(expected = "corrupted account value")]
    fn rejects_wrong_length() {
        let _ = decode_account(&[0u8; 72]);
    }

    #[test]
    #[should_panic(expected = "corrupted account value tag")]
    fn rejects_unknown_tag() {
        let mut bad = [0u8; ACCOUNT_VALUE_LEN];
        bad[0] = 0x42;
        let _ = decode_account(&bad);
    }

    #[test]
    fn code_key_is_identity_on_hash() {
        let ch: B256 = [0x12; 32];
        assert_eq!(code_key(&ch), ch);
    }
}
