import { expect, test, type Page } from "@playwright/test";
import type { DevicesChanged } from "../src/ipc/bindings";
import { diffCards, kernelName } from "../src/state/timing";
import { builtInSd, entry, list, sandisk } from "../src/ipc/scenarioKit";

// The opt-in timing log (bs-fuf3): `?timing=1` on the mock stands for BLANKSLATE_TIMING=1 and records what the app
// would have logged. The line format and the clock are the Rust side's (timing.rs tests).

test.use({ reducedMotion: "reduce" });

const marks = (page: Page) => page.evaluate(() => window.__blankslateMock?.timing ?? []);
const calls = (page: Page) => page.evaluate(() => window.__blankslateMock?.timingCalls ?? -1);
const push = (page: Page, update: DevicesChanged) => page.evaluate((u) => window.__blankslateMock?.push(u), update);
const ok = (entries: ReturnType<typeof entry>[]): DevicesChanged => ({ status: "ok", list: list(entries) });

test("with timing on, the first list, a card added and a card removed are each reported", async ({ page }) => {
  await page.goto("/?scenario=empty&timing=1");
  await expect(page.getByText("Plug in a USB stick or SD card")).toBeVisible();
  // An empty first list still counts as the list drawn.
  await expect.poll(() => marks(page)).toEqual([{ kind: "list_drawn", name: null, count: 0 }]);

  await push(page, ok([entry({ ...sandisk, id: "sdb" })]));
  await expect(page.getByRole("article")).toHaveCount(1);
  await expect.poll(async () => (await marks(page)).slice(1)).toEqual([{ kind: "card_drawn", name: "sdb", count: null }]);

  // Another list with the same card reports nothing; a second card is one more; both leaving is two removals.
  await push(page, ok([entry({ ...sandisk, id: "sdb" })]));
  await push(page, ok([entry({ ...sandisk, id: "sdb" }), entry({ ...builtInSd, id: "mmcblk0" })]));
  await expect(page.getByRole("article")).toHaveCount(2);
  await expect.poll(async () => (await marks(page)).slice(2)).toEqual([{ kind: "card_drawn", name: "mmcblk0", count: null }]);

  await push(page, ok([]));
  await expect(page.getByRole("article")).toHaveCount(0);
  await expect
    .poll(async () => (await marks(page)).slice(3).map((m) => `${m.kind} ${m.name}`).sort())
    .toEqual(["card_removed mmcblk0", "card_removed sdb"]);
});

test("the first list on a populated scenario reports its card count once", async ({ page }) => {
  await page.goto("/?scenario=one-stick&timing=1");
  await expect(page.getByRole("article").first()).toBeVisible();
  await expect.poll(() => marks(page)).toEqual([{ kind: "list_drawn", name: null, count: 1 }]);
});

test("with timing off nothing is recorded and the app asks exactly once", async ({ page }) => {
  await page.goto("/?scenario=empty");
  await expect(page.getByText("Plug in a USB stick or SD card")).toBeVisible();
  await expect.poll(() => calls(page)).toBe(1);

  await push(page, ok([entry({ ...sandisk, id: "sdb" })]));
  await expect(page.getByRole("article")).toHaveCount(1);
  await push(page, ok([]));
  await expect(page.getByRole("article")).toHaveCount(0);
  // Let any stray frame callbacks run, then check it stayed at the one probe.
  await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
  expect(await calls(page)).toBe(1);
  expect(await marks(page)).toEqual([]);
});

test("a card's name is the last segment of its real-shaped sysfs path", () => {
  const usb = "/sys/devices/pci0000:00/0000:00:14.0/usb1/1-2/1-2:1.0/host6/target6:0:0/6:0:0:0/block/sdb";
  expect(kernelName(usb)).toBe("sdb");
  expect(kernelName("/sys/devices/platform/soc/mmc_host/mmc0/mmc0:0001/block/mmcblk0/")).toBe("mmcblk0");
  expect(diffCards(new Set([usb]), [])).toEqual([{ kind: "card_removed", name: "sdb", count: null }]);
  expect(diffCards(null, [usb])).toEqual([{ kind: "list_drawn", name: null, count: 1 }]);
  expect(diffCards(new Set([usb]), [usb])).toEqual([]);
});

test("a change made while History is open is not reported later as if it had just happened", async ({ page }) => {
  await page.goto("/?scenario=empty&timing=1");
  await expect.poll(() => marks(page)).toEqual([{ kind: "list_drawn", name: null, count: 0 }]);
  await page.getByRole("tab", { name: "History" }).click();
  await push(page, ok([entry({ ...sandisk, id: "sdb" })]));
  await page.getByRole("tab", { name: "Devices" }).click();
  await expect(page.getByRole("article")).toHaveCount(1);
  await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
  expect(await marks(page)).toEqual([{ kind: "list_drawn", name: null, count: 0 }]);
  // Back on Devices, the next change is reported as usual.
  await push(page, ok([]));
  await expect(page.getByRole("article")).toHaveCount(0);
  await expect.poll(async () => (await marks(page)).slice(1)).toEqual([{ kind: "card_removed", name: "sdb", count: null }]);
});
