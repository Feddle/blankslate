//! The I/O guard: every device call goes through here (PRD §5.4, §6.2).
//!
//! Each job owns one I/O worker thread that holds the device. The job thread sends a request and waits at most
//! `stall_timeout` for the reply, so a call that never returns (a pulled or locked-up USB stick) ends the job
//! as `Unresponsive`; the worker and its fd are abandoned. Every range is bounds-checked before it is sent.

use std::io;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::Duration;

use crate::raw::{AlignedBuf, DiscardResult, IoFault, RawDevice, check_range};

use super::Stop;
use super::clock::Clock;

pub struct IoErr {
    pub kind: io::ErrorKind,
    pub fault: IoFault,
    pub text: String,
}

enum Req {
    Write {
        off: u64,
        buf: AlignedBuf,
        start: usize,
        len: usize,
    },
    Read {
        off: u64,
        buf: AlignedBuf,
        start: usize,
        len: usize,
    },
    Flush,
    DropCache,
    Discard {
        off: u64,
        len: u64,
        secure: bool,
    },
    IsGone,
}

pub enum Done {
    Bytes(usize),
    Unit,
    Discard(DiscardResult),
    Gone(bool),
}

struct Reply {
    result: Result<Done, IoErr>,
    buf: Option<AlignedBuf>,
}

pub struct Io {
    tx: Sender<Req>,
    rx: Receiver<Reply>,
    size: u64,
    sector: u32,
    stall: Duration,
    clock: Arc<dyn Clock>,
}

fn err(dev: &dyn RawDevice, e: &io::Error) -> IoErr {
    IoErr {
        kind: e.kind(),
        fault: dev.classify(e),
        text: e.to_string(),
    }
}

fn serve(mut dev: Box<dyn RawDevice>, rx: &Receiver<Req>, tx: &Sender<Reply>) {
    while let Ok(req) = rx.recv() {
        let reply = match req {
            Req::Write { off, buf, start, len } => {
                let r = dev.write_at(off, &buf.as_slice()[start..start + len]);
                Reply {
                    result: r.map(Done::Bytes).map_err(|e| err(dev.as_ref(), &e)),
                    buf: Some(buf),
                }
            }
            Req::Read {
                off,
                mut buf,
                start,
                len,
            } => {
                let r = dev.read_at(off, &mut buf.as_mut_slice()[start..start + len]);
                Reply {
                    result: r.map(Done::Bytes).map_err(|e| err(dev.as_ref(), &e)),
                    buf: Some(buf),
                }
            }
            Req::Flush => Reply {
                result: dev.flush().map(|()| Done::Unit).map_err(|e| err(dev.as_ref(), &e)),
                buf: None,
            },
            Req::DropCache => Reply {
                result: dev.drop_cache().map(|()| Done::Unit).map_err(|e| err(dev.as_ref(), &e)),
                buf: None,
            },
            Req::Discard { off, len, secure } => Reply {
                result: dev
                    .discard(off, len, secure)
                    .map(Done::Discard)
                    .map_err(|e| err(dev.as_ref(), &e)),
                buf: None,
            },
            Req::IsGone => Reply {
                result: Ok(Done::Gone(dev.is_gone())),
                buf: None,
            },
        };
        if tx.send(reply).is_err() {
            return;
        }
    }
}

impl Io {
    pub fn start(dev: Box<dyn RawDevice>, stall: Duration, clock: Arc<dyn Clock>) -> Self {
        let (size, sector) = (dev.size(), dev.logical_sector());
        let (req_tx, req_rx) = channel();
        let (rep_tx, rep_rx) = channel();
        // Detached on purpose: if a call hangs, the thread is abandoned with its fd (see module docs).
        std::thread::Builder::new()
            .name("blankslate-io".into())
            .spawn(move || serve(dev, &req_rx, &rep_tx))
            .expect("spawn io worker");
        Self {
            tx: req_tx,
            rx: rep_rx,
            size,
            sector,
            stall,
            clock,
        }
    }

    fn bounds(&self, off: u64, len: u64) -> Result<(), Stop> {
        match check_range(off, len, self.size, self.sector) {
            Ok(()) => Ok(()),
            Err(e) => {
                debug_assert!(false, "engine issued a bad range {off}+{len}: {e:?}");
                Err(Stop::Failed(format!("internal: refused range {off}+{len} ({e:?})")))
            }
        }
    }

    fn call(&mut self, req: Req) -> Result<Reply, Stop> {
        let t0 = self.clock.now();
        self.tx
            .send(req)
            .map_err(|_| Stop::Failed("io worker is gone".into()))?;
        let reply = match self.rx.recv_timeout(self.stall) {
            Ok(r) => r,
            Err(RecvTimeoutError::Timeout) => return Err(Stop::Unresponsive),
            Err(RecvTimeoutError::Disconnected) => return Err(Stop::Failed("io worker died".into())),
        };
        if self.clock.now().saturating_sub(t0) > self.stall {
            return Err(Stop::Unresponsive);
        }
        Ok(reply)
    }

    /// Writes `buf[start..start+len]` at `off`. Returns the buffer and the bytes written or the error.
    pub fn write(
        &mut self,
        off: u64,
        buf: AlignedBuf,
        start: usize,
        len: usize,
    ) -> Result<(AlignedBuf, Result<usize, IoErr>), Stop> {
        self.bounds(off, len as u64)?;
        let r = self.call(Req::Write { off, buf, start, len })?;
        let buf = r.buf.expect("write returns its buffer");
        Ok((buf, r.result.map(bytes)))
    }

    pub fn read(
        &mut self,
        off: u64,
        buf: AlignedBuf,
        start: usize,
        len: usize,
    ) -> Result<(AlignedBuf, Result<usize, IoErr>), Stop> {
        self.bounds(off, len as u64)?;
        let r = self.call(Req::Read { off, buf, start, len })?;
        let buf = r.buf.expect("read returns its buffer");
        Ok((buf, r.result.map(bytes)))
    }

    pub fn flush(&mut self) -> Result<Result<(), IoErr>, Stop> {
        Ok(self.call(Req::Flush)?.result.map(|_| ()))
    }

    pub fn drop_cache(&mut self) -> Result<Result<(), IoErr>, Stop> {
        Ok(self.call(Req::DropCache)?.result.map(|_| ()))
    }

    pub fn discard(&mut self, off: u64, len: u64, secure: bool) -> Result<Result<DiscardResult, IoErr>, Stop> {
        self.bounds(off, len)?;
        Ok(self.call(Req::Discard { off, len, secure })?.result.map(|d| match d {
            Done::Discard(r) => r,
            _ => unreachable!("discard replies with a discard result"),
        }))
    }

    pub fn is_gone(&mut self) -> Result<bool, Stop> {
        Ok(matches!(self.call(Req::IsGone)?.result, Ok(Done::Gone(true))))
    }
}

#[allow(clippy::needless_pass_by_value)]
fn bytes(d: Done) -> usize {
    match d {
        Done::Bytes(n) => n,
        _ => unreachable!("read/write reply with a byte count"),
    }
}
