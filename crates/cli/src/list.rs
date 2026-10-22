//! `blankslate list`: the pure part. A [`SystemSnapshot`] in, a [`DeviceList`] and its two renderings out.
//! The CLI only reads the core's verdicts (invariant 3); it never decides what is safe.

use std::fmt::Write as _;

use blankslate_core::{
    Block, Device, EmptySlot, HolderKind, Media, Partition, Reason, SystemSnapshot, Transport, Verdict, VirtualKind,
    Warning, classify, discover, empty_slots, size_label,
};
use serde::Serialize;

/// JSON schema version of `list --json` and `show --json`. Schema 2 carries each verdict's blocks and warnings.
pub const SCHEMA: u32 = 2;

/// One device with the core's verdict. Both are flattened, so an entry is the device's fields plus `"verdict"` (and
/// `"reason"` when protected), exactly as the core serialises them.
#[derive(Debug, Clone, Serialize)]
pub struct Entry {
    #[serde(flatten)]
    pub device: Device,
    #[serde(flatten)]
    pub verdict: Verdict,
}

/// Schema 2. `removable` holds what is not protected (wipeable, or blocked until the user resolves it), `protected` what the core refused; `empty_slots` (part of
/// the schema from the start) are reader slots with no card.
#[derive(Debug, Clone, Serialize)]
pub struct DeviceList {
    pub schema: u32,
    pub removable: Vec<Entry>,
    pub protected: Vec<Entry>,
    pub empty_slots: Vec<EmptySlot>,
}

/// Whether the default view shows a protected device anyway, greyed with its reason: a removable-transport device
/// that is only write-protected or empty (the user can fix that). This reads the core's reason and the transport; it
/// decides nothing about safety.
#[must_use]
pub fn greyed(e: &Entry) -> bool {
    matches!(
        e.verdict,
        Verdict::Protected {
            reason: Reason::ReadOnly | Reason::NoMedium
        }
    ) && matches!(e.device.fingerprint.transport, Transport::Usb { .. } | Transport::SdMmc)
}

#[must_use]
pub fn build(snapshot: &SystemSnapshot) -> DeviceList {
    let (removable, protected) = discover(snapshot)
        .into_iter()
        .map(|device| {
            let verdict = classify(snapshot, &device);
            Entry { device, verdict }
        })
        .partition(|e| !matches!(e.verdict, Verdict::Protected { .. }));
    DeviceList {
        schema: SCHEMA,
        removable,
        protected,
        empty_slots: empty_slots(snapshot),
    }
}

/// Pretty JSON, or one compact line when `compact` (the `--watch` stream is NDJSON).
#[must_use]
pub fn render_json(list: &DeviceList, compact: bool) -> String {
    let json = if compact {
        serde_json::to_string(list)
    } else {
        serde_json::to_string_pretty(list)
    };
    json.expect("a DeviceList always serialises")
}

#[must_use]
pub fn render_human(list: &DeviceList, all: bool) -> String {
    let mut out = String::new();
    let shown: Vec<&Entry> = list
        .removable
        .iter()
        .chain(list.protected.iter().filter(|e| all || greyed(e)))
        .collect();
    // A greyed device is on screen as a candidate-to-be, so the "none" line would contradict it.
    let none = list.removable.is_empty() && !list.protected.iter().any(greyed);
    if none {
        out.push_str("No removable devices found.\n");
    }
    for (i, e) in shown.iter().enumerate() {
        if i > 0 || none {
            out.push('\n');
        }
        out.push_str(&block(e));
    }
    for slot in &list.empty_slots {
        let _ = writeln!(out, "Empty slot: {} ({})", slot.label, slot_kind(&slot.transport));
    }
    let hidden: Vec<&Entry> = list.protected.iter().filter(|e| !all && !greyed(e)).collect();
    if !hidden.is_empty() {
        let _ = writeln!(out, "{}", hidden_hint(&hidden));
    }
    out
}

/// `show <device>`: the device's block, what identifies it (kernel name, by-id path, serial, bus path, sector sizes),
/// then each block or reason of its verdict on a line of its own (warnings are already part of the block).
#[must_use]
pub fn render_show(e: &Entry) -> String {
    let mut out = block(e);
    let (d, f) = (&e.device, &e.device.fingerprint);
    let _ = writeln!(
        out,
        "  Kernel name: /dev/{} ({})",
        d.platform.kernel_name, d.platform.major_minor
    );
    let _ = writeln!(out, "  By-id:       {}", f.by_id.as_deref().unwrap_or("-"));
    let _ = writeln!(out, "  Serial:      {}", f.serial.as_deref().unwrap_or("-"));
    let _ = writeln!(out, "  Bus path:    {}", f.bus_path.as_deref().unwrap_or("-"));
    let _ = writeln!(
        out,
        "  Sectors:     {} logical, {} physical",
        f.logical_sector, f.physical_sector
    );
    let _ = writeln!(
        out,
        "  Discard:     {}",
        if d.discard_supported {
            "supported"
        } else {
            "not supported"
        }
    );
    match &e.verdict {
        Verdict::Wipeable { .. } => {}
        Verdict::Blocked { blocks, .. } => {
            for b in blocks {
                let _ = writeln!(out, "  Block:  {}", block_text(std::slice::from_ref(b)));
            }
        }
        Verdict::Protected { reason } => {
            let _ = writeln!(out, "  Reason: {}", reason_text(reason));
        }
    }
    out
}

/// `show --json`: schema 2, one entry.
#[derive(Debug, Clone, Serialize)]
pub struct Shown<'a> {
    pub schema: u32,
    pub device: &'a Entry,
}

#[must_use]
pub fn render_show_json(e: &Entry) -> String {
    serde_json::to_string_pretty(&Shown {
        schema: SCHEMA,
        device: e,
    })
    .expect("an Entry always serialises")
}

fn warning_text(w: &Warning) -> String {
    match w {
        Warning::EfiSystemPartition => "has an EFI system partition".to_string(),
        Warning::IsoHybrid => "looks like a bootable ISO image".to_string(),
        Warning::LinuxRoot { fs: Some(fs) } => format!("holds a Linux root filesystem ({fs})"),
        Warning::LinuxRoot { fs: None } => "holds a Linux root filesystem".to_string(),
    }
}

fn hidden_hint(protected: &[&Entry]) -> String {
    // Counts per reason, in first-seen order.
    let mut counts: Vec<(String, usize)> = Vec::new();
    for e in protected {
        let name = match &e.verdict {
            Verdict::Protected { reason } => reason_kind(reason),
            Verdict::Wipeable { .. } | Verdict::Blocked { .. } => continue,
        };
        match counts.iter_mut().find(|(n, _)| *n == name) {
            Some((_, c)) => *c += 1,
            None => counts.push((name, 1)),
        }
    }
    let by_reason = counts
        .iter()
        .map(|(n, c)| format!("{c} {n}"))
        .collect::<Vec<_>>()
        .join(", ");
    let n = protected.len();
    let noun = if n == 1 { "device" } else { "devices" };
    format!("{n} protected {noun} hidden ({by_reason}), --all shows them")
}

fn reason_kind(r: &Reason) -> String {
    match r {
        Reason::SystemDisk { .. } => "system disk",
        Reason::NotRemovable { .. } => "not removable",
        Reason::Virtual { .. } => "virtual",
        Reason::ReadOnly => "read-only",
        Reason::NoMedium => "no medium",
        Reason::RunningFrom => "running from",
        Reason::Swap => "swap",
        Reason::InUse { .. } => "in use",
        Reason::SystemUntraceable { .. } => "system untraceable",
        Reason::TooLarge { .. } => "too large",
        Reason::Optical => "optical",
    }
    .to_string()
}

#[must_use]
pub fn block(e: &Entry) -> String {
    let d = &e.device;
    let mut out = String::new();
    let _ = writeln!(out, "{}", d.display_tag);
    let _ = writeln!(out, "  Connection: {}", connection(&d.fingerprint.transport));
    let _ = writeln!(out, "  Capacity:   {}", bytes_label(d.fingerprint.capacity_bytes));
    let _ = writeln!(out, "  Media:      {}", media(d));
    if d.read_only {
        out.push_str("  Write-protected\n");
    }
    if !d.partitions.is_empty() {
        out.push_str("  Partitions:\n");
        for p in &d.partitions {
            let _ = writeln!(out, "    {}", partition(p));
        }
    }
    let _ = match &e.verdict {
        Verdict::Wipeable { .. } => writeln!(out, "  Status: Wipeable"),
        Verdict::Blocked { blocks, .. } => writeln!(out, "  Status: Blocked - {}", block_text(blocks)),
        Verdict::Protected { reason } => writeln!(out, "  Status: Protected - {}", reason_text(reason)),
    };
    if let Verdict::Wipeable { warnings } | Verdict::Blocked { warnings, .. } = &e.verdict {
        for w in warnings {
            let _ = writeln!(out, "  Warning: {}", warning_text(w));
        }
    }
    out
}

fn partition(p: &Partition) -> String {
    let mounted = if p.mount_points.is_empty() {
        "not mounted".to_string()
    } else {
        format!("mounted at {}", p.mount_points.join(", "))
    };
    format!(
        "{}  {}  {}  {}  {mounted}",
        p.name,
        p.label.as_deref().unwrap_or("-"),
        p.fs_type.as_deref().unwrap_or("-"),
        bytes_label(p.capacity_bytes),
    )
}

fn media(d: &Device) -> &'static str {
    match (d.media, &d.fingerprint.transport) {
        (Media::UsbStick, _) => "USB stick",
        (Media::SdCard, Transport::Usb { .. }) => "SD card (in USB reader)",
        (Media::SdCard, _) => "SD card",
        (Media::Disk, _) => "Disk",
        (Media::Optical, _) => "Optical drive",
        (Media::Virtual, _) => "Virtual device",
    }
}

fn connection(t: &Transport) -> String {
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

fn slot_kind(t: &Transport) -> String {
    match t {
        Transport::Usb { .. } => "USB card reader".to_string(),
        other => connection(other),
    }
}

fn virtual_name(k: &VirtualKind) -> &'static str {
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

fn holder_name(k: HolderKind) -> &'static str {
    match k {
        HolderKind::Lvm => "LVM volume",
        HolderKind::Md => "md array",
        HolderKind::Luks => "LUKS mapping",
        HolderKind::DeviceMapper => "device-mapper volume",
        HolderKind::Other => "volume",
    }
}

/// Decimal units. From 1 GB up this is the core's `size_label`, so Capacity agrees with the display tag at every rounding
/// boundary; below that, MB with the same promote-after-rounding rule.
#[must_use]
pub fn bytes_label(bytes: u64) -> String {
    #[allow(clippy::cast_precision_loss)]
    let mb = bytes as f64 / 1e6;
    if mb < 1.0 {
        format!("{bytes} B")
    } else if mb.round() >= 1000.0 {
        size_label(bytes)
    } else if mb < 9.95 {
        format!("{mb:.1} MB")
    } else {
        format!("{mb:.0} MB")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bytes_label_units() {
        assert_eq!(bytes_label(0), "0 B");
        assert_eq!(bytes_label(512), "512 B");
        assert_eq!(bytes_label(4_194_304), "4.2 MB");
        assert_eq!(bytes_label(32_015_679_488), "32 GB");
        assert_eq!(bytes_label(4_000_000_000), "4.0 GB");
        assert_eq!(bytes_label(6_001_175_035_904), "6 TB");
    }

    #[test]
    fn bytes_label_does_not_round_across_its_boundaries() {
        assert_eq!(bytes_label(999_400), "999400 B");
        assert_eq!(bytes_label(9_940_000), "9.9 MB");
        assert_eq!(bytes_label(9_960_000), "10 MB");
        assert_eq!(bytes_label(999_400_000), "999 MB");
        assert_eq!(bytes_label(999_600_000), "1.0 GB");
        assert_eq!(bytes_label(999_600_000_000), "1 TB");
        assert_eq!(bytes_label(4_040_000_000_000), "4.04 TB");
        assert_eq!(bytes_label(4_000_000_000_000), "4 TB");
    }

    #[test]
    fn usb_speed_labels() {
        let usb = |s| connection(&Transport::Usb { speed_mbps: s });
        assert_eq!(usb(Some(12)), "USB 1.1 (12 Mbit/s)");
        assert_eq!(usb(Some(480)), "USB 2 (480 Mbit/s)");
        assert_eq!(usb(Some(5000)), "USB 3 (5000 Mbit/s)");
        assert_eq!(usb(Some(10_000)), "USB 3.1 (10000 Mbit/s)");
        assert_eq!(usb(Some(20_000)), "USB 3.2 (20000 Mbit/s)");
        assert_eq!(usb(Some(1)), "USB (1 Mbit/s)");
        assert_eq!(usb(None), "USB");
    }
}
