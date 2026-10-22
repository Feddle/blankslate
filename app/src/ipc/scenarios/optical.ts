import type { Scenario } from "../mockBackend";
import { entry, list, opticalDrive, sandisk } from "../scenarioKit";

export default {
  list: list([entry(sandisk), entry(opticalDrive, { verdict: "protected", reason: { reason: "optical" } })]),
} satisfies Scenario;
