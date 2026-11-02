import type { Scenario } from "../mockBackend";
import { batchScript, builtInSd, entry, list, sandisk } from "../scenarioKit";

// Two sticks; the SD card is unplugged after 10 s and the other stick's fingerprint changes after 20 s.
const changed = entry(sandisk);
changed.device.fingerprint.serial = "REPLACED";
export default {
  list: list([entry(sandisk), entry(builtInSd)]),
  steps: [
    { afterMs: 10_000, update: { status: "ok", list: list([entry(sandisk)]) } },
    { afterMs: 20_000, update: { status: "ok", list: list([changed]) } },
  ],
  batch: batchScript({ graceSecs: 2 }),
} satisfies Scenario;
