import type { Backend } from "./backend";
import { commands, events } from "./bindings";

export const tauriBackend: Backend = {
  kind: "real",
  label: "",
  listDevices: async () => {
    const result = await commands.listDevices();
    // The generated command resolves with a status object; the screen's error path wants a rejection.
    if (result.status === "error") throw new Error(result.error);
    return result.data;
  },
  unmount: async (byId) => {
    const result = await commands.unmount(byId);
    if (result.status === "error") throw new Error(result.error);
    return result.data;
  },
  onDevicesChanged: async (cb) => events.devicesChanged.listen((event) => cb(event.payload)),
};
