//! Linux: sysfs, udev properties, `/proc/self/mountinfo` and `/proc/swaps`. Reads only; nothing here opens `/dev/*`
//! (a udev device is addressed by its sysfs path, and block device nodes are only ever compared as strings).

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::time::{Duration, Instant};

use super::{Debouncer, Platform, PlatformEvent, UeventObserver, WatchHandle, feed_uevents};
use crate::error::{Error, Result};
use crate::model::Device;
use crate::snapshot::{
    BtrfsFs, DmInfo, DmKind, MdInfo, MountEntry, OpenBy, SNAPSHOT_VERSION, SnapBlock, SystemSnapshot, UDEV_ALLOWLIST,
};

const POLL_INTERVAL: Duration = Duration::from_millis(50);
const QUIET_MS: u64 = 150;

#[derive(Debug, Default, Clone)]
pub struct LinuxPlatform {
    /// Where the helper binary is, for `running_from`. Without one, the `blankslate-helper` next to the running
    /// executable (the install layout); the helper's own gate (P1) sets the real path.
    helper_path: Option<PathBuf>,
    /// Also count the executable of the parent process. Only the helper turns this on: under pkexec its parent is
    /// the CLI or app that asked for the wipe, while in any other process the parent is a shell or a launcher.
    caller: bool,
    /// Shown every block uevent the watch thread drains (the timing log); `None` for everyone else.
    observer: Option<UeventObserver>,
}

impl LinuxPlatform {
    /// Shows each block uevent to `observer` on the monitor thread, before the debouncer sees it.
    #[must_use]
    pub fn with_uevent_observer(mut self, observer: UeventObserver) -> Self {
        self.observer = Some(observer);
        self
    }

    #[must_use]
    pub fn with_helper_path(mut self, path: impl Into<PathBuf>) -> Self {
        self.helper_path = Some(path.into());
        self
    }

    /// Counts the parent process's executable in `running_from` (the helper's caller under pkexec).
    #[must_use]
    pub fn with_caller(mut self) -> Self {
        self.caller = true;
        self
    }

    /// `major:minor` of the filesystems holding what the system is running from. A file that cannot be read is
    /// skipped, except `/proc/self/exe`: without it the snapshot is too incomplete to classify safely.
    fn running_from(&self, mounts: &[MountEntry], blocks: &[SnapBlock]) -> Result<Vec<String>> {
        self.running_from_at(Path::new("/proc"), std::os::unix::process::parent_id(), mounts, blocks)
    }

    /// [`Self::running_from`] with the proc root and the parent pid given, so a test can stand in for both.
    fn running_from_at(
        &self,
        proc: &Path,
        ppid: u32,
        mounts: &[MountEntry],
        blocks: &[SnapBlock],
    ) -> Result<Vec<String>> {
        let exe = fs::metadata("/proc/self/exe").map_err(|e| Error::Io(format!("/proc/self/exe: {e}")))?;
        let exe_path = fs::read_link("/proc/self/exe").ok();
        let mut out = vec![locate(exe.dev(), exe_path.as_deref(), mounts, blocks)];
        let helper = self
            .helper_path
            .clone()
            .or_else(|| Some(std::env::current_exe().ok()?.parent()?.join("blankslate-helper")));
        out.extend(
            helper
                .and_then(|h| Some((fs::metadata(&h).ok()?, h)))
                .map(|(m, h)| locate(m.dev(), Some(&h), mounts, blocks)),
        );
        if let Some(image) = std::env::var_os("APPIMAGE") {
            // An unreadable image is skipped like the helper: it only means we cannot say where it lives.
            if let Ok(m) = fs::metadata(&image) {
                out.push(locate(m.dev(), Some(Path::new(&image)), mounts, blocks));
            }
        }
        if self.caller {
            // pkexec execs the helper without forking, so the parent is whoever spawned pkexec. Pid 1 (or 0) means
            // that process is gone and the entry would no longer name it. An unreadable exe is skipped like the helper.
            if let Some((dev, path)) = caller_exe(proc, ppid) {
                out.push(locate(dev, Some(&path), mounts, blocks));
            }
            // An AppImage runs from a FUSE mount, so the parent's exe names that mount, not the stick the image
            // file lives on. The runtime exports `APPIMAGE=<path of the image>` to the app (bs-jbsa). The caller is
            // untrusted, but this can only add a device to `running_from`, which only protects more.
            if let Some((dev, path)) = caller_appimage(proc, ppid) {
                out.push(locate(dev, Some(&path), mounts, blocks));
            }
        }
        out.sort();
        out.dedup();
        Ok(out)
    }
}

/// The `st_dev` and path of `<proc>/<ppid>/exe`, or `None` for pid 0 or 1 and for an exe that cannot be read.
fn caller_exe(proc: &Path, ppid: u32) -> Option<(u64, PathBuf)> {
    if ppid <= 1 {
        return None;
    }
    let link = proc.join(ppid.to_string()).join("exe");
    let dev = fs::metadata(&link).ok()?.dev();
    Some((dev, fs::read_link(&link).ok()?))
}

/// The `st_dev` and path of the file `APPIMAGE=` names in `<proc>/<ppid>/environ`, or `None` when the variable is
/// absent or empty, the environ is unreadable, or the file cannot be `stat`ed.
fn caller_appimage(proc: &Path, ppid: u32) -> Option<(u64, PathBuf)> {
    use std::os::unix::ffi::OsStrExt;
    if ppid <= 1 {
        return None;
    }
    let environ = fs::read(proc.join(ppid.to_string()).join("environ")).ok()?;
    let value = environ
        .split(|b| *b == 0)
        .find_map(|entry| entry.strip_prefix(b"APPIMAGE="))
        .filter(|v| !v.is_empty())?;
    let path = PathBuf::from(std::ffi::OsStr::from_bytes(value));
    // A relative value means relative to the caller's working directory, not the helper's: resolve it through
    // `<proc>/<ppid>/cwd`, which `stat` follows. An unreadable cwd leaves it unresolved and skipped.
    let path = if path.is_relative() {
        // Canonical, so the path names the file itself and not a route through `<proc>`.
        fs::canonicalize(proc.join(ppid.to_string()).join("cwd").join(path)).ok()?
    } else {
        path
    };
    Some((fs::metadata(&path).ok()?.dev(), path))
}

/// The `major:minor` to walk for a file on device `dev`. A filesystem with an anonymous device number (a nested
/// btrfs subvolume) is in neither the block devices nor mountinfo; then the mount containing the path stands for it.
fn locate(dev: u64, path: Option<&Path>, mounts: &[MountEntry], blocks: &[SnapBlock]) -> String {
    let mm = split_dev(dev);
    let known = blocks.iter().any(|b| b.major_minor == mm) || mounts.iter().any(|m| m.major_minor == mm);
    if known {
        return mm;
    }
    path.and_then(|p| {
        mounts
            .iter()
            .filter(|m| p.starts_with(&m.mount_point))
            .max_by_key(|m| m.mount_point.len())
    })
    .map_or(mm, |m| m.major_minor.clone())
}

/// glibc's `major()` and `minor()` for a `st_dev` / `st_rdev`, as `major:minor`.
fn split_dev(dev: u64) -> String {
    let major = ((dev >> 8) & 0xfff) | ((dev >> 32) & 0xffff_f000);
    let minor = (dev & 0xff) | ((dev >> 12) & 0xffff_ff00);
    format!("{major}:{minor}")
}

/// Each swap area as `major:minor`: a block device's own number, a swap file's filesystem. Only `stat`s, never opens.
fn swap_devices(swaps: &[String]) -> Vec<String> {
    let mut out: Vec<String> = swaps
        .iter()
        .filter_map(|s| {
            let m = fs::metadata(s).ok()?;
            Some(split_dev(if m.file_type().is_block_device() {
                m.rdev()
            } else {
                m.dev()
            }))
        })
        .collect();
    out.sort();
    out.dedup();
    out
}

/// Processes with a block device open, from `<proc>/<pid>/fd/*`. Only `stat`s the links (`metadata` follows them and
/// reads `st_rdev`), never opens a device. A process whose `fd` directory the user cannot read is skipped: not
/// visible means not listed, and `O_EXCL` in the helper is the backstop.
fn open_by(proc: &Path) -> Vec<OpenBy> {
    let mut out = Vec::new();
    for pid in list_names(proc).iter().filter_map(|n| n.parse::<u32>().ok()) {
        let Ok(fds) = fs::read_dir(proc.join(pid.to_string()).join("fd")) else {
            continue;
        };
        let numbers: Vec<String> = fds
            .filter_map(|e| {
                let m = fs::metadata(e.ok()?.path()).ok()?;
                block_number(m.file_type().is_block_device(), m.rdev())
            })
            .collect();
        if numbers.is_empty() {
            continue;
        }
        let comm = read_trim(&proc.join(pid.to_string()).join("comm")).unwrap_or_default();
        out.extend(open_by_entries(pid, &comm, numbers));
    }
    out
}

/// The `major:minor` of an open fd's target, if it is a block device.
fn block_number(is_block_device: bool, rdev: u64) -> Option<String> {
    is_block_device.then(|| split_dev(rdev))
}

/// One [`OpenBy`] per distinct device a process has open, sorted by device.
fn open_by_entries(pid: u32, comm: &str, mut numbers: Vec<String>) -> Vec<OpenBy> {
    numbers.sort();
    numbers.dedup();
    numbers
        .into_iter()
        .map(|major_minor| OpenBy {
            major_minor,
            pid,
            comm: comm.to_string(),
        })
        .collect()
}

impl Platform for LinuxPlatform {
    fn unmount(&self, device: &Device) -> Result<Vec<String>> {
        super::udisks::unmount_on_system_bus(device)
    }

    fn snapshot(&self) -> Result<SystemSnapshot> {
        let mountinfo = fs::read_to_string("/proc/self/mountinfo").map_err(|e| Error::Io(format!("mountinfo: {e}")))?;
        let mounts = parse_mountinfo(&mountinfo);
        require_root(&mounts)?;
        // A missing /proc/swaps only means no swap information; it never makes a device look safer.
        let swaps = fs::read_to_string("/proc/swaps")
            .map(|s| parse_swaps(&s))
            .unwrap_or_default();
        let block_devices = read_block_devices(Path::new("/sys/class/block"))?;
        let running_from = self.running_from(&mounts, &block_devices)?;
        let btrfs = read_btrfs(Path::new("/sys/fs/btrfs"), &mounts, &block_devices);
        Ok(SystemSnapshot {
            version: SNAPSHOT_VERSION,
            note: None,
            block_devices,
            mounts,
            swap_devices: swap_devices(&swaps),
            swaps,
            running_from,
            open_by: open_by(Path::new("/proc")),
            btrfs,
        })
    }

    fn watch(&self, tx: Sender<PlatformEvent>) -> Result<WatchHandle> {
        let stop = Arc::new(AtomicBool::new(false));
        let stop_thread = Arc::clone(&stop);
        let observer = self.observer.clone();
        let (ready_tx, ready_rx) = mpsc::channel::<Result<()>>();
        let thread = std::thread::Builder::new()
            .name("blankslate-udev-watch".into())
            .spawn(move || {
                // The monitor socket is created here: it is not `Send`.
                let socket = udev::MonitorBuilder::new()
                    .and_then(|b| b.match_subsystem("block"))
                    .and_then(udev::MonitorBuilder::listen);
                let socket = match socket {
                    Ok(s) => s,
                    Err(e) => {
                        let _ = ready_tx.send(Err(Error::Monitor(e.to_string())));
                        return;
                    }
                };
                let _ = ready_tx.send(Ok(()));
                let start = Instant::now();
                let mut debounce = Debouncer::new(QUIET_MS);
                while !stop_thread.load(Ordering::Relaxed) {
                    let now = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);
                    // The iterator is non-blocking: it drains what is pending and ends.
                    let drained = feed_uevents(
                        socket
                            .iter()
                            .map(|e| (e.sysname().to_string_lossy().into_owned(), e.event_type().to_string())),
                        observer.as_ref(),
                    );
                    if drained > 0 {
                        debounce.event(now);
                    }
                    if debounce.poll(now) && tx.send(PlatformEvent::Changed).is_err() {
                        break;
                    }
                    std::thread::sleep(POLL_INTERVAL);
                }
            })
            .map_err(|e| Error::Monitor(e.to_string()))?;
        match ready_rx.recv() {
            Ok(Ok(())) => Ok(WatchHandle::new(stop, thread)),
            Ok(Err(e)) => {
                let _ = thread.join();
                Err(e)
            }
            Err(_) => Err(Error::Monitor("monitor thread ended before starting".into())),
        }
    }
}

/// Without a mount table that names `/`, nothing could be marked as the system disk, so everything would look safer
/// than it is: refuse to produce a snapshot at all.
fn require_root(mounts: &[MountEntry]) -> Result<()> {
    if mounts.iter().any(|m| m.mount_point == "/") {
        Ok(())
    } else {
        Err(Error::Incomplete("mountinfo is empty or has no entry for /".into()))
    }
}

fn read_trim(path: &Path) -> Option<String> {
    fs::read_to_string(path).ok().map(|s| s.trim().to_string())
}

fn read_num<T: std::str::FromStr>(path: &Path) -> Option<T> {
    read_trim(path)?.parse().ok()
}

/// `queue/discard_max_bytes` of a disk: 0 when the file is missing or not a number (a device that does not say it can
/// discard is treated as unable to).
fn read_discard_max_bytes(disk_dir: &Path) -> u64 {
    read_num(&disk_dir.join("queue/discard_max_bytes")).unwrap_or(0)
}

/// `diskseq` of a disk (kernel 5.15+): 0 when the file is missing or not a number, which makes the fingerprint fall back
/// to its other fields.
fn read_diskseq(disk_dir: &Path) -> u64 {
    read_num(&disk_dir.join("diskseq")).unwrap_or(0)
}

fn list_names(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(dir)
        .map(|d| d.filter_map(|e| e.ok()?.file_name().into_string().ok()).collect())
        .unwrap_or_default();
    v.sort();
    v
}

fn read_block_devices(class_block: &Path) -> Result<Vec<SnapBlock>> {
    let entries = fs::read_dir(class_block).map_err(|e| Error::Io(format!("{}: {e}", class_block.display())))?;
    let mut names: Vec<String> = entries.filter_map(|e| e.ok()?.file_name().into_string().ok()).collect();
    names.sort();
    // Whole disks first so a partition's parent is always listed before it.
    let mut devices: Vec<SnapBlock> = names.iter().filter_map(|n| read_block(class_block, n)).collect();
    devices.sort_by_key(|b| (b.parent.is_some(), b.name.clone()));
    Ok(devices)
}

fn read_block(class_block: &Path, name: &str) -> Option<SnapBlock> {
    // A device can vanish between listing and reading (unplug): skip it, the next snapshot is consistent.
    let sys: PathBuf = fs::canonicalize(class_block.join(name)).ok()?;
    let is_partition = sys.join("partition").exists();
    let parent = is_partition
        .then(|| sys.parent()?.file_name()?.to_str().map(str::to_string))
        .flatten();
    let disk_dir = if is_partition {
        sys.parent()?.to_path_buf()
    } else {
        sys.clone()
    };
    let major_minor = read_trim(&sys.join("dev"))?;
    let size_sectors = read_num::<u64>(&sys.join("size"))?;
    let device = udev::Device::from_syspath(&sys).ok();
    let mut props = BTreeMap::new();
    let mut initialized = false;
    if let Some(d) = &device {
        initialized = d.is_initialized();
        for p in d.properties() {
            let key = p.name().to_string_lossy().into_owned();
            if UDEV_ALLOWLIST.contains(&key.as_str()) {
                props.insert(key, p.value().to_string_lossy().into_owned());
            }
        }
    }
    Some(SnapBlock {
        name: name.to_string(),
        parent,
        sysfs_path: sys.to_string_lossy().into_owned(),
        major_minor,
        size_sectors,
        removable: read_num::<u8>(&disk_dir.join("removable")) == Some(1),
        read_only: read_num::<u8>(&sys.join("ro")) == Some(1),
        logical_sector: read_num(&disk_dir.join("queue/logical_block_size")).unwrap_or(512),
        physical_sector: read_num(&disk_dir.join("queue/physical_block_size")).unwrap_or(512),
        discard_max_bytes: read_discard_max_bytes(&disk_dir),
        diskseq: read_diskseq(&disk_dir),
        device_type: (!is_partition).then(|| read_trim(&sys.join("device/type"))).flatten(),
        usb_speed_mbps: if is_partition { None } else { usb_speed(&sys) },
        loop_backing_file: (!is_partition)
            .then(|| read_trim(&sys.join("loop/backing_file")))
            .flatten(),
        holders: list_names(&sys.join("holders")),
        slaves: list_names(&sys.join("slaves")),
        dm: read_dm(&sys),
        md: read_md(&sys),
        udev_initialized: initialized,
        udev: props,
    })
}

/// The member devices of every mounted btrfs filesystem. mountinfo gives each btrfs mount an anonymous `major:minor`
/// and the path of one member as its source; `<sysfs>/<fsid>/devices/` lists all members, so the filesystem of a
/// mount is the one whose member list holds that source's device. A mount whose source is not a known block device,
/// or whose filesystem is not found, gets no entry: the walk then treats an essential one as untraceable.
fn read_btrfs(sysfs_btrfs: &Path, mounts: &[MountEntry], blocks: &[SnapBlock]) -> Vec<BtrfsFs> {
    let filesystems: Vec<(String, Vec<String>)> = list_names(sysfs_btrfs)
        .into_iter()
        .map(|fsid| {
            let members = list_names(&sysfs_btrfs.join(&fsid).join("devices"));
            (fsid, members)
        })
        .filter(|(_, members)| !members.is_empty())
        .collect();
    let mut out = Vec::new();
    for m in mounts.iter().filter(|m| m.fs_type == "btrfs") {
        let source = blocks
            .iter()
            .find(|b| b.dev_path() == m.source || b.has_link(&m.source));
        let Some(source) = source else { continue };
        if let Some((fsid, members)) = filesystems.iter().find(|(_, members)| members.contains(&source.name)) {
            out.push(BtrfsFs {
                major_minor: m.major_minor.clone(),
                fsid: fsid.clone(),
                members: members.clone(),
            });
        }
    }
    out.sort_by(|a, b| a.major_minor.cmp(&b.major_minor));
    out.dedup_by(|a, b| a.major_minor == b.major_minor);
    out
}

fn read_dm(sys: &Path) -> Option<DmInfo> {
    let name = read_trim(&sys.join("dm/name"))?;
    let uuid = read_trim(&sys.join("dm/uuid")).unwrap_or_default();
    Some(DmInfo {
        kind: DmKind::from_uuid(&uuid),
        name,
        uuid,
    })
}

fn read_md(sys: &Path) -> Option<MdInfo> {
    Some(MdInfo {
        level: read_trim(&sys.join("md/level"))?,
        members: list_names(&sys.join("slaves")),
    })
}

/// The `speed` attribute (Mbit/s) of the nearest USB device above a block device.
fn usb_speed(sys: &Path) -> Option<u32> {
    sys.ancestors()
        .skip(1)
        .take_while(|p| p.starts_with("/sys/devices"))
        .find(|p| p.join("idVendor").exists())
        .and_then(|p| read_trim(&p.join("speed")))
        // "480", "5000", or "1.5" for low speed: the whole Mbit/s part is enough.
        .and_then(|s| s.split('.').next()?.parse::<u32>().ok())
}

/// Unescapes the octal escapes the kernel uses in mountinfo and swaps (`\040` is a space).
fn unescape(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\' && i + 3 < b.len() && b[i + 1..i + 4].iter().all(|c| (b'0'..=b'7').contains(c)) {
            let v = u32::from(b[i + 1] - b'0') * 64 + u32::from(b[i + 2] - b'0') * 8 + u32::from(b[i + 3] - b'0');
            out.push(u8::try_from(v & 0xff).unwrap_or(b'?'));
            i += 4;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Parses `/proc/self/mountinfo`; lines that do not parse are skipped.
pub(crate) fn parse_mountinfo(text: &str) -> Vec<MountEntry> {
    text.lines()
        .filter_map(|line| {
            let f: Vec<&str> = line.split(' ').collect();
            let sep = f.iter().position(|x| *x == "-")?;
            if f.len() < 6 || sep < 6 || f.len() < sep + 4 {
                return None;
            }
            Some(MountEntry {
                major_minor: f[2].to_string(),
                root: unescape(f[3]),
                mount_point: unescape(f[4]),
                fs_type: f[sep + 1].to_string(),
                source: unescape(f[sep + 2]),
                super_options: f[sep + 3..].join(" "),
            })
        })
        .collect()
}

/// Parses `/proc/swaps`: the first column of every line after the header.
pub(crate) fn parse_swaps(text: &str) -> Vec<String> {
    text.lines()
        .skip(1)
        .filter_map(|l| {
            let p = l.split_whitespace().next()?;
            Some(unescape(p))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(name: &str) -> SnapBlock {
        SnapBlock {
            name: name.into(),
            parent: None,
            sysfs_path: String::new(),
            major_minor: String::new(),
            size_sectors: 0,
            removable: false,
            read_only: false,
            logical_sector: 512,
            physical_sector: 512,
            discard_max_bytes: 0,
            diskseq: 0,
            device_type: None,
            usb_speed_mbps: None,
            loop_backing_file: None,
            holders: vec![],
            slaves: vec![],
            dm: None,
            md: None,
            udev_initialized: true,
            udev: BTreeMap::new(),
        }
    }

    #[test]
    fn discard_max_bytes_is_read_from_the_disk_queue_and_missing_or_garbage_is_zero() {
        let root = std::env::temp_dir().join(format!("blankslate-discard-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for (disk, text) in [
            ("sda", Some("2199023255040\n")),
            ("sdb", Some("0\n")),
            ("sdc", Some("lots")),
            ("sdd", None),
        ] {
            fs::create_dir_all(root.join(disk).join("queue")).unwrap();
            if let Some(t) = text {
                fs::write(root.join(disk).join("queue/discard_max_bytes"), t).unwrap();
            }
        }
        let got: Vec<u64> = ["sda", "sdb", "sdc", "sdd", "gone"]
            .iter()
            .map(|d| read_discard_max_bytes(&root.join(d)))
            .collect();
        let _ = fs::remove_dir_all(&root);
        assert_eq!(got, [2_199_023_255_040, 0, 0, 0, 0]);
    }

    #[test]
    fn diskseq_is_read_from_the_disk_and_missing_or_garbage_is_zero() {
        let root = std::env::temp_dir().join(format!("blankslate-diskseq-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for (disk, text) in [("loop1", Some("301\n")), ("sdb", Some("soon")), ("sdc", None)] {
            fs::create_dir_all(root.join(disk)).unwrap();
            if let Some(t) = text {
                fs::write(root.join(disk).join("diskseq"), t).unwrap();
            }
        }
        let got: Vec<u64> = ["loop1", "sdb", "sdc", "gone"]
            .iter()
            .map(|d| read_diskseq(&root.join(d)))
            .collect();
        let _ = fs::remove_dir_all(&root);
        assert_eq!(got, [301, 0, 0, 0]);
    }

    #[test]
    fn btrfs_members_come_from_the_filesystem_that_holds_the_mount_source() {
        let root = std::env::temp_dir().join(format!("blankslate-btrfs-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for (fsid, members) in [("aaaa-1", &["sda2", "sdb1"][..]), ("bbbb-2", &["sdc1"][..])] {
            for m in members {
                fs::create_dir_all(root.join(fsid).join("devices")).unwrap();
                fs::write(root.join(fsid).join("devices").join(m), "").unwrap();
            }
        }
        // sysfs also holds entries that are not filesystems.
        fs::create_dir_all(root.join("features")).unwrap();
        let blocks = [block("sda2"), block("sdb1"), block("sdc1")];
        let mounts = parse_mountinfo(
            "22 1 0:45 /@ / rw - btrfs /dev/sda2 rw\n23 1 0:46 /@home /home rw - btrfs /dev/sda2 rw\n\
             24 1 0:47 / /mnt rw - btrfs /dev/sdc1 rw\n25 1 0:48 / /gone rw - btrfs /dev/sdz9 rw\n\
             26 1 8:17 / /data rw - ext4 /dev/sdb1 rw",
        );
        let got = read_btrfs(&root, &mounts, &blocks);
        let _ = fs::remove_dir_all(&root);
        let summary: Vec<_> = got
            .iter()
            .map(|f| (f.major_minor.as_str(), f.fsid.as_str(), f.members.len()))
            .collect();
        // Both subvolume mounts of the first filesystem list both members; the unknown source and the ext4 mount get none.
        assert_eq!(
            summary,
            [("0:45", "aaaa-1", 2), ("0:46", "aaaa-1", 2), ("0:47", "bbbb-2", 1)]
        );
    }

    #[test]
    fn a_btrfs_on_luks_is_found_by_the_mapper_link_of_its_source() {
        let root = std::env::temp_dir().join(format!("blankslate-btrfs-dm-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        // The kernel lists the dm device (dm-0), not the /dev/mapper name mountinfo shows, next to a plain partition.
        for m in ["dm-0", "sdb1"] {
            fs::create_dir_all(root.join("cccc-3").join("devices")).unwrap();
            fs::write(root.join("cccc-3").join("devices").join(m), "").unwrap();
        }
        let mut dm0 = block("dm-0");
        dm0.udev.insert(
            "DEVLINKS".into(),
            "/dev/mapper/cryptroot /dev/disk/by-id/dm-name-cryptroot".into(),
        );
        let blocks = [dm0, block("sdb1")];
        let mounts = parse_mountinfo(
            "22 1 0:45 /@ / rw - btrfs /dev/mapper/cryptroot rw\n23 1 0:46 / /mnt rw - btrfs /dev/mapper/other rw",
        );
        let got = read_btrfs(&root, &mounts, &blocks);
        let _ = fs::remove_dir_all(&root);
        assert_eq!(got.len(), 1, "{got:?}");
        assert_eq!(got[0].major_minor, "0:45");
        assert_eq!(got[0].members, ["dm-0", "sdb1"]);
    }

    #[test]
    fn open_by_lists_only_block_device_links_and_skips_what_it_cannot_read() {
        let root = std::env::temp_dir().join(format!("blankslate-openby-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let file = root.join("plain-file");
        fs::create_dir_all(root.join("42/fd")).unwrap();
        fs::create_dir_all(root.join("self/fd")).unwrap();
        fs::write(&file, "x").unwrap();
        // A link to a regular file is not a block device; a dangling one cannot be statted; neither is listed.
        std::os::unix::fs::symlink(&file, root.join("42/fd/3")).unwrap();
        std::os::unix::fs::symlink(root.join("missing"), root.join("42/fd/4")).unwrap();
        fs::write(root.join("42/comm"), "tool\n").unwrap();
        // A process without a readable fd directory, and a non-numeric entry, are skipped.
        fs::create_dir_all(root.join("43")).unwrap();
        assert_eq!(open_by(&root), vec![]);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_block_target_yields_its_major_minor_and_anything_else_yields_none() {
        assert_eq!(block_number(true, 0x811).as_deref(), Some("8:17"));
        assert_eq!(block_number(true, 0x1_0301).as_deref(), Some("259:1"));
        assert_eq!(block_number(false, 0x811), None);
    }

    #[test]
    fn a_process_with_a_device_open_twice_is_listed_once_per_device_with_its_comm() {
        let numbers = vec!["8:17".to_string(), "8:16".to_string(), "8:17".to_string()];
        assert_eq!(
            open_by_entries(4242, "dd", numbers),
            vec![
                OpenBy {
                    major_minor: "8:16".into(),
                    pid: 4242,
                    comm: "dd".into()
                },
                OpenBy {
                    major_minor: "8:17".into(),
                    pid: 4242,
                    comm: "dd".into()
                },
            ]
        );
        assert_eq!(open_by_entries(1, "x", vec![]), vec![]);
    }

    #[test]
    fn mountinfo_with_optional_fields_and_escapes() {
        let text = "\
36 35 98:0 /mnt1 /mnt2 rw,noatime master:1 - ext3 /dev/root rw,errors=continue
40 1 8:17 / /media/ana/MY\\040STICK rw,nosuid shared:2 shared:3 - vfat /dev/sdb1 rw,fmask=0022
22 1 0:45 /@ / rw - btrfs /dev/nvme0n1p2 rw,subvol=/@
garbage line
";
        let m = parse_mountinfo(text);
        assert_eq!(m.len(), 3);
        assert_eq!(m[0].root, "/mnt1");
        assert_eq!(m[0].mount_point, "/mnt2");
        assert_eq!(m[0].fs_type, "ext3");
        assert_eq!(m[0].super_options, "rw,errors=continue");
        assert_eq!(m[1].mount_point, "/media/ana/MY STICK");
        assert_eq!(m[1].major_minor, "8:17");
        assert_eq!(m[1].source, "/dev/sdb1");
        assert_eq!(m[2].major_minor, "0:45");
        assert_eq!(m[2].source, "/dev/nvme0n1p2");
    }

    /// glibc's `makedev`, the inverse of `split_dev`.
    fn makedev(major: u64, minor: u64) -> u64 {
        ((major & 0xfff) << 8) | ((major & 0xffff_f000) << 32) | (minor & 0xff) | ((minor & 0xffff_ff00) << 12)
    }

    #[test]
    fn st_dev_splits_like_glibc() {
        // Known values: 8:17 is 0x811, 259:1 is 0x10301.
        assert_eq!(split_dev(0x811), "8:17");
        assert_eq!(split_dev(0x1_0301), "259:1");
        assert_eq!(split_dev(0), "0:0");
        for (major, minor) in [
            (8, 17),
            (259, 1),
            (0, 25),
            (252, 0),
            (8, 0x12c),
            (0x1388, 7),
            (0xfff, 0xfffff),
        ] {
            assert_eq!(split_dev(makedev(major, minor)), format!("{major}:{minor}"));
        }
    }

    #[test]
    fn running_from_names_this_binarys_filesystem() {
        let mm = LinuxPlatform::default().running_from(&[], &[]).unwrap();
        assert!(!mm.is_empty() && mm.iter().all(|m| m.contains(':')), "{mm:?}");
    }

    #[test]
    fn the_caller_counts_only_when_asked_and_only_for_a_readable_real_parent() {
        let dir = std::env::temp_dir().join(format!("bs-6ef-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let cli = dir.join("cli");
        fs::create_dir_all(&dir).unwrap();
        fs::write(&cli, b"").unwrap();
        // Pids 0 and 1 have a readable exe too, so only the guard keeps them out.
        for pid in ["0", "1", "4242"] {
            fs::create_dir_all(dir.join(pid)).unwrap();
            std::os::unix::fs::symlink(&cli, dir.join(pid).join("exe")).unwrap();
        }
        // Neither the file's device number nor a block device is known, so `locate` resolves the caller through
        // the mount containing its path: a mount nothing else in `running_from` can come from.
        let mounts = [MountEntry {
            major_minor: "8:99".into(),
            root: "/".into(),
            mount_point: dir.to_str().unwrap().into(),
            fs_type: "ext4".into(),
            source: "/dev/sdz1".into(),
            super_options: String::new(),
        }];
        let plain = LinuxPlatform::default();
        let helper = LinuxPlatform::default().with_caller();
        let base = plain.running_from_at(&dir, 4242, &mounts, &[]).unwrap();
        assert!(!base.contains(&"8:99".to_string()), "{base:?}");
        let with = helper.running_from_at(&dir, 4242, &mounts, &[]).unwrap();
        assert!(with.contains(&"8:99".to_string()), "{with:?}");
        // Near misses leave the output as it is without a caller: a missing exe, pid 1, pid 0.
        for ppid in [4243, 1, 0] {
            assert_eq!(
                helper.running_from_at(&dir, ppid, &mounts, &[]).unwrap(),
                base,
                "ppid {ppid}"
            );
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_callers_appimage_counts_when_its_environ_names_a_file() {
        let dir = std::env::temp_dir().join(format!("bs-jbsa-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let stick = dir.join("stick");
        fs::create_dir_all(&stick).unwrap();
        let image = stick.join("app.AppImage");
        fs::write(&image, b"").unwrap();
        let mount = |mm: &str, point: &Path| MountEntry {
            major_minor: mm.into(),
            root: "/".into(),
            mount_point: point.to_str().unwrap().into(),
            fs_type: "vfat".into(),
            source: "/dev/sdz1".into(),
            super_options: String::new(),
        };
        let mounts = [mount("8:99", &stick)];
        let environ = |pid: &str, bytes: &[u8]| {
            fs::create_dir_all(dir.join(pid)).unwrap();
            fs::write(dir.join(pid).join("environ"), bytes).unwrap();
        };
        let with_image = format!("HOME=/home/u\0APPIMAGE={}\0PATH=/usr/bin\0", image.display());
        environ("4242", with_image.as_bytes());
        environ("4243", b"HOME=/home/u\0APPIMAGE_EXTRACT=1\0PATH=/usr/bin\0");
        environ("4244", b"APPIMAGE=\0");
        environ(
            "4245",
            format!("APPIMAGE={}\0", stick.join("gone").display()).as_bytes(),
        );
        let helper = LinuxPlatform::default().with_caller();
        let none = helper.running_from_at(&dir, 4299, &mounts, &[]).unwrap();
        assert!(!none.contains(&"8:99".to_string()), "{none:?}");
        let with = helper.running_from_at(&dir, 4242, &mounts, &[]).unwrap();
        assert!(with.contains(&"8:99".to_string()), "{with:?}");
        // No APPIMAGE (a lookalike name too), an empty one, a missing file, an unreadable environ: nothing added.
        for ppid in [4243, 4244, 4245, 4299] {
            assert_eq!(
                helper.running_from_at(&dir, ppid, &mounts, &[]).unwrap(),
                none,
                "ppid {ppid}"
            );
        }
        // Only a caller that was asked for counts.
        let plain = LinuxPlatform::default();
        assert_eq!(plain.running_from_at(&dir, 4242, &mounts, &[]).unwrap(), none);
        // A relative APPIMAGE is the caller's: it is resolved against that process's cwd, not the helper's.
        let cwd = dir.join("4246");
        fs::create_dir_all(&cwd).unwrap();
        fs::write(dir.join("4246").join("environ"), b"APPIMAGE=stick/app.AppImage\0").unwrap();
        std::os::unix::fs::symlink(&dir, cwd.join("cwd")).unwrap();
        let rel = helper.running_from_at(&dir, 4246, &mounts, &[]).unwrap();
        assert!(rel.contains(&"8:99".to_string()), "{rel:?}");
        // Without a readable cwd it is skipped, never looked up against the helper's own directory.
        fs::create_dir_all(dir.join("4247")).unwrap();
        fs::write(dir.join("4247").join("environ"), b"APPIMAGE=stick/app.AppImage\0").unwrap();
        assert_eq!(helper.running_from_at(&dir, 4247, &mounts, &[]).unwrap(), none);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_stick_holding_the_callers_appimage_is_protected_as_running_from() {
        let dir = std::env::temp_dir().join(format!("bs-jbsa-classify-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let stick = dir.join("stick");
        fs::create_dir_all(&stick).unwrap();
        let image = stick.join("app.AppImage");
        fs::write(&image, b"").unwrap();
        fs::create_dir_all(dir.join("4242")).unwrap();
        fs::write(
            dir.join("4242").join("environ"),
            format!("APPIMAGE={}\0", image.display()),
        )
        .unwrap();
        // The fixture's stick partition is 8:17; the image's file system stands in for it through its mount point.
        let root = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
        let text = fs::read_to_string(root.join("../../fixtures/snapshots/usb-stick-mounted.json")).unwrap();
        let mut snap: SystemSnapshot = serde_json::from_str(&text).unwrap();
        let mut mounts = snap.mounts.clone();
        for m in &mut mounts {
            if m.major_minor == "8:17" {
                m.mount_point = stick.to_str().unwrap().into();
            }
        }
        let verdict = |snap: &SystemSnapshot| {
            let devices = crate::discover(snap);
            let sdb = devices.iter().find(|d| d.platform.kernel_name == "sdb").unwrap();
            crate::classify(snap, sdb)
        };
        let helper = LinuxPlatform::default().with_caller();
        snap.running_from = helper
            .running_from_at(&dir, 4299, &mounts, &snap.block_devices)
            .unwrap();
        assert!(
            !matches!(verdict(&snap), crate::model::Verdict::Protected { .. }),
            "{:?}",
            verdict(&snap)
        );
        snap.running_from = helper
            .running_from_at(&dir, 4242, &mounts, &snap.block_devices)
            .unwrap();
        assert_eq!(
            verdict(&snap),
            crate::model::Verdict::Protected {
                reason: crate::model::Reason::RunningFrom
            }
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn anonymous_device_falls_back_to_the_containing_mount() {
        let mount = |mm: &str, point: &str| MountEntry {
            major_minor: mm.into(),
            root: "/".into(),
            mount_point: point.into(),
            fs_type: "ext4".into(),
            source: "/dev/sda1".into(),
            super_options: String::new(),
        };
        let mounts = [mount("8:1", "/"), mount("8:17", "/media/usb")];
        let anon = makedev(0, 77);
        assert_eq!(locate(anon, Some(Path::new("/media/usb/app/x")), &mounts, &[]), "8:17");
        assert_eq!(locate(anon, Some(Path::new("/opt/x")), &mounts, &[]), "8:1");
        assert_eq!(locate(anon, None, &mounts, &[]), "0:77");
        assert_eq!(locate(makedev(8, 17), Some(Path::new("/opt/x")), &mounts, &[]), "8:17");
    }

    #[test]
    fn swaps_skip_header() {
        let text = "Filename\t\t\t\tType\t\tSize\t\tUsed\t\tPriority\n/swap\\040file file 1024 0 -2\n/dev/zram0 partition 8 0 100\n";
        assert_eq!(
            parse_swaps(text),
            vec!["/swap file".to_string(), "/dev/zram0".to_string()]
        );
    }

    #[test]
    fn a_mount_table_without_root_is_incomplete() {
        let m = |mp: &str| parse_mountinfo(&format!("1 0 8:1 / {mp} rw - ext4 /dev/sda1 rw"));
        assert!(require_root(&m("/")).is_ok());
        assert!(matches!(require_root(&m("/boot")), Err(Error::Incomplete(_))));
        assert!(matches!(require_root(&parse_mountinfo("")), Err(Error::Incomplete(_))));
    }

    #[test]
    fn empty_input_parses_to_nothing() {
        assert_eq!(parse_mountinfo(""), vec![]);
        assert_eq!(parse_swaps(""), Vec::<String>::new());
    }

    #[test]
    fn watch_starts_and_drop_joins_the_thread() {
        let (tx, rx) = mpsc::channel();
        let started = Instant::now();
        match LinuxPlatform::default().watch(tx) {
            Ok(handle) => {
                drop(handle);
                // Dropping joined the thread, which dropped its sender: the channel is disconnected.
                assert_eq!(rx.try_recv(), Err(mpsc::TryRecvError::Disconnected));
                assert!(
                    started.elapsed() < Duration::from_secs(2),
                    "stop took {:?}",
                    started.elapsed()
                );
            }
            Err(Error::Monitor(why)) => eprintln!("skipping: netlink monitor unavailable: {why}"),
            Err(e) => panic!("unexpected error: {e}"),
        }
    }
}
