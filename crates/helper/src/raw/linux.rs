//! The Linux block device (PRD §6.1). The only file in the workspace allowed `unsafe`: it is confined to the
//! `ioctl` calls. Reads, writes and `fdatasync` go through safe `std` APIs (`FileExt`, `sync_data`), so the same
//! code path is exercised on a regular file in tests; the test-only `from_file` picks ioctls only for real block devices.

#![allow(unsafe_code)]

use std::fs::{File, OpenOptions};
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{FileExt, FileTypeExt, OpenOptionsExt};
use std::path::Path;

use super::{DiscardResult, IoFault, RawDevice};

// ioctl numbers from <linux/fs.h>, written out because libc does not export them all. They use the generic
// Linux encoding (`_IO(0x12, n)`, `_IOR(0x12, 114, size_t)`), which holds on x86 and ARM.
const BLKFLSBUF: u64 = 0x1261;
const BLKSSZGET: u64 = 0x1268;
const BLKDISCARD: u64 = 0x1277;
const BLKPBSZGET: u64 = 0x127b;
const BLKSECDISCARD: u64 = 0x127d;
const BLKGETSIZE64: u64 = 0x8008_1272;
/// `_IOR(0x12, 128, __u64)`, Linux 5.15 and later.
const BLKGETDISKSEQ: u64 = 0x8008_1280;

/// `O_RDWR | O_EXCL | O_DIRECT | O_CLOEXEC`: exclusive (EBUSY if mounted or claimed), unbuffered, not inherited.
pub fn open_flags() -> i32 {
    libc::O_EXCL | libc::O_DIRECT | libc::O_CLOEXEC
}

pub struct LinuxDevice {
    file: File,
    block: bool,
    size: u64,
    logical: u32,
    physical: u32,
}

impl LinuxDevice {
    /// Opens a block device. Anything else is refused before it is opened for writing, and checked again on the
    /// open file, so the production helper never writes to a regular file or a path swapped in after the check.
    pub fn open(path: &Path) -> io::Result<Self> {
        if !std::fs::metadata(path)?.file_type().is_block_device() {
            return Err(not_a_block_device());
        }
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(open_flags())
            .open(path)?;
        if !file.metadata()?.file_type().is_block_device() {
            return Err(not_a_block_device());
        }
        Self::from_file(file)
    }

    /// Wraps an already open file. A block device is sized and probed with ioctls; a regular file uses its
    /// length and 512-byte sectors. Only the unit tests use the regular-file path; `open` never reaches it.
    fn from_file(file: File) -> io::Result<Self> {
        let meta = file.metadata()?;
        if meta.file_type().is_block_device() {
            let size = ioctl_u64(&file, BLKGETSIZE64)?;
            let logical = ioctl_u32(&file, BLKSSZGET)?;
            let physical = ioctl_u32(&file, BLKPBSZGET).unwrap_or(logical);
            Ok(Self {
                file,
                block: true,
                size,
                logical,
                physical,
            })
        } else if meta.is_file() {
            Ok(Self {
                file,
                block: false,
                size: meta.len(),
                logical: 512,
                physical: 512,
            })
        } else {
            Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "not a block device or regular file",
            ))
        }
    }

    pub fn physical_sector(&self) -> u32 {
        self.physical
    }
}

fn not_a_block_device() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, "not a block device")
}

fn ioctl_u64(file: &File, request: u64) -> io::Result<u64> {
    let mut value: u64 = 0;
    // SAFETY: `request` is a read-only query (`BLKGETSIZE64` or `BLKGETDISKSEQ`) that writes one `u64` through
    // the pointer, which points at a live local; the fd is valid for the lifetime of `file`.
    let rc = unsafe { libc::ioctl(file.as_raw_fd(), request as _, &raw mut value) };
    if rc < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(value)
    }
}

fn ioctl_u32(file: &File, request: u64) -> io::Result<u32> {
    let mut value: libc::c_int = 0;
    // SAFETY: `request` is a sector-size query that writes one `c_int` through the pointer, which points at a
    // live local; the fd is valid for the lifetime of `file`.
    let rc = unsafe { libc::ioctl(file.as_raw_fd(), request as _, &raw mut value) };
    if rc < 0 {
        Err(io::Error::last_os_error())
    } else {
        u32::try_from(value).map_err(|_| io::Error::from(io::ErrorKind::InvalidData))
    }
}

fn ioctl_none(file: &File, request: u64) -> io::Result<()> {
    // SAFETY: `request` is `BLKFLSBUF`, which takes no argument; the fd is valid for the lifetime of `file`.
    let rc = unsafe { libc::ioctl(file.as_raw_fd(), request as _, 0) };
    if rc < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

fn ioctl_range(file: &File, request: u64, off: u64, len: u64) -> io::Result<()> {
    let range: [u64; 2] = [off, len];
    // SAFETY: `request` is `BLKDISCARD` or `BLKSECDISCARD`, which read two `u64`s (start, length) through the
    // pointer; it points at a live two-element array, and the fd is valid for the lifetime of `file`.
    let rc = unsafe { libc::ioctl(file.as_raw_fd(), request as _, range.as_ptr()) };
    if rc < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

impl RawDevice for LinuxDevice {
    fn size(&self) -> u64 {
        self.size
    }

    fn logical_sector(&self) -> u32 {
        self.logical
    }

    fn write_at(&mut self, off: u64, buf: &[u8]) -> io::Result<usize> {
        self.file.write_at(buf, off)
    }

    fn read_at(&mut self, off: u64, buf: &mut [u8]) -> io::Result<usize> {
        self.file.read_at(buf, off)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.sync_data()
    }

    fn drop_cache(&mut self) -> io::Result<()> {
        if self.block {
            let r = ioctl_none(&self.file, BLKFLSBUF);
            // BLKFLSBUF needs CAP_SYS_ADMIN, which the real helper has under pkexec but the loop-device suite's
            // helper (run as the user, PRD §11) does not. Every read is O_DIRECT, so the verify reads the medium
            // regardless. A release build keeps the error.
            #[cfg(feature = "test-devices")]
            if r.as_ref().is_err_and(|e| e.kind() == io::ErrorKind::PermissionDenied) {
                return Ok(());
            }
            r
        } else {
            Ok(())
        }
    }

    fn discard(&mut self, off: u64, len: u64, secure: bool) -> io::Result<DiscardResult> {
        if !self.block {
            return Err(io::Error::from(io::ErrorKind::Unsupported));
        }
        let request = if secure { BLKSECDISCARD } else { BLKDISCARD };
        match ioctl_range(&self.file, request, off, len) {
            Ok(()) => Ok(DiscardResult { secure }),
            Err(e) if matches!(e.raw_os_error(), Some(libc::EOPNOTSUPP | libc::ENOTTY)) => {
                Err(io::Error::from(io::ErrorKind::Unsupported))
            }
            Err(e) => Err(e),
        }
    }

    fn classify(&self, err: &io::Error) -> IoFault {
        match err.raw_os_error() {
            Some(libc::ENODEV | libc::ENXIO | libc::ESHUTDOWN | libc::ENOMEDIUM) => IoFault::Gone,
            Some(libc::EINTR | libc::EAGAIN) => IoFault::Transient,
            _ => match err.kind() {
                io::ErrorKind::Interrupted | io::ErrorKind::WouldBlock => IoFault::Transient,
                _ => IoFault::Bad,
            },
        }
    }

    fn diskseq(&self) -> io::Result<Option<u64>> {
        if !self.block {
            return Ok(None);
        }
        match ioctl_u64(&self.file, BLKGETDISKSEQ) {
            Ok(n) => Ok(Some(n)),
            Err(e) if e.raw_os_error() == Some(libc::ENOTTY) => Ok(None),
            Err(e) => Err(e),
        }
    }

    fn is_gone(&self) -> bool {
        // A removed disk reports capacity 0 (or fails the query); a regular file never goes away.
        self.block && ioctl_u64(&self.file, BLKGETSIZE64).map_or(true, |size| size == 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn temp_file(len: u64) -> (File, std::path::PathBuf) {
        let path = std::env::temp_dir().join(format!("blankslate-linux-dev-{}-{len}", std::process::id()));
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(true)
            .open(&path)
            .unwrap();
        file.write_all(&vec![0xAB; usize::try_from(len).unwrap()]).unwrap();
        (file, path)
    }

    #[test]
    fn open_builds_the_exclusive_direct_cloexec_flags() {
        let flags = open_flags();
        assert_ne!(flags & libc::O_EXCL, 0);
        assert_ne!(flags & libc::O_DIRECT, 0);
        assert_ne!(flags & libc::O_CLOEXEC, 0);
    }

    #[test]
    fn a_regular_file_reads_writes_flushes_and_reports_its_size() {
        let (file, path) = temp_file(8192);
        let mut dev = LinuxDevice::from_file(file).unwrap();
        assert_eq!(dev.size(), 8192);
        assert_eq!(dev.logical_sector(), 512);
        assert_eq!(dev.write_at(512, &[7u8; 512]).unwrap(), 512);
        dev.flush().unwrap();
        dev.drop_cache().unwrap();
        let mut back = [0u8; 1024];
        assert_eq!(dev.read_at(0, &mut back).unwrap(), 1024);
        assert_eq!(back[0], 0xAB);
        assert_eq!(back[512], 7);
        assert!(!dev.is_gone());
        assert_eq!(
            dev.discard(0, 512, true).unwrap_err().kind(),
            io::ErrorKind::Unsupported
        );
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn a_regular_file_has_no_diskseq() {
        let (file, path) = temp_file(4096);
        let dev = LinuxDevice::from_file(file).unwrap();
        assert_eq!(dev.diskseq().unwrap(), None);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn errno_classification() {
        let (file, path) = temp_file(512);
        let dev = LinuxDevice::from_file(file).unwrap();
        let gone = io::Error::from_raw_os_error(libc::ENODEV);
        let intr = io::Error::from_raw_os_error(libc::EINTR);
        let eio = io::Error::from_raw_os_error(libc::EIO);
        assert_eq!(dev.classify(&gone), IoFault::Gone);
        assert_eq!(dev.classify(&io::Error::from_raw_os_error(libc::ENXIO)), IoFault::Gone);
        assert_eq!(dev.classify(&intr), IoFault::Transient);
        assert_eq!(dev.classify(&eio), IoFault::Bad);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn open_refuses_regular_files_and_other_non_block_paths() {
        let (_file, path) = temp_file(1024);
        for p in [path.as_path(), Path::new("/dev/null"), Path::new("/")] {
            let err = LinuxDevice::open(p).err().expect("refused");
            assert_eq!(err.kind(), io::ErrorKind::InvalidInput, "{}", p.display());
        }
        let after = std::fs::read(&path).unwrap();
        assert!(
            after.iter().all(|&b| b == 0xAB),
            "a refused open leaves the file untouched"
        );
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn a_non_file_is_refused() {
        // A directory is neither a block device nor a regular file; it is opened read-only, never written.
        let dir = File::open(std::env::temp_dir()).unwrap();
        assert!(LinuxDevice::from_file(dir).is_err());
    }
}
