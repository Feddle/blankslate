// The mock's stand-in for the core's wipe commands. It exists so the screens can be built and tested without a helper:
// it applies the same checks the core applies to the confirmation (a small copy of `confirm::check_answer` and
// `check_large_answer`, in this test double only, returning the same typed `StartError`s), and it replays a script as
// `batch_event`s in the order the Rust sink sends them. All time goes through `setTimeout`, so Playwright's
// `page.clock` runs a long batch in milliseconds. The screens never decide any of this (invariant 3); the Rust tests
// are the authority.
import { CommandError } from "./backend";
import type {
  BadRange,
  BatchEvent,
  BatchPlan,
  DeviceEntry,
  Device_Serialize,
  HistoryPage,
  LargeAck,
  Method,
  MethodText,
  Outcome,
  OutcomeText,
  PlanError,
  PlannedDevice,
  Record_Serialize,
  StartError,
  Verify,
  VerifyOutcome,
} from "./bindings";
import type { BatchScript, DeviceRun } from "./mockBackend";

/** The core's words (`run::texts`), copied for the double. */
const FLASH_NOTE =
  "Overwriting a USB stick or SD card erases everything the device lets the computer address, but flash controllers keep spare and remapped blocks that no overwrite can reach. A verified full overwrite is the accepted standard for most uses (NIST SP 800-88 Clear). For media that held secrets that must never be recovered, physically destroy the device.";
const METHODS: MethodText[] = [
  { method: "zero", name: "zero", text: "one pass of zeros (default; NIST SP 800-88 Clear for flash)" },
  { method: "random", name: "random", text: "one pass of random data" },
  { method: "quick", name: "quick", text: "clears the first and last 64 MiB (partition tables and signatures); not a secure erase" },
  { method: "multipass", name: "multipass", text: "three passes (random, random, zero); adds nothing on flash and wears it" },
  {
    method: "discard",
    name: "discard",
    text: "hardware discard (secure erase where the device has it), then the quick pass; only for devices that advertise it (see show)",
  },
];

/** `Outcome::text()` for each outcome, copied for the double. */
const OUTCOMES: OutcomeText[] = [
  { outcome: "completed", text: "completed" },
  { outcome: "completed_bad_ranges", text: "completed with bad ranges" },
  { outcome: "verify_failed", text: "verify failed" },
  { outcome: "failed", text: "failed" },
  { outcome: "cancelled", text: "cancelled" },
  { outcome: "removed", text: "removed" },
  { outcome: "unresponsive", text: "unresponsive" },
  { outcome: "refused_by_helper", text: "refused by the helper" },
  { outcome: "refused_before_helper", text: "refused before the helper" },
];
const FINGERPRINT_HINT = "This device changed since you confirmed it. Select it again to confirm.";

const TICK_MS = 250;
const SUFFIX_LEN = 4;

const suffix = (tag: string) => [...tag].slice(-SUFFIX_LEN).join("");

/** `confirm::check_answer`: the number of devices, or for one device the last four characters of its tag. */
function checkAnswer(tags: string[], answer: string): boolean {
  const a = answer.trim();
  if (a === String(tags.length)) return true;
  const only = tags.length === 1 ? tags[0] : undefined;
  return only !== undefined && [...a].length === SUFFIX_LEN && a.toLowerCase() === suffix(only).toLowerCase();
}

/** `confirm::check_large_answer`. */
const checkLargeAnswer = (answer: string) => answer.trim().toLowerCase() === "large";

const defaultVerify = (m: Method): Verify => (m === "zero" || m === "random" ? "full" : "sampled");

function isLarge(e: DeviceEntry): boolean {
  return e.verdict.verdict === "blocked" && e.verdict.blocks.length > 0 && e.verdict.blocks.every((b) => b.block === "large_needs_ack");
}

function admitted(e: DeviceEntry): boolean {
  return e.verdict.verdict === "wipeable" || isLarge(e);
}

const planErr = (e: PlanError) => new CommandError<PlanError>(e);
const startErr = (e: StartError) => new CommandError<StartError>(e);

interface JobState {
  id: number;
  entry: DeviceEntry;
  run: DeviceRun;
  /** Milliseconds of mock time spent writing and verifying. */
  elapsed: number;
  writeMs: number;
  verifyMs: number;
  cancelReq: boolean;
  cancelAt: number | null;
  /** The helper's flush (a progress with no total) between the write and the verify has been sent. */
  flushed: boolean;
  done: boolean;
}

interface Running {
  batchId: number;
  method: Method;
  verify: Verify;
  jobs: JobState[];
  timer: ReturnType<typeof setTimeout> | null;
  tripped: boolean;
  trippedFirst: boolean;
}

export class MockBatches {
  private nextPlan = 0;
  private nextBatch = 0;
  private plan: { id: number; devices: PlannedDevice[]; method: Method; verify: Verify; tags: string[] } | null = null;
  private running: Running | null = null;
  private readonly subscribers = new Set<(e: BatchEvent) => void>();
  private opened = false;
  private history: Record_Serialize[];

  constructor(
    private readonly entries: () => DeviceEntry[],
    private readonly script: BatchScript,
    history: Record_Serialize[],
  ) {
    this.history = structuredClone(history);
  }

  /** Any number of listeners, like the Tauri event; returns the function that removes this one. */
  subscribe(cb: (e: BatchEvent) => void): () => void {
    this.subscribers.add(cb);
    return () => void this.subscribers.delete(cb);
  }

  private emit(e: BatchEvent) {
    for (const cb of [...this.subscribers]) cb(e);
  }

  private runFor(entry: DeviceEntry): DeviceRun {
    const key = entry.device.fingerprint.sysfs_path.split("/").pop() ?? "";
    return this.script.runs?.[key] ?? this.script.fallback;
  }

  planBatch(byIds: string[], method: Method, verify: Verify | null): BatchPlan {
    if (byIds.length === 0) throw planErr({ kind: "nothing_selected", message: "Select at least one device." });
    const picked: DeviceEntry[] = [];
    for (const key of byIds) {
      const entry = this.entries().find((e) => e.device.fingerprint.by_id === key || e.device.fingerprint.sysfs_path === key);
      if (entry === undefined) throw planErr({ kind: "not_connected", by_id: key, message: `${key} is no longer connected.` });
      if (picked.includes(entry)) throw planErr({ kind: "other", message: `${entry.device.display_tag} is selected twice.` });
      if (!admitted(entry)) {
        throw planErr({ kind: "not_wipeable", by_id: key, message: `${entry.device.display_tag}: not wipeable (mock verdict ${entry.verdict.verdict}).` });
      }
      picked.push(entry);
    }
    if (method === "discard") {
      const no = picked.find((e) => e.device.discard_supported !== true);
      if (no !== undefined) {
        throw planErr({ kind: "discard_unsupported", message: `${no.device.display_tag} does not support hardware discard` });
      }
    }
    const devices: PlannedDevice[] = picked.map((e, i) => ({
      job_id: i + 1,
      device: structuredClone(e.device) as Device_Serialize,
      large: isLarge(e),
      discard_supported: e.device.discard_supported ?? false,
    }));
    const planned = verify ?? defaultVerify(method);
    this.plan = { id: ++this.nextPlan, devices, method, verify: planned, tags: picked.map((e) => e.device.display_tag) };
    return { plan_id: this.plan.id, method, verify: planned, devices, methods: METHODS, flash_note: FLASH_NOTE, outcomes: OUTCOMES };
  }

  startBatch(planId: number, answer: string, acks: LargeAck[], simulate: boolean): number {
    const plan = this.plan;
    if (plan === null || plan.id !== planId) {
      throw startErr({ kind: "plan_not_current", message: "That plan is no longer current; confirm again." });
    }
    if (this.running !== null) throw startErr({ kind: "wipe_running", message: "A wipe is running." });
    if (!checkAnswer(plan.tags, answer)) {
      throw startErr({ kind: "wrong_answer", message: "That is not the number of devices or the last four characters of the tag." });
    }
    for (const d of plan.devices.filter((x) => x.large)) {
      const ack = acks.find((a) => a.job_id === d.job_id);
      if (ack === undefined) {
        throw startErr({ kind: "missing_large_ack", job_id: d.job_id, message: `${d.device.display_tag} is over 512 GB; type "large" to confirm it.` });
      }
      if (!checkLargeAnswer(ack.answer)) {
        throw startErr({ kind: "wrong_large_ack", job_id: d.job_id, message: `${d.device.display_tag} needs the word "large".` });
      }
    }
    const stray = acks.find((a) => !plan.devices.some((d) => d.job_id === a.job_id && d.large));
    if (stray !== undefined) {
      throw startErr({ kind: "ack_not_needed", job_id: stray.job_id, message: "That device does not need the large-device acknowledgement." });
    }
    // The plan is used up from here, as in the core.
    this.plan = null;
    const batchId = ++this.nextBatch;
    if (simulate) {
      setTimeout(() => this.emit({ event: "simulated", batch_id: batchId }), 0);
      return batchId;
    }
    this.running = { batchId, method: plan.method, verify: plan.verify, jobs: [], timer: null, tripped: false, trippedFirst: false };
    const run = this.running;
    run.jobs = plan.devices.map((d) => {
      const entry = this.entries().find((e) => e.device.fingerprint.sysfs_path === d.device.fingerprint.sysfs_path) ?? {
        device: d.device,
        verdict: { verdict: "wipeable" as const, warnings: [] },
        admission: "ready" as const,
      };
      const r = this.runFor(entry);
      const bytes = d.device.fingerprint.capacity_bytes ?? 0;
      const writeMs = Math.max(TICK_MS, (bytes / r.rate) * 1000);
      return {
        id: d.job_id,
        entry,
        run: r,
        elapsed: 0,
        writeMs,
        verifyMs: plan.verify === "none" ? 0 : plan.verify === "sampled" ? writeMs * 0.1 : writeMs,
        cancelReq: false,
        cancelAt: null,
        flushed: false,
        done: false,
      };
    });
    run.timer = setTimeout(() => this.begin(plan), 0);
    return batchId;
  }

  cancelJob(batchId: number, jobId: number) {
    const run = this.running;
    if (run === null || run.batchId !== batchId || run.tripped) return;
    const job = run.jobs.find((j) => j.id === jobId);
    if (job === undefined || job.done || job.cancelReq) return;
    job.cancelReq = true;
    this.emit({ event: "job_cancel_requested", job_id: jobId });
  }

  cancelAll(batchId: number) {
    const run = this.running;
    if (run === null || run.batchId !== batchId) return;
    run.trippedFirst = !run.tripped;
    run.tripped = true;
  }

  readHistory(query: string): HistoryPage {
    const q = query.trim();
    const tail = q.replace(/^[.…]+/, "").toLowerCase();
    const records = this.history.filter(
      (r) =>
        q === "" ||
        r.fingerprint.serial === q ||
        r.fingerprint.by_id === q ||
        (tail !== "" && r.display_tag.toLowerCase().endsWith(tail)),
    );
    return { records: structuredClone(records), skipped: this.script.historySkipped ?? 0 };
  }

  // --- the run ------------------------------------------------------------------------------------------------------

  private begin(plan: NonNullable<MockBatches["plan"]> | { devices: PlannedDevice[]; verify: Verify; method: Method }) {
    const run = this.running;
    if (run === null) return;
    // The session opens first (once per app session); a refusal ends the batch before any countdown.
    if (this.script.auth === "refused") {
      this.emit({ event: "notice", message: "not authorised: the helper could not be started with administrator rights" });
      for (const j of run.jobs) this.finish(j, "failed", "not authorised: the helper could not be started with administrator rights", 0, null, []);
      this.end("not_authorised");
      return;
    }
    this.opened = true;
    // A job the helper refuses at the plan is over before the countdown.
    for (const j of run.jobs) {
      if (j.run.end === "refused_before") {
        this.finish(j, "refused_before_helper", j.run.reason ?? "not wipeable any more", 0, null, []);
      } else if (j.run.end === "refused") {
        const reason = j.run.reason ?? "the device changed (serial differs)";
        const differs = j.run.refusal === "fingerprint_differs";
        this.emit({ event: "refused", job_id: j.id, reason, kind: differs ? "fingerprint_differs" : "other", hint: differs ? FINGERPRINT_HINT : null });
        this.finish(j, "refused_by_helper", reason, 0, null, []);
      }
    }
    if (run.jobs.every((j) => j.done)) {
      this.end(null);
      return;
    }
    const graceMs = (this.script.graceSecs ?? 5) * 1000;
    let t = 0;
    const loop = () => {
      if (this.running !== run) return;
      if (run.tripped || run.jobs.filter((j) => !j.done).every((j) => j.cancelReq)) {
        this.emit({ event: "grace_cancelled" });
        if (run.tripped) this.emit({ event: "cancel_requested", first: true });
        for (const j of run.jobs.filter((x) => !x.done)) this.finish(j, "cancelled", "cancelled in the grace period", 0, null, []);
        this.end(null);
        return;
      }
      if (t >= graceMs) {
        this.emit({ event: "grace_over" });
        this.emit({ event: "started" });
        for (const message of this.script.notices ?? []) this.emit({ event: "notice", message });
        this.tick(plan.verify);
        return;
      }
      if (t % 1000 === 0) this.emit({ event: "countdown", seconds_left: Math.ceil((graceMs - t) / 1000) });
      t += TICK_MS;
      run.timer = setTimeout(loop, TICK_MS);
    };
    loop();
  }

  private tick(verify: Verify) {
    const run = this.running;
    if (run === null) return;
    if (run.tripped) {
      if (run.trippedFirst) this.emit({ event: "cancel_requested", first: true });
      run.trippedFirst = false;
      for (const j of run.jobs) j.cancelReq = true;
    }
    for (const j of run.jobs.filter((x) => !x.done)) {
      if (j.cancelReq) {
        // The helper answers a cancel within a tick.
        j.cancelAt ??= j.elapsed;
        const written = Math.min(1, j.elapsed / j.writeMs) * (j.entry.device.fingerprint.capacity_bytes ?? 0);
        this.finish(j, "cancelled", null, written, null, []);
        continue;
      }
      j.elapsed += TICK_MS;
      const total = j.entry.device.fingerprint.capacity_bytes ?? 0;
      const writing = j.elapsed <= j.writeMs;
      const at = j.run.at ?? 0.5;
      if (writing && j.run.end === "failed" && j.elapsed >= j.writeMs * at) {
        this.finish(j, "failed", j.run.reason ?? "write error", j.elapsed * (total / j.writeMs), null, []);
        continue;
      }
      if (writing && j.run.end === "removed_at" && j.elapsed >= j.writeMs * at) {
        this.finish(j, "removed", "the device was removed", j.elapsed * (total / j.writeMs), null, []);
        continue;
      }
      if (writing && j.run.end === "unresponsive" && j.elapsed >= j.writeMs * at) {
        this.finish(j, "unresponsive", "the device stopped responding", j.elapsed * (total / j.writeMs), null, []);
        continue;
      }
      if (j.elapsed >= j.writeMs + j.verifyMs) {
        const bad: BadRange[] = j.run.end === "bad_ranges" ? [{ off: 4096, len: 4096 }] : [];
        const result: VerifyOutcome =
          verify === "none"
            ? { result: "skipped" }
            : j.run.end === "verify_failed"
              ? { result: "failed", mismatched_bytes: 7, first_offsets: [1], unreadable: [] }
              : { result: "passed" };
        const outcome: Outcome = j.run.end === "verify_failed" ? "verify_failed" : j.run.end === "bad_ranges" ? "completed_bad_ranges" : "completed";
        this.finish(j, outcome, null, total, result, bad);
        continue;
      }
      if (!writing && !j.flushed && j.verifyMs > 0) {
        // As the helper does: the flush starts with no total, between the last pass and the verify.
        j.flushed = true;
        this.emit({ event: "progress", job_id: j.id, phase: { kind: "flush" }, done: 0, total: 0, speed_bps: 0, eta_s: null });
      }
      const phase = writing ? ({ kind: "pass", n: 1, of: 1 } as const) : ({ kind: "verify" } as const);
      const into = writing ? j.elapsed : j.elapsed - j.writeMs;
      const span = writing ? j.writeMs : j.verifyMs;
      this.emit({
        event: "progress",
        job_id: j.id,
        phase,
        done: Math.floor((into / span) * total),
        total,
        speed_bps: j.run.rate,
        eta_s: Math.ceil((j.writeMs + j.verifyMs - j.elapsed) / 1000),
      });
    }
    if (run.jobs.every((j) => j.done)) {
      this.end(null);
      return;
    }
    run.timer = setTimeout(() => this.tick(verify), TICK_MS);
  }

  private finish(j: JobState, outcome: Outcome, reason: string | null, bytes: number, verify: VerifyOutcome | null, bad: BadRange[]) {
    if (j.done) return;
    j.done = true;
    const now = new Date().toISOString().replace(/\.\d+Z$/, "Z");
    this.history.unshift({
      schema: 1,
      job_id: j.id,
      started: now,
      ended: now,
      display_tag: j.entry.device.display_tag,
      fingerprint: structuredClone(j.entry.device.fingerprint) as Record_Serialize["fingerprint"],
      method: this.running?.method ?? "zero",
      verify: this.running?.verify ?? "full",
      verify_result: verify,
      outcome,
      reason,
      bytes_written: Math.floor(bytes),
      bad_ranges: bad,
      discard_secure: null,
      app_version: "mock",
      hostname: "mock-host",
    });
    this.emit({
      event: "finished",
      job_id: j.id,
      outcome,
      reason,
      verify,
      bad_ranges: bad,
      bytes_written: Math.floor(bytes),
      discard_secure: null,
    });
  }

  private end(broke: "not_authorised" | "helper_failed" | null) {
    const run = this.running;
    if (run === null) return;
    if (run.timer !== null) clearTimeout(run.timer);
    // Cleared before `ended` goes out, as in the Rust worker, so the screen may start the next batch at once.
    this.running = null;
    this.emit({ event: "ended", batch_id: run.batchId, broke });
  }

  /** Sends `close_requested`, as the app does when a close is held. */
  hold() {
    this.emit({ event: "close_requested" });
  }

  get currentBatchId(): number {
    return this.running?.batchId ?? 0;
  }

  /** A batch is in its countdown or running: the real app holds a window close then. */
  get busy() {
    return this.running !== null;
  }

  /** Whether the session is open (the mock opens it on the first batch, like the app). */
  get sessionOpen() {
    return this.opened;
  }
}
