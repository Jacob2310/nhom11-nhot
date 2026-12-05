//! MPT Node Decoding
//!
//! Decodes RLP-encoded Merkle Patricia Trie nodes.

use ethereum_types::H256;

/// Decoded MPT node types
#[derive(Debug)]
pub enum MPTNode {
    Empty,
    Leaf { path: Vec<u8>, value: Vec<u8> },
    Extension { path: Vec<u8>, child: ChildRef },
    Branch { children: [ChildRef; 16], value: Option<Vec<u8>> },
}

/// Reference to a child node
#[derive(Debug, Clone)]
pub enum ChildRef {
    Empty,
    Hash(H256),
    Inline(Vec<u8>),
}

/// Decode Hex-Prefix encoded path
///
/// Returns (nibbles, is_leaf)
pub fn decode_hp_path(encoded: &[u8]) -> (Vec<u8>, bool) {
    if encoded.is_empty() {
        return (vec![], false);
    }
    let first = encoded[0];
    let is_leaf = (first >> 4) >= 2;
    let is_odd = (first >> 4) % 2 == 1;

    let mut nibbles = Vec::new();
    if is_odd {
        nibbles.push(first & 0x0f);
    }
    for byte in &encoded[1..] {
        nibbles.push(byte >> 4);
        nibbles.push(byte & 0x0f);
    }
    (nibbles, is_leaf)
}

/// Decode an RLP-encoded MPT node
pub fn decode_node(rlp_data: &[u8]) -> Option<MPTNode> {
    use rlp::Rlp;

    if rlp_data.is_empty() || rlp_data == [0x80] {
        return Some(MPTNode::Empty);
    }

    let rlp = Rlp::new(rlp_data);
    let item_count = rlp.item_count().ok()?;

    match item_count {
        2 => {
            let encoded_path: Vec<u8> = rlp.val_at(0).ok()?;
            let (path, is_leaf) = decode_hp_path(&encoded_path);

            if is_leaf {
                let value: Vec<u8> = rlp.val_at(1).ok()?;
                Some(MPTNode::Leaf { path, value })
            } else {
                let child = decode_child_ref(&rlp.at(1).ok()?)?;
                Some(MPTNode::Extension { path, child })
            }
        }
        17 => {
            let mut children: [ChildRef; 16] = std::array::from_fn(|_| ChildRef::Empty);
            for i in 0..16 {
                children[i] = decode_child_ref(&rlp.at(i).ok()?)?;
            }
            let value_rlp = rlp.at(16).ok()?;
            let value = if value_rlp.is_empty() {
                None
            } else {
                Some(value_rlp.as_val::<Vec<u8>>().ok()?)
            };
            Some(MPTNode::Branch { children, value })
        }
        _ => None,
    }
}

/// Decode a child reference from RLP
pub fn decode_child_ref(rlp: &rlp::Rlp) -> Option<ChildRef> {
    if rlp.is_empty() {
        return Some(ChildRef::Empty);
    }
    let data = rlp.as_raw();
    if data.len() == 33 && data[0] == 0xa0 {
        Some(ChildRef::Hash(H256::from_slice(&data[1..33])))
    } else if data.len() == 32 {
        Some(ChildRef::Hash(H256::from_slice(data)))
    } else {
        Some(ChildRef::Inline(data.to_vec()))
    }
}
