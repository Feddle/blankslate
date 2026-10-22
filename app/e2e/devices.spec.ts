import { expect, test, type Page } from "@playwright/test";

const themes = ["light", "dark"] as const;
const viewports = [
  { name: "960x640", width: 960, height: 640 },
  { name: "720x480", width: 720, height: 480 },
];

// Outside Playwright's outputDir (which is cleaned every run) so the files can be viewed afterwards.
const shot = (name: string) => `screenshots/${name}.png`;

async function noHorizontalOverflow(page: Page) {
  const overflow = await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth);
  expect(overflow).toBeLessThanOrEqual(0);
}

for (const theme of themes) {
  for (const viewport of viewports) {
    test.describe(`${theme} ${viewport.name}`, () => {
      test.use({ colorScheme: theme, viewport, reducedMotion: "reduce" });

      const screens: { scenario: string; articles: number; protectedCount: number; text?: string }[] = [
        { scenario: "empty", articles: 0, protectedCount: 0, text: "Plug in a USB stick or SD card" },
        { scenario: "one-stick", articles: 1, protectedCount: 0 },
        { scenario: "mixed", articles: 4, protectedCount: 1 },
        { scenario: "read-only", articles: 1, protectedCount: 0 },
        { scenario: "blocked", articles: 3, protectedCount: 0 },
        { scenario: "optical", articles: 1, protectedCount: 1 },
        { scenario: "reader-slot", articles: 0, protectedCount: 0, text: "Plug in a USB stick or SD card" },
        { scenario: "updates-unavailable", articles: 1, protectedCount: 0, text: "Devices will not update on their own" },
      ];
      for (const { scenario, articles, protectedCount, text } of screens) {
        test(`${scenario} screen`, async ({ page }) => {
          await page.goto(`/?scenario=${scenario}`);
          if (text) await expect(page.getByText(text)).toBeVisible();
          await expect(page.getByRole("article")).toHaveCount(articles);
          if (protectedCount > 0) {
            await page.getByRole("button", { name: `Protected (${protectedCount})` }).click();
            await expect(page.getByRole("article")).toHaveCount(articles + protectedCount);
            // Open every disclosure so the reason and fix text are in the screenshot.
            for (const badge of await page.getByRole("button", { name: /^Protected: / }).all()) await badge.click();
          }
          for (const badge of await page.getByRole("button", { name: /^(Blocked|Protected): / }).all()) {
            if ((await badge.getAttribute("aria-expanded")) === "false") await badge.click();
          }
          await noHorizontalOverflow(page);
          await page.screenshot({ path: shot(`devices-${scenario}-${theme}-${viewport.name}`), fullPage: true });
        });
      }
    });
  }
}

test.describe("content", () => {
  test.use({ viewport: viewports[1] });

  test("cards, badges and labels are exposed by role and name", async ({ page }) => {
    await page.goto("/?scenario=mixed");
    await expect(page.getByRole("article", { name: "SanDisk Ultra 32 GB · ...4F2A, 32 GB, Removable" })).toBeVisible();
    await expect(page.getByRole("article", { name: "Built-in reader SD 64 GB · ...91C0, 64 GB, Removable" })).toBeVisible();
    await expect(page.getByRole("list", { name: "Partitions" }).first()).toBeVisible();
    await expect(page.getByTestId("mock-banner")).toHaveText("Mock data (scenario: mixed)");
  });

  test("the Protected group is collapsed, keyboard operable, and shows the core's reasons", async ({ page }) => {
    await page.goto("/?scenario=mixed");
    const toggle = page.getByRole("button", { name: "Protected (1)" });
    await expect(toggle).toHaveAttribute("aria-expanded", "false");
    await expect(page.getByText("Protected: System disk")).toBeHidden();
    // Reach the toggle with Tab alone: it must be in the tab order, within a bounded number of stops.
    for (let i = 0; i < 20 && !(await toggle.evaluate((el) => el === document.activeElement)); i++) {
      await page.keyboard.press("Tab");
    }
    await expect(toggle).toBeFocused();
    await page.keyboard.press("Enter");
    await expect(toggle).toHaveAttribute("aria-expanded", "true");
    await expect(page.getByText("Protected: System disk")).toBeVisible();
    await page.keyboard.press("Space");
    await expect(toggle).toHaveAttribute("aria-expanded", "false");
  });

  test("a long display tag wraps so its identifying suffix stays readable; long partition labels are truncated", async ({ page }) => {
    await page.goto("/?scenario=mixed");
    const tag = page.getByRole("heading", { name: /Exceedingly Long Marketing Name/ });
    await expect(tag).toContainText("...0007");
    const metrics = await tag.evaluate((el) => ({ clipped: el.scrollWidth > el.clientWidth, wraps: el.getBoundingClientRect().height > 30 }));
    expect(metrics).toEqual({ clipped: false, wraps: true });
    const label = page.getByRole("listitem").filter({ hasText: "A partition label that goes on" });
    const labelMetrics = await label.evaluate((el) => ({ clipped: el.scrollWidth > el.clientWidth, ellipsis: getComputedStyle(el).textOverflow }));
    expect(labelMetrics).toEqual({ clipped: true, ellipsis: "ellipsis" });
    await noHorizontalOverflow(page);
  });

  test("the empty state is absent when removable devices are listed", async ({ page }) => {
    await page.goto("/?scenario=mixed");
    await expect(page.getByText("Plug in a USB stick or SD card")).toHaveCount(0);
  });

  test("an unknown scenario is an error, not other fake data", async ({ page }) => {
    await page.goto("/?scenario=emtpy");
    await expect(page.getByRole("alert")).toContainText('Unknown mock scenario "emtpy"');
    await expect(page.getByRole("article")).toHaveCount(0);
  });

  test("the backend contract delivers devices_changed to the screen", async ({ page }) => {
    await page.goto("/?scenario=hotplug");
    await expect(page.getByRole("article", { name: /SanDisk Ultra 32 GB/ })).toBeVisible();
    await expect(page.getByText("Plug in a USB stick or SD card")).toHaveCount(0);
  });
});

test.describe("verdict rendering", () => {
  test.use({ viewport: viewports[1] });

  test("a blocked device gets the amber badge and each block's text, with Unmount only for a mounted block", async ({ page }) => {
    await page.goto("/?scenario=blocked");
    const card = page.getByRole("article", { name: /SanDisk Ultra 32 GB.*Blocked/ });
    const badge = card.getByRole("button", { name: /^Blocked: Mounted at/ });
    await expect(badge).toHaveClass(/bg-warn-bg/);
    await badge.click();
    await expect(card.getByRole("list", { name: "Blocks" }).getByRole("listitem")).toHaveText(["Mounted at /media/ana/PHOTOS"]);
    await expect(card.getByRole("button")).toHaveCount(2);
    await expect(card.getByRole("button", { name: "Unmount" })).toBeVisible();
    const two = page.getByRole("article", { name: /Built-in reader SD/ });
    await two.getByRole("button", { name: /^Blocked: / }).click();
    await expect(two.getByRole("listitem").filter({ hasText: /^(Mounted|Open by)/ })).toHaveText([
      "Mounted at /media/ana/CAMERA",
      "Open by rsync (4242)",
    ]);
  });

  test("a write-protected card is greyed in the main grid, with its reason", async ({ page }) => {
    await page.goto("/?scenario=read-only");
    const card = page.getByRole("article");
    await expect(card).toHaveAttribute("data-greyed", "true");
    await expect(card.getByRole("button", { name: "Protected: Write-protected" })).toBeVisible();
    await expect(page.getByRole("button", { name: /^Protected \(/ })).toHaveCount(0);
    await expect(page.getByText("Plug in a USB stick or SD card")).toHaveCount(0);
  });

  test("an optical drive stays in the protected group with its own reason", async ({ page }) => {
    await page.goto("/?scenario=optical");
    await page.getByRole("button", { name: "Protected (1)" }).click();
    await page.getByRole("button", { name: "Protected: Optical drive" }).click();
    await expect(page.getByText("optical drives are never erased")).toBeVisible();
  });
});

test.describe("failure and provenance", () => {
  test("an error is shown as an error, never as the empty state", async ({ page }) => {
    await page.goto("/?scenario=error");
    await expect(page.getByRole("alert")).toContainText("Couldn't read devices");
    await expect(page.getByRole("alert")).toContainText("udev is not available");
    await expect(page.getByText("Plug in a USB stick or SD card")).toHaveCount(0);
  });

  test("the mock banner is absent and ?scenario= ignored when Tauri internals are present", async ({ page }) => {
    await page.addInitScript(() => {
      (window as unknown as Record<string, unknown>)["__TAURI_INTERNALS__"] = {
        invoke: () => Promise.reject(new Error("no core in this stub")),
        transformCallback: () => 1,
      };
    });
    await page.goto("/?scenario=mixed");
    await expect(page.getByRole("alert")).toContainText("no core in this stub");
    await expect(page.getByTestId("mock-banner")).toHaveCount(0);
    await expect(page.getByRole("article")).toHaveCount(0);
  });
});

test.describe("motion", () => {
  async function cardDurations(page: Page): Promise<string> {
    await page.goto("/?scenario=one-stick");
    return page.getByRole("article").first().evaluate((el) => getComputedStyle(el).transitionDuration);
  }

  test("reduce motion removes CSS transitions", async ({ browser }) => {
    const context = await browser.newContext({ reducedMotion: "reduce" });
    const durations = (await cardDurations(await context.newPage())).split(", ");
    expect(durations.every((d) => d === "0s")).toBe(true);
    await context.close();
  });

  test("without reduce motion cards transition, and hover really triggers it", async ({ browser }) => {
    const context = await browser.newContext({ reducedMotion: "no-preference" });
    const page = await context.newPage();
    const durations = (await cardDurations(page)).split(", ");
    expect(durations.some((d) => d !== "0s")).toBe(true);
    const card = page.getByRole("article").first();
    await card.hover();
    await expect.poll(() => card.evaluate((el) => getComputedStyle(el).transform)).toBe("matrix(1, 0, 0, 1, 0, -1)");
    await context.close();
  });
});

test.describe("unmount", () => {
  for (const theme of themes) {
    test.describe(theme, () => {
      test.use({ colorScheme: theme, viewport: viewports[0], reducedMotion: "reduce" });

      test("the amber badge's Unmount clears the mounted block and the list refreshes", async ({ page }) => {
        await page.goto("/?scenario=blocked");
        const card = page.getByRole("article", { name: /^SanDisk Ultra 32 GB/ });
        await expect(card).toContainText("Mounted at /media/ana/PHOTOS");
        await card.getByRole("button", { name: /^Blocked: / }).click();
        await expect(card.getByRole("list", { name: "Blocks" })).toContainText("Mounted at /media/ana/PHOTOS");
        await page.screenshot({ path: shot(`unmount-before-${theme}`), fullPage: true });

        await card.getByRole("button", { name: "Unmount" }).click();

        // The mock answers with a devices_changed update: the card is now wipeable and has no mount line.
        await expect(card.getByText("Mounted at")).toHaveCount(0);
        await expect(card.getByRole("button", { name: "Unmount" })).toHaveCount(0);
        await expect(page.getByRole("article", { name: /^SanDisk Ultra 32 GB.*Removable$/ })).toBeVisible();
        await page.screenshot({ path: shot(`unmount-after-${theme}`), fullPage: true });
      });

      test("a device with an open-by block keeps it after Unmount and only the mounted line goes", async ({ page }) => {
        await page.goto("/?scenario=blocked");
        const card = page.getByRole("article", { name: /^Built-in reader SD 64 GB/ });
        await card.getByRole("button", { name: /^Blocked: / }).click();
        await card.getByRole("button", { name: "Unmount" }).click();
        await expect(card.getByText("Mounted at")).toHaveCount(0);
        await expect(card.getByRole("list", { name: "Blocks" })).toContainText("Open by rsync");
      });

      test("devices without a mounted block have no Unmount button", async ({ page }) => {
        await page.goto("/?scenario=blocked");
        const card = page.getByRole("article").filter({ has: page.getByRole("button", { name: /over 512 GB/ }) });
        await card.getByRole("button", { name: /^Blocked: / }).click();
        await expect(card.getByRole("button", { name: "Unmount" })).toHaveCount(0);
      });
    });
  }
});
