// LOCAL STAND-IN for the tauri-specta bindings. Field names and shapes follow the core types in
// plans/m0-scaffold/implementation-plan.md (C1) in camelCase; U2 deletes this file and imports the generated
// bindings instead. `platform` detail is opaque to the UI and omitted.

export type Transport =
  | { kind: "usb"; speed: string | null }
  | { kind: "sdMmc" }
  | { kind: "sata" }
  | { kind: "nvme" }
  | { kind: "virtio" }
  | { kind: "scsi" }
  | { kind: "virtual"; virtualKind: string }
  | { kind: "other" };

// PLACEHOLDER-ONLY: C1 does not pin the media type yet; U2 maps whatever the core generates.
export type Media = "stick" | "sd" | "microSd" | "reader" | "disk" | "unknown";

export interface Partition {
  label: string | null;
  mounts: string[];
}

export interface Device {
  fingerprint: string;
  displayTag: string;
  capacity: number;
  logicalSector: number;
  physicalSector: number;
  transport: Transport;
  media: Media;
  removableHint: boolean;
  readOnly: boolean;
  partitions: Partition[];
}

export type Reason =
  | { kind: "systemDisk"; mounts: string[] }
  | { kind: "notRemovable"; transport: Transport }
  | { kind: "virtual"; virtualKind: string }
  | { kind: "readOnly" };

export type Verdict = { kind: "candidate" } | { kind: "protected"; reason: Reason };

export interface DeviceEntry {
  device: Device;
  verdict: Verdict;
}

// `list_devices` returns this; `devices_changed` carries the full list again (no delta).
export interface DeviceList {
  devices: DeviceEntry[];
}
