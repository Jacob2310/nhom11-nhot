mod amt;
mod hot;
#[cfg(feature = "lmpts")]
mod lmpts;
mod lvmt;
mod mpt;
pub mod mpt_proof;
mod rain_mpt;
mod raw;

pub use mpt_proof::{MPTProof, VerifyError};
// Re-export key_distribution from persistent-hot
pub use persistent_hot::key_distribution::{KeyDistribution, generate_keys};

use lvmt::LvmtCounter;
use mpt::MptCounter;

use asb_options::{AuthAlgo, HashAlgo, Options};
use asb_profile::CounterTrait;
use asb_profile::{Counter, Reporter};
use authdb::AuthDB;
use cfx_kvdb_rocksdb::Database as RocksDBDatabase;
use kvdb::KeyValueDB;
use std::sync::Arc;

fn open_lmpts(dir: &str) -> Box<dyn AuthDB> {
    #[cfg(feature = "lmpts")]
    {
        Box::new(lmpts::new(dir))
    }
    #[cfg(not(feature = "lmpts"))]
    {
        let _ = dir;
        panic!("LMPTs can only work with feature asb-backend!")
    }
}

pub fn new<'a>(
    backend: Arc<dyn KeyValueDB>,
    rocksdb_database: Option<Arc<RocksDBDatabase>>,
    opts: &'a Options,
) -> (Box<dyn AuthDB>, Reporter<'a>) {
    let (db, counter): (Box<dyn AuthDB>, Box<dyn CounterTrait>) = match opts.algorithm {
        AuthAlgo::RAW => (Box::new(raw::new(backend)), Box::new(Counter::default())),
        AuthAlgo::LVMT => (
            Box::new(lvmt::new(backend, opts)),
            Box::new(LvmtCounter::default()),
        ),
        AuthAlgo::MPT => {
            let mpt_db = mpt::new(backend, opts);
            let counter = MptCounter::from_mpt_db(&mpt_db);
            (Box::new(mpt_db), Box::new(counter))
        }
        AuthAlgo::LMPTS => (open_lmpts(&opts.db_dir), Box::new(Counter::default())),
        AuthAlgo::AMT(x) => {
            let authdb = exaust_construct!(x, backend, opts, 20, 21, 22, 23, 24, 25, 26, 27, 28);
            (authdb, Box::new(Counter::default()))
        }
        AuthAlgo::RAIN => (
            Box::new(rain_mpt::new(backend)),
            Box::new(Counter::default()),
        ),
        AuthAlgo::HOT => {
            // HOT unified entry: determine specific configuration based on --hash-algo, --immediate, --async-flush
            // Default: blake3 + deferred + sync flush
            #[cfg(feature = "async-flush")]
            let async_flush = opts.async_flush;
            #[cfg(not(feature = "async-flush"))]
            let async_flush = false;

            let db: Box<dyn AuthDB> = match (opts.hash_algo, opts.immediate, async_flush) {
                // Immediate mode (not recommended)
                #[cfg(feature = "immediate")]
                (HashAlgo::Blake3, true, _) => {Box::new(hot::new_blake3(backend))},
                #[cfg(feature = "immediate")]
                (HashAlgo::Keccak, true, _) => {Box::new(hot::new_keccak(backend))},

                // Deferred + Async flush
                #[cfg(feature = "async-flush")]
                (HashAlgo::Blake3, false, true) => {
                    Box::new(hot::new_blake3_async_flush(backend, opts.flush_interval))
                }
                #[cfg(feature = "async-flush")]
                (HashAlgo::Keccak, false, true) => {
                    Box::new(hot::new_keccak_async_flush(backend, opts.flush_interval))
                }

                // Deferred + Sync flush (default)
                (HashAlgo::Blake3, false, false) => Box::new(hot::new_blake3_deferred(backend)),
                (HashAlgo::Keccak, false, false) => Box::new(hot::new_keccak_deferred(backend)),

                #[cfg(not(feature = "async-flush"))]
                (_, false, true) => unreachable!(),

                // Immediate mode requested but feature not enabled
                #[cfg(not(feature = "immediate"))]
                (_, true, _) => panic!("Immediate mode requires --features immediate"),
            };
            (db, Box::new(Counter::default()))
        }
    };

    let mut reporter = Reporter::new(opts);
    reporter.set_counter(counter);
    reporter.set_rocksdb_database(rocksdb_database);

    return (db, reporter);
}

macro_rules! exaust_construct {
    ($input: ident, $backend: ident, $opts: ident, $idx:tt $(, $rest:tt)*) => {
        if $input == $idx {
            Box::new(amt::new::<$idx>($backend, $opts)) as Box<dyn AuthDB>
        } else {
            exaust_construct!($input, $backend, $opts, $($rest),*)
        }
    };
    ($input: ident, $backend: ident, $opts: ident, )=>{
        unreachable!("Unsupport index")
    }
}
use exaust_construct;
