//! Shared helpers for the engine tests.
#![allow(dead_code)]

use std::sync::atomic::AtomicBool;
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use blankslate_helper::engine::{Event, JobResult, JobSpec, Method, Verify, run_job};
use blankslate_helper::raw::RawDevice;
use blankslate_helper::testkit::{MemDevice, MemHandle, Script};

pub const KIB: u64 = 1024;
pub const MIB: u64 = 1024 * 1024;
pub const SEED: [u8; 32] = [7; 32];

/// A spec with small blocks and edges so tiny devices exercise every path, and a fixed seed.
pub fn spec(method: Method, verify: Verify) -> JobSpec {
    let mut s = JobSpec::new(method, verify);
    s.block_size = 64 * 1024;
    s.edge_bytes = 128 * KIB;
    s.discard_chunk = MIB;
    s.seed = Some(SEED);
    s.stall_timeout = Duration::from_secs(5);
    s
}

pub fn run(dev: impl RawDevice + 'static, spec: &JobSpec) -> (JobResult, Vec<Event>) {
    let cancel = AtomicBool::new(false);
    run_with_cancel(dev, spec, &cancel)
}

pub fn run_with_cancel(dev: impl RawDevice + 'static, spec: &JobSpec, cancel: &AtomicBool) -> (JobResult, Vec<Event>) {
    let (tx, rx): (_, Receiver<Event>) = channel();
    let result = run_job(Box::new(dev), spec, cancel, &tx);
    drop(tx);
    (result, rx.try_iter().collect())
}

pub fn mem(size: u64, sector: u32, script: Script) -> (MemDevice, MemHandle) {
    let dev = MemDevice::scripted(size, sector, script);
    let handle = dev.handle();
    (dev, handle)
}

/// A tiny xorshift64* generator (std only, as in core's property test).
pub struct Xorshift(pub u64);

impl Xorshift {
    pub fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    pub fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }
}
