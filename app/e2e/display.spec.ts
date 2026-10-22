import { expect, test } from "@playwright/test";
import { blockFixText, blockLines, blockText, deviceKey, fixText, formatCapacity, groupDevices, isGreyed, partitionLabels, reasonText, slotKey, transportLabel, verdictBadge } from "../src/lib/display";
import type { Block, Reason } from "../src/ipc/bindings";
import { device, entry, list, sandisk } from "../src/ipc/scenarioKit";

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
  expect(formatCapacity(null)).toBe("Unknown size");
});

const allReasons: [Reason, string][] = [
  [{ reason: "system_disk", mounts: ["/"] }, "System disk"],
  [{ reason: "not_removable", transport: { kind: "sata" } }, "Not removable (SATA)"],
  [{ reason: "not_removable", transport: { kind: "nvme" } }, "Not removable (NVMe)"],
  [{ reason: "virtual", virtual_kind: "loop" }, "Virtual device (loop)"],
  [{ reason: "virtual", virtual_kind: "device_mapper" }, "Virtual device (device-mapper)"],
  [{ reason: "read_only" }, "Write-protected"],
  [{ reason: "no_medium" }, "No media"],
  [{ reason: "system_untraceable", mounts: ["/"] }, "System disk could not be traced"],
  [{ reason: "too_large", capacity_bytes: 6_000_000_000_000 }, "Over 4 TB"],
  [{ reason: "optical" }, "Optical drive"],
];

test("reasonText covers every core reason", () => {
  for (const [reason, text] of allReasons) expect(reasonText(reason)).toBe(text);
});

test("fixText covers every core reason with text that depends on the reason only", () => {
  for (const [reason] of allReasons) expect(fixText(reason).length).toBeGreaterThan(10);
  // Same variant, different data: the same fix (nothing is derived from device fields).
  expect(fixText({ reason: "system_disk", mounts: ["/"] })).toBe(fixText({ reason: "system_disk", mounts: ["/home"] }));
  // Read-only is not specific to SD cards, so the fix says "device".
  expect(fixText({ reason: "read_only" })).toContain("device");
  expect(fixText({ reason: "read_only" })).not.toMatch(/\bcard\b/);
});

test("transportLabel names the connection", () => {
  expect(transportLabel({ kind: "usb", speed_mbps: 5000 })).toBe("USB · 5 Gbit/s");
  expect(transportLabel({ kind: "usb", speed_mbps: 480 })).toBe("USB · 480 Mbit/s");
  expect(transportLabel({ kind: "usb", speed_mbps: 10000 })).toBe("USB · 10 Gbit/s");
  expect(transportLabel({ kind: "usb", speed_mbps: null })).toBe("USB");
  expect(transportLabel({ kind: "sd_mmc" })).toBe("SD/MMC");
  expect(transportLabel({ kind: "emmc" })).toBe("eMMC");
});

test("verdictBadge renders the verdict and nothing else", () => {
  expect(verdictBadge({ verdict: "wipeable", warnings: [] })).toEqual({ tone: "ok", icon: "check", label: "Removable", detail: "" });
  expect(verdictBadge({ verdict: "protected", reason: { reason: "read_only" } })).toEqual({
    tone: "grey",
    icon: "lock",
    label: "Protected",
    detail: "Write-protected",
  });
});

test("verdictBadge renders a blocked verdict with its blocks as the detail", () => {
  expect(verdictBadge({ verdict: "blocked", warnings: [], blocks: [{ block: "mounted", mount_points: ["/media/ana/PHOTOS"] }] })).toEqual({
    tone: "warn",
    icon: "lock",
    label: "Blocked",
    detail: "Mounted at /media/ana/PHOTOS",
  });
});

test("blockText and blockFixText cover every block and render the capacity", () => {
  const mounted: Block = { block: "mounted", mount_points: ["/a", "/b"] };
  const openBy: Block = { block: "open_by", processes: [{ pid: 7, comm: "dd" }] };
  const large: Block = { block: "large_needs_ack", capacity_bytes: 600_000_000_000 };
  expect(blockText([mounted, openBy, large])).toBe("Mounted at /a, /b; Open by dd (7); 600 GB, over 512 GB");
  expect(blockFixText([mounted])).toContain("Unmount");
  expect(blockFixText([openBy])).toContain("Close the programs");
  // A large device needs an acknowledgement, not a refresh.
  expect(blockFixText([large])).toContain("acknowledgement");
  expect(blockFixText([large])).not.toContain("refresh");
  expect(blockFixText([mounted, mounted])).toBe(blockFixText([mounted]));
});

test("partition labels fall back to the filesystem and skip anonymous partitions", () => {
  const d = device({ ...sandisk, partitions: [{ label: "PHOTOS" }, { fs_type: "ext4" }, {}, { label: "" }] });
  expect(partitionLabels(d)).toEqual(["PHOTOS", "ext4"]);
});

test("groupDevices splits by the verdict, ignoring device fields", () => {
  const a = entry({ ...sandisk, id: "a" });
  const b = entry({ ...sandisk, id: "b", transport: { kind: "sata" } }, { verdict: "protected", reason: { reason: "read_only" } });
  const { removable, protectedEntries } = groupDevices(list([a, b]));
  expect(removable.map(deviceKey)).toEqual([deviceKey(a)]);
  expect(protectedEntries.map(deviceKey)).toEqual([deviceKey(b)]);
});

test("groupDevices puts a blocked device with the removable ones", () => {
  const blocked = entry({ ...sandisk, id: "c" }, { verdict: "blocked", warnings: [], blocks: [{ block: "mounted", mount_points: ["/m"] }] });
  const { removable, protectedEntries } = groupDevices(list([blocked]));
  expect(removable.map(deviceKey)).toEqual([deviceKey(blocked)]);
  expect(protectedEntries).toEqual([]);
});

test("blockLines gives one line per block", () => {
  const mounted: Block = { block: "mounted", mount_points: ["/a"] };
  const openBy: Block = { block: "open_by", processes: [{ pid: 7, comm: "dd" }] };
  expect(blockLines([mounted, openBy])).toEqual(["Mounted at /a", "Open by dd (7)"]);
});

test("read-only and no-medium devices on removable transports are greyed into the main grid; nothing else is", () => {
  const ro = { verdict: "protected", reason: { reason: "read_only" } } as const;
  const nm = { verdict: "protected", reason: { reason: "no_medium" } } as const;
  const sd = entry({ ...sandisk, id: "sd", transport: { kind: "sd_mmc" } }, nm);
  const usb = entry({ ...sandisk, id: "usb" }, ro);
  const sata = entry({ ...sandisk, id: "sata", transport: { kind: "sata" } }, ro);
  const system = entry({ ...sandisk, id: "sys" }, { verdict: "protected", reason: { reason: "system_disk", mounts: ["/"] } });
  const optical = entry({ ...sandisk, id: "sr0", media: "optical" }, { verdict: "protected", reason: { reason: "optical" } });
  expect([sd, usb].map(isGreyed)).toEqual([true, true]);
  expect([sata, system, optical, entry(sandisk)].map(isGreyed)).toEqual([false, false, false, false]);
  const groups = groupDevices(list([sd, usb, sata, system, optical]));
  expect(groups.greyed.map(deviceKey)).toEqual([deviceKey(sd), deviceKey(usb)]);
  expect(groups.protectedEntries.map(deviceKey)).toEqual([deviceKey(sata), deviceKey(system), deviceKey(optical)]);
});

test("optical has its own reason and fix text", () => {
  expect(reasonText({ reason: "optical" })).toBe("Optical drive");
  expect(fixText({ reason: "optical" })).toContain("optical drives are never erased");
});

test("two identical sticks with no serial get different card keys", () => {
  const one = entry({ ...sandisk, id: "sdb" });
  const two = entry({ ...sandisk, id: "sdc" });
  expect(one.device.fingerprint.serial).toBeNull();
  expect(one.device.display_tag).toBe(two.device.display_tag);
  expect(deviceKey(one)).not.toBe(deviceKey(two));
});

test("slot keys cannot collide with device keys", () => {
  const slot = { label: "Reader", transport: { kind: "sd_mmc" as const }, platform: { kernel_name: "sdb", major_minor: "8:0" } };
  expect(slotKey(slot)).not.toBe(deviceKey(entry({ ...sandisk, id: "sdb" })));
});
