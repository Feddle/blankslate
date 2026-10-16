//! The portable device model (PRD §4). No Linux paths beyond `PlatformDetail` and the fingerprint's sysfs/by-id
//! fields, which PRD §4.2 puts in the fingerprint so M1's helper can compare them.
//!
//! Byte counts are `u64`, serialised as JSON numbers (exact below 2^53, about 9 PB) and exported to TypeScript as
//! `number`; L1's JSON schema 1 and U2's bindings rely on that.

use serde::{Deserialize, Serialize};
use specta::Type;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum VirtualKind {
    Loop,
    Ram,
    Zram,
    Nbd,
    DeviceMapper,
    Md,
    Optical,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Transport {
    Usb {
        speed_mbps: Option<u32>,
    },
    /// An SD card (sysfs `device/type` is `SD`).
    SdMmc,
    /// Soldered eMMC (sysfs `device/type` is `MMC`); not removable.
    Emmc,
    Sata,
    Nvme,
    Virtio,
    Scsi,
    Virtual {
        virtual_kind: VirtualKind,
    },
    Other,
}

impl Transport {
    #[must_use]
    pub fn is_removable_class(&self) -> bool {
        matches!(self, Transport::Usb { .. } | Transport::SdMmc)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum Media {
    UsbStick,
    SdCard,
    Disk,
    Optical,
    Virtual,
}

/// PRD §4.2. Compared by the helper right before it opens a device (M1), so it derives `Eq`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct Fingerprint {
    pub transport: Transport,
    pub bus_path: Option<String>,
    pub vendor: Option<String>,
    pub model: Option<String>,
    pub serial: Option<String>,
    #[specta(type = f64)]
    pub capacity_bytes: u64,
    pub logical_sector: u32,
    pub physical_sector: u32,
    pub by_id: Option<String>,
    pub sysfs_path: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct Partition {
    pub name: String,
    pub fs_type: Option<String>,
    pub label: Option<String>,
    #[specta(type = f64)]
    pub capacity_bytes: u64,
    pub mount_points: Vec<String>,
}

/// Linux specifics the core's callers may show but never decide on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct PlatformDetail {
    pub kernel_name: String,
    pub major_minor: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct Device {
    pub fingerprint: Fingerprint,
    pub display_tag: String,
    pub media: Media,
    pub removable_hint: bool,
    pub read_only: bool,
    pub partitions: Vec<Partition>,
    pub platform: PlatformDetail,
}

/// A reader slot with no card in it (PRD §4.3): shown as a slot, never as a device, never selectable.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct EmptySlot {
    pub label: String,
    pub transport: Transport,
    pub platform: PlatformDetail,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum Reason {
    SystemDisk {
        mounts: Vec<String>,
    },
    NotRemovable {
        transport: Transport,
    },
    Virtual {
        virtual_kind: VirtualKind,
    },
    ReadOnly,
    /// Defensive: a device with no capacity is never a candidate. `discover` never yields one.
    NoMedium,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(tag = "verdict", rename_all = "snake_case")]
pub enum Verdict {
    Candidate,
    Protected { reason: Reason },
}

/// `SanDisk Ultra 32 GB · ...4F2A` (PRD §4.2). The suffix is the last four alphanumerics of the serial; without a
/// serial it is four hex digits of a stable hash of the bus path, capacity and model, never a bus-path tail.
#[must_use]
pub fn display_tag(fp: &Fingerprint, media: Media) -> String {
    let name = match (fp.vendor.as_deref(), fp.model.as_deref()) {
        (Some(v), Some(m)) if m.starts_with(v) => m.to_string(),
        (Some(v), Some(m)) => format!("{v} {m}"),
        (Some(x), None) | (None, Some(x)) => x.to_string(),
        (None, None) => match media {
            Media::UsbStick => "USB device",
            Media::SdCard => "SD card",
            _ => "Disk",
        }
        .to_string(),
    };
    format!("{name} {} · ...{}", size_label(fp.capacity_bytes), suffix(fp))
}

/// Decimal size as the display tag prints it (`32 GB`, `1 TB`, `4.04 TB`); the unit is picked after rounding.
#[must_use]
pub fn size_label(bytes: u64) -> String {
    #[allow(clippy::cast_precision_loss)]
    let gb = bytes as f64 / 1e9;
    // Pick the unit from the rounded value, so 999.6 GB reads "1 TB" and 9.96 GB reads "10 GB", never "1000 GB".
    if gb < 9.95 {
        format!("{gb:.1} GB")
    } else if gb.round() < 1000.0 {
        format!("{} GB", gb.round())
    } else {
        // Two decimals so a disk just over the PRD 5.2 limit of 4 TB does not read as exactly "4 TB".
        let tb = format!("{:.2}", gb / 1000.0);
        format!("{} TB", tb.trim_end_matches('0').trim_end_matches('.'))
    }
}

fn suffix(fp: &Fingerprint) -> String {
    if let Some(serial) = fp.serial.as_deref() {
        let alnum: Vec<char> = serial.chars().filter(char::is_ascii_alphanumeric).collect();
        if !alnum.is_empty() {
            let from = alnum.len().saturating_sub(4);
            return alnum[from..].iter().collect::<String>().to_uppercase();
        }
    }
    // FNV-1a, 32 bit.
    let mut h: u32 = 0x811c_9dc5;
    let seed = format!(
        "{}|{}|{}",
        fp.bus_path.as_deref().unwrap_or(""),
        fp.capacity_bytes,
        fp.model.as_deref().unwrap_or("")
    );
    for b in seed.bytes() {
        h ^= u32::from(b);
        h = h.wrapping_mul(0x0100_0193);
    }
    format!("{:04X}", h & 0xffff)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fp(vendor: Option<&str>, model: Option<&str>, serial: Option<&str>, bytes: u64) -> Fingerprint {
        Fingerprint {
            transport: Transport::Usb { speed_mbps: Some(480) },
            bus_path: Some("pci-0000:00:14.0-usb-0:2.1:1.0-scsi-0:0:0:0".into()),
            vendor: vendor.map(Into::into),
            model: model.map(Into::into),
            serial: serial.map(Into::into),
            capacity_bytes: bytes,
            logical_sector: 512,
            physical_sector: 512,
            by_id: None,
            sysfs_path: "/sys/devices/x".into(),
        }
    }

    #[test]
    fn size_label_does_not_round_across_its_boundaries() {
        assert_eq!(size_label(999_400_000_000), "999 GB");
        assert_eq!(size_label(999_600_000_000), "1 TB");
        assert_eq!(size_label(9_940_000_000), "9.9 GB");
        assert_eq!(size_label(9_960_000_000), "10 GB");
        assert_eq!(size_label(4_000_000_000_000), "4 TB");
        assert_eq!(size_label(4_040_000_000_000), "4.04 TB");
        assert_eq!(size_label(1_500_000_000_000), "1.5 TB");
    }

    #[test]
    fn prd_example_tag() {
        let f = fp(
            Some("SanDisk"),
            Some("Ultra"),
            Some("4C530001230508114F2A"),
            32_015_679_488,
        );
        assert_eq!(display_tag(&f, Media::UsbStick), "SanDisk Ultra 32 GB · ...4F2A");
    }

    #[test]
    fn model_already_naming_vendor_is_not_doubled() {
        let f = fp(
            Some("Samsung"),
            Some("Samsung_SSD_T7"),
            Some("S6XNNS0T123456A"),
            1_000_204_886_016,
        );
        assert_eq!(display_tag(&f, Media::Disk), "Samsung_SSD_T7 1 TB · ...456A");
    }

    #[test]
    fn missing_serial_uses_stable_hash_not_bus_path_tail() {
        let f = fp(Some("Generic"), Some("Flash Disk"), None, 8_000_000_000);
        let tag = display_tag(&f, Media::UsbStick);
        assert_eq!(tag, display_tag(&f, Media::UsbStick));
        assert!(!tag.ends_with("2.1"), "{tag}");
        let mut other = f.clone();
        other.bus_path = Some("pci-0000:00:14.0-usb-0:3:1.0-scsi-0:0:0:0".into());
        assert_ne!(tag, display_tag(&other, Media::UsbStick));
    }

    #[test]
    fn no_vendor_or_model_falls_back_by_media() {
        let f = fp(None, None, Some("ABCD1234"), 16_000_000_000);
        assert_eq!(display_tag(&f, Media::SdCard), "SD card 16 GB · ...1234");
        assert_eq!(display_tag(&f, Media::UsbStick), "USB device 16 GB · ...1234");
    }

    #[test]
    fn small_sizes_keep_a_decimal() {
        let f = fp(Some("A"), Some("B"), Some("1111"), 4_000_000_000);
        assert!(display_tag(&f, Media::UsbStick).contains("4.0 GB"));
    }
}
