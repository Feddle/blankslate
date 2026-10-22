//! Verify (PRD §6.1): read back what the final pass wrote and compare it with the regenerated content.
//!
//! The rule: verify covers exactly the ranges the last pass wrote (quick and discard: the head and tail
//! regions; multipass: the final zero pass). Sampled verify reads those edge regions plus about 1% of the device
//! in `SAMPLE_BLOCK` blocks at offsets drawn lazily from a seeded `ChaCha20` stream. Sectors recorded as bad
//! writes are skipped, and read failures are recorded as unreadable instead of as mismatches.

use rand_chacha::ChaCha20Rng;
use rand_core::{Rng, SeedableRng};

use super::pass::Step;
use super::ranges::edge_regions;
use super::source::{Source, derive};
use super::{Job, MAX_MISMATCH_OFFSETS, PassPlan, Phase, RETRIES, SAMPLE_BLOCK, Stop, Verify, VerifyOutcome};
use crate::raw::IoFault;

#[derive(Default)]
pub(crate) struct Tally {
    mismatched: u64,
    first: Vec<u64>,
}

impl Job<'_> {
    /// Runs verify and leaves its findings in `self.verify`, also when it stops early: mismatches and unreadable
    /// ranges found before a cancel, a removal, a stall or the unreadable-sector cap are not dropped.
    pub(super) fn verify_phase(&mut self, plan: &PassPlan) -> Result<(), Stop> {
        let result = self.verify_scan(plan);
        let found = self.vtally.mismatched > 0 || !self.vunread.is_empty();
        if result.is_ok() || found {
            self.verify = if found {
                VerifyOutcome::Failed {
                    mismatched_bytes: self.vtally.mismatched,
                    first_offsets: std::mem::take(&mut self.vtally.first),
                    unreadable: self.vunread.as_slice().to_vec(),
                }
            } else {
                VerifyOutcome::Passed
            };
        }
        result
    }

    fn verify_scan(&mut self, plan: &PassPlan) -> Result<(), Stop> {
        match self.io.drop_cache()? {
            Ok(()) => {}
            Err(e) if e.fault == IoFault::Gone => return Err(Stop::Removed),
            Err(e) => {
                return Err(Stop::Failed(format!(
                    "could not drop the cache before verify: {}",
                    e.text
                )));
            }
        }
        let whole = plan.regions == [(0, self.size)];
        let want_sampled = self.spec.verify == Verify::Sampled;
        let block = self.spec.block_size as u64;
        let sample_block = (SAMPLE_BLOCK as u64).min(block);
        let mut regions = if want_sampled && whole {
            edge_regions(self.size, self.spec.edge_bytes)
        } else {
            plan.regions.clone()
        };
        let samples = if want_sampled && whole {
            ((self.size / 100) / sample_block).max(1).min(self.size / sample_block)
        } else {
            0
        };
        let total = regions.iter().map(|r| r.1).sum::<u64>() + samples * sample_block;
        self.prog.begin(Phase::Verify, total);
        let mut source = Source::new(plan.source);
        for (start, len) in regions.drain(..) {
            let mut off = start;
            while off < start + len {
                let n = block.min(start + len - off);
                self.verify_block(&mut source, off, usize::try_from(n).expect("a block fits in memory"))?;
                off += n;
            }
        }
        if samples > 0 {
            let slots = self.size / sample_block;
            let mut rng = ChaCha20Rng::from_seed(derive(&self.master, 3));
            for _ in 0..samples {
                let off = (rng.next_u64() % slots) * sample_block;
                self.verify_block(
                    &mut source,
                    off,
                    usize::try_from(sample_block).expect("a block fits in memory"),
                )?;
            }
        }
        self.prog.end();
        Ok(())
    }

    fn verify_block(&mut self, source: &mut Source, off: u64, len: usize) -> Result<(), Stop> {
        self.check_cancel()?;
        // Expected content goes in the write buffer, which is idle during verify.
        let want = self.wbuf.as_mut().expect("write buffer is home");
        source.fill(off, &mut want.as_mut_slice()[..len]);
        if self.read_with_retries(off, 0, len)? {
            self.compare(off, 0, len);
        } else {
            if self.io.is_gone()? {
                return Err(Stop::Removed);
            }
            let sector = self.sector as usize;
            for s in (0..len).step_by(sector) {
                self.check_cancel()?;
                if self.bad.overlaps(off + s as u64, sector as u64) {
                    continue;
                }
                if self.read_with_retries(off + s as u64, s, sector)? {
                    self.compare(off + s as u64, s, sector);
                } else if self.vunread.add(off + s as u64, sector as u64).is_err() {
                    return Err(Stop::Failed("too many unreadable sectors".into()));
                }
                self.prog.tick();
            }
        }
        self.prog.advance(len as u64);
        Ok(())
    }

    /// Compares `vbuf[start..start+len]` with `wbuf[start..start+len]`, skipping sectors known to be bad.
    fn compare(&mut self, off: u64, start: usize, len: usize) {
        let got = &self.vbuf.as_ref().expect("verify buffer is home").as_slice()[start..start + len];
        let want = &self.wbuf.as_ref().expect("write buffer is home").as_slice()[start..start + len];
        let tally = &mut self.vtally;
        if got == want {
            return;
        }
        let sector = self.sector as usize;
        for (i, (g, w)) in got.chunks(sector).zip(want.chunks(sector)).enumerate() {
            let at = off + (i * sector) as u64;
            if g == w || self.bad.overlaps(at, sector as u64) {
                continue;
            }
            for (j, (a, b)) in g.iter().zip(w).enumerate() {
                if a != b {
                    tally.mismatched += 1;
                    if tally.first.len() < MAX_MISMATCH_OFFSETS {
                        tally.first.push(at + j as u64);
                    }
                }
            }
        }
    }

    fn read_with_retries(&mut self, off: u64, start: usize, len: usize) -> Result<bool, Stop> {
        let sector = self.sector as usize;
        let (mut pos, mut attempts, mut transient) = (0usize, 0, 0);
        while pos < len {
            let buf = self.vbuf.take().expect("verify buffer is home");
            let (buf, r) = self.io.read(off + pos as u64, buf, start + pos, len - pos)?;
            self.vbuf = Some(buf);
            match r {
                Ok(n) if n - n % sector > 0 => pos += (n - n % sector).min(len - pos),
                Ok(_) => attempts += 1,
                Err(e) => match Self::fault_step(&e, &mut transient)? {
                    Step::Retry => continue,
                    Step::Failed => attempts += 1,
                },
            }
            if attempts >= RETRIES {
                return Ok(false);
            }
        }
        Ok(true)
    }
}
