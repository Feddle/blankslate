import type { Scenario } from "../mockBackend";
import { entry, list, sandisk } from "../scenarioKit";

// The hotplug monitor could not start: the list is a one-time read (review point 5).
export default {
  list: list([entry(sandisk)], [], "Live updates are unavailable: the hotplug monitor could not be set up"),
} satisfies Scenario;
