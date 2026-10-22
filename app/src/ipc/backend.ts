import type { DeviceList, DevicesChanged } from "./bindings";

export type Unlisten = () => void;

/** The one contract the UI talks to. The real (Tauri) and mock backends both implement it. */
export interface Backend {
  readonly kind: "real" | "mock";
  /** Shown in the mock banner; empty for the real backend. */
  readonly label: string;
  /** Rejects with an `Error` when the core cannot read the system. */
  listDevices(): Promise<DeviceList>;
  /** Calls `cb` with each `devices_changed` payload: the full fresh list, or the failure of a refresh. */
  /** Unmounts the device with this by-id path; resolves with the mount points released. The list then refreshes through `devices_changed`. Rejects with an `Error` carrying the reason. */
  unmount(byId: string): Promise<string[]>;
  onDevicesChanged(cb: (update: DevicesChanged) => void): Promise<Unlisten>;
}
