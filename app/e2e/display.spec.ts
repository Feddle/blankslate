import { expect, test } from "@playwright/test";
import { formatCapacity, groupDevices, reasonText, transportLabel, verdictBadge } from "../src/lib/display";
import type { DeviceEntry, Reason } from "../src/ipc/types";

test("formatCapacity uses decimal units and promotes at rounding boundaries", () => {
  expect(formatCapacity(0)).toBe("0 B");
  expect(formatCapacity(999)).toBe("999 B");
  expect(formatCapacity(1000)).toBe("1 kB");
  expect(formatCapacity(999_499)).toBe("999 kB");
  expect(formatCapacity(999_500)).toBe("1 MB");
  expect(formatCapacity(999_960)).toBe("1 MB");
  expect(formatCapacity(32_000_000_000)).toBe("32 GB");
  expect(formatCapacity(15_931_539_456)).toBe("15.9 GB");
  expect(formatCapacity(128_035_676_160)).toBe("128 GB");
  expect(formatCapacity(999_960_000_000)).toBe("1 TB");
  expect(formatCapacity(2_000_000_000_000_000)).toBe("2000 TB");
});

test("reasonText covers every core reason", () => {
  const reasons: [Reason, string][] = [
    [{ kind: "systemDisk", mounts: ["/"] }, "System disk"],
    [{ kind: "notRemovable", transport: { kind: "sata" } }, "Not removable (SATA)"],
    [{ kind: "notRemovable", transport: { kind: "nvme" } }, "Not removable (NVMe)"],
    [{ kind: "virtual", virtualKind: "loop" }, "Virtual device (loop)"],
    [{ kind: "readOnly" }, "Write-protected"],
  ];
  for (const [reason, text] of reasons) expect(reasonText(reason)).toBe(text);
});

test("transportLabel names the connection", () => {
  expect(transportLabel({ kind: "usb", speed: "5 Gbit/s" })).toBe("USB · 5 Gbit/s");
  expect(transportLabel({ kind: "usb", speed: null })).toBe("USB");
  expect(transportLabel({ kind: "sdMmc" })).toBe("SD/MMC");
});

test("verdictBadge renders the verdict and nothing else", () => {
  expect(verdictBadge({ kind: "candidate" })).toEqual({ tone: "ok", icon: "check", label: "Removable", detail: "" });
  expect(verdictBadge({ kind: "protected", reason: { kind: "readOnly" } })).toEqual({
    tone: "grey",
    icon: "lock",
    label: "Protected",
    detail: "Write-protected",
  });
});

test("groupDevices splits by the verdict, ignoring device fields", () => {
  const device = (fingerprint: string, removableHint: boolean): DeviceEntry["device"] => ({
    fingerprint,
    displayTag: fingerprint,
    capacity: 1,
    logicalSector: 512,
    physicalSector: 512,
    transport: { kind: "other" },
    media: "unknown",
    removableHint,
    readOnly: false,
    partitions: [],
  });
  const list = {
    devices: [
      { device: device("a", false), verdict: { kind: "candidate" } as const },
      { device: device("b", true), verdict: { kind: "protected", reason: { kind: "readOnly" } } as const },
    ],
  };
  const { removable, protectedEntries } = groupDevices(list);
  expect(removable.map((e) => e.device.fingerprint)).toEqual(["a"]);
  expect(protectedEntries.map((e) => e.device.fingerprint)).toEqual(["b"]);
});
