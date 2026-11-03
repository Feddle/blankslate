import { CommandError, type Backend } from "./backend";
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

  planBatch: async (byIds, method, verify) => {
    const result = await commands.planBatch(byIds, method, verify);
    if (result.status === "error") throw new CommandError(result.error);
    return result.data;
  },
  startBatch: async (planId, answer, acks, simulate) => {
    const result = await commands.startBatch(planId, answer, acks, simulate);
    if (result.status === "error") throw new CommandError(result.error);
    return result.data;
  },
  cancelJob: async (batchId, jobId) => {
    await commands.cancelJob(batchId, jobId);
  },
  cancelAll: async (batchId) => {
    await commands.cancelAll(batchId);
  },
  readHistory: async (query) => {
    const result = await commands.readHistory(query);
    if (result.status === "error") throw new Error(result.error);
    return result.data;
  },
  getSettings: () => commands.getSettings(),
  setSettings: async (settings) => {
    const result = await commands.setSettings(settings);
    if (result.status === "error") throw new Error(result.error);
  },
  confirmClose: async () => {
    await commands.confirmClose();
  },
  timingMark: (kind, name, count) => commands.timingMark(kind, name, count),
  onBatchEvent: async (cb) => events.batchEvent.listen((event) => cb(event.payload)),
};
