//! The device abstraction (PRD §6.1). OS-specific code lives in this directory only; `open_device` is the one
//! item that picks a platform.

use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

#[cfg(target_os = "linux")]
pub mod linux;

/// Required alignment of every buffer handed to a device (covers 4Kn sectors and `O_DIRECT`).
pub const BUF_ALIGN: usize = 4096;

/// What a failed device call means for the job; decided by the device, never by errno in the engine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IoFault {
    /// The device is gone (unplugged, medium removed). The job ends as `Removed`.
    Gone,
    /// Interrupted or would-block: retry without spending an attempt.
    Transient,
    /// A media or I/O error at this range: retried, then split into sectors.
    Bad,
}

/// Which discard the device performed. A plain discard is not a secure erase, so history must say which ran.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DiscardResult {
    pub secure: bool,
}

/// A raw block device or a stand-in for one. All offsets and lengths are bytes; the engine only issues
/// sector-aligned, in-bounds calls (`check_range`). A failed call returns `io::Error`; `ErrorKind::Unsupported`
/// from `discard` means the device cannot do that kind of discard.
///
/// This deviates from the design's trait in two ways, both from the plan review: `discard` takes a range so
/// it passes the same bounds guard as writes, and `classify` / `is_gone` keep errno knowledge in `raw`.
pub trait RawDevice: Send {
    fn size(&self) -> u64;
    fn logical_sector(&self) -> u32;
    fn write_at(&mut self, off: u64, buf: &[u8]) -> io::Result<usize>;
    fn read_at(&mut self, off: u64, buf: &mut [u8]) -> io::Result<usize>;
    /// `fdatasync`: everything written so far is on the medium when this returns `Ok`.
    fn flush(&mut self) -> io::Result<()>;
    /// `BLKFLSBUF`: drop cached pages so the next read comes from the medium.
    fn drop_cache(&mut self) -> io::Result<()>;
    fn discard(&mut self, off: u64, len: u64, secure: bool) -> io::Result<DiscardResult>;
    fn classify(&self, err: &io::Error) -> IoFault;
    /// A cheap probe that does not touch data: true when the device has gone away.
    fn is_gone(&self) -> bool;
    /// `BLKGETDISKSEQ` on the opened device: the kernel's sequence number for this disk instance. `None` when the
    /// device cannot say (a regular file, or a kernel before 5.15 answering `ENOTTY`).
    fn diskseq(&self) -> io::Result<Option<u64>> {
        Ok(None)
    }
}

/// Why a range was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RangeError {
    Empty,
    Unaligned,
    OutOfBounds,
}

/// The one bounds rule (PRD §5.4): `[off, off+len)` lies inside `[0, size)` and is sector-aligned.
pub fn check_range(off: u64, len: u64, size: u64, sector: u32) -> Result<(), RangeError> {
    let sector = u64::from(sector.max(1));
    if len == 0 {
        return Err(RangeError::Empty);
    }
    if !off.is_multiple_of(sector) || !len.is_multiple_of(sector) {
        return Err(RangeError::Unaligned);
    }
    match off.checked_add(len) {
        Some(end) if end <= size => Ok(()),
        _ => Err(RangeError::OutOfBounds),
    }
}

/// Counts live and peak buffer bytes for one job (the 16 MiB per-job budget, PRD §3.4).
#[derive(Clone, Default, Debug)]
pub struct BufBudget {
    live: Arc<AtomicUsize>,
    peak: Arc<AtomicUsize>,
}

impl BufBudget {
    pub fn peak(&self) -> usize {
        self.peak.load(Ordering::Relaxed)
    }
    fn add(&self, n: usize) {
        let now = self.live.fetch_add(n, Ordering::Relaxed) + n;
        self.peak.fetch_max(now, Ordering::Relaxed);
    }
    fn sub(&self, n: usize) {
        self.live.fetch_sub(n, Ordering::Relaxed);
    }
}

/// A buffer whose usable slice starts on a `BUF_ALIGN` boundary. Over-allocates a `Vec` and offsets into it,
/// so it needs no `unsafe`.
pub struct AlignedBuf {
    mem: Vec<u8>,
    start: usize,
    len: usize,
    budget: BufBudget,
}

impl AlignedBuf {
    pub fn new(len: usize, budget: &BufBudget) -> Self {
        let mem = vec![0u8; len + BUF_ALIGN];
        let start = mem.as_ptr().align_offset(BUF_ALIGN);
        budget.add(mem.capacity());
        Self {
            mem,
            start,
            len,
            budget: budget.clone(),
        }
    }
    pub fn len(&self) -> usize {
        self.len
    }
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
    pub fn as_slice(&self) -> &[u8] {
        &self.mem[self.start..self.start + self.len]
    }
    pub fn as_mut_slice(&mut self) -> &mut [u8] {
        &mut self.mem[self.start..self.start + self.len]
    }
}

impl Drop for AlignedBuf {
    fn drop(&mut self) {
        self.budget.sub(self.mem.capacity());
    }
}

/// Opens a real block device for exclusive, direct I/O. The only platform `cfg` outside tests.
#[cfg(target_os = "linux")]
pub fn open_device(path: &std::path::Path) -> io::Result<Box<dyn RawDevice>> {
    Ok(Box::new(linux::LinuxDevice::open(path)?))
}

/// Opens `/dev/<kernel_name>` for a name from the helper's own snapshot. A name that is not a plain kernel name
/// (letters and digits) is refused, so no caller-supplied string can steer the path.
pub fn open_by_name(kernel_name: &str) -> io::Result<Box<dyn RawDevice>> {
    let plain =
        !kernel_name.is_empty() && kernel_name.len() <= 32 && kernel_name.bytes().all(|b| b.is_ascii_alphanumeric());
    if !plain {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "not a kernel device name"));
    }
    open_device(&std::path::Path::new("/dev").join(kernel_name))
}

#[cfg(not(target_os = "linux"))]
pub fn open_device(_path: &std::path::Path) -> io::Result<Box<dyn RawDevice>> {
    Err(io::Error::from(io::ErrorKind::Unsupported))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_range_accepts_exactly_the_aligned_in_bounds_ranges() {
        assert_eq!(check_range(0, 512, 1024, 512), Ok(()));
        assert_eq!(check_range(512, 512, 1024, 512), Ok(()));
        assert_eq!(check_range(512, 1024, 1024, 512), Err(RangeError::OutOfBounds));
        assert_eq!(check_range(1024, 512, 1024, 512), Err(RangeError::OutOfBounds));
        assert_eq!(
            check_range(u64::MAX - 511, 512, u64::MAX, 512),
            Err(RangeError::OutOfBounds)
        );
        assert_eq!(
            check_range(512, u64::MAX - 511, u64::MAX, 512),
            Err(RangeError::OutOfBounds)
        );
        assert_eq!(check_range(0, 0, 1024, 512), Err(RangeError::Empty));
        assert_eq!(check_range(1, 512, 1024, 512), Err(RangeError::Unaligned));
        assert_eq!(check_range(0, 100, 1024, 512), Err(RangeError::Unaligned));
    }

    #[test]
    fn aligned_buf_is_aligned_and_counted() {
        let budget = BufBudget::default();
        let a = AlignedBuf::new(8192, &budget);
        let b = AlignedBuf::new(4096, &budget);
        assert_eq!(a.as_slice().as_ptr() as usize % BUF_ALIGN, 0);
        assert_eq!(b.as_slice().as_ptr() as usize % BUF_ALIGN, 0);
        assert_eq!(a.len(), 8192);
        let peak = budget.peak();
        assert!(peak >= 8192 + 4096 + 2 * BUF_ALIGN);
        drop(a);
        drop(b);
        assert_eq!(budget.peak(), peak, "peak survives the drops");
        let _c = AlignedBuf::new(4096, &budget);
        assert_eq!(budget.peak(), peak);
    }
}
