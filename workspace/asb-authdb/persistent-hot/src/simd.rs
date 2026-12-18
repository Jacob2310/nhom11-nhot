//! SIMD search module
//!
//! Provides AVX2-optimized sparse partial key search with software fallback implementation.
//!
//! # Compile-time dispatch
//!
//! Uses `target_feature = "avx2"` for compile-time implementation selection, no runtime branches.
//! AVX2 is enabled by default through `.cargo/config.toml` configuration.
//!
//! # Search algorithm
//!
//! HOT uses sparse matching: `(dense & sparse) == sparse`
//!
//! Since entries are arranged in trie traversal order, take the last match.
//!
//! # SIMD optimization
//!
//! Uses AVX2 to compare 8 u32 partial keys at once:
//! 1. Broadcast dense key to ymm register
//! 2. Load 8 sparse keys
//! 3. AND operation
//! 4. Compare if equal to sparse keys
//! 5. Take last match

#[cfg(all(target_arch = "x86_64", target_feature = "avx2"))]
use std::arch::x86_64::*;

use crate::node::{low_bits_entry_mask, EntryMask, PartialKey, MAX_FANOUT};

// SIMD search now directly returns index (usize)
// HOT invariant guarantees non-empty nodes always have a match, caller should ensure len > 0

// ============================================================================
// AVX2 implementation (used when enabled at compile time)
// ============================================================================

/// SIMD search (AVX2 optimized version)
#[cfg(all(target_arch = "x86_64", target_feature = "avx2"))]
#[inline]
pub fn simd_search(
    sparse_keys: &[PartialKey; MAX_FANOUT],
    dense_key: PartialKey,
    used_entries_mask: EntryMask,
) -> usize {
    #[cfg(feature = "fanout64")]
    {
        unsafe { simd_search_avx2_u64(sparse_keys, dense_key, used_entries_mask) }
    }
    #[cfg(not(feature = "fanout64"))]
    {
        unsafe { simd_search_avx2(sparse_keys, dense_key, used_entries_mask) }
    }
}

#[cfg(all(target_arch = "x86_64", target_feature = "avx2", not(feature = "fanout64")))]
#[inline]
unsafe fn simd_search_avx2(
    sparse_keys: &[u32; MAX_FANOUT],
    dense_key: u32,
    used_entries_mask: u32,
) -> usize {
    if used_entries_mask == 0 {
        return 0;
    }

    let len = used_entries_mask.count_ones() as u8;
    let dense_vec = _mm256_set1_epi32(dense_key as i32);
    let mut match_mask: u32 = 0;

    // Group 0: entries 0-7
    {
        let sparse_vec = _mm256_loadu_si256(sparse_keys.as_ptr() as *const __m256i);
        let and_result = _mm256_and_si256(dense_vec, sparse_vec);
        let cmp_result = _mm256_cmpeq_epi32(and_result, sparse_vec);
        let mask = _mm256_movemask_ps(_mm256_castsi256_ps(cmp_result)) as u32;
        match_mask |= mask;
    }

    if len <= 8 {
        match_mask &= used_entries_mask;
        debug_assert!(match_mask != 0, "HOT invariant violated: no matching entry");
        return 31 - match_mask.leading_zeros() as usize;
    }

    // Group 1: entries 8-15
    {
        let sparse_vec = _mm256_loadu_si256(sparse_keys.as_ptr().add(8) as *const __m256i);
        let and_result = _mm256_and_si256(dense_vec, sparse_vec);
        let cmp_result = _mm256_cmpeq_epi32(and_result, sparse_vec);
        let mask = _mm256_movemask_ps(_mm256_castsi256_ps(cmp_result)) as u32;
        match_mask |= mask << 8;
    }

    #[cfg(feature = "fanout16")]
    {
        match_mask &= used_entries_mask;
        debug_assert!(match_mask != 0, "HOT invariant violated: no matching entry");
        return 31 - match_mask.leading_zeros() as usize;
    }

    #[cfg(not(feature = "fanout16"))]
    {
        if len <= 16 {
            match_mask &= used_entries_mask;
            debug_assert!(match_mask != 0, "HOT invariant violated: no matching entry");
            return 31 - match_mask.leading_zeros() as usize;
        }

        // Group 2: entries 16-23
        {
            let sparse_vec = _mm256_loadu_si256(sparse_keys.as_ptr().add(16) as *const __m256i);
            let and_result = _mm256_and_si256(dense_vec, sparse_vec);
            let cmp_result = _mm256_cmpeq_epi32(and_result, sparse_vec);
            let mask = _mm256_movemask_ps(_mm256_castsi256_ps(cmp_result)) as u32;
            match_mask |= mask << 16;
        }

        if len <= 24 {
            match_mask &= used_entries_mask;
            debug_assert!(match_mask != 0, "HOT invariant violated: no matching entry");
            return 31 - match_mask.leading_zeros() as usize;
        }

        // Group 3: entries 24-31
        {
            let sparse_vec = _mm256_loadu_si256(sparse_keys.as_ptr().add(24) as *const __m256i);
            let and_result = _mm256_and_si256(dense_vec, sparse_vec);
            let cmp_result = _mm256_cmpeq_epi32(and_result, sparse_vec);
            let mask = _mm256_movemask_ps(_mm256_castsi256_ps(cmp_result)) as u32;
            match_mask |= mask << 24;
        }

        match_mask &= used_entries_mask;
        debug_assert!(match_mask != 0, "HOT invariant violated: no matching entry");
        31 - match_mask.leading_zeros() as usize
    }
}

#[cfg(all(target_arch = "x86_64", target_feature = "avx2", feature = "fanout64"))]
#[inline]
unsafe fn simd_search_avx2_u64(
    sparse_keys: &[u64; MAX_FANOUT],
    dense_key: u64,
    used_entries_mask: u64,
) -> usize {
    if used_entries_mask == 0 {
        return 0;
    }

    let len = used_entries_mask.count_ones() as usize;
    let dense_vec = _mm256_set1_epi64x(dense_key as i64);
    let mut match_mask: u64 = 0;

    let mut g = 0usize;
    while g * 4 < len {
        let sparse_vec = _mm256_loadu_si256(sparse_keys.as_ptr().add(g * 4) as *const __m256i);
        let and_result = _mm256_and_si256(dense_vec, sparse_vec);
        let cmp_result = _mm256_cmpeq_epi64(and_result, sparse_vec);
        let m = _mm256_movemask_pd(_mm256_castsi256_pd(cmp_result)) as u64;
        match_mask |= m << (g * 4);
        g += 1;
    }

    match_mask &= used_entries_mask;
    debug_assert!(match_mask != 0, "HOT invariant violated: no matching entry");
    63 - match_mask.leading_zeros() as usize
}

/// Find position where sparse_key should be inserted (maintain ascending order) - AVX2 version
#[cfg(all(target_arch = "x86_64", target_feature = "avx2"))]
#[inline]
pub fn simd_find_insert_position(
    sparse_keys: &[PartialKey; MAX_FANOUT],
    sparse_key: PartialKey,
    len: u8,
) -> usize {
    #[cfg(feature = "fanout64")]
    {
        unsafe { simd_find_insert_position_avx2_u64(sparse_keys, sparse_key, len) }
    }
    #[cfg(not(feature = "fanout64"))]
    {
        unsafe { simd_find_insert_position_avx2(sparse_keys, sparse_key, len) }
    }
}

#[cfg(all(target_arch = "x86_64", target_feature = "avx2", not(feature = "fanout64")))]
#[inline]
unsafe fn simd_find_insert_position_avx2(
    sparse_keys: &[u32; MAX_FANOUT],
    sparse_key: u32,
    len: u8,
) -> usize {
    if len == 0 {
        return 0;
    }

    let sign_bit = _mm256_set1_epi32(0x80000000u32 as i32);
    let key_vec = _mm256_xor_si256(_mm256_set1_epi32(sparse_key as i32), sign_bit);
    let valid_mask: u32 = low_bits_entry_mask(len as usize);
    let mut gt_mask: u32 = 0;

    // Group 0: entries 0-7
    {
        let sparse_vec = _mm256_loadu_si256(sparse_keys.as_ptr() as *const __m256i);
        let sparse_xor = _mm256_xor_si256(sparse_vec, sign_bit);
        let cmp_result = _mm256_cmpgt_epi32(sparse_xor, key_vec);
        let mask = _mm256_movemask_ps(_mm256_castsi256_ps(cmp_result)) as u32;
        gt_mask |= mask;
    }

    if len <= 8 {
        gt_mask &= valid_mask;
        return if gt_mask == 0 {
            len as usize
        } else {
            gt_mask.trailing_zeros() as usize
        };
    }

    // Group 1: entries 8-15
    {
        let sparse_vec = _mm256_loadu_si256(sparse_keys.as_ptr().add(8) as *const __m256i);
        let sparse_xor = _mm256_xor_si256(sparse_vec, sign_bit);
        let cmp_result = _mm256_cmpgt_epi32(sparse_xor, key_vec);
        let mask = _mm256_movemask_ps(_mm256_castsi256_ps(cmp_result)) as u32;
        gt_mask |= mask << 8;
    }

    #[cfg(feature = "fanout16")]
    {
        gt_mask &= valid_mask;
        return if gt_mask == 0 {
            len as usize
        } else {
            gt_mask.trailing_zeros() as usize
        };
    }

    #[cfg(not(feature = "fanout16"))]
    {
        if len <= 16 {
            gt_mask &= valid_mask;
            return if gt_mask == 0 {
                len as usize
            } else {
                gt_mask.trailing_zeros() as usize
            };
        }

        // Group 2: entries 16-23
        {
            let sparse_vec = _mm256_loadu_si256(sparse_keys.as_ptr().add(16) as *const __m256i);
            let sparse_xor = _mm256_xor_si256(sparse_vec, sign_bit);
            let cmp_result = _mm256_cmpgt_epi32(sparse_xor, key_vec);
            let mask = _mm256_movemask_ps(_mm256_castsi256_ps(cmp_result)) as u32;
            gt_mask |= mask << 16;
        }

        if len <= 24 {
            gt_mask &= valid_mask;
            return if gt_mask == 0 {
                len as usize
            } else {
                gt_mask.trailing_zeros() as usize
            };
        }

        // Group 3: entries 24-31
        {
            let sparse_vec = _mm256_loadu_si256(sparse_keys.as_ptr().add(24) as *const __m256i);
            let sparse_xor = _mm256_xor_si256(sparse_vec, sign_bit);
            let cmp_result = _mm256_cmpgt_epi32(sparse_xor, key_vec);
            let mask = _mm256_movemask_ps(_mm256_castsi256_ps(cmp_result)) as u32;
            gt_mask |= mask << 24;
        }

        gt_mask &= valid_mask;
        if gt_mask == 0 {
            len as usize
        } else {
            gt_mask.trailing_zeros() as usize
        }
    }
}

#[cfg(all(target_arch = "x86_64", target_feature = "avx2", feature = "fanout64"))]
#[inline]
unsafe fn simd_find_insert_position_avx2_u64(
    sparse_keys: &[u64; MAX_FANOUT],
    sparse_key: u64,
    len: u8,
) -> usize {
    if len == 0 {
        return 0;
    }

    let len_usize = len as usize;
    let sign_bit = _mm256_set1_epi64x(0x8000_0000_0000_0000u64 as i64);
    let key_vec = _mm256_xor_si256(_mm256_set1_epi64x(sparse_key as i64), sign_bit);
    let valid_mask: u64 = low_bits_entry_mask(len_usize);
    let mut gt_mask: u64 = 0;

    let mut g = 0usize;
    while g * 4 < len_usize {
        let sparse_vec = _mm256_loadu_si256(sparse_keys.as_ptr().add(g * 4) as *const __m256i);
        let sparse_xor = _mm256_xor_si256(sparse_vec, sign_bit);
        let cmp_result = _mm256_cmpgt_epi64(sparse_xor, key_vec);
        let m = _mm256_movemask_pd(_mm256_castsi256_pd(cmp_result)) as u64;
        gt_mask |= m << (g * 4);
        g += 1;
    }

    gt_mask &= valid_mask;
    if gt_mask == 0 {
        len_usize
    } else {
        gt_mask.trailing_zeros() as usize
    }
}

// ============================================================================
// Software fallback implementation (used for non-AVX2 targets)
// ============================================================================

/// SIMD search (software fallback version)
#[cfg(not(all(target_arch = "x86_64", target_feature = "avx2")))]
#[inline]
pub fn simd_search(
    sparse_keys: &[PartialKey; MAX_FANOUT],
    dense_key: PartialKey,
    used_entries_mask: EntryMask,
) -> usize {
    simd_search_scalar(sparse_keys, dense_key, used_entries_mask)
}

/// Find position where sparse_key should be inserted (maintain ascending order) - software fallback version
#[cfg(not(all(target_arch = "x86_64", target_feature = "avx2")))]
#[inline]
pub fn simd_find_insert_position(
    sparse_keys: &[PartialKey; MAX_FANOUT],
    sparse_key: PartialKey,
    len: u8,
) -> usize {
    find_insert_position_scalar(sparse_keys, sparse_key, len)
}

/// Software fallback implementation - search
#[inline]
pub fn simd_search_scalar(
    sparse_keys: &[PartialKey; MAX_FANOUT],
    dense_key: PartialKey,
    used_entries_mask: EntryMask,
) -> usize {
    if used_entries_mask == 0 {
        return 0;
    }

    let len = used_entries_mask.count_ones() as usize;
    let mut last_match: usize = 0;

    for i in 0..len {
        let sparse = sparse_keys[i];
        if (dense_key & sparse) == sparse {
            last_match = i;
        }
    }

    last_match
}

/// Software fallback implementation - insert position
#[inline]
pub fn find_insert_position_scalar(
    sparse_keys: &[PartialKey; MAX_FANOUT],
    sparse_key: PartialKey,
    len: u8,
) -> usize {
    for i in 0..len as usize {
        if sparse_keys[i] > sparse_key {
            return i;
        }
    }
    len as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_simd_matches_scalar_all_lengths() {
        let mut keys = [0 as PartialKey; MAX_FANOUT];
        for i in 0..MAX_FANOUT {
            // Include values across full bit-width (including top bit = 1 under u32/u64)
            keys[i] = ((i as PartialKey) << ((std::mem::size_of::<PartialKey>() * 8 - 8) as u32))
                | ((i as PartialKey) * 3);
        }
        for len in 1..=MAX_FANOUT {
            let mask = low_bits_entry_mask(len);
            for probe_idx in 0..len {
                let dense = keys[probe_idx] | 1;
                assert_eq!(
                    simd_search(&keys, dense, mask),
                    simd_search_scalar(&keys, dense, mask),
                    "search mismatch len={len}, probe={probe_idx}"
                );
                let target = keys[probe_idx].wrapping_add(1);
                assert_eq!(
                    simd_find_insert_position(&keys, target, len as u8),
                    find_insert_position_scalar(&keys, target, len as u8),
                    "insert_pos mismatch len={len}, probe={probe_idx}"
                );
            }
            assert_eq!(
                simd_find_insert_position(&keys, PartialKey::MAX, len as u8),
                find_insert_position_scalar(&keys, PartialKey::MAX, len as u8)
            );
        }
    }
}
