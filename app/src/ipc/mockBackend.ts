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
      onDevicesChanged: async () => () => {},
    };
  }
  return {
    kind: "mock",
    label: name,
    listDevices: async () => {
      if (scenario.error !== undefined) throw new Error(scenario.error);
      return scenario.list ?? { entries: [], empty_slots: [], updates_unavailable: null };
    },
    onDevicesChanged: async (cb) => {
      const timers = (scenario.steps ?? []).map((s) => setTimeout(() => cb(s.update), s.afterMs));
      window.__blankslateMock = { push: cb };
      return () => {
        timers.forEach(clearTimeout);
        delete window.__blankslateMock;
      };
    },
  };
}
