import type { DeviceList, DevicesChanged } from "./bindings";

export type Unlisten = () => void;

/** The one contract the UI talks to. The real (Tauri) and mock backends both implement it. */
export interface Backend {
  readonly kind: "real" | "mock";
  /** Shown in the mock banner; empty for the real backend. */
  readonly label: string;
  /** Rejects with an `Error` when the core cannot read the system. */
  listDevices(): Promise<DeviceList>;
  /** Unmounts the device with this by-id path; resolves with the mount points released. The real backend then emits a fresh `devices_changed` (an unmount raises no uevent). Rejects with an `Error` carrying the reason. */
  unmount(byId: string): Promise<string[]>;
  /** Calls `cb` with each `devices_changed` payload: the full fresh list, or the failure of a refresh. */
  onDevicesChanged(cb: (update: DevicesChanged) => void): Promise<Unlisten>;
}
