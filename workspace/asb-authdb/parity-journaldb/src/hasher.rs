use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

static MPT_METRICS_ENABLED: AtomicBool = AtomicBool::new(false);
static MPT_KECCAK_PERMS: AtomicU64 = AtomicU64::new(0);
static MPT_RLP_BYTES_MOVED: AtomicU64 = AtomicU64::new(0);

#[inline]
pub fn set_mpt_metrics_enabled(enabled: bool) {
    MPT_METRICS_ENABLED.store(enabled, Ordering::SeqCst);
}

#[inline]
pub fn reset_mpt_metrics() {
    MPT_KECCAK_PERMS.store(0, Ordering::SeqCst);
    MPT_RLP_BYTES_MOVED.store(0, Ordering::SeqCst);
}

#[inline]
pub fn snapshot_mpt_metrics() -> (u64, u64) {
    (
        MPT_RLP_BYTES_MOVED.load(Ordering::SeqCst),
        MPT_KECCAK_PERMS.load(Ordering::SeqCst),
    )
}

#[cfg(feature = "light-hash")]
pub use blake2_hasher::Blake2bHasher as DBHasher;

mod counting {
    use super::{MPT_KECCAK_PERMS, MPT_METRICS_ENABLED, MPT_RLP_BYTES_MOVED};
    use ethereum_types::H256;
    use keccak_hasher::KeccakHasher;
    use std::sync::atomic::Ordering;

    #[derive(Default, Debug, Clone, PartialEq, Eq)]
    pub struct CountingKeccakHasher;

    impl hash_db::Hasher for CountingKeccakHasher {
        type Out = H256;
        type StdHasher = <KeccakHasher as hash_db::Hasher>::StdHasher;
        const LENGTH: usize = <KeccakHasher as hash_db::Hasher>::LENGTH;

        #[inline]
        fn hash(x: &[u8]) -> Self::Out {
            if MPT_METRICS_ENABLED.load(Ordering::Relaxed) {
                let perms = ((x.len() as u64) + 136) / 136;
                let moved = 3 * (x.len() as u64);
                MPT_KECCAK_PERMS.fetch_add(perms, Ordering::Relaxed);
                MPT_RLP_BYTES_MOVED.fetch_add(moved, Ordering::Relaxed);
            }
            KeccakHasher::hash(x)
        }
    }
}

pub use self::counting::CountingKeccakHasher;
#[cfg(not(feature = "light-hash"))]
pub use self::counting::CountingKeccakHasher as DBHasher;
