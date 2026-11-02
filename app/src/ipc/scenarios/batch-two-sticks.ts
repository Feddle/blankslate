import type { Scenario } from "../mockBackend";
import { batchScript, builtInSd, deviceRun, entry, historyRecord, list, sandisk } from "../scenarioKit";

// Two candidates and a short batch: 2 s of grace, then 4 s of write and 4 s of verify on the stick; the SD card ends
// with a bad range. Past runs are in the history.
export default {
  list: list([entry(sandisk), entry(builtInSd)]),
  batch: batchScript({
    graceSecs: 2,
    runs: { sdb: deviceRun(8_000_000_000), mmcblk0: deviceRun(16_000_000_000, "bad_ranges") },
    history: [historyRecord(sandisk, { ended: "2026-10-29T18:03:10Z" }), historyRecord(builtInSd, { outcome: "failed", reason: "write error" })],
  }),
} satisfies Scenario;
