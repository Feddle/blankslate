import type { Scenario } from "../mockBackend";
import { batchScript, deviceRun, entry, list, sticks } from "../scenarioKit";

// Nine sticks, each ending differently, so every Done card can be seen in one batch (stick 09 is for cancelling).
const s = sticks(9);
export default {
  list: list(s.map((x) => entry(x))),
  batch: batchScript({
    runs: {
      sd01: deviceRun(1_000_000_000),
      sd02: deviceRun(1_000_000_000, "bad_ranges"),
      sd03: deviceRun(1_000_000_000, "verify_failed"),
      sd04: deviceRun(1_000_000_000, "failed", { at: 0.5, reason: "write error at offset 2147483648" }),
      sd05: deviceRun(1_000_000_000, "removed_at", { at: 0.5 }),
      sd06: deviceRun(1_000_000_000, "unresponsive", { at: 0.5 }),
      sd07: deviceRun(1_000_000_000, "refused", { refusal: "fingerprint_differs", reason: "the device changed (serial differs)" }),
      sd08: deviceRun(1_000_000_000, "refused_before", { reason: "not wipeable any more" }),
      sd09: deviceRun(1_000_000_000),
    },
  }),
} satisfies Scenario;
