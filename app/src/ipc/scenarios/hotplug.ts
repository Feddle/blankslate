import type { Scenario } from "../mockBackend";
import { entry, list, sandisk } from "../scenarioKit";

// Starts empty; the stick is plugged in after 50 ms and out again after 600 ms.
export default {
  list: list([]),
  steps: [
    { afterMs: 50, update: { status: "ok", list: list([entry(sandisk)]) } },
    { afterMs: 600, update: { status: "ok", list: list([]) } },
  ],
} satisfies Scenario;
