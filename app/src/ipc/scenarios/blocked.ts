import type { Scenario } from "../mockBackend";
import { bigDisk, builtInSd, entry, list, sandisk } from "../scenarioKit";

// Each kind of block on its own card, and one device with two.
export default {
  list: list([
    entry({ ...sandisk, partitions: [{ label: "PHOTOS", fs_type: "exfat", mount_points: ["/media/ana/PHOTOS"] }] }, {
      verdict: "blocked",
      warnings: [],
      blocks: [{ block: "mounted", mount_points: ["/media/ana/PHOTOS"] }],
    }),
    entry(builtInSd, {
      verdict: "blocked",
      warnings: [],
      blocks: [
        { block: "mounted", mount_points: ["/media/ana/CAMERA"] },
        { block: "open_by", processes: [{ pid: 4242, comm: "rsync" }] },
      ],
    }),
    entry(bigDisk, { verdict: "blocked", warnings: [], blocks: [{ block: "large_needs_ack", capacity_bytes: bigDisk.bytes }] }),
  ]),
} satisfies Scenario;
