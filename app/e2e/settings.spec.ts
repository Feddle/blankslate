import { expect, test, type Page } from "@playwright/test";
import { entry, list, sandisk } from "../src/ipc/scenarioKit";

const themes = ["light", "dark"] as const;
const viewports = [
  { name: "960x640", width: 960, height: 640 },
  { name: "720x480", width: 720, height: 480 },
];
const shot = (name: string) => `screenshots/${name}.png`;

const html = (page: Page, attr: string) => page.evaluate((a) => document.documentElement.getAttribute(a), attr);
const bg = (page: Page) => page.evaluate(() => getComputedStyle(document.body).backgroundColor);

async function openSettings(page: Page, scenario = "empty") {
  await page.goto(`/?scenario=${scenario}`);
  await page.getByRole("tab", { name: "Settings" }).click();
  await expect(page.getByRole("heading", { name: "Settings" })).toBeVisible();
}

test.describe("theme", () => {
  test.use({ colorScheme: "light" });

  test("Light and Dark set data-theme, System removes it", async ({ page }) => {
    await openSettings(page);
    await expect(page.getByLabel("System")).toBeChecked();
    expect(await html(page, "data-theme")).toBeNull();
    await page.getByLabel("Dark").check();
    expect(await html(page, "data-theme")).toBe("dark");
    expect(await bg(page)).toBe("rgb(18, 18, 17)");
    await page.getByLabel("Light").check();
    expect(await html(page, "data-theme")).toBe("light");
    expect(await bg(page)).toBe("rgb(246, 246, 243)");
    await page.getByLabel("System").check();
    expect(await html(page, "data-theme")).toBeNull();
  });

  test("System follows the system colour scheme live", async ({ page }) => {
    await openSettings(page);
    expect(await bg(page)).toBe("rgb(246, 246, 243)");
    await page.emulateMedia({ colorScheme: "dark" });
    expect(await bg(page)).toBe("rgb(18, 18, 17)");
    await page.emulateMedia({ colorScheme: "light" });
    expect(await bg(page)).toBe("rgb(246, 246, 243)");
    // An explicit choice beats the system.
    await page.getByLabel("Dark").check();
    await page.emulateMedia({ colorScheme: "light" });
    expect(await bg(page)).toBe("rgb(18, 18, 17)");
  });
});

test("the saved settings survive a reload and are applied before the first paint", async ({ page }) => {
  await openSettings(page);
  await page.getByLabel("Dark").check();
  await page.getByLabel("Random", { exact: true }).check();
  await page.getByLabel("Sampled").check();
  await page.getByLabel("Reduce motion").check();

  // The attributes are on <html> before the app mounts: record them at the moment #app first gets content.
  await page.addInitScript(() => {
    const seen: Record<string, string | null> = {};
    const obs = new MutationObserver(() => {
      const app = document.getElementById("app");
      if (app && app.childElementCount > 0 && !("theme" in seen)) {
        seen.theme = document.documentElement.getAttribute("data-theme");
        seen.motion = document.documentElement.getAttribute("data-reduce-motion");
        (window as unknown as { __atMount: unknown }).__atMount = seen;
      }
    });
    obs.observe(document, { childList: true, subtree: true });
  });
  await page.reload();
  expect(await page.evaluate(() => (window as unknown as { __atMount: unknown }).__atMount)).toEqual({ theme: "dark", motion: "true" });

  await page.getByRole("tab", { name: "Settings" }).click();
  await expect(page.getByLabel("Dark")).toBeChecked();
  await expect(page.getByLabel("Random", { exact: true })).toBeChecked();
  await expect(page.getByLabel("Sampled")).toBeChecked();
  await expect(page.getByLabel("Reduce motion")).toBeChecked();

  // Back to the method's own verify default: stored as no value, and shown again after a reload.
  await page.getByLabel("The method's own default").check();
  await page.reload();
  await page.getByRole("tab", { name: "Settings" }).click();
  await expect(page.getByLabel("The method's own default")).toBeChecked();
});

test.describe("reduce motion", () => {
  test.use({ reducedMotion: "no-preference" });

  test("the setting zeroes the CSS durations, and the system flag does too", async ({ page }) => {
    await openSettings(page);
    const dur = () => page.evaluate(() => getComputedStyle(document.documentElement).getPropertyValue("--dur-base").trim());
    expect(await dur()).toMatch(/^(200ms|0?\.2s)$/);
    await page.getByLabel("Reduce motion").check();
    expect(await html(page, "data-reduce-motion")).toBe("true");
    expect(await dur()).toMatch(/^0(ms|s)?$/);
    await page.getByLabel("Reduce motion").uncheck();
    expect(await html(page, "data-reduce-motion")).toBeNull();
    expect(await dur()).toMatch(/^(200ms|0?\.2s)$/);
  });
});

test.describe("reduce motion in the JS transitions", () => {
  test.use({ reducedMotion: "no-preference" });

  test("with the setting on, a plugged-in card gets no animation of any length; with it off, it does", async ({ page }) => {
    await page.addInitScript(() => {
      const w = window as unknown as { __durations: number[] };
      w.__durations = [];
      const original = Element.prototype.animate;
      Element.prototype.animate = function (keyframes, options) {
        w.__durations.push(typeof options === "number" ? options : Number(options?.duration ?? 0));
        return original.call(this, keyframes, options);
      };
    });
    const durations = () => page.evaluate(() => (window as unknown as { __durations: number[] }).__durations);
    const plug = () => page.evaluate((u) => window.__blankslateMock?.push(u), { status: "ok" as const, list: list([entry(sandisk)]) });
    const unplug = () => page.evaluate((u) => window.__blankslateMock?.push(u), { status: "ok" as const, list: list([]) });

    await openSettings(page);
    await page.getByLabel("Reduce motion").check();
    await page.getByRole("tab", { name: "Devices" }).click();
    await plug();
    await expect(page.getByRole("article")).toHaveCount(1);
    expect((await durations()).filter((d) => d > 0)).toEqual([]);

    await unplug();
    await expect(page.getByRole("article")).toHaveCount(0);
    await page.getByRole("tab", { name: "Settings" }).click();
    await page.getByLabel("Reduce motion").uncheck();
    await page.getByRole("tab", { name: "Devices" }).click();
    await plug();
    await expect(page.getByRole("article")).toHaveCount(1);
    expect((await durations()).some((d) => d > 0)).toBe(true);
  });
});

test("two quick changes are saved in order and a failed one leaves the later one alone", async ({ page }) => {
  await openSettings(page);
  await page.evaluate(() => {
    const b = window.__blankslateMock!.backend;
    const real = b.setSettings.bind(b);
    (window as unknown as { __saves: unknown[] }).__saves = [];
    let n = 0;
    b.setSettings = async (s) => {
      const mine = ++n;
      (window as unknown as { __saves: unknown[] }).__saves.push(s);
      // The first save is slow and fails; a concurrent writer would let the second one finish first.
      await new Promise((r) => setTimeout(r, mine === 1 ? 150 : 0));
      if (mine === 1) throw new Error("disk is full");
      return real(s);
    };
  });
  await page.getByLabel("Dark").click();
  await page.getByLabel("Reduce motion").click();
  await expect(page.getByText("The setting was not saved")).toBeVisible();
  // Dark came back to System; Reduce motion, the later change, stays on and was saved on top of the confirmed values.
  await expect(page.getByLabel("System")).toBeChecked();
  await expect(page.getByLabel("Reduce motion")).toBeChecked();
  expect(await html(page, "data-theme")).toBeNull();
  const saves = await page.evaluate(() => (window as unknown as { __saves: unknown[] }).__saves);
  expect(saves).toHaveLength(2);
  expect(saves[1]).toMatchObject({ theme: "system", reduce_motion: true });
  const got = await page.evaluate(() => window.__blankslateMock!.backend.getSettings());
  expect(got.settings).toMatchObject({ theme: "system", reduce_motion: true });
});

test("the large-device paragraph states the limits and has no control", async ({ page }) => {
  await openSettings(page);
  const section = page.getByTestId("large-devices");
  await expect(section).toContainText("512 GB");
  await expect(section).toContainText("4 TB");
  await expect(section.locator("input, button, select, textarea")).toHaveCount(0);
});

test("a damaged settings file is reported once", async ({ page }) => {
  await openSettings(page, "settings-corrupt");
  await expect(page.getByText("Your settings file could not be read")).toBeVisible();
  await page.getByRole("tab", { name: "Devices" }).click();
  await page.getByRole("tab", { name: "Settings" }).click();
  await expect(page.getByText("Your settings file could not be read")).toHaveCount(0);
});

test("a failed save puts the control back and says why", async ({ page }) => {
  await openSettings(page);
  await page.evaluate(() => {
    window.__blankslateMock!.backend.setSettings = async () => {
      throw new Error("disk is full");
    };
  });
  // click, not check(): the control springs back, which check() would report as a failure.
  await page.getByLabel("Dark").click();
  await expect(page.getByText("The setting was not saved")).toBeVisible();
  await expect(page.getByText("disk is full")).toBeVisible();
  await expect(page.getByLabel("System")).toBeChecked();
  expect(await html(page, "data-theme")).toBeNull();
});

// The Erase sheet (U1, bs-8umg) is not on main yet, so the defaults are shown to reach the backend the sheet reads
// them from; U1 asserts that the sheet preselects them.
test("the default method and verify are what getSettings returns", async ({ page }) => {
  await openSettings(page);
  await page.getByLabel("Multi-pass").check();
  await page.getByLabel("Full", { exact: true }).check();
  const got = await page.evaluate(() => window.__blankslateMock!.backend.getSettings());
  expect(got.settings).toMatchObject({ method: "multipass", verify: "full" });
});

for (const theme of themes) {
  for (const viewport of viewports) {
    test.describe(`${theme} ${viewport.name}`, () => {
      test.use({ colorScheme: theme, viewport, reducedMotion: "reduce" });
      test("settings screenshot", async ({ page }) => {
        await openSettings(page);
        const overflow = await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth);
        expect(overflow).toBeLessThanOrEqual(0);
        await page.screenshot({ path: shot(`settings-${theme}-${viewport.name}`), fullPage: true });
      });
    });
  }
}
