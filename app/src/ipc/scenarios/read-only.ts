import type { Scenario } from "../mockBackend";
import { entry, list, lockedSd } from "../scenarioKit";

export default {
  list: list([entry(lockedSd, { verdict: "protected", reason: { reason: "read_only" } })]),
} satisfies Scenario;
