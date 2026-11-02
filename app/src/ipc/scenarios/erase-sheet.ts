import type { Scenario } from "../mockBackend";
import { batchScript, bigDisk, builtInSd, entry, list, longName, sandisk, systemDisk } from "../scenarioKit";

// For the Erase sheet: three sticks (one advertises hardware discard), a 2 TB disk that needs the large acknowledgement,
// and a protected system disk.
export default {
  list: list([
    entry({ ...sandisk, discard: true }),
    entry(builtInSd),
    entry(longName),
    entry(bigDisk, { verdict: "blocked", blocks: [{ block: "large_needs_ack", capacity_bytes: bigDisk.bytes }], warnings: [] }),
    entry(systemDisk, { verdict: "protected", reason: { reason: "system_disk", mounts: ["/", "/boot/efi"] } }),
  ]),
  batch: batchScript({ graceSecs: 2 }),
} satisfies Scenario;
