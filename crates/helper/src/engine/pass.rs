//! Discard, write passes and flush (PRD §6.1, §6.2).

use std::io::ErrorKind;

use crate::raw::{DiscardResult, IoFault};

use super::io::IoErr;
use super::source::Source;
use super::{Job, PassPlan, Phase, RETRIES, Stop};

/// Interrupted/transient errors are retried without spending an attempt, but not forever.
const MAX_TRANSIENT: u32 = 100;

impl Job<'_> {
    pub(super) fn discard_phase(&mut self) -> Result<(), Stop> {
        self.prog.begin(Phase::Discard, self.size);
        let mut secure = true;
        let mut off = 0;
        while off < self.size {
            self.check_cancel()?;
            let len = self.spec.discard_chunk.min(self.size - off);
            let done = loop {
                match self.io.discard(off, len, secure)? {
                    Ok(done) => break done,
                    Err(e) if e.kind == ErrorKind::Unsupported && secure && off == 0 => secure = false,
                    Err(e) if e.kind == ErrorKind::Unsupported => {
                        return Err(Stop::Failed("device does not support discard".into()));
                    }
                    Err(e) if e.fault == IoFault::Gone => return Err(Stop::Removed),
                    Err(e) => return Err(Stop::Failed(format!("discard failed at {off}: {}", e.text))),
                }
            };
            self.discard = Some(DiscardResult { secure: done.secure });
            off += len;
            self.bytes_written += len;
            self.prog.advance(len);
        }
        self.prog.end();
        Ok(())
    }

    pub(super) fn write_pass(&mut self, plan: &PassPlan, n: u8, of: u8) -> Result<(), Stop> {
        let total: u64 = plan.regions.iter().map(|r| r.1).sum();
        self.prog.begin(Phase::Pass { n, of }, total);
        let mut source = Source::new(plan.source);
        let block = self.spec.block_size as u64;
        for &(start, len) in &plan.regions {
            let end = start + len;
            let mut off = start;
            while off < end {
                self.check_cancel()?;
                let n = block.min(end - off);
                let n_bytes = usize::try_from(n).expect("a block fits in memory");
                let buf = self.wbuf.as_mut().expect("write buffer is home");
                source.fill(off, &mut buf.as_mut_slice()[..n_bytes]);
                self.write_block(off, n_bytes)?;
                off += n;
                self.bytes_written += n;
                self.prog.advance(n);
            }
        }
        self.prog.end();
        Ok(())
    }

    pub(super) fn flush_phase(&mut self) -> Result<(), Stop> {
        self.prog.begin(Phase::Flush, 0);
        match self.io.flush()? {
            Ok(()) => {
                self.prog.end();
                Ok(())
            }
            Err(e) if e.fault == IoFault::Gone => Err(Stop::Removed),
            Err(e) => Err(Stop::Failed(format!("flush failed: {}", e.text))),
        }
    }

    /// Writes `wbuf[..len]` at `off`: three attempts, then device-gone probe, then sector by sector with the
    /// failing sectors recorded as bad ranges.
    fn write_block(&mut self, off: u64, len: usize) -> Result<(), Stop> {
        if self.write_with_retries(off, 0, len)? {
            return Ok(());
        }
        if self.io.is_gone()? {
            return Err(Stop::Removed);
        }
        let sector = self.sector as usize;
        let mut any_ok = false;
        for s in (0..len).step_by(sector) {
            self.check_cancel()?;
            if self.write_with_retries(off + s as u64, s, sector)? {
                any_ok = true;
            } else if self.bad.add(off + s as u64, sector as u64).is_err() {
                return Err(Stop::Failed("too many bad sectors".into()));
            }
            self.prog.tick();
        }
        if !any_ok && self.io.is_gone()? {
            return Err(Stop::Removed);
        }
        Ok(())
    }

    /// `Ok(true)` once `[off, off+len)` is fully written from `wbuf[start..]`; `Ok(false)` after `RETRIES`
    /// failed attempts. Short writes continue where they stopped.
    fn write_with_retries(&mut self, off: u64, start: usize, len: usize) -> Result<bool, Stop> {
        let sector = self.sector as usize;
        let (mut pos, mut attempts, mut transient) = (0usize, 0, 0);
        while pos < len {
            let buf = self.wbuf.take().expect("write buffer is home");
            let (buf, r) = self.io.write(off + pos as u64, buf, start + pos, len - pos)?;
            self.wbuf = Some(buf);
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

    /// Shared by writes and reads: a gone device ends the job, a transient error is free, anything else is an
    /// attempt.
    pub(super) fn fault_step(e: &IoErr, transient: &mut u32) -> Result<Step, Stop> {
        match e.fault {
            IoFault::Gone => Err(Stop::Removed),
            IoFault::Transient if *transient < MAX_TRANSIENT => {
                *transient += 1;
                Ok(Step::Retry)
            }
            _ => Ok(Step::Failed),
        }
    }
}

pub(super) enum Step {
    Retry,
    Failed,
}
