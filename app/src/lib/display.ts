import type { Device, DeviceEntry, DeviceList, Media, Reason, Transport, Verdict } from "../ipc/types";

export type Tone = "ok" | "grey";
export type BadgeIcon = "check" | "lock";

export interface Badge {
  tone: Tone;
  icon: BadgeIcon;
  label: string;
  /** Why, for a protected device; empty for a candidate. */
  detail: string;
}

/** Renders the core's verdict. The UI never derives safety from device fields (invariant 3). */
export function verdictBadge(verdict: Verdict): Badge {
  if (verdict.kind === "candidate") {
    return { tone: "ok", icon: "check", label: "Removable", detail: "" };
  }
  return { tone: "grey", icon: "lock", label: "Protected", detail: reasonText(verdict.reason) };
}

export function reasonText(reason: Reason): string {
  switch (reason.kind) {
    case "systemDisk":
      return "System disk";
    case "notRemovable":
      return `Not removable (${transportLabel(reason.transport)})`;
    case "virtual":
      return `Virtual device (${reason.virtualKind})`;
    case "readOnly":
      return "Write-protected";
  }
}

export function transportLabel(transport: Transport): string {
  switch (transport.kind) {
    case "usb":
      return transport.speed ? `USB · ${transport.speed}` : "USB";
    case "sdMmc":
      return "SD/MMC";
    case "sata":
      return "SATA";
    case "nvme":
      return "NVMe";
    case "virtio":
      return "virtio";
    case "scsi":
      return "SCSI";
    case "virtual":
      return `Virtual (${transport.virtualKind})`;
    case "other":
      return "Other";
  }
}

export function mediaLabel(media: Media): string {
  switch (media) {
    case "stick":
      return "USB stick";
    case "sd":
      return "SD card";
    case "microSd":
      return "microSD card";
    case "reader":
      return "Card reader";
    case "disk":
      return "Disk";
    case "unknown":
      return "Storage device";
  }
}

/** Decimal units, as drive makers and the PRD's display tags use them. Rounding may promote to the next unit. */
export function formatCapacity(bytes: number): string {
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

export function partitionLabels(device: Device): string[] {
  return device.partitions.map((p) => p.label).filter((l): l is string => l !== null && l !== "");
}

export function groupDevices(list: DeviceList): { removable: DeviceEntry[]; protectedEntries: DeviceEntry[] } {
  return {
    removable: list.devices.filter((e) => e.verdict.kind === "candidate"),
    protectedEntries: list.devices.filter((e) => e.verdict.kind === "protected"),
  };
}
