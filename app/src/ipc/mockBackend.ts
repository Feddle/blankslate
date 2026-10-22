import type { Backend } from "./backend";
import type { DeviceList, DevicesChanged } from "./bindings";

/** A scenario: the first list (or an error), plus updates delivered after subscribing. */
export interface Scenario {
  list?: DeviceList;
  error?: string;
  steps?: { afterMs: number; update: DevicesChanged }[];
}

const files = import.meta.glob<{ default: Scenario }>("./scenarios/*.ts", { eager: true });

const scenarios = new Map<string, Scenario>();
for (const [path, module] of Object.entries(files)) {
  scenarios.set(path.replace(/^.*\//, "").replace(/\.ts$/, ""), module.default);
}

export const defaultScenario = "mixed";

/** Playwright pushes `devices_changed` payloads through this; it exists only on the mock backend. */
export interface MockControl {
  push(update: DevicesChanged): void;
}

declare global {
  interface Window {
    __blankslateMock?: MockControl;
  }
}

export function mockBackend(requested: string | null): Backend {
  const name = requested ?? defaultScenario;
  const scenario = scenarios.get(name);
  if (scenario === undefined) {
    // A typo must not quietly show other fake data as if it were the one asked for.
    const known = [...scenarios.keys()].join(", ");
    return {
      kind: "mock",
      label: name,
      listDevices: async () => {
        throw new Error(`Unknown mock scenario "${name}" (known: ${known})`);
      },
      unmount: async () => {
        throw new Error(`Unknown mock scenario "${name}"`);
      },
      onDevicesChanged: async () => () => {},
    };
  }
  // The mock's own copy of the list, so an unmount can change it. Updates from `steps` carry their own lists.
  let current: DeviceList = structuredClone(scenario.list ?? { entries: [], empty_slots: [], updates_unavailable: null });
  let subscriber: ((update: DevicesChanged) => void) | null = null;
  return {
    kind: "mock",
    label: name,
    listDevices: async () => {
      if (scenario.error !== undefined) throw new Error(scenario.error);
      return current;
    },
    // Stands in for the core: the device loses its mounted block and the "udev event" delivers the new list.
    unmount: async (byId) => {
      const entry = current.entries.find((e) => e.device.fingerprint.by_id === byId);
      if (entry === undefined) throw new Error(`${byId} is no longer connected`);
      const released = entry.device.partitions.flatMap((p) => p.mount_points);
      entry.device.partitions.forEach((p) => (p.mount_points = []));
      if (entry.verdict.verdict === "blocked") {
        const blocks = entry.verdict.blocks.filter((b) => b.block !== "mounted");
        entry.verdict = blocks.length > 0 ? { ...entry.verdict, blocks } : { verdict: "wipeable", warnings: entry.verdict.warnings };
      }
      const update: DevicesChanged = { status: "ok", list: structuredClone(current) };
      setTimeout(() => subscriber?.(update), 50);
      return released;
    },
    onDevicesChanged: async (cb) => {
      subscriber = cb;
      const timers = (scenario.steps ?? []).map((s) => setTimeout(() => cb(s.update), s.afterMs));
      window.__blankslateMock = { push: cb };
      return () => {
        subscriber = null;
        timers.forEach(clearTimeout);
        delete window.__blankslateMock;
      };
    },
  };
}
