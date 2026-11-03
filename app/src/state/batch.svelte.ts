import { SvelteMap } from "svelte/reactivity";
import type { BadRange, BatchEvent, DeviceEntry, Outcome, OutcomeText, Phase, PlannedDevice, RefusalKind, Verify, VerifyOutcome } from "../ipc/bindings";

/** The most points a sparkline draws, and how far back it looks (PRD §9.1). */
export const SPARK_POINTS = 120;
export const SPARK_WINDOW_MS = 30_000;

export interface Sample {
  /** Milliseconds on the page clock. */
  t: number;
  /** Bytes per second. */
  bps: number;
}

/** A device whose batch has started: waiting out the grace period, or being erased and verified. */
export interface Running {
  kind: "running";
  /** False in the countdown, true once `started` has been seen. */
  started: boolean;
  phase: Phase | null;
  /** 0..1 within the current phase (all passes of a multi-pass count as one). */
  fraction: number;
  /** 0..1 across erase and verify, for the ring and the batch bar. */
  overall: number;
  speed: number | null;
  eta: number | null;
  samples: Sample[];
  cancelRequested: boolean;
  /** A cancel was asked before `started`: the helper cancels such a job before it opens the device. */
  cancelledEarly: boolean;
}

/** A device whose job has ended, until Wipe again clears it. */
export interface Done {
  kind: "done";
  outcome: Outcome;
  reason: string | null;
  verify: VerifyOutcome | null;
  badRanges: BadRange[];
  bytesWritten: number;
  /** Something was written before it ended: cancelled, failed, removed and unresponsive then leave a partial erase. */
  wroteSome: boolean;
  refusal: RefusalKind | null;
  hint: string | null;
}

export type DeviceRun = Running | Done;

const PARTIAL: Outcome[] = ["cancelled", "failed", "removed", "unresponsive"];

/** "Partially erased" applies to these outcomes when anything was written (PRD §5.4, §9.1). */
export function isPartial(d: Done): boolean {
  return PARTIAL.includes(d.outcome) && d.wroteSome;
}

/** The weights of erasing and verifying in the overall fraction. */
function weights(verify: Verify): [number, number] {
  return verify === "none" ? [1, 0] : verify === "sampled" ? [0.9, 0.1] : [0.5, 0.5];
}

/** At most `SPARK_POINTS` samples, evenly thinned, newest kept. */
export function thin(samples: Sample[]): Sample[] {
  if (samples.length <= SPARK_POINTS) return samples;
  const out: Sample[] = [];
  const step = (samples.length - 1) / (SPARK_POINTS - 1);
  for (let i = 0; i < SPARK_POINTS; i++) out.push(samples[Math.round(i * step)]!);
  return out;
}

interface Job {
  key: string;
}

const keyOf = (d: PlannedDevice["device"]) => d.fingerprint.sysfs_path;

/**
 * The batch as the window shows it. It reduces `batch_event`s into one state per device and nothing else: what the
 * events mean is the core's (invariant 3).
 */
class Batch {
  /** The running batch's id, or null between batches. */
  batchId = $state<number | null>(null);
  /** Seconds left of the grace period; null once it is over or cancelled. */
  secondsLeft = $state<number | null>(null);
  started = $state(false);
  /** A notice about the batch as a whole (authorisation refused, the helper stopped). */
  notice = $state<string | null>(null);
  /** The core's own warnings during the batch (a helper error, a cancel it did not answer), in order. */
  warnings = $state<string[]>([]);
  /** The first countdown value, so only it and the last seconds are announced. */
  firstSeconds = $state<number | null>(null);
  /** The window was asked to close during the batch. */
  closeAsked = $state(false);
  /** The core's words for each outcome, from the last plan. */
  outcomeTexts = $state<OutcomeText[]>([]);

  #runs = new SvelteMap<string, DeviceRun>();
  #jobs = new Map<number, Job>();
  #refusals = new Map<number, { kind: RefusalKind; hint: string | null }>();
  #verify: Verify = "full";
  /** The core's last entry (device and verdict) of each device of this batch, so a card stays after the stick is pulled. */
  #devices = new SvelteMap<string, DeviceEntry>();
  /** Events that arrived before `begin` (the command's answer and the first event race). */
  #early: BatchEvent[] = [];
  #now: () => number = () => Date.now();

  /** A batch is in its countdown or running: other cards are not selectable. */
  get active(): boolean {
    return this.batchId !== null;
  }

  run(key: string): DeviceRun | undefined {
    return this.#runs.get(key);
  }

  /** Devices of the batch that are not in `present`, for the cards of sticks pulled mid-wipe. */
  vanished(present: Set<string>): DeviceEntry[] {
    return [...this.#devices.entries()].filter(([k]) => !present.has(k) && this.#runs.has(k)).map(([, d]) => d);
  }

  get jobCount(): number {
    return this.#jobs.size;
  }

  get doneCount(): number {
    return [...this.#runs.values()].filter((r) => r.kind === "done").length;
  }

  /** 0..1 over every device of the batch, finished ones counting as complete. */
  get overall(): number {
    if (this.#jobs.size === 0) return 0;
    let sum = 0;
    for (const job of this.#jobs.values()) {
      const r = this.#runs.get(job.key);
      sum += r === undefined ? 0 : r.kind === "done" ? 1 : r.overall;
    }
    return sum / this.#jobs.size;
  }

  texts(outcome: Outcome): string {
    return this.outcomeTexts.find((t) => t.outcome === outcome)?.text ?? outcome;
  }

  /** The job id of a device in the running batch, for `cancelJob`. */
  jobOf(key: string): number | null {
    for (const [id, job] of this.#jobs) if (job.key === key) return id;
    return null;
  }

  /** Called when `start_batch` has answered: from here the events belong to these devices. */
  begin(batchId: number, devices: PlannedDevice[], entries: DeviceEntry[], verify: Verify, outcomes: OutcomeText[], now: () => number = () => Date.now()) {
    this.#now = now;
    this.#runs.clear();
    this.#jobs.clear();
    this.#devices.clear();
    this.#refusals.clear();
    this.#verify = verify;
    this.outcomeTexts = outcomes;
    this.notice = null;
    this.warnings = [];
    this.firstSeconds = null;
    this.started = false;
    this.secondsLeft = null;
    this.batchId = batchId;
    for (const d of devices) {
      const key = keyOf(d.device);
      this.#jobs.set(d.job_id, { key });
      const known = entries.find((e) => e.device.fingerprint.sysfs_path === key);
      if (known !== undefined) this.#devices.set(key, known);
      this.#runs.set(key, {
        kind: "running",
        started: false,
        phase: null,
        fraction: 0,
        overall: 0,
        speed: null,
        eta: null,
        samples: [],
        cancelRequested: false,
        cancelledEarly: false,
      });
    }
    const early = this.#early;
    this.#early = [];
    for (const e of early) this.apply(e);
  }

  /** Wipe again: the card goes back to idle (and to selectable). */
  clear(key: string) {
    const r = this.#runs.get(key);
    if (r?.kind !== "done") return;
    this.#runs.delete(key);
    this.#devices.delete(key);
    for (const [id, job] of this.#jobs) if (job.key === key) this.#jobs.delete(id);
  }

  dismissClose() {
    this.closeAsked = false;
  }

  #update(id: number, f: (r: Running) => Running) {
    const job = this.#jobs.get(id);
    const r = job === undefined ? undefined : this.#runs.get(job.key);
    if (job === undefined || r === undefined || r.kind !== "running") return;
    this.#runs.set(job.key, f(r));
  }

  apply(e: BatchEvent) {
    if (e.event === "close_requested") {
      this.closeAsked = true;
      return;
    }
    if (e.event === "simulated") return;
    if (this.batchId === null) {
      // Before `begin`: keep it for the replay (bounded: a batch has a handful of events per tick).
      if (this.#early.length < 10_000) this.#early.push(e);
      return;
    }
    switch (e.event) {
      case "notice":
        this.warnings = [...this.warnings, e.message];
        break;
      case "countdown":
        this.firstSeconds ??= e.seconds_left;
        this.secondsLeft = e.seconds_left;
        break;
      case "grace_over":
      case "grace_cancelled":
        this.secondsLeft = null;
        break;
      case "started":
        this.started = true;
        this.secondsLeft = null;
        for (const [id] of this.#jobs) this.#update(id, (r) => ({ ...r, started: true }));
        break;
      case "job_cancel_requested":
        this.#update(e.job_id, (r) => ({ ...r, cancelRequested: true, cancelledEarly: r.cancelledEarly || !r.started }));
        break;
      case "cancel_requested":
        for (const [id] of this.#jobs) this.#update(id, (r) => ({ ...r, cancelRequested: true, cancelledEarly: r.cancelledEarly || !r.started }));
        break;
      case "progress": {
        const total = e.total ?? 0;
        const phaseFraction = total > 0 ? Math.min(1, (e.done ?? 0) / total) : 0;
        const [w, v] = weights(this.#verify);
        this.#update(e.job_id, (r) => {
          const t = this.#now();
          const keep = e.speed_bps === null ? r.samples : [...r.samples, { t, bps: e.speed_bps }];
          const samples = thin(keep.filter((s) => t - s.t <= SPARK_WINDOW_MS));
          let fraction = phaseFraction;
          let overall: number;
          if (total === 0 && e.phase.kind !== "verify") {
            // Flush (and a discard) start with no total: erasing is over (or not begun), so the ring holds where it was.
            fraction = e.phase.kind === "flush" ? 1 : r.fraction;
            overall = e.phase.kind === "flush" ? Math.max(r.overall, w) : r.overall;
          } else if (e.phase.kind === "verify") {
            overall = w + v * phaseFraction;
          } else if (e.phase.kind === "pass") {
            fraction = (e.phase.n - 1 + phaseFraction) / Math.max(1, e.phase.of);
            overall = w * fraction;
          } else {
            overall = w * phaseFraction;
          }
          return { ...r, started: true, phase: e.phase, fraction, overall, speed: e.speed_bps, eta: e.eta_s, samples };
        });
        break;
      }
      case "refused":
        // The `finished` that follows ends the card; remember why.
        if (this.#jobs.has(e.job_id)) this.#refusals.set(e.job_id, { kind: e.kind, hint: e.hint });
        break;
      case "finished": {
        const job = this.#jobs.get(e.job_id);
        if (job === undefined) break;
        const was = this.#runs.get(job.key);
        const refusal = this.#refusals.get(e.job_id);
        this.#refusals.delete(e.job_id);
        const bytes = e.bytes_written ?? 0;
        this.#runs.set(job.key, {
          kind: "done",
          outcome: e.outcome,
          reason: e.reason,
          verify: e.verify,
          badRanges: e.bad_ranges,
          bytesWritten: bytes,
          // Started and ended before the first progress: the helper may have written, so it counts unless the core said 0.
          wroteSome: bytes > 0 || (was?.kind === "running" && ((was.started && !was.cancelledEarly) || was.phase !== null)),
          refusal: refusal?.kind ?? null,
          hint: refusal?.hint ?? null,
        });
        break;
      }
      case "ended":
        this.#end(e.broke);
        break;
    }
  }

  #end(broke: "not_authorised" | "helper_failed" | null) {
    this.batchId = null;
    this.secondsLeft = null;
    this.started = false;
    this.closeAsked = false;
    this.#refusals.clear();
    if (broke === "not_authorised") {
      this.notice = "Authorisation was refused; nothing was written.";
      this.warnings = [];
      // Nothing ran: every card goes back to idle.
      this.#runs.clear();
      this.#jobs.clear();
      this.#devices.clear();
      return;
    }
    if (broke === "helper_failed") this.notice = "The helper stopped before the batch finished. The cards show what was recorded.";
    // The core gives every job an outcome before `ended`; a card still running is dropped to idle, never left spinning.
    const left = [...this.#runs].filter(([, r]) => r.kind === "running");
    for (const [key] of left) this.#runs.delete(key);
  }
}

export const batch = new Batch();
