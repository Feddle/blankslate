import type { Scenario } from "../mockBackend";
import { batchScript, entry, list, sticks } from "../scenarioKit";

// Sixteen sticks, a hub's worth. Same timing as eight.
export default {
  list: list(sticks(16).map((s) => entry(s))),
  batch: batchScript({}),
} satisfies Scenario;
