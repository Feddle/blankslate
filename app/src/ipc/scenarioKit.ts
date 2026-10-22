// Builders for mock scenarios. They return the generated binding types, so a scenario that drifts from the core's wire
// shape fails `bun run check` (the bindings themselves are pinned by a Rust test).
import type { Device, DeviceEntry, DeviceList, EmptySlot, Media, Partition, Transport, Verdict } from "./bindings";

export interface DeviceSpec {
  /** Becomes the sysfs path (the card key) and kernel name. */
  id: string;
  tag: string;
  bytes: number;
  transport: Transport;
  media: Media;
  readOnly?: boolean;
  partitions?: Partial<Partition>[];
}

export function device(spec: DeviceSpec): Device {
  return {
    fingerprint: {
      transport: spec.transport,
      bus_path: null,
      vendor: null,
      model: null,
      serial: null,
      capacity_bytes: spec.bytes,
      logical_sector: 512,
      physical_sector: 512,
      by_id: `/dev/disk/by-id/mock-${spec.id}`,
      sysfs_path: `/sys/devices/mock/${spec.id}`,
    },
    display_tag: spec.tag,
    media: spec.media,
    removable_hint: spec.media === "usb_stick" || spec.media === "sd_card",
    read_only: spec.readOnly ?? false,
    discard_supported: false,
    partitions: (spec.partitions ?? []).map((p, i) => ({
      name: `${spec.id}${i + 1}`,
      fs_type: null,
      label: null,
      capacity_bytes: null,
      mount_points: [],
      ...p,
    })),
    mount_points: [],
    platform: { kernel_name: spec.id, major_minor: "8:0" },
  };
}

export const candidate: Verdict = { verdict: "wipeable", warnings: [] };

export function entry(spec: DeviceSpec, verdict: Verdict = candidate): DeviceEntry {
  return { device: device(spec), verdict };
}

export function list(entries: DeviceEntry[], empty_slots: EmptySlot[] = [], updates_unavailable: string | null = null): DeviceList {
  return { entries, empty_slots, updates_unavailable };
}

export const sandisk: DeviceSpec = {
  id: "sdb",
  tag: "SanDisk Ultra 32 GB · ...4F2A",
  bytes: 32_000_000_000,
  transport: { kind: "usb", speed_mbps: 5000 },
  media: "usb_stick",
  partitions: [{ label: "PHOTOS", fs_type: "exfat" }, { fs_type: "ext4" }],
};

export const builtInSd: DeviceSpec = {
  id: "mmcblk0",
  tag: "Built-in reader SD 64 GB · ...91C0",
  bytes: 64_000_000_000,
  transport: { kind: "sd_mmc" },
  media: "sd_card",
  partitions: [{ label: "CAMERA", fs_type: "vfat", mount_points: ["/media/ana/CAMERA"] }],
};

export const longName: DeviceSpec = {
  id: "sdc",
  tag: "Generic Mass Storage Device With An Exceedingly Long Marketing Name 128 GB · ...0007",
  bytes: 128_000_000_000,
  transport: { kind: "usb", speed_mbps: 480 },
  media: "usb_stick",
  partitions: [{ label: "A partition label that goes on and on and does not fit in any card at all" }],
};

export const systemDisk: DeviceSpec = {
  id: "vda",
  tag: "Virtio disk 40 GB · ...A1B2",
  bytes: 40_000_000_000,
  transport: { kind: "virtio" },
  media: "disk",
  partitions: [{ fs_type: "ext4", mount_points: ["/", "/boot/efi"] }],
};

export const lockedSd: DeviceSpec = {
  id: "mmcblk1",
  tag: "Locked SD 16 GB · ...5D3E",
  bytes: 16_000_000_000,
  transport: { kind: "sd_mmc" },
  media: "sd_card",
  readOnly: true,
  partitions: [{ label: "LOCKED" }],
};

export const opticalDrive: DeviceSpec = {
  id: "sr0",
  tag: "QEMU DVD-ROM 1.2 GB · ...8C21",
  bytes: 1_200_000_000,
  transport: { kind: "scsi" },
  media: "optical",
};

export const bigDisk: DeviceSpec = {
  id: "sdd",
  tag: "Seagate Backup 2 TB · ...77AB",
  bytes: 2_000_000_000_000,
  transport: { kind: "usb", speed_mbps: 5000 },
  media: "usb_stick",
  partitions: [{ label: "BACKUP", fs_type: "ntfs" }],
};
