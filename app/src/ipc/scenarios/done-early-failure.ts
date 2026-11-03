import type { Scenario } from "../mockBackend";
import { batchScript, deviceRun, entry, list, stick } from "../scenarioKit";

// One stick that fails the moment writing starts, before any progress is reported.
export default {
  list: list([entry(stick(1))]),
  batch: batchScript({ notices: ["the helper reported: write error at offset 0"], runs: { sd01: deviceRun(1_000_000_000, "failed", { at: 0, reason: "write error at offset 0" }) } }),
} satisfies Scenario;
