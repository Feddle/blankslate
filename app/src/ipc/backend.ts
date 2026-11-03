import type {
  BatchEvent,
  BatchPlan,
  DeviceList,
  DevicesChanged,
  HistoryPage,
  LargeAck,
  Loaded,
  Method,
  PlanError,
  Settings,
  StartError,
  TimingKind,
  Verify,
} from "./bindings";

export type Unlisten = () => void;

/**
 * A refusal from the core with its typed detail. `message` is the core's text; branch on `detail.kind`, never on the
 * text (invariant 3). `plan_batch` rejects with a `PlanError`, `start_batch` with a `StartError`.
 */
export class CommandError<E extends { message: string }> extends Error {
  readonly detail: E;
  constructor(detail: E) {
    super(detail.message);
    this.name = "CommandError";
    this.detail = detail;
  }
}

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

  /**
   * Asks the core to plan a wipe of these devices (a device is named by its by-id path, or its sysfs path when it has
   * none). `verify: null` is the method's own default. Rejects with `CommandError<PlanError>`.
   */
  planBatch(byIds: string[], method: Method, verify: Verify | null): Promise<BatchPlan>;
  /**
   * Confirms and starts the current plan; the core checks `answer` and `acks`. Resolves with the batch id that
   * `cancelJob` and `cancelAll` take. A plan is single-use. Rejects with `CommandError<StartError>`.
   */
  startBatch(planId: number, answer: string, acks: LargeAck[], simulate: boolean): Promise<number>;
  /** Cancels one job of the running batch; a stale batch id is ignored. */
  cancelJob(batchId: number, jobId: number): Promise<void>;
  /** Cancels every job of the running batch; a stale batch id is ignored. */
  cancelAll(batchId: number): Promise<void>;
  /** The history, newest first, filtered by a device's tag suffix, serial or by-id path (empty: everything). */
  readHistory(query: string): Promise<HistoryPage>;
  getSettings(): Promise<Loaded>;
  /** Rejects with an `Error` carrying the reason when the file cannot be written. */
  setSettings(settings: Settings): Promise<void>;
  /** The user confirmed closing the window while a batch runs (after `close_requested`); the exit cancels and records. */
  confirmClose(): Promise<void>;
  /**
   * Reports when the first list or a card was painted, for the opt-in timing log (`BLANKSLATE_TIMING=1`). Resolves
   * with whether timing is on; the caller stops asking after a `false`.
   */
  timingMark(kind: TimingKind, name: string | null, count: number | null): Promise<boolean>;
  /** Calls `cb` with each `batch_event` of the running batch, in order. */
  onBatchEvent(cb: (event: BatchEvent) => void): Promise<Unlisten>;
}

export type { PlanError, StartError };
