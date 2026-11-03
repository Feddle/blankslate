import { expect, test, type Page } from "@playwright/test";
import { advance, card, cards, dialog, open, outcomes, startWipe } from "./support";

// U2: how a wipe ends, on the mock backend and a fake clock: every outcome with the core's words, "partially erased",
// the refusals, Wipe again, a refused authorisation, and the confirmation before closing the window (bs-a5er).

async function allOutcomes(page: Page) {
  await open(page, "done-outcomes");
  await startWipe(page);
  // Stick 09 is cancelled while it is being written; the others end as the scenario scripts them.
  await advance(page, 6500);
  await card(page, "Stick 09").getByRole("button", { name: /^Cancel/ }).click();
  await advance(page, 12_000);
}

test("every outcome shows the core's words, and partially erased where it applies", async ({ page }) => {
  await allOutcomes(page);
  const outcome = (n: string) => card(page, `Stick ${n}`).getByTestId("outcome");
  await expect(outcome("01")).toHaveText("completed");
  await expect(outcome("02")).toHaveText("completed with bad ranges");
  await expect(outcome("03")).toHaveText("verify failed");
  await expect(outcome("04")).toHaveText("failed");
  await expect(outcome("05")).toHaveText("removed");
  await expect(outcome("06")).toHaveText("unresponsive");
  await expect(outcome("07")).toHaveText("refused by the helper");
  await expect(outcome("08")).toHaveText("refused before the helper");
  await expect(outcome("09")).toHaveText("cancelled");

  // Partially erased: cancelled, failed, removed and unresponsive after writing began; never on the rest.
  for (const n of ["04", "05", "06", "09"]) await expect(card(page, `Stick ${n}`).getByTestId("partial")).toHaveText("Partially erased");
  for (const n of ["01", "02", "03", "07", "08"]) await expect(card(page, `Stick ${n}`).getByTestId("partial")).toHaveCount(0);

  // Details: bad ranges, the failed verify, the reason, and the refusal.
  await expect(card(page, "Stick 02").getByTestId("bad-ranges")).toContainText("1 bad range, 4.1 kB in all (offset 4096)");
  await expect(card(page, "Stick 03").getByTestId("verify-detail")).toContainText("7 bytes that differ");
  await expect(card(page, "Stick 04").getByTestId("reason")).toContainText("write error at offset 2147483648");
  await expect(card(page, "Stick 07").getByTestId("reason")).toContainText("the device changed (serial differs)");
  await expect(card(page, "Stick 07").getByTestId("hint")).toHaveText("This device changed since you confirmed it. Select it again to confirm.");
  await expect(card(page, "Stick 08").getByTestId("hint")).toHaveCount(0);
  await expect(card(page, "Stick 07")).toContainText("Nothing was written");

  // Nothing is selectable until Wipe again, and the batch bar is gone.
  await expect(page.getByRole("checkbox")).toHaveCount(0);
  await expect(page.getByRole("button", { name: "Cancel all" })).toHaveCount(0);
  await expect(page.getByRole("button", { name: "Wipe again" })).toHaveCount(9);
});

test("a job that fails right after Start, before any progress, is still partially erased", async ({ page }) => {
  await open(page, "done-early-failure");
  await startWipe(page);
  await advance(page, 7000);
  await expect(card(page, "Stick 01").getByTestId("outcome")).toHaveText("failed");
  await expect(card(page, "Stick 01").getByTestId("partial")).toHaveText("Partially erased");
});

test("a notice from the core is shown with the results", async ({ page }) => {
  await open(page, "done-early-failure");
  await startWipe(page);
  await advance(page, 7000);
  await expect(page.getByText("the helper reported: write error at offset 0")).toBeVisible();
});

test("Wipe again returns one device to the grid, unselected, and leaves the other results", async ({ page }) => {
  await allOutcomes(page);
  await card(page, "Stick 04").getByRole("button", { name: "Wipe again" }).click();
  await expect(page.getByRole("checkbox")).toHaveCount(1);
  const box = page.getByRole("checkbox", { name: /Stick 04/ });
  await expect(box).toBeEnabled();
  await expect(box).not.toBeChecked();
  await expect(card(page, "Stick 04").getByTestId("outcome")).toHaveCount(0);
  await expect(card(page, "Stick 01").getByTestId("outcome")).toHaveText("completed");
  // Nothing re-runs without a new confirmation: it needs the sheet again.
  await box.check();
  await page.getByRole("button", { name: "Erase 1 device" }).click();
  await expect(dialog(page).getByRole("button", { name: /^Hold to erase/ })).toBeDisabled();
});

test("a refused authorisation says so, writes nothing and leaves every card as it was", async ({ page }) => {
  await open(page, "batch-auth-refused");
  await startWipe(page);
  await advance(page, 500);
  await expect(page.getByText("Authorisation was refused; nothing was written.")).toBeVisible();
  await expect(page.getByTestId("outcome")).toHaveCount(0);
  await expect(page.getByTestId("countdown")).toHaveCount(0);
  await expect(page.getByRole("checkbox")).toBeEnabled();
  expect(await outcomes(cards(page))).toEqual(["-"]);
});

test("closing the window with no batch closes at once", async ({ page }) => {
  await open(page, "progress-eight");
  await page.evaluate(() => window.__blankslateMock!.requestClose());
  await expect(page.getByRole("alertdialog")).toHaveCount(0);
  expect(await page.evaluate(() => window.__blankslateMock!.closed)).toBe(1);
});

test.describe("closing the window during a batch", () => {
  test("Keep wiping (the default) and Escape keep the batch running", async ({ page }) => {
    await open(page, "progress-eight");
    await startWipe(page, [/Stick 01/]);
    await advance(page, 2000);
    await page.evaluate(() => window.__blankslateMock!.requestClose());
    const d = page.getByRole("alertdialog");
    await expect(d).toContainText("A wipe is running");
    await expect(d).toContainText("partially erased");
    await expect(d.getByRole("button", { name: "Keep wiping" })).toBeFocused();
    await page.keyboard.press("Enter");
    await expect(d).toHaveCount(0);
    expect(await page.evaluate(() => window.__blankslateMock!.closed)).toBe(0);
    await expect(page.getByTestId("countdown")).toBeVisible();

    // Again, dismissed with Escape; focus returns to where it was.
    await page.evaluate(() => window.__blankslateMock!.requestClose());
    await expect(d).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(d).toHaveCount(0);
    expect(await page.evaluate(() => window.__blankslateMock!.closed)).toBe(0);
    await advance(page, 14_000);
    await expect(card(page, "Stick 01").getByTestId("outcome")).toHaveText("completed");
  });

  test("Close and cancel cancels the batch and closes", async ({ page }) => {
    await open(page, "progress-eight");
    await startWipe(page, [/Stick 01/, /Stick 02/]);
    await advance(page, 7000);
    await page.evaluate(() => window.__blankslateMock!.requestClose());
    const d = page.getByRole("alertdialog");
    // Tab stays inside the dialog.
    await page.keyboard.press("Tab");
    await expect(d.getByRole("button", { name: "Close and cancel" })).toBeFocused();
    await page.keyboard.press("Tab");
    await expect(d.getByRole("button", { name: "Keep wiping" })).toBeFocused();
    await d.getByRole("button", { name: "Close and cancel" }).click();
    await advance(page, 1000);
    expect(await page.evaluate(() => window.__blankslateMock!.closed)).toBe(1);
    expect(await outcomes(cards(page).filter({ hasText: /Stick 0[12]/ }))).toEqual(["cancelled", "cancelled"]);
  });

  test("the dialog is not offered once the batch has ended", async ({ page }) => {
    await open(page, "progress-eight");
    await startWipe(page, [/Stick 01/]);
    await page.evaluate(() => window.__blankslateMock!.requestClose());
    await expect(page.getByRole("alertdialog")).toBeVisible();
    await page.getByRole("button", { name: "Close and cancel" }).click();
    await advance(page, 1000);
    // The batch is over: a later close is immediate again.
    await page.evaluate(() => window.__blankslateMock!.requestClose());
    await expect(page.getByRole("alertdialog")).toHaveCount(0);
    expect(await page.evaluate(() => window.__blankslateMock!.closed)).toBe(2);
  });
});

// Screenshots (git-ignored, generated to be viewed; operator 2026-11-03).
for (const theme of ["light", "dark"] as const) {
  for (const viewport of [
    { name: "960x640", width: 960, height: 640 },
    { name: "720x480", width: 720, height: 480 },
  ]) {
    test.describe(`done ${theme} ${viewport.name}`, () => {
      test.use({ colorScheme: theme, viewport });
      const path = (name: string) => `screenshots/done-${name}-${theme}-${viewport.name}.png`;
      test("every outcome and the close dialog", async ({ page }) => {
        await allOutcomes(page);
        await page.screenshot({ path: path("outcomes"), fullPage: true });
        const overflow = await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth);
        expect(overflow).toBeLessThanOrEqual(0);
      });
      test("close dialog", async ({ page }) => {
        await open(page, "progress-eight");
        await startWipe(page, [/Stick 01/, /Stick 02/]);
        await advance(page, 7000);
        await page.evaluate(() => window.__blankslateMock!.requestClose());
        await expect(page.getByRole("alertdialog")).toBeVisible();
        await page.screenshot({ path: path("close-dialog") });
      });
      test("auth refused", async ({ page }) => {
        await open(page, "batch-auth-refused");
        await startWipe(page);
        await advance(page, 500);
        await page.screenshot({ path: path("auth-refused"), fullPage: true });
      });
    });
  }
}
