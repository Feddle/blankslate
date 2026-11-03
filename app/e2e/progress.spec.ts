import { expect, test, type Page } from "@playwright/test";
import { advance, card, cards, open, outcomes, startWipe } from "./support";

// U2: the grace countdown and the live progress of parallel wipes, on the mock backend and a fake clock. The mock
// ticks at 4 Hz; a stick is 4 GB at 1 GB/s: 5 s of grace, 4 s of write, 4 s of verify.

for (const [scenario, count] of [
  ["progress-eight", 8],
  ["progress-sixteen", 16],
] as const) {
  test(`${count} wipes in parallel all reach Done, each card in place`, async ({ page }) => {
    await open(page, scenario);
    await startWipe(page);
    await expect(page.getByTestId("countdown")).toContainText("Erasing starts in 5 s");
    await expect(page.getByRole("button", { name: "Cancel all" })).toBeVisible();
    await advance(page, 1000);
    await expect(page.getByTestId("countdown")).toContainText("Erasing starts in 4 s");
    // Every card is in the batch: none offers a selection.
    await expect(page.getByRole("checkbox")).toHaveCount(0);

    await advance(page, 4500);
    await expect(page.getByTestId("batch-summary")).toContainText(`0 of ${count} done`);
    await expect(page.getByTestId("phase")).toHaveCount(count);
    await expect(page.getByTestId("phase").first()).toHaveText("Erasing");
    await advance(page, 4000);
    await expect(page.getByTestId("phase").first()).toHaveText("Verifying");
    await advance(page, 5000);
    await expect(cards(page)).toHaveCount(count);
    expect(await outcomes(cards(page))).toEqual(Array(count).fill("completed"));
    await expect(page.getByRole("button", { name: "Cancel all" })).toHaveCount(0);
  });
}

test("a card cancelled in the countdown and one cancelled mid-wipe end cancelled; the others complete", async ({ page }) => {
  await open(page, "progress-eight");
  await startWipe(page);
  await card(page, "Stick 03").getByRole("button", { name: /^Cancel/ }).click();
  await expect(card(page, "Stick 03").getByRole("button", { name: "Cancelling…" })).toBeVisible();
  await advance(page, 5500);
  await expect(card(page, "Stick 03").getByTestId("outcome")).toHaveText("cancelled");
  await expect(card(page, "Stick 03")).toContainText("Nothing was written");
  await expect(card(page, "Stick 03")).not.toContainText("Partially erased");
  await expect(page.getByTestId("phase")).toHaveCount(7);

  await advance(page, 1000);
  await card(page, "Stick 05").getByRole("button", { name: /^Cancel/ }).click();
  await advance(page, 500);
  await expect(card(page, "Stick 05").getByTestId("outcome")).toHaveText("cancelled");
  await expect(card(page, "Stick 05").getByTestId("partial")).toHaveText("Partially erased");

  await advance(page, 10_000);
  const got = await outcomes(cards(page));
  expect(got.filter((o) => o === "completed")).toHaveLength(6);
  expect(got.filter((o) => o === "cancelled")).toHaveLength(2);
});

test("Cancel all in the countdown writes nothing", async ({ page }) => {
  await open(page, "progress-eight");
  await startWipe(page);
  await advance(page, 2000);
  await page.getByRole("button", { name: "Cancel all" }).click();
  await advance(page, 1000);
  expect(await outcomes(cards(page))).toEqual(Array(8).fill("cancelled"));
  await expect(page.getByText("Nothing was written")).toHaveCount(8);
  await expect(page.getByText("Partially erased")).toHaveCount(0);
});

test("a stick pulled mid-wipe ends removed and the others are not disturbed", async ({ page }) => {
  await open(page, "done-outcomes");
  await startWipe(page, [/Stick 01/, /Stick 05/, /Stick 09/]);
  await advance(page, 6000);
  // The stick leaves the list (the udev event) while it is being written.
  await page.evaluate(async () => {
    const mock = window.__blankslateMock!;
    const list = await mock.backend.listDevices();
    list.entries = list.entries.filter((e) => !e.device.display_tag.includes("Stick 05"));
    mock.push({ status: "ok", list });
  });
  await advance(page, 10_000);
  await expect(card(page, "Stick 05").getByTestId("outcome")).toHaveText("removed");
  await expect(card(page, "Stick 05").getByTestId("partial")).toBeVisible();
  await expect(card(page, "Stick 01").getByTestId("outcome")).toHaveText("completed");
  await expect(card(page, "Stick 09").getByTestId("outcome")).toHaveText("completed");
});

test("while a batch runs the other cards cannot be selected and say why", async ({ page }) => {
  await open(page, "progress-eight");
  await startWipe(page, [/Stick 01/, /Stick 02/]);
  await advance(page, 6000);
  await expect(page.getByText("A wipe is running")).toHaveCount(6);
  await expect(page.getByRole("checkbox")).toHaveCount(6);
  for (const box of await page.getByRole("checkbox").all()) await expect(box).toBeDisabled();
  await expect(page.getByRole("button", { name: /^Erase \d/ })).toHaveCount(0);
  // The batch ends and the others are selectable again.
  await advance(page, 10_000);
  await expect(page.getByText("A wipe is running")).toHaveCount(0);
  await expect(page.getByRole("checkbox", { name: /Stick 03/ })).toBeEnabled();
});

test("hotplug keeps working while a batch runs", async ({ page }) => {
  await open(page, "progress-eight");
  await startWipe(page, [/Stick 01/]);
  await advance(page, 6000);
  await page.evaluate(async () => {
    const mock = window.__blankslateMock!;
    const list = await mock.backend.listDevices();
    list.entries = list.entries.filter((e) => !e.device.display_tag.includes("Stick 08"));
    mock.push({ status: "ok", list });
  });
  await expect(cards(page)).toHaveCount(7);
  await expect(card(page, "Stick 01").getByTestId("phase")).toBeVisible();
});

test("the progress of a card updates at least four times a second in the DOM", async ({ page }) => {
  await open(page, "progress-eight");
  await startWipe(page, [/Stick 01/]);
  await advance(page, 5250);
  const running = card(page, "Stick 01").locator("[data-state=running]");
  await expect(running).toBeVisible();
  await running.evaluate((el) => {
    const w = window as unknown as { __mutations: number };
    w.__mutations = 0;
    new MutationObserver((records) => (w.__mutations += records.length)).observe(el, { subtree: true, childList: true, characterData: true, attributes: true });
  });
  await advance(page, 1000);
  const mutations = await page.evaluate(() => (window as unknown as { __mutations: number }).__mutations);
  expect(mutations).toBeGreaterThanOrEqual(4);
  // The sparkline keeps at most 120 points.
  await advance(page, 2000);
  const points = Number(await card(page, "Stick 01").getByTestId("sparkline").getAttribute("data-points"));
  expect(points).toBeGreaterThan(0);
  expect(points).toBeLessThanOrEqual(120);
});

test.describe("reduce motion", () => {
  test.use({ reducedMotion: "reduce" });
  test("the ring jumps to the value and the completion glow does not play", async ({ page }) => {
    await open(page, "progress-eight");
    await startWipe(page, [/Stick 01/]);
    await advance(page, 6000);
    const ring = card(page, "Stick 01").getByRole("progressbar");
    const percent = Number(await ring.getAttribute("aria-valuenow"));
    expect(percent).toBeGreaterThan(0);
    // No tween: the drawn arc is the value already, with no frame to wait for.
    const dash = await ring.locator("circle").nth(1).getAttribute("stroke-dasharray");
    expect(Number.parseFloat(dash!)).toBeCloseTo(percent, 0);
    await advance(page, 10_000);
    const glow = card(page, "Stick 01").getByRole("progressbar");
    expect(await glow.evaluate((el) => getComputedStyle(el).animationName)).toBe("none");
  });
});

test("the whole run works from the keyboard: select, confirm, reach Done, Wipe again", async ({ page }) => {
  await open(page, "progress-eight");
  const stick1 = page.getByRole("checkbox", { name: /Stick 01/ });
  await stick1.focus();
  await page.keyboard.press("Space");
  await page.getByRole("button", { name: "Erase 1 device" }).focus();
  await page.keyboard.press("Enter");
  await page.getByRole("dialog").getByRole("textbox").fill("A001");
  await page.getByRole("button", { name: /^Hold to erase/ }).focus();
  await page.keyboard.down("Enter");
  await page.clock.runFor(1500);
  await page.keyboard.up("Enter");
  await expect(page.getByRole("dialog")).toHaveCount(0);
  await page.clock.runFor(10);
  await expect(page.getByTestId("countdown")).toBeVisible();
  await advance(page, 14_000);
  await expect(card(page, "Stick 01").getByTestId("outcome")).toHaveText("completed");
  const again = card(page, "Stick 01").getByRole("button", { name: "Wipe again" });
  await again.focus();
  await page.keyboard.press("Enter");
  await expect(page.getByRole("checkbox", { name: /Stick 01/ })).toBeEnabled();
  await expect(page.getByRole("checkbox", { name: /Stick 01/ })).not.toBeChecked();
});

// Screenshots (git-ignored, generated to be viewed; operator 2026-11-03).
for (const theme of ["light", "dark"] as const) {
  for (const viewport of [
    { name: "960x640", width: 960, height: 640 },
    { name: "720x480", width: 720, height: 480 },
  ]) {
    test.describe(`progress ${theme} ${viewport.name}`, () => {
      test.use({ colorScheme: theme, viewport, reducedMotion: "reduce" });
      const shoot = async (page: Page, name: string) => page.screenshot({ path: `screenshots/progress-${name}-${theme}-${viewport.name}.png`, fullPage: true });
      test("countdown and running", async ({ page }) => {
        await open(page, "progress-eight");
        await startWipe(page, [/Stick 01/, /Stick 02/, /Stick 03/, /Stick 04/]);
        await advance(page, 2000);
        await shoot(page, "countdown");
        await advance(page, 6500);
        await shoot(page, "running");
        const overflow = await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth);
        expect(overflow).toBeLessThanOrEqual(0);
      });
    });
  }
}

test("the flush between erasing and verifying does not reset the ring or the batch bar", async ({ page }) => {
  await open(page, "progress-eight");
  await startWipe(page, [/Stick 01/]);
  await advance(page, 5500);
  const ring = card(page, "Stick 01").getByRole("progressbar");
  const bar = page.getByRole("progressbar", { name: "Whole batch" });
  const seen: number[] = [];
  const seenBar: number[] = [];
  for (let i = 0; i < 30; i++) {
    if ((await bar.count()) === 0) break;
    seen.push(Number(await ring.getAttribute("aria-valuenow")));
    seenBar.push(Number(await bar.getAttribute("aria-valuenow")));
    await page.clock.runFor(250);
  }
  // Monotonic through the flush (the verify phase restarts its own count, not the overall one).
  for (let i = 1; i < seen.length; i++) {
    if (seen[i]! === 100) break;
    expect(seen[i]!).toBeGreaterThanOrEqual(seen[i - 1]!);
    expect(seenBar[i]!).toBeGreaterThanOrEqual(seenBar[i - 1]!);
  }
  expect(Math.max(...seen)).toBeGreaterThan(50);
});
