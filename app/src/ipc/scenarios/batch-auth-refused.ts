import type { Scenario } from "../mockBackend";
import { batchScript, entry, list, sandisk } from "../scenarioKit";

// The polkit prompt is dismissed: the batch ends at once with `not_authorised`.
export default {
  list: list([entry(sandisk)]),
  batch: batchScript({ auth: "refused" }),
} satisfies Scenario;
