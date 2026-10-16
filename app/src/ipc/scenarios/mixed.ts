import type { Scenario } from "../mockBackend";
import { builtInSd, entry, list, lockedSd, longName, sandisk, systemDisk } from "../scenarioKit";

// Three candidates of different kinds (one with a very long name) and two protected devices.
export default {
  list: list([
    entry(sandisk),
    entry(builtInSd),
    entry(longName),
    entry(systemDisk, { verdict: "protected", reason: { reason: "system_disk", mounts: ["/", "/boot/efi"] } }),
    entry(lockedSd, { verdict: "protected", reason: { reason: "read_only" } }),
  ]),
} satisfies Scenario;
