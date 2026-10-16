import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { Backend } from "./backend";
import type { DeviceList } from "./types";

// `list_devices` and `devices_changed` arrive with U2 (with the core:event permission). Until then this
// implementation is covered by the type check only.
export const tauriBackend: Backend = {
  kind: "real",
  label: "",
  listDevices: () => invoke<DeviceList>("list_devices"),
  onDevicesChanged: async (cb) => listen<DeviceList>("devices_changed", (event) => cb(event.payload)),
};
