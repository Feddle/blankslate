import { expect, test, type Page } from "@playwright/test";
import type { BatchEvent } from "../src/ipc/bindings";

// U1: selection and the Erase sheet, on the mock backend with a paused fake clock so a hold is exact. The check of
// the typed answer is the core's (the mock copies it); the UI only enables the button.

declare global {
  interface Window {
    __events?: BatchEvent[];
  }
}

async function open(page: Page, scenario: string) {
  await page.clock.install({ time: 0 });
  await page.goto(`/?scenario=${scenario}`);
  await page.waitForFunction(() => window.__blankslateMock !== undefined);
  await page.clock.pauseAt(1000);
  await page.evaluate(() => {
    window.__events = [];
    void window.__blankslateMock!.backend.onBatchEvent((e) => window.__events!.push(e));
  });
}

const pick = (page: Page, tag: string | RegExp) => page.getByRole("checkbox", { name: tag }).check();
const dialog = (page: Page) => page.getByRole("dialog");
const holdButton = (page: Page) => dialog(page).getByRole("button", { name: /^Hold to/ });
const events = (page: Page) => page.evaluate(() => window.__events ?? []);

async function hold(page: Page, ms: number) {
  const box = (await holdButton(page).boundingBox())!;
  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
  await page.mouse.down();
  await page.clock.runFor(ms);
}

test("nothing is pre-selected, blocked and protected cards cannot be selected, and there is no select-all", async ({ page }) => {
  await open(page, "erase-sheet");
  await expect(page.getByRole("checkbox", { checked: true })).toHaveCount(0);
  await expect(page.getByRole("button", { name: /^Erase/ })).toHaveCount(0);
  // Four selectable cards (three sticks and the large disk); the system disk is protected and has no control.
  await expect(page.getByRole("checkbox")).toHaveCount(4);
  await expect(page.getByRole("button", { name: /select all/i })).toHaveCount(0);

  // A card blocked by a mount has no control either.
  await open(page, "blocked");
  await expect(page.getByRole("article").filter({ hasText: "Mounted at" }).getByRole("checkbox")).toHaveCount(0);
});

test("the sheet lists tag, capacity, partitions and labels and the core's texts", async ({ page }) => {
  await open(page, "erase-sheet");
  await pick(page, /SanDisk/);
  await page.getByRole("button", { name: "Erase 1 device" }).click();
  const d = dialog(page);
  await expect(d.getByRole("heading", { name: "Erase 1 device" })).toBeVisible();
  await expect(d.getByRole("listitem").first()).toContainText("SanDisk Ultra 32 GB");
  await expect(d.getByRole("listitem").first()).toContainText("PHOTOS");
  await expect(d).toContainText("NIST SP 800-88");
  await expect(d).toContainText("adds no safety");
  await expect(d.getByRole("radio", { name: /discard/ })).toBeVisible();
});

test("a wrong count and a wrong suffix do not start; the right ones need a 1.5 s hold", async ({ page }) => {
  await open(page, "erase-sheet");
  await pick(page, /SanDisk/);
  await pick(page, /Built-in reader/);
  await page.getByRole("button", { name: "Erase 2 devices" }).click();
  const d = dialog(page);
  await expect(holdButton(page)).toBeDisabled();

  // An answer of the wrong shape keeps the button disabled; one of the right shape but wrong is the core's to refuse.
  await d.getByLabel("Type 2 to erase 2 devices").fill("abc");
  await expect(holdButton(page)).toBeDisabled();
  await d.getByLabel("Type 2 to erase 2 devices").fill("22");
  await expect(holdButton(page)).toBeDisabled();
  await d.getByLabel("Type 2 to erase 2 devices").fill("3");
  await expect(holdButton(page)).toBeEnabled();
  await hold(page, 1500);
  await page.mouse.up();
  await expect(d.getByRole("alert")).toContainText("not the number of devices");
  expect(await events(page)).toEqual([]);
  await expect(d).toBeVisible();

  // One device: the last four characters of its tag.
  await page.keyboard.press("Escape");
  await expect(d).toHaveCount(0);
  await page.getByRole("checkbox", { name: /Built-in reader/ }).uncheck();
  await page.getByRole("button", { name: "Erase 1 device" }).click();
  await dialog(page).getByLabel(/last four characters/).fill("ZZ");
  await expect(holdButton(page)).toBeDisabled();
  await dialog(page).getByLabel(/last four characters/).fill("ZZZZ");
  await hold(page, 1500);
  await page.mouse.up();
  await expect(dialog(page).getByRole("alert")).toBeVisible();
  expect(await events(page)).toEqual([]);

  // A fresh sheet has no stale error: a 1.4 s hold with the right answer shows none and starts nothing.
  await page.keyboard.press("Escape");
  await page.getByRole("button", { name: "Erase 1 device" }).click();
  await dialog(page).getByLabel(/last four characters/).fill("4F2A");
  await expect(dialog(page).getByRole("alert")).toHaveCount(0);
  await hold(page, 1400);
  await expect(dialog(page)).toBeVisible();
  await page.mouse.up();
  await expect(dialog(page).getByRole("alert")).toHaveCount(0);
  expect(await events(page)).toEqual([]);
});

test("a refusal keeps keyboard focus on the hold button", async ({ page }) => {
  await open(page, "erase-sheet");
  await pick(page, /SanDisk/);
  await page.getByRole("button", { name: "Erase 1 device" }).click();
  await dialog(page).getByLabel(/last four characters/).fill("ZZZZ");
  await holdButton(page).focus();
  await page.keyboard.down("Enter");
  await page.clock.runFor(1500);
  await page.keyboard.up("Enter");
  await expect(dialog(page).getByRole("alert")).toContainText("not the number of devices");
  await expect(holdButton(page)).toBeFocused();
});

test("a plan that is no longer current clears the answer and says why", async ({ page }) => {
  await open(page, "erase-sheet");
  await pick(page, /SanDisk/);
  await page.getByRole("button", { name: "Erase 1 device" }).click();
  const d = dialog(page);
  await d.getByLabel(/last four characters/).fill("4F2A");
  // Another plan replaces the sheet's.
  await page.evaluate(async () => {
    const backend = window.__blankslateMock!.backend;
    const stick = (await backend.listDevices()).entries.find((e) => e.device.display_tag.includes("SanDisk"))!;
    await backend.planBatch([stick.device.fingerprint.by_id!], "zero", null);
  });
  await hold(page, 1500);
  await page.mouse.up();
  await expect(d.getByRole("alert")).toContainText("no longer current");
  await expect(d.getByLabel(/last four characters/)).toHaveValue("");
  expect(await events(page)).toEqual([]);
});

test("a 1.4 s hold does nothing and 1.5 s starts", async ({ page }) => {
  await open(page, "erase-sheet");
  await pick(page, /SanDisk/);
  await page.getByRole("button", { name: "Erase 1 device" }).click();
  await dialog(page).getByLabel(/last four characters/).fill("4F2A");

  await hold(page, 1400);
  await page.mouse.up();
  expect(await events(page)).toEqual([]);
  await expect(dialog(page)).toBeVisible();

  await hold(page, 1400);
  await page.clock.runFor(100);
  await expect(dialog(page)).toHaveCount(0);
  await page.clock.runFor(1000);
  expect((await events(page)).map((e) => e.event)).toContain("countdown");
});

test("a hold that leaves the button is cancelled", async ({ page }) => {
  await open(page, "erase-sheet");
  await pick(page, /SanDisk/);
  await page.getByRole("button", { name: "Erase 1 device" }).click();
  await dialog(page).getByLabel(/last four characters/).fill("4F2A");
  await hold(page, 1000);
  await page.mouse.move(0, 0);
  await page.clock.runFor(1000);
  await expect(dialog(page)).toBeVisible();
  expect(await events(page)).toEqual([]);
});

test("a large device needs its own acknowledgement", async ({ page }) => {
  await open(page, "erase-sheet");
  await pick(page, /Seagate/);
  await page.getByRole("button", { name: "Erase 1 device" }).click();
  const d = dialog(page);
  await expect(d).toContainText("larger than a typical stick");
  await d.getByLabel(/last four characters/).fill("77AB");
  await expect(holdButton(page)).toBeDisabled();
  await d.getByLabel(/Type "large"/).fill("nope");
  await hold(page, 1500);
  await page.mouse.up();
  await expect(d.getByRole("alert")).toContainText("large");
  await d.getByLabel(/Type "large"/).fill("large");
  await hold(page, 1500);
  await page.mouse.up();
  await expect(d).toHaveCount(0);
});

test("discard is offered only when every device advertises it", async ({ page }) => {
  await open(page, "erase-sheet");
  await pick(page, /SanDisk/);
  await page.getByRole("button", { name: "Erase 1 device" }).click();
  await expect(dialog(page).getByRole("radio", { name: /discard/ })).toBeVisible();
  await page.keyboard.press("Escape");
  await pick(page, /Built-in reader/);
  await page.getByRole("button", { name: "Erase 2 devices" }).click();
  await expect(dialog(page).getByRole("radio", { name: /^zero:/ })).toBeVisible();
  await expect(dialog(page).getByRole("radio", { name: /discard/ })).toHaveCount(0);
  await expect(dialog(page).getByTestId("discard-why")).toContainText("Built-in reader");
});

test("Simulate starts nothing real and says so", async ({ page }) => {
  await open(page, "erase-sheet");
  await pick(page, /SanDisk/);
  await page.getByRole("button", { name: "Erase 1 device" }).click();
  const d = dialog(page);
  await d.getByLabel(/Simulate/).check();
  await expect(d.getByRole("heading", { name: /Simulate erasing/ })).toBeVisible();
  await d.getByLabel(/last four characters/).fill("4F2A");
  await hold(page, 1500);
  await page.mouse.up();
  await page.clock.runFor(1000);
  await expect(page.getByText("Simulated, no device was opened")).toBeVisible();
  expect((await events(page)).map((e) => e.event)).toEqual(["simulated"]);
});

test("an unplug while the sheet is open drops the device and clears the confirmation", async ({ page }) => {
  await open(page, "sheet-unplug");
  await pick(page, /SanDisk/);
  await pick(page, /Built-in reader/);
  await page.getByRole("button", { name: "Erase 2 devices" }).click();
  await dialog(page).getByLabel("Type 2 to erase 2 devices").fill("2");
  await page.clock.runFor(10_000);
  const d = dialog(page);
  await expect(d.getByRole("heading", { name: "Erase 1 device" })).toBeVisible();
  await expect(d).toContainText("confirmation was cleared");
  await expect(d.getByLabel(/last four characters/)).toHaveValue("");
  await expect(holdButton(page)).toBeDisabled();

  // Then the remaining stick's fingerprint changes: it is dropped and the sheet closes.
  await page.clock.runFor(10_000);
  await expect(d).toHaveCount(0);
  await expect(page.getByText(/changed and was removed from the selection/)).toBeVisible();
});

test("a fingerprint change clears the confirmation while other devices remain selected", async ({ page }) => {
  await open(page, "erase-sheet");
  await pick(page, /SanDisk/);
  await pick(page, /Built-in reader/);
  await page.getByRole("button", { name: "Erase 2 devices" }).click();
  const d = dialog(page);
  await d.getByLabel("Type 2 to erase 2 devices").fill("2");
  await expect(holdButton(page)).toBeEnabled();
  await page.evaluate(async () => {
    const mock = window.__blankslateMock!;
    const current = await mock.backend.listDevices();
    const entries = current.entries.map((e) => (e.device.display_tag.includes("SanDisk") ? { ...e, device: { ...e.device, fingerprint: { ...e.device.fingerprint, serial: "REPLACED" } } } : e));
    mock.push({ status: "ok", list: { ...current, entries } } as Parameters<typeof mock.push>[0]);
  });
  await expect(d.getByRole("heading", { name: "Erase 1 device" })).toBeVisible();
  await expect(d).toContainText("confirmation was cleared");
  await expect(d.getByLabel(/last four characters/)).toHaveValue("");
  await expect(holdButton(page)).toBeDisabled();
});

test("keyboard only, from the first card to the start", async ({ page }) => {
  await open(page, "erase-sheet");
  await page.getByRole("checkbox", { name: /SanDisk/ }).focus();
  await page.keyboard.press("Space");
  await page.getByRole("button", { name: "Erase 1 device" }).focus();
  await page.keyboard.press("Enter");
  const d = dialog(page);
  await expect(d).toBeVisible();
  await d.getByLabel(/last four characters/).focus();
  await page.keyboard.type("4F2A");
  await holdButton(page).focus();
  await page.keyboard.down("Space");
  await page.clock.runFor(1500);
  await page.keyboard.up("Space");
  await expect(d).toHaveCount(0);
  await page.clock.runFor(1000);
  expect((await events(page)).map((e) => e.event)).toContain("countdown");
});

test("Escape closes the sheet and Tab stays inside it", async ({ page }) => {
  await open(page, "erase-sheet");
  await pick(page, /SanDisk/);
  await page.getByRole("button", { name: "Erase 1 device" }).click();
  for (let i = 0; i < 20; i++) {
    await page.keyboard.press("Tab");
    expect(await page.evaluate(() => document.activeElement?.closest("[role=dialog]") !== null)).toBe(true);
  }
  await page.keyboard.press("Escape");
  await expect(dialog(page)).toHaveCount(0);
});

// Screenshots of the sheet: outside Playwright's outputDir so they can be viewed afterwards (as devices.spec.ts does).
for (const theme of ["light", "dark"] as const) {
  for (const viewport of [
    { name: "960x640", width: 960, height: 640 },
    { name: "720x480", width: 720, height: 480 },
  ]) {
    test.describe(`sheet ${theme} ${viewport.name}`, () => {
      test.use({ colorScheme: theme, viewport, reducedMotion: "reduce" });
      const states: { state: string; picks: RegExp[]; simulate?: boolean }[] = [
        { state: "one-device", picks: [/SanDisk/] },
        { state: "three-devices", picks: [/SanDisk/, /Built-in reader/, /Generic Mass/] },
        { state: "large-device", picks: [/Seagate/] },
        { state: "simulate", picks: [/SanDisk/], simulate: true },
      ];
      for (const { state, picks, simulate } of states) {
        test(state, async ({ page }) => {
          await open(page, "erase-sheet");
          for (const p of picks) await pick(page, p);
          await page.getByRole("button", { name: /^Erase \d/ }).click();
          const d = dialog(page);
          await expect(d.getByText(/^Verify$/)).toBeVisible();
          if (simulate) await d.getByLabel(/Simulate/).check();
          await page.screenshot({ path: `screenshots/erase-sheet-${state}-${theme}-${viewport.name}.png` });
          // The sheet scrolls inside the window: the same state again, at its end (flash note, acknowledgements, answer).
          await d.locator("div.overflow-y-auto").evaluate((el) => (el.scrollTop = el.scrollHeight));
          await page.screenshot({ path: `screenshots/erase-sheet-${state}-${theme}-${viewport.name}-end.png` });
          const overflow = await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth);
          expect(overflow).toBeLessThanOrEqual(0);
        });
      }
    });
  }
}
