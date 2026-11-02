import type { Scenario } from "../mockBackend";
import { batchScript, builtInSd, historyRecord, list, sandisk } from "../scenarioKit";
import type { Method, Outcome, Verify } from "../bindings";

// Fifty past wipes, newest first, alternating two devices, methods and outcomes. Serials are 4C530001 (the stick) and MMC-91C0 (the reader).
const methods: Method[] = ["zero", "quick", "random", "multipass", "discard"];
const outcomes: Outcome[] = ["completed", "completed", "completed_bad_ranges", "failed", "cancelled", "verify_failed"];
const verifies: Verify[] = ["full", "sampled", "none"];

const records = Array.from({ length: 50 }, (_, i) => {
  const spec = i % 2 === 0 ? sandisk : builtInSd;
  const day = String(30 - Math.floor(i / 2)).padStart(2, "0");
  const base = historyRecord(spec);
  return historyRecord(spec, {
    fingerprint: { ...base.fingerprint, serial: spec === sandisk ? "4C530001" : "MMC-91C0" },
    job_id: i + 1,
    started: `2026-09-${day}T09:00:00Z`,
    ended: `2026-09-${day}T09:${String(5 + i).padStart(2, "0")}:10Z`,
    method: methods[i % methods.length],
    verify: verifies[i % verifies.length],
    outcome: outcomes[i % outcomes.length],
    bad_ranges: outcomes[i % outcomes.length] === "completed_bad_ranges" ? [{ off: 4096, len: 512 }] : [],
  });
});

export default {
  list: list([]),
  batch: batchScript({ history: records }),
} satisfies Scenario;
