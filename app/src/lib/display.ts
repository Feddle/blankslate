import type { BadRange, Block, Device, DeviceEntry, DeviceList, EmptySlot, Media, Partition, Phase, Reason, Transport, Verdict } from "../ipc/bindings";

export type Tone = "ok" | "warn" | "grey";
export type BadgeIcon = "check" | "lock";

export interface Badge {
  tone: Tone;
  icon: BadgeIcon;
  label: string;
  /** Why, for a blocked or protected device; empty for a wipeable one. */
  detail: string;
}

/** Renders the core's verdict. The UI never derives safety from device fields (invariant 3). */
export function verdictBadge(verdict: Verdict): Badge {
  if (verdict.verdict === "wipeable") {
    return { tone: "ok", icon: "check", label: "Removable", detail: "" };
  }
  if (verdict.verdict === "blocked") {
    return { tone: "warn", icon: "lock", label: "Blocked", detail: blockText(verdict.blocks) };
  }
  return { tone: "grey", icon: "lock", label: "Protected", detail: reasonText(verdict.reason) };
}

/** Each block as its own line of text, in the core's order. */
export function blockLines(blocks: Block[]): string[] {
  return blocks.map((b) => {
    switch (b.block) {
      case "mounted":
        return `Mounted at ${b.mount_points.join(", ")}`;
      case "open_by":
        return `Open by ${b.processes.map((p) => `${p.comm} (${p.pid})`).join(", ")}`;
      case "large_needs_ack":
        return `${formatCapacity(b.capacity_bytes)}, over 512 GB`;
    }
  });
}

export function blockText(blocks: Block[]): string {
  return blockLines(blocks).join("; ");
}

/** What to do about a blocked device, keyed only on its blocks (static text, no safety decision). */
export function blockFixText(blocks: Block[]): string {
  const hints = new Set(
    blocks.map((b) => {
      switch (b.block) {
        case "mounted":
          return "Unmount it, then refresh the list.";
        case "open_by":
          return "Close the programs that have it open, then refresh the list.";
        case "large_needs_ack":
          return "This device is over 512 GB, so erasing it needs an explicit acknowledgement.";
      }
    }),
  );
  return [...hints].join(" ");
}

export function reasonText(reason: Reason): string {
  switch (reason.reason) {
    case "system_disk":
      return "System disk";
    case "not_removable":
      return `Not removable (${transportLabel(reason.transport)})`;
    case "virtual":
      return `Virtual device (${virtualKindLabel(reason.virtual_kind)})`;
    case "read_only":
      return "Write-protected";
    case "no_medium":
      return "No media";
    case "running_from":
      return "Running from it";
    case "swap":
      return "Swap is on it";
    case "in_use":
      return "In use";
    case "system_untraceable":
      return "System disk could not be traced";
    case "too_large":
      return "Over 4 TB";
    case "optical":
      return "Optical drive";
  }
}

/**
 * What the user can do about a protected device, keyed only on the core's reason. Static text: it makes no safety
 * decision and reads no device field. The amber "resolvable block" (`blockFixText`) has its *Unmount* action on the card.
 */
export function fixText(reason: Reason): string {
  switch (reason.reason) {
    case "system_disk":
      return "Nothing to fix: this is the disk your system runs from, and blankslate never erases it.";
    case "not_removable":
      return "Nothing to fix: only USB sticks and SD cards can be erased, never internal disks.";
    case "virtual":
      return "Nothing to fix: virtual devices (loop, RAM, optical, device-mapper, md) are never erased.";
    case "read_only":
      return "The device reports itself write-protected. If it has a lock switch, slide it to unlocked and plug the device in again; otherwise it cannot be erased.";
    case "no_medium":
      return "No media is present. Insert a card or stick.";
    case "running_from":
      return "The system is running from this device. Restart from another disk first.";
    case "swap":
      return "Swap is active on this device. Turn it off first (swapoff).";
    case "in_use":
      return "A volume group, md array or encrypted mapping is active on this device. Close it first.";
    case "system_untraceable":
      return "Nothing to fix here: blankslate could not tell which disks the system runs from, so it refuses every device.";
    case "too_large":
      return "Nothing to fix: devices over 4 TB are not removable media and are never erased.";
    case "optical":
      return "Nothing to fix: optical drives are never erased.";
  }
}

function virtualKindLabel(kind: string): string {
  return kind === "device_mapper" ? "device-mapper" : kind;
}

/** USB link speed as the bus advertises it: 480 -> "480 Mbit/s", 5000 -> "5 Gbit/s". */
function speedLabel(mbps: number): string {
  return mbps >= 1000 ? `${mbps / 1000} Gbit/s` : `${mbps} Mbit/s`;
}

export function transportLabel(transport: Transport): string {
  switch (transport.kind) {
    case "usb":
      return transport.speed_mbps === null ? "USB" : `USB · ${speedLabel(transport.speed_mbps)}`;
    case "sd_mmc":
      return "SD/MMC";
    case "emmc":
      return "eMMC";
    case "sata":
      return "SATA";
    case "nvme":
      return "NVMe";
    case "virtio":
      return "virtio";
    case "scsi":
      return "SCSI";
    case "virtual":
      return `Virtual (${virtualKindLabel(transport.virtual_kind)})`;
    case "other":
      return "Other";
  }
}

export function mediaLabel(media: Media): string {
  switch (media) {
    case "usb_stick":
      return "USB stick";
    case "sd_card":
      return "SD card";
    case "disk":
      return "Disk";
    case "optical":
      return "Optical drive";
    case "virtual":
      return "Virtual device";
  }
}

/** Decimal units, as drive makers and the PRD's display tags use them. Rounding may promote to the next unit. */
export function formatCapacity(bytes: number | null): string {
  if (bytes === null) return "Unknown size";
  const units = ["B", "kB", "MB", "GB", "TB"];
  const round = (v: number) => (v >= 100 ? Math.round(v) : Math.round(v * 10) / 10);
  let value = bytes;
  let unit = 0;
  while (unit < units.length - 1 && (value >= 1000 || (unit > 0 && round(value) >= 1000))) {
    value /= 1000;
    unit += 1;
  }
  return `${unit === 0 ? Math.round(value) : round(value)} ${units[unit]}`;
}

/** A partition as the user recognises it: its label, else its filesystem. Unlabelled, typeless ones are omitted. */
export function partitionName(partition: Partition): string | null {
  return partition.label || partition.fs_type || null;
}

export function partitionLabels(device: Device): string[] {
  return device.partitions.map(partitionName).filter((l): l is string => l !== null);
}

/** Where partitions are mounted. Informational only: nothing decides a badge from it. */
export function mountPoints(device: Device): string[] {
  return device.partitions.flatMap((p) => p.mount_points);
}

/** Card key. `sysfs_path` is unique per disk even for identical sticks that report no serial. */
export function deviceKey(entry: DeviceEntry): string {
  return entry.device.fingerprint.sysfs_path;
}

export function slotKey(slot: EmptySlot): string {
  return `slot:${slot.platform.kernel_name}`;
}

/**
 * A protected device the main grid shows anyway, greyed with its reason: removable transport (USB, SD/MMC) and only
 * write-protected or empty, which the user can fix. Same rule as `blankslate list` (PRD 4.1). It reads the core's
 * reason and the transport; it decides nothing about safety.
 */
export function isGreyed(entry: DeviceEntry): boolean {
  const v = entry.verdict;
  if (v.verdict !== "protected") return false;
  if (v.reason.reason !== "read_only" && v.reason.reason !== "no_medium") return false;
  const kind = entry.device.fingerprint.transport.kind;
  return kind === "usb" || kind === "sd_mmc";
}

export function groupDevices(list: DeviceList): {
  removable: DeviceEntry[];
  greyed: DeviceEntry[];
  protectedEntries: DeviceEntry[];
} {
  return {
    removable: list.entries.filter((e) => e.verdict.verdict !== "protected"),
    greyed: list.entries.filter(isGreyed),
    protectedEntries: list.entries.filter((e) => e.verdict.verdict === "protected" && !isGreyed(e)),
  };
}

/** "Erasing", "Verifying" and so on, for the running card. */
export function phaseLabel(phase: Phase | null): string {
  if (phase === null) return "Starting";
  switch (phase.kind) {
    case "discard":
      return "Discarding";
    case "pass":
      return phase.of > 1 ? `Erasing, pass ${phase.n} of ${phase.of}` : "Erasing";
    case "flush":
      return "Flushing";
    case "verify":
      return "Verifying";
  }
}

/** Bytes per second, e.g. "42.5 MB/s". */
export function formatSpeed(bps: number | null): string {
  return bps === null ? "-" : `${formatCapacity(bps)}/s`;
}

/** Seconds left as "0:45", "12:05" or "1:02:03". */
export function formatEta(seconds: number | null): string {
  if (seconds === null) return "-";
  const s = Math.max(0, Math.round(seconds));
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  const ss = String(s % 60).padStart(2, "0");
  return h > 0 ? `${h}:${String(m).padStart(2, "0")}:${ss}` : `${m}:${ss}`;
}

/** The bad ranges as one line: how many, how much, and where the first few start. */
export function badRangesLine(ranges: BadRange[]): string {
  const total = ranges.reduce((sum, r) => sum + (r.len ?? 0), 0);
  const first = ranges
    .slice(0, 3)
    .map((r) => (r.off === null ? "unknown offset" : `offset ${r.off}`))
    .join(", ");
  const more = ranges.length > 3 ? `, and ${ranges.length - 3} more` : "";
  return `${ranges.length} bad ${ranges.length === 1 ? "range" : "ranges"}, ${formatCapacity(total)} in all (${first}${more})`;
}
