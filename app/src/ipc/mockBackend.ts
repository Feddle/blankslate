import type { Backend } from "./backend";
import type { DeviceList } from "./types";

/** A scenario file: a static list, or an error, plus an optional list delivered once after subscribing. */
export interface Scenario {
  devices: DeviceList["devices"];
  error?: string;
  after?: DeviceList;
}

const files = import.meta.glob<Scenario>("./scenarios/*.json", { eager: true, import: "default" });

const scenarios = new Map<string, Scenario>();
for (const [path, scenario] of Object.entries(files)) {
  const name = path.replace(/^.*\//, "").replace(/\.json$/, "");
  scenarios.set(name, scenario);
}

export const defaultScenario = "mixed";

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
      return { devices: scenario.devices };
    },
    onDevicesChanged: async (cb) => {
      const timer = scenario.after ? setTimeout(() => cb(scenario.after as DeviceList), 50) : undefined;
      return () => clearTimeout(timer);
    },
  };
}
