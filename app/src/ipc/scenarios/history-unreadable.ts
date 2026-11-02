import type { Scenario } from "../mockBackend";
import { batchScript, builtInSd, historyRecord, list, sandisk } from "../scenarioKit";

// Three history lines the core could not read, among two it could.
export default {
  list: list([]),
  batch: batchScript({
    historySkipped: 3,
    history: [historyRecord(sandisk, { ended: "2026-10-29T18:03:10Z" }), historyRecord(builtInSd, { outcome: "failed", reason: "write error" })],
  }),
} satisfies Scenario;
