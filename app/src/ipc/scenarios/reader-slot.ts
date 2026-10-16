import type { Scenario } from "../mockBackend";
import { list } from "../scenarioKit";

// A card reader with no card: a slot, not a device (PRD §4.3).
export default {
  list: list([], [{ label: "Generic Card Reader", transport: { kind: "usb", speed_mbps: 480 }, platform: { kernel_name: "sdd", major_minor: "8:48" } }]),
} satisfies Scenario;
