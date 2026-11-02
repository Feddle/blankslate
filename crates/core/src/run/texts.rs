//! The words shared by every front end: why a device is blocked or protected, what a refusal says, what the methods
//! do, and the note on flash (PRD §6.1, §6.3). The CLI prints them and the app shows the same text.

use std::fmt::Write as _;

use crate::Verdict;
use crate::model::{Block, HolderKind, Reason, Transport, VirtualKind, size_label};
use crate::protocol::Method;

/// PRD §6.3, printed after a completed wipe and carried in the `--json` summary.
pub const FLASH_NOTE: &str = "Overwriting a USB stick or SD card erases everything the device lets the computer address, but flash controllers keep spare and remapped blocks that no overwrite can reach. A verified full overwrite is the accepted standard for most uses (NIST SP 800-88 Clear). For media that held secrets that must never be recovered, physically destroy the device.";

/// The sentence after the flash caveat in `wipe --help`.
const FLASH_HELP: &str = "Overwriting flash erases everything the device lets the computer address, but spare and remapped blocks are out of reach. For secrets that must never be recovered, destroy the device.";

/// One line on what a method does (PRD §6.1).
#[must_use]
pub fn method_line(m: Method) -> &'static str {
    match m {
        Method::Zero => "one pass of zeros (default; NIST SP 800-88 Clear for flash)",
        Method::Random => "one pass of random data",
        Method::Quick => "clears the first and last 64 MiB (partition tables and signatures); not a secure erase",
        Method::Multipass => "three passes (random, random, zero); adds nothing on flash and wears it",
        Method::Discard => {
            "hardware discard (secure erase where the device has it), then the quick pass; only for devices that advertise it (see show)"
        }
    }
}

/// The methods in the order `wipe --help` lists them, with the name the command line uses.
pub const METHODS: [(Method, &str); 5] = [
    (Method::Zero, "zero"),
    (Method::Random, "random"),
    (Method::Quick, "quick"),
    (Method::Multipass, "multipass"),
    (Method::Discard, "discard"),
];

/// What `wipe --help` says about the methods, including the honest note on flash (PRD §6.1, §6.3).
#[must_use]
pub fn method_help() -> String {
    let mut s = String::from("Methods:\n");
    for (m, name) in METHODS {
        let _ = writeln!(s, "  {name:<9}  {}", method_line(m));
    }
    s.push('\n');
    s.push_str(FLASH_HELP);
    s
}

/// Why the helper's gate says a verdict is not wipeable, in words.
#[must_use]
pub fn verdict_text(v: &Verdict) -> String {
    match v {
        Verdict::Wipeable { .. } => "wipeable".into(),
        Verdict::Blocked { blocks, .. } => block_text(blocks),
        Verdict::Protected { reason } => reason_text(reason),
    }
}

#[must_use]
pub fn connection(t: &Transport) -> String {
    match t {
        Transport::Usb { speed_mbps: None } => "USB".to_string(),
        Transport::Usb { speed_mbps: Some(mbps) } => {
            let name = match mbps {
                12 => "USB 1.1",
                480 => "USB 2",
                5000 => "USB 3",
                10_000 => "USB 3.1",
                20_000 => "USB 3.2",
                _ => "USB",
            };
            format!("{name} ({mbps} Mbit/s)")
        }
        Transport::SdMmc => "SD card slot".to_string(),
        Transport::Emmc => "eMMC".to_string(),
        Transport::Sata => "SATA".to_string(),
        Transport::Nvme => "NVMe".to_string(),
        Transport::Virtio => "virtio".to_string(),
        Transport::Scsi => "SCSI".to_string(),
        Transport::Virtual { virtual_kind } => format!("virtual ({})", virtual_name(virtual_kind)),
        Transport::Other => "unknown bus".to_string(),
    }
}

#[must_use]
pub fn virtual_name(k: &VirtualKind) -> &'static str {
    match k {
        VirtualKind::Loop => "loop",
        VirtualKind::Ram => "ram",
        VirtualKind::Zram => "zram",
        VirtualKind::Nbd => "nbd",
        VirtualKind::DeviceMapper => "device-mapper",
        VirtualKind::Md => "md",
        VirtualKind::Optical => "optical",
    }
}

#[must_use]
pub fn reason_text(r: &Reason) -> String {
    match r {
        Reason::SystemDisk { mounts } if mounts.is_empty() => "system disk".to_string(),
        Reason::SystemDisk { mounts } => format!("system disk (holds {})", mounts.join(", ")),
        Reason::NotRemovable { transport } => format!("not removable ({})", connection(transport)),
        Reason::Virtual { virtual_kind } => format!("virtual device ({})", virtual_name(virtual_kind)),
        Reason::ReadOnly => "write-protected".to_string(),
        Reason::NoMedium => "no medium".to_string(),
        Reason::RunningFrom => "the system is running from it".to_string(),
        Reason::Swap => "swap is on it".to_string(),
        Reason::SystemUntraceable { mounts } => {
            format!("could not trace the system mounts ({})", mounts.join(", "))
        }
        Reason::TooLarge { capacity_bytes } => format!("too large ({})", size_label(*capacity_bytes)),
        Reason::Optical => "optical drive".to_string(),
        Reason::InUse { holders } => format!(
            "in use ({})",
            holders
                .iter()
                .map(|h| format!("{} {}", holder_name(h.kind), h.name))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

#[must_use]
pub fn block_text(blocks: &[Block]) -> String {
    blocks
        .iter()
        .map(|b| match b {
            Block::Mounted { mount_points } => format!("mounted at {}", mount_points.join(", ")),
            Block::OpenBy { processes } => format!(
                "open by {}",
                processes
                    .iter()
                    .map(|p| format!("{} ({})", p.comm, p.pid))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            Block::LargeNeedsAck { capacity_bytes } => format!("large ({})", size_label(*capacity_bytes)),
        })
        .collect::<Vec<_>>()
        .join("; ")
}

#[must_use]
pub fn holder_name(k: HolderKind) -> &'static str {
    match k {
        HolderKind::Lvm => "LVM volume",
        HolderKind::Md => "md array",
        HolderKind::Luks => "LUKS mapping",
        HolderKind::DeviceMapper => "device-mapper volume",
        HolderKind::Other => "volume",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The text `wipe --help` printed before the words moved here; it must not change.
    const OLD_METHOD_HELP: &str = "Methods:\n  zero       one pass of zeros (default; NIST SP 800-88 Clear for flash)\n  random     one pass of random data\n  quick      clears the first and last 64 MiB (partition tables and signatures); not a secure erase\n  multipass  three passes (random, random, zero); adds nothing on flash and wears it\n  discard    hardware discard (secure erase where the device has it), then the quick pass; only for devices that advertise it (see show)\n\nOverwriting flash erases everything the device lets the computer address, but spare and remapped blocks are out of reach. For secrets that must never be recovered, destroy the device.";

    #[test]
    fn method_help_is_byte_for_byte_what_the_cli_printed() {
        assert_eq!(method_help(), OLD_METHOD_HELP);
    }
}
