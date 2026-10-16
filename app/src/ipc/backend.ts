import type { DeviceList } from "./types";

export type Unlisten = () => void;

/** The one contract the UI talks to. The real (Tauri) and mock backends both implement it. */
export interface Backend {
  readonly kind: "real" | "mock";
  /** Shown in the mock banner; empty for the real backend. */
  readonly label: string;
  listDevices(): Promise<DeviceList>;
  /** Calls `cb` with the full list whenever devices change. */
  onDevicesChanged(cb: (list: DeviceList) => void): Promise<Unlisten>;
}
