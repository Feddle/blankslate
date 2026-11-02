import type { Scenario } from "../mockBackend";
import { batchScript, bigDisk, entry, list, sandisk } from "../scenarioKit";

// A 2 TB disk the gate admits only with the large-device acknowledgement, beside an ordinary stick.
export default {
  list: list([entry(sandisk), entry(bigDisk, { verdict: "blocked", blocks: [{ block: "large_needs_ack", capacity_bytes: bigDisk.bytes }], warnings: [] })]),
  batch: batchScript({ graceSecs: 0 }),
} satisfies Scenario;
