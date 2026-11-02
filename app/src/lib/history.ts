import type { Method, Outcome, Verify, VerifyOutcome } from "../ipc/bindings";

// Text for the History rows. The core decided every outcome; this only words it.

export const methodName: Record<Method, string> = {
  quick: "Quick",
  zero: "Zero fill",
  random: "Random",
  multipass: "Multi-pass",
  discard: "Discard",
};

const verifyName: Record<Verify, string> = { none: "No verify", sampled: "Sampled verify", full: "Full verify" };

export function verifyText(mode: Verify, result: VerifyOutcome | null): string {
  if (mode === "none") return verifyName.none;
  if (result === null || result.result === "skipped") return `${verifyName[mode]}: not run`;
  return `${verifyName[mode]}: ${result.result}`;
}

export type Tone = "ok" | "warn" | "grey";

export function outcomeText(o: Outcome): { label: string; tone: Tone } {
  switch (o) {
    case "completed":
      return { label: "Completed", tone: "ok" };
    case "completed_bad_ranges":
      return { label: "Completed with bad ranges", tone: "warn" };
    case "verify_failed":
      return { label: "Verify failed", tone: "warn" };
    case "failed":
      return { label: "Failed", tone: "warn" };
    case "cancelled":
      return { label: "Cancelled", tone: "grey" };
    case "removed":
      return { label: "Removed during the wipe", tone: "warn" };
    case "unresponsive":
      return { label: "Stopped responding", tone: "warn" };
    case "refused_by_helper":
      return { label: "Refused by the helper", tone: "grey" };
    case "refused_before_helper":
      return { label: "Refused", tone: "grey" };
  }
}

/** "12 min 40 s", "45 s", "1 h 02 min"; "unknown" when a timestamp does not parse or runs backwards. */
export function formatDuration(started: string, ended: string): string {
  const secs = Math.round((Date.parse(ended) - Date.parse(started)) / 1000);
  if (!Number.isFinite(secs) || secs < 0) return "unknown";
  if (secs < 60) return `${secs} s`;
  const m = Math.floor(secs / 60);
  if (m < 60) return `${m} min ${String(secs % 60).padStart(2, "0")} s`;
  return `${Math.floor(m / 60)} h ${String(m % 60).padStart(2, "0")} min`;
}

export function formatTime(iso: string): string {
  const t = Date.parse(iso);
  return Number.isNaN(t) ? iso : new Date(t).toLocaleString();
}
