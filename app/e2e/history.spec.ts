import { expect, test, type Page } from "@playwright/test";
import { formatDuration, outcomeText, verifyText } from "../src/lib/history";

const themes = ["light", "dark"] as const;
const viewports = [
  { name: "960x640", width: 960, height: 640 },
  { name: "720x480", width: 720, height: 480 },
];
const shot = (name: string) => `screenshots/${name}.png`;

const rows = (page: Page) => page.getByTestId("history-row");

async function openHistory(page: Page, scenario: string) {
  await page.clock.install();
  await page.goto(`/?scenario=${scenario}`);
  await page.getByRole("tab", { name: "History" }).click();
}

test("the header is a keyboard-operable tab list", async ({ page }) => {
  await page.goto("/?scenario=empty");
  const tabs = page.getByRole("tab");
  await expect(tabs).toHaveText(["Devices", "History", "Settings"]);
  await expect(page.getByRole("tab", { name: "Devices" })).toHaveAttribute("aria-selected", "true");
  await page.getByRole("tab", { name: "Devices" }).focus();
  await page.keyboard.press("ArrowRight");
  await expect(page.getByRole("tab", { name: "History" })).toHaveAttribute("aria-selected", "true");
  await expect(page.getByRole("heading", { name: "History" })).toBeVisible();
  await page.keyboard.press("End");
  await expect(page.getByRole("tab", { name: "Settings" })).toBeFocused();
  await expect(page.getByRole("heading", { name: "Settings" })).toBeVisible();
  await page.keyboard.press("ArrowRight");
  await expect(page.getByRole("tab", { name: "Devices" })).toHaveAttribute("aria-selected", "true");
  // Only the selected tab is in the tab order.
  await expect(page.getByRole("tab", { name: "History" })).toHaveAttribute("tabindex", "-1");
});

test("an empty history says so", async ({ page }) => {
  await openHistory(page, "history-empty");
  await expect(page.getByText("No wipes recorded yet")).toBeVisible();
  await expect(rows(page)).toHaveCount(0);
  await expect(page.getByText(/could not be read/)).toHaveCount(0);
});

test("fifty records are listed newest first and searched by tag and by serial", async ({ page }) => {
  await openHistory(page, "history-50");
  await expect(rows(page)).toHaveCount(50);
  await expect(rows(page).first()).toContainText("SanDisk Ultra 32 GB · ...4F2A");
  await expect(rows(page).first()).toContainText("Zero fill");
  await expect(rows(page).first()).toContainText("Full verify: passed");
  // Newest first: the Started times (the cell's title) never increase down the list, and the ends differ.
  const started = await rows(page).getByText("Started").locator("xpath=following-sibling::dd").evaluateAll((els) => els.map((e) => e.getAttribute("title") ?? ""))
  const at = (i: number) => Date.parse(started[i] ?? "");;
  expect(started).toHaveLength(50);
  for (let i = 1; i < started.length; i++) expect(at(i - 1)).toBeGreaterThanOrEqual(at(i));
  expect(at(0)).toBeGreaterThan(at(49));

  const search = page.getByLabel("Search by device tag or serial");
  await search.fill("4F2A");
  await page.clock.runFor(250);
  await expect(rows(page)).toHaveCount(25);
  for (const text of await rows(page).allTextContents()) expect(text).toContain("SanDisk");

  await search.fill("MMC-91C0");
  await page.clock.runFor(250);
  await expect(rows(page)).toHaveCount(25);
  for (const text of await rows(page).allTextContents()) expect(text).toContain("Built-in reader");

  await search.fill("nothing-like-this");
  await page.clock.runFor(250);
  await expect(page.getByText("Nothing matches")).toBeVisible();

  await search.fill("");
  await page.clock.runFor(250);
  await expect(rows(page)).toHaveCount(50);
});

test("lines the core could not read are counted, and the readable ones still show", async ({ page }) => {
  await openHistory(page, "history-unreadable");
  await expect(page.getByText("3 lines could not be read")).toBeVisible();
  await expect(rows(page)).toHaveCount(2);
});

test("the history is read again when the screen is shown", async ({ page }) => {
  await openHistory(page, "batch-two-sticks");
  await expect(rows(page)).toHaveCount(2);
  await page.getByRole("tab", { name: "Devices" }).click();
  await page.evaluate(async () => {
    const b = window.__blankslateMock!.backend;
    const plan = await b.planBatch(["/dev/disk/by-id/mock-sdb"], "zero", null);
    await b.startBatch(plan.plan_id, "1", [], false);
  });
  await page.clock.runFor(60_000);
  await page.getByRole("tab", { name: "History" }).click();
  await expect(rows(page)).toHaveCount(3);
});

test("a wipe that ends while the History screen is shown adds its row", async ({ page }) => {
  await openHistory(page, "batch-two-sticks");
  await expect(rows(page)).toHaveCount(2);
  await page.evaluate(async () => {
    const b = window.__blankslateMock!.backend;
    const plan = await b.planBatch(["/dev/disk/by-id/mock-sdb"], "zero", null);
    await b.startBatch(plan.plan_id, "1", [], false);
  });
  await page.clock.runFor(60_000);
  await expect(rows(page)).toHaveCount(3);
});

test("the bad ranges of a record are in the cell's title", async ({ page }) => {
  await openHistory(page, "history-50");
  // Record 3 (index 2) is completed_bad_ranges with one range at 4096, 512 bytes.
  await expect(page.getByTestId("bad-ranges").nth(2)).toHaveAttribute("title", "offset 4096, 512 bytes");
  await expect(page.getByTestId("bad-ranges").first()).toHaveAttribute("title", "");
});

test("the wording helpers", () => {
  expect(formatDuration("2026-10-30T09:00:00Z", "2026-10-30T09:00:45Z")).toBe("45 s");
  expect(formatDuration("2026-10-30T09:00:00Z", "2026-10-30T09:12:40Z")).toBe("12 min 40 s");
  expect(formatDuration("2026-10-30T09:00:00Z", "2026-10-30T10:02:00Z")).toBe("1 h 02 min");
  expect(formatDuration("2026-10-30T09:00:00Z", "2026-10-30T08:00:00Z")).toBe("unknown");
  expect(formatDuration("x", "y")).toBe("unknown");
  expect(verifyText("none", null)).toBe("No verify");
  expect(verifyText("full", { result: "passed" })).toBe("Full verify: passed");
  expect(verifyText("sampled", null)).toBe("Sampled verify: not run");
  expect(outcomeText("completed_bad_ranges").tone).toBe("warn");
});

for (const theme of themes) {
  for (const viewport of viewports) {
    test.describe(`${theme} ${viewport.name}`, () => {
      test.use({ colorScheme: theme, viewport, reducedMotion: "reduce" });
      for (const scenario of ["history-50", "history-unreadable", "history-empty"]) {
        test(`${scenario} screenshot`, async ({ page }) => {
          await page.goto(`/?scenario=${scenario}`);
          await page.getByRole("tab", { name: "History" }).click();
          await expect(page.getByRole("heading", { name: "History" })).toBeVisible();
          if (scenario === "history-empty") await expect(page.getByText("No wipes recorded yet")).toBeVisible();
          else await expect(rows(page).first()).toBeVisible();
          const overflow = await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth);
          expect(overflow).toBeLessThanOrEqual(0);
          await page.screenshot({ path: shot(`${scenario}-${theme}-${viewport.name}`), fullPage: scenario !== "history-50" });
        });
      }
    });
  }
}
