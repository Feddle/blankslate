import type { Scenario } from "../mockBackend";
import { batchScript, list } from "../scenarioKit";

export default {
  list: list([]),
  batch: batchScript({ history: [] }),
} satisfies Scenario;
