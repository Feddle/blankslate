// Builders for mock scenarios. They return the generated binding types, so a scenario that drifts from the core's wire
// shape fails `bun run check` (the bindings themselves are pinned by a Rust test).
import type {
  Admission,
  BadRange,
  Device,
  DeviceEntry,
  DeviceList,
  EmptySlot,
  Media,
  Partition,
  Record_Serialize,
  Settings,
  Transport,
  Verdict,
  VerifyOutcome,
} from "./bindings";
import type { BatchScript, DeviceEnd, DeviceRun } from "./mockBackend";

export interface DeviceSpec {
  /** Becomes the sysfs path (the card key) and kernel name. */
  id: string;
  tag: string;
  bytes: number;
  transport: Transport;
  media: Media;
  readOnly?: boolean;
  /** The device advertises hardware discard. */
  discard?: boolean;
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
    discard_supported: spec.discard ?? false,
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

/**
 * The mock's stand-in for the core's `jobs::admission` (the real app gets `admission` from the core): wipeable is
 * ready, blocked only by the over-512 GB acknowledgement needs it, everything else is refused.
 */
export function admissionOf(verdict: Verdict): Admission {
  if (verdict.verdict === "wipeable") return "ready";
  const onlyLarge = verdict.verdict === "blocked" && verdict.blocks.length > 0 && verdict.blocks.every((b) => b.block === "large_needs_ack");
  return onlyLarge ? "needs_large_ack" : "refused";
}

export function entry(spec: DeviceSpec, verdict: Verdict = candidate): DeviceEntry {
  return { device: device(spec), verdict, admission: admissionOf(verdict) };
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

// --- batch scripts -------------------------------------------------------------------------------------------------


/** How one device behaves in a mock batch: bytes per second of mock time, and how it ends. */
export function deviceRun(rate: number, end: DeviceEnd = "completed", extra: Partial<DeviceRun> = {}): DeviceRun {
  return { rate, end, ...extra };
}

/** A batch script. `runs` is keyed by the device spec `id` (`sdb`); devices without one use `fallback`. */
export function batchScript(script: Partial<BatchScript> = {}): BatchScript {
  return { fallback: deviceRun(1_000_000_000), ...script };
}

const noBadRanges: BadRange[] = [];

/** One history line for a device spec, as `read_history` returns it (newest first in the scenario's list). */
export function historyRecord(spec: DeviceSpec, over: Partial<Record_Serialize> = {}): Record_Serialize {
  const verify: VerifyOutcome = { result: "passed" };
  return {
    schema: 1,
    job_id: 1,
    started: "2026-10-30T09:00:00Z",
    ended: "2026-10-30T09:12:40Z",
    display_tag: spec.tag,
    fingerprint: device(spec).fingerprint as Record_Serialize["fingerprint"],
    method: "zero",
    verify: "full",
    verify_result: verify,
    outcome: "completed",
    reason: null,
    bytes_written: spec.bytes,
    bad_ranges: noBadRanges,
    discard_secure: null,
    app_version: "mock",
    hostname: "mock-host",
    ...over,
  };
}

export const defaultSettings: Required<Settings> = { theme: "system", method: "zero", verify: null, reduce_motion: false };

export function settings(over: Partial<Settings> = {}): Settings {
  return { ...defaultSettings, ...over };
}

/** The n-th of a row of identical 4 GB sticks (`sd01`, `sd02`, ...): the tag suffix is unique per n. */
export function stick(n: number, bytes = 4_000_000_000): DeviceSpec {
  const nn = String(n).padStart(2, "0");
  return {
    id: `sd${nn}`,
    tag: `Stick ${nn} 4 GB · ...A0${nn}`,
    bytes,
    transport: { kind: "usb", speed_mbps: 480 },
    media: "usb_stick",
    partitions: [{ label: `STICK${nn}`, fs_type: "vfat" }],
  };
}

export const sticks = (count: number): DeviceSpec[] => Array.from({ length: count }, (_, i) => stick(i + 1));
