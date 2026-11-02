//! Fakes for the engine and for later beads' tests (P1, J1): `FileDevice` (a regular file) and a scriptable
//! `MemDevice`. Behind the `testkit` feature (always on for this crate's own tests) so the production helper
//! does not ship them. Nothing here opens a block device: `FileDevice::open` refuses anything that is not a
//! regular file, and uses only `std::io` (no OS-specific API).

use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::engine::Clock;
use crate::raw::{DiscardResult, IoFault, RawDevice, check_range};

fn fault_of(err: &io::Error) -> IoFault {
    match err.kind() {
        io::ErrorKind::NotConnected => IoFault::Gone,
        io::ErrorKind::Interrupted | io::ErrorKind::WouldBlock => IoFault::Transient,
        _ => IoFault::Bad,
    }
}

/// A clock tests advance by hand; `MemDevice` stalls by advancing it.
#[derive(Clone, Default)]
pub struct FakeClock(Arc<AtomicU64>);

impl FakeClock {
    pub fn advance(&self, d: Duration) {
        self.0
            .fetch_add(u64::try_from(d.as_nanos()).unwrap_or(u64::MAX), Ordering::Relaxed);
    }
}

impl Clock for FakeClock {
    fn now(&self) -> Duration {
        Duration::from_nanos(self.0.load(Ordering::Relaxed))
    }
}

/// A temp file path removed on drop.
pub struct TempPath(pub PathBuf);

impl TempPath {
    pub fn new(tag: &str) -> Self {
        static N: AtomicU64 = AtomicU64::new(0);
        Self(std::env::temp_dir().join(format!(
            "blankslate-testkit-{tag}-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        )))
    }
}

impl Drop for TempPath {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// A regular file standing in for a device.
pub struct FileDevice {
    file: File,
    size: u64,
    sector: u32,
    diskseq: Option<u64>,
}

impl FileDevice {
    /// Creates (or truncates) a regular file of `size` bytes filled with `0xA5`.
    pub fn create(path: &Path, size: u64, sector: u32) -> io::Result<Self> {
        if let Ok(meta) = std::fs::metadata(path)
            && !meta.is_file()
        {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "not a regular file"));
        }
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(true)
            .open(path)?;
        file.write_all(&vec![
            0xA5;
            usize::try_from(size).map_err(|_| io::ErrorKind::InvalidInput)?
        ])?;
        Ok(Self {
            file,
            size,
            sector,
            diskseq: None,
        })
    }

    /// Opens an existing regular file. Anything else (a device node, a directory) is refused before it is
    /// opened.
    pub fn open(path: &Path, sector: u32) -> io::Result<Self> {
        let meta = std::fs::metadata(path)?;
        if !meta.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "FileDevice takes regular files only",
            ));
        }
        let file = OpenOptions::new().read(true).write(true).open(path)?;
        Ok(Self {
            file,
            size: meta.len(),
            sector,
            diskseq: None,
        })
    }

    /// Makes this stand-in report `seq` for `BLKGETDISKSEQ`.
    #[must_use]
    pub fn with_diskseq(mut self, seq: u64) -> Self {
        self.diskseq = Some(seq);
        self
    }
}

impl RawDevice for FileDevice {
    fn size(&self) -> u64 {
        self.size
    }
    fn logical_sector(&self) -> u32 {
        self.sector
    }
    fn write_at(&mut self, off: u64, buf: &[u8]) -> io::Result<usize> {
        check_range(off, buf.len() as u64, self.size, self.sector)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, format!("{e:?}")))?;
        self.file.seek(SeekFrom::Start(off))?;
        self.file.write_all(buf)?;
        Ok(buf.len())
    }
    fn read_at(&mut self, off: u64, buf: &mut [u8]) -> io::Result<usize> {
        check_range(off, buf.len() as u64, self.size, self.sector)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, format!("{e:?}")))?;
        self.file.seek(SeekFrom::Start(off))?;
        self.file.read_exact(buf)?;
        Ok(buf.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        self.file.sync_data()
    }
    fn drop_cache(&mut self) -> io::Result<()> {
        Ok(())
    }
    fn discard(&mut self, _off: u64, _len: u64, _secure: bool) -> io::Result<DiscardResult> {
        Err(io::Error::from(io::ErrorKind::Unsupported))
    }
    fn classify(&self, err: &io::Error) -> IoFault {
        fault_of(err)
    }
    fn is_gone(&self) -> bool {
        false
    }
    fn diskseq(&self) -> io::Result<Option<u64>> {
        Ok(self.diskseq)
    }
}

/// Which discards a `MemDevice` supports.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiscardSupport {
    Both,
    PlainOnly,
    Neither,
}

/// What a `MemDevice` does wrong. All offsets are bytes; a scripted offset applies to any call whose range
/// covers it.
#[derive(Clone, Debug)]
pub struct Script {
    /// Write calls covering `offset` fail `n` times (`u32::MAX`: always).
    pub fail_writes: Vec<(u64, u32)>,
    pub fail_reads: Vec<(u64, u32)>,
    /// Every write call returns at most this many bytes (rounded down to a sector, at least one).
    pub short_writes: Option<usize>,
    /// The first write covering `offset` advances the fake clock by `dur` (needs `with_clock`).
    pub stall: Option<(u64, Duration)>,
    /// A write covering `offset` never returns.
    pub hang_at: Option<u64>,
    /// After this many bytes have been written, the device is gone.
    pub vanish_after: Option<u64>,
    /// Reads covering these offsets return the stored byte XOR 0xFF (a flipped bit that "happened" later).
    pub flip_on_read: Vec<u64>,
    pub discard: DiscardSupport,
    pub fail_flush: bool,
    /// The first `n` write calls fail with a transient (`Interrupted`) error.
    pub interrupt_first_writes: u32,
    /// A write covering `offset` sets the flag, as a user pressing cancel mid-pass would.
    pub cancel_on_write: Option<(Arc<AtomicBool>, u64)>,
    /// What `BLKGETDISKSEQ` reports on the opened device; `None` is a device that cannot say.
    pub diskseq: Option<u64>,
    /// `BLKGETDISKSEQ` fails with an I/O error instead of answering.
    pub diskseq_fails: bool,
}

impl Default for Script {
    fn default() -> Self {
        Self {
            fail_writes: Vec::new(),
            fail_reads: Vec::new(),
            short_writes: None,
            stall: None,
            hang_at: None,
            vanish_after: None,
            flip_on_read: Vec::new(),
            discard: DiscardSupport::Both,
            fail_flush: false,
            interrupt_first_writes: 0,
            cancel_on_write: None,
            diskseq: None,
            diskseq_fails: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Write { off: u64, len: u64 },
    Read { off: u64, len: u64 },
    Flush,
    DropCache,
    Discard { off: u64, len: u64, secure: bool },
}

#[derive(Default)]
struct Shared {
    data: Vec<u8>,
    ops: Vec<Op>,
    violations: usize,
    vanished: bool,
    written: u64,
    fail_writes: HashMap<u64, u32>,
    fail_reads: HashMap<u64, u32>,
    stalled: bool,
    interrupts_left: u32,
}

/// The test's view of a `MemDevice` after the engine has taken ownership of it.
#[derive(Clone)]
pub struct MemHandle(Arc<Mutex<Shared>>);

impl MemHandle {
    pub fn data(&self) -> Vec<u8> {
        self.0.lock().unwrap().data.clone()
    }
    pub fn ops(&self) -> Vec<Op> {
        self.0.lock().unwrap().ops.clone()
    }
    /// Calls the device received outside `[0, size)` or unaligned. Must always be zero.
    pub fn violations(&self) -> usize {
        self.0.lock().unwrap().violations
    }
    pub fn poke(&self, off: usize, byte: u8) {
        self.0.lock().unwrap().data[off] = byte;
    }
}

pub struct MemDevice {
    shared: Arc<Mutex<Shared>>,
    script: Script,
    size: u64,
    sector: u32,
    clock: Option<FakeClock>,
}

impl MemDevice {
    /// A device of `size` bytes filled with `0xA5`.
    pub fn new(size: u64, sector: u32) -> Self {
        Self::scripted(size, sector, Script::default())
    }

    pub fn scripted(size: u64, sector: u32, script: Script) -> Self {
        let shared = Shared {
            data: vec![0xA5; usize::try_from(size).expect("test device fits in memory")],
            fail_writes: script.fail_writes.iter().copied().collect(),
            fail_reads: script.fail_reads.iter().copied().collect(),
            interrupts_left: script.interrupt_first_writes,
            ..Shared::default()
        };
        Self {
            shared: Arc::new(Mutex::new(shared)),
            script,
            size,
            sector,
            clock: None,
        }
    }

    pub fn with_clock(mut self, clock: FakeClock) -> Self {
        self.clock = Some(clock);
        self
    }

    pub fn handle(&self) -> MemHandle {
        MemHandle(self.shared.clone())
    }

    fn range_ok(&self, s: &mut Shared, off: u64, len: u64) -> io::Result<()> {
        if check_range(off, len, self.size, self.sector).is_err() {
            s.violations += 1;
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "out of range"));
        }
        Ok(())
    }
}

fn scripted_failure(map: &mut HashMap<u64, u32>, off: u64, len: u64) -> bool {
    for (at, left) in map.iter_mut() {
        if *at >= off && *at < off + len && *left > 0 {
            if *left != u32::MAX {
                *left -= 1;
            }
            return true;
        }
    }
    false
}

fn gone() -> io::Error {
    io::Error::new(io::ErrorKind::NotConnected, "device vanished")
}

impl RawDevice for MemDevice {
    fn size(&self) -> u64 {
        self.size
    }
    fn logical_sector(&self) -> u32 {
        self.sector
    }

    fn write_at(&mut self, off: u64, buf: &[u8]) -> io::Result<usize> {
        let mut s = self.shared.lock().unwrap();
        s.ops.push(Op::Write {
            off,
            len: buf.len() as u64,
        });
        self.range_ok(&mut s, off, buf.len() as u64)?;
        if s.vanished {
            return Err(gone());
        }
        let end = off + buf.len() as u64;
        if let Some((flag, at)) = &self.script.cancel_on_write
            && *at >= off
            && *at < end
        {
            flag.store(true, Ordering::Relaxed);
        }
        if self.script.hang_at.is_some_and(|h| h >= off && h < end) {
            drop(s);
            loop {
                std::thread::park();
            }
        }
        if let Some((at, dur)) = self.script.stall
            && at >= off
            && at < end
            && !s.stalled
        {
            s.stalled = true;
            if let Some(clock) = &self.clock {
                clock.advance(dur);
            }
        }
        if s.interrupts_left > 0 {
            s.interrupts_left -= 1;
            return Err(io::Error::from(io::ErrorKind::Interrupted));
        }
        if scripted_failure(&mut s.fail_writes, off, buf.len() as u64) {
            return Err(io::Error::other("scripted write failure"));
        }
        let mut n = buf.len();
        if let Some(max) = self.script.short_writes {
            let sector = self.sector as usize;
            n = n.min((max - max % sector).max(sector));
        }
        let at = usize::try_from(off).expect("fits");
        s.data[at..at + n].copy_from_slice(&buf[..n]);
        s.written += n as u64;
        if self.script.vanish_after.is_some_and(|v| s.written >= v) {
            s.vanished = true;
        }
        Ok(n)
    }

    fn read_at(&mut self, off: u64, buf: &mut [u8]) -> io::Result<usize> {
        let mut s = self.shared.lock().unwrap();
        s.ops.push(Op::Read {
            off,
            len: buf.len() as u64,
        });
        self.range_ok(&mut s, off, buf.len() as u64)?;
        if s.vanished {
            return Err(gone());
        }
        if scripted_failure(&mut s.fail_reads, off, buf.len() as u64) {
            return Err(io::Error::other("scripted read failure"));
        }
        let at = usize::try_from(off).expect("fits");
        buf.copy_from_slice(&s.data[at..at + buf.len()]);
        for &flip in &self.script.flip_on_read {
            if flip >= off && flip < off + buf.len() as u64 {
                buf[usize::try_from(flip - off).expect("fits")] ^= 0xFF;
            }
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        let mut s = self.shared.lock().unwrap();
        s.ops.push(Op::Flush);
        if s.vanished {
            return Err(gone());
        }
        if self.script.fail_flush {
            return Err(io::Error::other("scripted flush failure"));
        }
        Ok(())
    }

    fn drop_cache(&mut self) -> io::Result<()> {
        let mut s = self.shared.lock().unwrap();
        s.ops.push(Op::DropCache);
        if s.vanished { Err(gone()) } else { Ok(()) }
    }

    fn discard(&mut self, off: u64, len: u64, secure: bool) -> io::Result<DiscardResult> {
        let mut s = self.shared.lock().unwrap();
        s.ops.push(Op::Discard { off, len, secure });
        self.range_ok(&mut s, off, len)?;
        if s.vanished {
            return Err(gone());
        }
        let supported = match self.script.discard {
            DiscardSupport::Both => true,
            DiscardSupport::PlainOnly => !secure,
            DiscardSupport::Neither => false,
        };
        if !supported {
            return Err(io::Error::from(io::ErrorKind::Unsupported));
        }
        let at = usize::try_from(off).expect("fits");
        let n = usize::try_from(len).expect("fits");
        // Device-defined content after a discard; verify must not depend on it.
        s.data[at..at + n].fill(0xDD);
        Ok(DiscardResult { secure })
    }

    fn classify(&self, err: &io::Error) -> IoFault {
        fault_of(err)
    }

    fn is_gone(&self) -> bool {
        self.shared.lock().unwrap().vanished
    }

    fn diskseq(&self) -> io::Result<Option<u64>> {
        if self.script.diskseq_fails {
            return Err(io::Error::other("diskseq query failed"));
        }
        Ok(self.script.diskseq)
    }
}
