import type { Backend } from "./backend";
import type { BatchEvent, DeviceList, DevicesChanged, Record_Serialize, Settings, TimingKind } from "./bindings";
import { MockBatches } from "./mockBatch";
import { admissionOf, defaultSettings } from "./scenarioKit";

/** How a mock device ends its batch. `refused` is the helper's refusal at the plan. */
export type DeviceEnd = "completed" | "bad_ranges" | "verify_failed" | "failed" | "removed_at" | "unresponsive" | "refused" | "refused_before";

export interface DeviceRun {
  /** Bytes per second of mock time; the write takes capacity / rate. */
  rate: number;
  end: DeviceEnd;
  /** For `failed`, `removed_at` and `unresponsive`: how far into the write it happens (0 to 1; default 0.5). */
  at?: number;
  reason?: string;
  /** For `refused`: the typed cause. Default `other`. */
  refusal?: "fingerprint_differs";
}

/** What a mock batch does. Build with `batchScript` in `scenarioKit.ts`. */
export interface BatchScript {
  /** Per device, keyed by the spec id (`sdb`). */
  runs?: Record<string, DeviceRun>;
  /** For devices without an entry in `runs`. */
  fallback: DeviceRun;
  /** `refused`: the helper cannot be authorised; the batch ends at once with `not_authorised`. */
  auth?: "refused";
  /** Core notices (a helper error) sent right after `started`. */
  notices?: string[];
  /** Seconds of grace (default 5; 0 skips the countdown). */
  graceSecs?: number;
  /** History lines, newest first. A finished job adds one at the front. */
  history?: Record_Serialize[];
  historySkipped?: number;
  settings?: Settings;
  /** The notice `get_settings` returns (a damaged file). */
  settingsNotice?: string;
}

/** A scenario: the first list (or an error), plus updates delivered after subscribing. */
export interface Scenario {
  list?: DeviceList;
  error?: string;
  steps?: { afterMs: number; update: DevicesChanged }[];
  batch?: BatchScript;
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
  /** The window's close button: while a batch runs the mock sends `close_requested` and stays open, like the app. */
  requestClose(): void;
  /** How many times the window was closed (`confirm_close`, or a close with no batch). */
  closed: number;
  /** What `timing_mark` received while `?timing=1` was on, and how many calls it got in all (on or off). */
  timing: { kind: TimingKind; name: string | null; count: number | null }[];
  timingCalls: number;
  /** The mock backend itself, so a spec can drive the commands without a screen. */
  backend: Backend;
}

declare global {
  interface Window {
    __blankslateMock?: MockControl;
  }
}

const SETTINGS_KEY = "blankslate.mock.settings";

/** The mock keeps saved settings for the tab, so a reload shows them like the core's settings.json would. */
function savedSettings(): Settings {
  try {
    return JSON.parse(sessionStorage.getItem(SETTINGS_KEY) ?? "{}") as Settings;
  } catch {
    return {};
  }
}

/** The batch commands of a backend that has no scenario: every one rejects with the reason. */
function unavailable(reason: string): Pick<Backend, "timingMark" | "confirmClose" | "planBatch" | "startBatch" | "cancelJob" | "cancelAll" | "readHistory" | "getSettings" | "setSettings" | "onBatchEvent"> {
  const no = async (): Promise<never> => {
    throw new Error(reason);
  };
  return {
    timingMark: async () => false,
    confirmClose: no,
    planBatch: no,
    startBatch: no,
    cancelJob: no,
    cancelAll: no,
    readHistory: no,
    getSettings: no,
    setSettings: no,
    onBatchEvent: async () => () => {},
  };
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
      ...unavailable(`Unknown mock scenario "${name}" (known: ${known})`),
    };
  }
  // The mock's own copy of the list, so an unmount can change it. Updates from `steps` carry their own lists.
  let current: DeviceList = structuredClone(scenario.list ?? { entries: [], empty_slots: [], updates_unavailable: null });
  let subscriber: ((update: DevicesChanged) => void) | null = null;
  // `?timing=1` stands in for BLANKSLATE_TIMING=1: the mock records what the app would have logged.
  const timingOn = new URLSearchParams(window.location.search).get("timing") === "1";
  const timing: { kind: TimingKind; name: string | null; count: number | null }[] = [];
  const script = scenario.batch ?? { fallback: { rate: 1_000_000_000, end: "completed" as const } };
  const batches = new MockBatches(() => current.entries, script, script.history ?? []);
  let stored: Settings = { ...defaultSettings, ...script.settings, ...savedSettings() };
  const backend: Backend = {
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
        entry.admission = admissionOf(entry.verdict);
      }
      const update: DevicesChanged = { status: "ok", list: structuredClone(current) };
      setTimeout(() => subscriber?.(update), 50);
      return released;
    },
    onDevicesChanged: async (cb) => {
      subscriber = cb;
      const timers = (scenario.steps ?? []).map((s) =>
        setTimeout(() => {
          // The mock's own list follows its updates, so a later `plan_batch` sees the same devices the UI does.
          if (s.update.status === "ok") current = structuredClone(s.update.list);
          cb(s.update);
        }, s.afterMs),
      );
      const control: MockControl = {
        push: cb,
        backend,
        closed: 0,
        timing,
        timingCalls: 0,
        requestClose: () => {
          if (batches.busy) batches.hold();
          else control.closed += 1;
        },
      };
      window.__blankslateMock = control;
      return () => {
        subscriber = null;
        timers.forEach(clearTimeout);
        delete window.__blankslateMock;
      };
    },
    planBatch: async (byIds, method, verify) => batches.planBatch(byIds, method, verify),
    startBatch: async (planId, answer, acks, simulate) => batches.startBatch(planId, answer, acks, simulate),
    cancelJob: async (batchId, jobId) => batches.cancelJob(batchId, jobId),
    cancelAll: async (batchId) => batches.cancelAll(batchId),
    readHistory: async (query) => batches.readHistory(query),
    getSettings: async () => ({ settings: structuredClone(stored), notice: script.settingsNotice ?? null }),
    setSettings: async (settings) => {
      stored = structuredClone(settings);
      try {
        sessionStorage.setItem(SETTINGS_KEY, JSON.stringify(stored));
      } catch {
        // No storage (private mode): the settings last until reload.
      }
    },
    confirmClose: async () => {
      // Only a held close can be confirmed, as in the app.
      if (batches.busy && window.__blankslateMock) {
        batches.cancelAll(batches.currentBatchId);
        window.__blankslateMock.closed += 1;
      }
    },
    timingMark: async (kind, name, count) => {
      const mock = window.__blankslateMock;
      if (mock) mock.timingCalls += 1;
      if (!timingOn) return false;
      timing.push({ kind, name, count });
      return true;
    },
    onBatchEvent: async (cb: (e: BatchEvent) => void) => {
      return batches.subscribe(cb);
    },
  };
  return backend;
}
