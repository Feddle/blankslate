import { expect, type Locator, type Page } from "@playwright/test";

// Shared by progress.spec.ts and done.spec.ts: the mock backend on a paused fake clock, and the way a user starts a
// wipe (tick, Erase, answer, hold 1.5 s). Time only moves when a test calls `page.clock.runFor`.

export async function open(page: Page, scenario: string) {
  await page.clock.install({ time: 0 });
  await page.goto(`/?scenario=${scenario}`);
  await page.waitForFunction(() => window.__blankslateMock !== undefined);
  await page.clock.pauseAt(1000);
}

export const cards = (page: Page) => page.getByRole("article");
export const card = (page: Page, tag: string | RegExp) => page.getByRole("article").filter({ hasText: tag });
export const dialog = (page: Page) => page.getByRole("dialog");

/** Ticks every selectable card (or those named), clicks Erase and confirms with the count (a hold of 1.5 s). */
export async function startWipe(page: Page, tags?: (string | RegExp)[]) {
  const boxes = tags === undefined ? await page.getByRole("checkbox").all() : tags.map((t) => page.getByRole("checkbox", { name: t }));
  for (const box of boxes) await box.check();
  const n = boxes.length;
  await page.getByRole("button", { name: /^Erase \d/ }).click();
  const d = dialog(page);
  await d.getByRole("textbox").fill(String(n));
  const hold = d.getByRole("button", { name: /^Hold to/ });
  await expect(hold).toBeEnabled();
  const box = (await hold.boundingBox())!;
  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
  await page.mouse.down();
  await page.clock.runFor(1500);
  await page.mouse.up();
  await expect(d).toHaveCount(0);
  // The first events (the countdown) are one timer away.
  await page.clock.runFor(10);
}

/** Moves the fake clock in 250 ms steps (the mock's tick), so every update lands before the next. */
export async function advance(page: Page, ms: number) {
  for (let t = 0; t < ms; t += 250) await page.clock.runFor(Math.min(250, ms - t));
}

export async function outcomes(cardsLocator: Locator): Promise<string[]> {
  return cardsLocator.evaluateAll((els) => els.map((el) => el.querySelector("[data-state=done]")?.getAttribute("data-outcome") ?? "-"));
}
