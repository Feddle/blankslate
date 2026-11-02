import { expect, test, type Page } from "@playwright/test";
import type { BatchEvent } from "../src/ipc/bindings";

// The mock backend's batch commands, driven through `window.__blankslateMock.backend` with a fake clock. The screens
// are U1-U3; this proves the scripts run on `setTimeout`, check the confirmation like the core, and emit the same
// events in the same order as the Rust sink.

declare global {
  interface Window {
    __events?: BatchEvent[];
  }
}

async function open(page: Page, scenario: string) {
  await page.clock.install();
  await page.goto(`/?scenario=${scenario}`);
  await page.waitForFunction(() => window.__blankslateMock !== undefined);
  await page.evaluate(async () => {
    window.__events = [];
    await window.__blankslateMock!.backend.onBatchEvent((e) => window.__events!.push(e));
  });
}

const events = (page: Page) => page.evaluate(() => window.__events ?? []);
const kinds = async (page: Page) => (await events(page)).map((e) => e.event);

/** The `kind` of a typed refusal, or "ok". */
async function startKind(page: Page, planId: number, answer: string, acks: { job_id: number; answer: string }[] = []) {
  return page.evaluate(
    async ([id, a, k]) => {
      try {
        await window.__blankslateMock!.backend.startBatch(id as number, a as string, k as { job_id: number; answer: string }[], false);
        return "ok";
      } catch (e) {
        return (e as { detail: { kind: string } }).detail.kind;
      }
    },
    [planId, answer, acks] as const,
  );
}

const plan = (page: Page, ids: string[]) =>
  page.evaluate((i) => window.__blankslateMock!.backend.planBatch(i, "zero", null), ids);

test("a two-device batch counts down, writes, verifies and ends, on the fake clock", async ({ page }) => {
  await open(page, "batch-two-sticks");
  const p = await plan(page, ["/dev/disk/by-id/mock-sdb", "/dev/disk/by-id/mock-mmcblk0"]);
  expect(p.devices.map((d) => d.job_id)).toEqual([1, 2]);
  expect(p.verify).toBe("full");
  expect(p.flash_note).toContain("NIST SP 800-88");

  // The core's checks, in the core's order: the answer first, and a wrong one keeps the plan.
  expect(await startKind(page, p.plan_id, "1")).toBe("wrong_answer");
  expect(await startKind(page, p.plan_id + 1, "2")).toBe("plan_not_current");
  expect(await startKind(page, p.plan_id, "2")).toBe("ok");
  // A second batch while one runs.
  const second = await plan(page, ["/dev/disk/by-id/mock-sdb"]);
  expect(await startKind(page, second.plan_id, "1")).toBe("wipe_running");

  await page.clock.runFor(60_000);
  const ev = await events(page);
  const k = ev.map((e) => e.event);
  expect(k.filter((x) => x === "countdown")).toHaveLength(2);
  expect(k.indexOf("started")).toBeGreaterThan(k.indexOf("grace_over"));
  expect(k.indexOf("progress")).toBeGreaterThan(k.indexOf("started"));
  expect(k.filter((x) => x === "finished")).toHaveLength(2);
  expect(k.at(-1)).toBe("ended");
  const finished = ev.filter((e) => e.event === "finished");
  expect(finished.map((e) => e.event === "finished" && e.outcome).sort()).toEqual(["completed", "completed_bad_ranges"]);
  const ended = ev.at(-1);
  expect(ended).toMatchObject({ event: "ended", broke: null });

  // The plan is used up; a new confirmation starts the next batch (the flag was clear before `ended`).
  expect(await startKind(page, second.plan_id, "1")).toBe("ok");
  await page.clock.runFor(60_000);
  expect((await kinds(page)).filter((x) => x === "ended")).toHaveLength(2);

  // Finished jobs are in the history, newest first, and the query filters by tag suffix.
  const all = await page.evaluate(() => window.__blankslateMock!.backend.readHistory(""));
  expect(all.records.length).toBe(2 + 3);
  expect(all.records[0]!.outcome).toBe("completed");
  const filtered = await page.evaluate(() => window.__blankslateMock!.backend.readHistory("4F2A"));
  expect(filtered.records.every((r) => r.display_tag.endsWith("4F2A"))).toBe(true);
});

test("a large device needs its acknowledgement, named by job", async ({ page }) => {
  await open(page, "batch-large");
  const p = await plan(page, ["/dev/disk/by-id/mock-sdb", "/dev/disk/by-id/mock-sdd"]);
  const large = p.devices.filter((d) => d.large).map((d) => d.job_id);
  expect(large).toEqual([2]);
  expect(await startKind(page, p.plan_id, "2")).toBe("missing_large_ack");
  expect(await startKind(page, p.plan_id, "2", [{ job_id: 2, answer: "yes" }])).toBe("wrong_large_ack");
  expect(await startKind(page, p.plan_id, "2", [{ job_id: 2, answer: "LARGE" }, { job_id: 1, answer: "large" }])).toBe("ack_not_needed");
  expect(await startKind(page, p.plan_id, "2", [{ job_id: 2, answer: "large" }])).toBe("ok");
});

test("one device is confirmed by the last four characters of its tag, and simulate records nothing", async ({ page }) => {
  await open(page, "batch-two-sticks");
  const p = await plan(page, ["/dev/disk/by-id/mock-sdb"]);
  const ok = await page.evaluate(async (id) => window.__blankslateMock!.backend.startBatch(id, "4f2a", [], true), p.plan_id);
  expect(ok).toBeGreaterThan(0);
  await page.clock.runFor(1000);
  expect(await kinds(page)).toEqual(["simulated"]);
  const h = await page.evaluate(() => window.__blankslateMock!.backend.readHistory(""));
  expect(h.records).toHaveLength(2);
});

test("a refused authorisation ends the batch at once with not_authorised", async ({ page }) => {
  await open(page, "batch-auth-refused");
  const p = await plan(page, ["/dev/disk/by-id/mock-sdb"]);
  expect(await startKind(page, p.plan_id, "1")).toBe("ok");
  await page.clock.runFor(1000);
  const k = await kinds(page);
  expect(k).toEqual(["notice", "finished", "ended"]);
  expect((await events(page)).at(-1)).toMatchObject({ event: "ended", broke: "not_authorised" });
});

test("cancelling in the grace period ends the batch before any write, and a stale batch id is ignored", async ({ page }) => {
  await open(page, "batch-two-sticks");
  const p = await plan(page, ["/dev/disk/by-id/mock-sdb", "/dev/disk/by-id/mock-mmcblk0"]);
  const batch = await page.evaluate(async (id) => window.__blankslateMock!.backend.startBatch(id, "2", [], false), p.plan_id);
  await page.clock.runFor(500);
  await page.evaluate((b) => window.__blankslateMock!.backend.cancelAll(b + 1), batch);
  await page.clock.runFor(500);
  expect(await kinds(page)).not.toContain("grace_cancelled");
  await page.evaluate((b) => window.__blankslateMock!.backend.cancelAll(b), batch);
  await page.clock.runFor(1000);
  const ev = await events(page);
  expect(ev.map((e) => e.event)).toContain("grace_cancelled");
  expect(ev.filter((e) => e.event === "finished").every((e) => e.event === "finished" && e.outcome === "cancelled" && e.bytes_written === 0)).toBe(true);
  expect(ev.at(-1)).toMatchObject({ event: "ended", broke: null });
});

test("one job can be cancelled mid-wipe while the other completes", async ({ page }) => {
  await open(page, "batch-two-sticks");
  const p = await plan(page, ["/dev/disk/by-id/mock-sdb", "/dev/disk/by-id/mock-mmcblk0"]);
  const batch = await page.evaluate(async (id) => window.__blankslateMock!.backend.startBatch(id, "2", [], false), p.plan_id);
  await page.clock.runFor(4000);
  await page.evaluate((b) => window.__blankslateMock!.backend.cancelJob(b, 1), batch);
  await page.clock.runFor(60_000);
  const ev = await events(page);
  const by = (id: number) => ev.find((e) => e.event === "finished" && e.job_id === id);
  expect(by(1)).toMatchObject({ outcome: "cancelled" });
  expect(by(2)).toMatchObject({ outcome: "completed_bad_ranges" });
  expect(ev.some((e) => e.event === "job_cancel_requested" && e.job_id === 1)).toBe(true);
});

test("settings round trip through the mock", async ({ page }) => {
  await open(page, "batch-two-sticks");
  const first = await page.evaluate(() => window.__blankslateMock!.backend.getSettings());
  expect(first.notice).toBeNull();
  expect(first.settings).toMatchObject({ theme: "system", method: "zero", reduce_motion: false });
  await page.evaluate(() => window.__blankslateMock!.backend.setSettings({ theme: "dark", method: "quick", verify: "none", reduce_motion: true }));
  const back = await page.evaluate(() => window.__blankslateMock!.backend.getSettings());
  expect(back.settings).toEqual({ theme: "dark", method: "quick", verify: "none", reduce_motion: true });
});
