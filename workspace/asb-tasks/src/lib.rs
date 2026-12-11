pub mod read_then_write;
pub mod real_trace;

use asb_options::{Options, Workload};
use rand::prelude::*;
use std::sync::Arc;

pub use read_then_write::ReadThenWrite;
pub use real_trace::RealTrace;

type Key = Vec<u8>;
type Value = Vec<u8>;

pub fn tasks(opts: &Options) -> Arc<dyn TaskTrait> {
    match opts.workload {
        Some(Workload::Trace) => Arc::new(RealTrace::new(opts, opts.warmup_from.is_none())),
        Some(Workload::Uniform) => Arc::new(UniformUnitTask::new(opts)),
        Some(Workload::Attack) => {
            panic!("--workload attack requires pre-mined attack slots; use `nhot-eval` for E4 attack runs")
        }
        None => {
            if opts.real_trace {
                Arc::new(RealTrace::new(opts, opts.warmup_from.is_none()))
            } else {
                Arc::new(ReadThenWrite::<rand_pcg::Pcg64>::new(opts))
            }
        }
    }
}

pub struct UniformUnitTask {
    pub total_keys: usize,
    pub unit_writes: usize,
    pub seed: u64,
}

impl UniformUnitTask {
    pub fn new(opts: &Options) -> Self {
        let unit_writes = ((opts.unit_gas / 7750) as usize).max(1);
        Self {
            total_keys: opts.total_keys,
            unit_writes,
            seed: opts.seed,
        }
    }
}

impl TaskTrait for UniformUnitTask {
    fn warmup<'a>(&'a self) -> Box<dyn Iterator<Item = Events> + 'a> {
        let mut random = rand_pcg::Pcg64::seed_from_u64(self.seed + 1);
        let mut keys: Vec<usize> = (0..self.total_keys).collect();
        keys.shuffle(&mut random);
        let mut out = Vec::new();
        for chunk in keys.chunks(50_000) {
            let events = chunk
                .iter()
                .map(|k| Event::Write(hash(&k.to_be_bytes()).to_vec(), random.gen::<[u8; 32]>().to_vec()))
                .collect();
            out.push(Events(events));
        }
        Box::new(out.into_iter())
    }

    fn tasks(&self) -> Box<dyn Iterator<Item = Events>> {
        let total = self.total_keys;
        let writes = self.unit_writes;
        let mut rng = rand_pcg::Pcg64::seed_from_u64(self.seed + 100);
        let iter = (0usize..).map(move |_| {
            let mut chosen = std::collections::HashSet::with_capacity(writes * 2);
            let mut evs = Vec::with_capacity(writes);
            while evs.len() < writes {
                let idx = rng.gen_range(0, total);
                if chosen.insert(idx) {
                    evs.push(Event::Write(
                        hash(&idx.to_be_bytes()).to_vec(),
                        rng.gen::<[u8; 32]>().to_vec(),
                    ));
                }
            }
            Events(evs)
        });
        Box::new(iter)
    }
}

pub trait TaskTrait {
    fn warmup<'a>(&'a self) -> Box<dyn Iterator<Item = Events> + 'a> {
        Box::new(NoopIter)
    }
    fn tasks<'a>(&'a self) -> Box<dyn Iterator<Item = Events> + 'a>;
}

pub enum Event {
    Read(Key),
    Write(Key, Value),
}

pub struct Events(pub Vec<Event>);

fn hash(input: &[u8]) -> [u8; 32] {
    keccak_hash::keccak(input).0
}

pub struct NoopIter;

impl Iterator for NoopIter {
    type Item = Events;

    fn next(&mut self) -> Option<Self::Item> {
        None
    }
}
