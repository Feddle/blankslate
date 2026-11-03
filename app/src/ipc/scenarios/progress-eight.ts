import type { Scenario } from "../mockBackend";
import { batchScript, entry, list, sticks } from "../scenarioKit";

// Eight identical sticks. 5 s of grace, then 4 s of write and 4 s of verify at the mock's 4 Hz.
export default {
  list: list(sticks(8).map((s) => entry(s))),
  batch: batchScript({}),
} satisfies Scenario;
