import { expect, test, type Page } from "@playwright/test";
import type { DeviceList, DevicesChanged } from "../src/ipc/bindings";
import { builtInSd, entry, list, sandisk, systemDisk } from "../src/ipc/scenarioKit";

const ok = (l: DeviceList): DevicesChanged => ({ status: "ok", list: l });

async function push(page: Page, update: DevicesChanged) {
  await page.evaluate((u) => window.__blankslateMock?.push(u), update);
}

async function noHorizontalOverflow(page: Page) {
  const overflow = await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth);
  expect(overflow).toBeLessThanOrEqual(0);
}

test.describe("hotplug on the mock backend", () => {
  test.use({ reducedMotion: "reduce" });

  test("a stick plugged in and out updates the screen without a reload", async ({ page }) => {
    await page.goto("/?scenario=empty");
    await expect(page.getByText("Plug in a USB stick or SD card")).toBeVisible();
    await page.evaluate(() => ((window as unknown as Record<string, unknown>)["marker"] = "same page"));

    await push(page, ok(list([entry(sandisk)])));
    await expect(page.getByRole("article")).toHaveCount(1);
    await expect(page.getByText("Plug in a USB stick or SD card")).toHaveCount(0);

    await push(page, ok(list([entry(sandisk), entry(builtInSd)])));
    await expect(page.getByRole("article")).toHaveCount(2);

    await push(page, ok(list([])));
    await expect(page.getByRole("article")).toHaveCount(0);
    await expect(page.getByText("Plug in a USB stick or SD card")).toBeVisible();
    expect(await page.evaluate(() => (window as unknown as Record<string, unknown>)["marker"])).toBe("same page");
  });

  test("two identical sticks with no serial are two cards, and one can leave", async ({ page }) => {
    await page.goto("/?scenario=empty");
    await push(page, ok(list([entry({ ...sandisk, id: "sdb" }), entry({ ...sandisk, id: "sdc" })])));
    await expect(page.getByRole("article")).toHaveCount(2);
    await push(page, ok(list([entry({ ...sandisk, id: "sdc" })])));
    await expect(page.getByRole("article")).toHaveCount(1);
  });

  test("a failed refresh keeps the list and says it may be out of date, until the next good update", async ({ page }) => {
    await page.goto("/?scenario=one-stick");
    await expect(page.getByRole("article")).toHaveCount(1);
    await push(page, { status: "error", message: "mountinfo unreadable" });
    await expect(page.getByRole("status").filter({ hasText: "may be out of date" })).toContainText("mountinfo unreadable");
    await expect(page.getByRole("article")).toHaveCount(1);
    await push(page, ok(list([entry(sandisk), entry(builtInSd)])));
    await expect(page.getByText("may be out of date")).toHaveCount(0);
    await expect(page.getByRole("article")).toHaveCount(2);
  });

  test("when live updates could not start, the screen says so", async ({ page }) => {
    await page.goto("/?scenario=updates-unavailable");
    await expect(page.getByRole("article")).toHaveCount(1);
    await expect(page.getByRole("status").filter({ hasText: "will not update" })).toContainText("hotplug monitor");
  });

  test("a protected device appearing and leaving while its group is collapsed is counted, not shown", async ({ page }) => {
    await page.goto("/?scenario=empty");
    const protectedSd = entry(systemDisk, { verdict: "protected", reason: { reason: "system_disk", mounts: ["/"] } });
    await push(page, ok(list([protectedSd])));
    await expect(page.getByRole("button", { name: "Protected (1)" })).toBeVisible();
    await expect(page.getByRole("article")).toHaveCount(0);
    await push(page, ok(list([])));
    await expect(page.getByRole("button", { name: /^Protected/ })).toHaveCount(0);
  });
});

test.describe("reader slots", () => {
  test("an empty slot is a slot, not a device; the empty state stays; it is not counted as Protected", async ({ page }) => {
    await page.goto("/?scenario=reader-slot");
    const slot = page.getByRole("group", { name: "Empty card reader slot: Generic Card Reader" });
    await expect(slot).toBeVisible();
    await expect(slot).toContainText("No card inserted");
    await expect(page.getByRole("article")).toHaveCount(0);
    await expect(page.getByText("Plug in a USB stick or SD card")).toBeVisible();
    await expect(page.getByRole("button", { name: /^Protected/ })).toHaveCount(0);
    await expect(slot.getByRole("button")).toHaveCount(0);
  });

  test("a card inserted into the slot's reader appears as a card beside the slot", async ({ page }) => {
    await page.goto("/?scenario=reader-slot");
    await push(page, ok(list([entry(builtInSd)], [{ label: "Generic Card Reader", transport: { kind: "sd_mmc" }, platform: { kernel_name: "sdd", major_minor: "8:48" } }])));
    await expect(page.getByRole("article")).toHaveCount(1);
    await expect(page.getByRole("group", { name: /Empty card reader slot/ })).toBeVisible();
    await expect(page.getByText("Plug in a USB stick or SD card")).toHaveCount(0);
  });
});

test.describe("cards", () => {
  test.use({ viewport: { width: 720, height: 480 } });

  test("mount points are informational text and do not change the badge", async ({ page }) => {
    await page.goto("/?scenario=mixed");
    const card = page.getByRole("article", { name: /Built-in reader SD/ });
    await expect(card).toContainText("Mounted at /media/ana/CAMERA");
    await expect(card).toContainText("Removable");
    await expect(card.getByRole("button")).toHaveCount(0);
  });

  test("a protected badge discloses the core's reason and the fix, by mouse and keyboard", async ({ page }) => {
    await page.goto("/?scenario=read-only");
    const badge = page.getByRole("button", { name: "Protected: Write-protected" });
    await expect(badge).toHaveAttribute("aria-expanded", "false");
    await expect(page.getByText("slide it to unlocked")).toBeHidden();
    await badge.click();
    await expect(badge).toHaveAttribute("aria-expanded", "true");
    await expect(page.getByText("slide it to unlocked")).toBeVisible();
    await badge.press("Space");
    await expect(badge).toHaveAttribute("aria-expanded", "false");
    await badge.press("Enter");
    await expect(badge).toHaveAttribute("aria-expanded", "true");
  });

  test("the system disk explains that nothing needs fixing", async ({ page }) => {
    await page.goto("/?scenario=mixed");
    await page.getByRole("button", { name: "Protected (1)" }).click();
    await page.getByRole("button", { name: "Protected: System disk" }).click();
    await expect(page.getByText("never erases it")).toBeVisible();
  });
});

test.describe("motion", () => {
  async function recordAnimations(page: Page) {
    await page.addInitScript(() => {
      const w = window as unknown as { __durations: number[] };
      w.__durations = [];
      const original = Element.prototype.animate;
      Element.prototype.animate = function (keyframes, options) {
        const duration = typeof options === "number" ? options : Number(options?.duration ?? 0);
        w.__durations.push(duration);
        return original.call(this, keyframes, options);
      };
    });
  }
  const durations = (page: Page) => page.evaluate(() => (window as unknown as { __durations: number[] }).__durations);

  test.describe("motion enabled", () => {
    test.use({ reducedMotion: "no-preference" });

    test("a plugged-in card animates in, an unplugged one animates out and is then gone, with no overflow", async ({ page }) => {
      await recordAnimations(page);
      await page.goto("/?scenario=empty");
      await push(page, ok(list([entry(sandisk), entry(builtInSd)])));
      await expect(page.getByRole("article")).toHaveCount(2);
      await noHorizontalOverflow(page);
      await expect.poll(async () => (await durations(page)).filter((d) => d > 0).length).toBeGreaterThan(0);

      await push(page, ok(list([entry(builtInSd)])));
      // The leaving card is still there for its outro, then removed.
      await expect(page.getByRole("article")).toHaveCount(1);
      await noHorizontalOverflow(page);
      await expect(page.getByRole("article", { name: /Built-in reader/ })).toBeVisible();
    });
  });

  test.describe("collapsed Protected group", () => {
    test.use({ reducedMotion: "no-preference" });

    test("cards entering and leaving a collapsed group run no transition", async ({ page }) => {
      await recordAnimations(page);
      await page.goto("/?scenario=empty");
      const protectedSd = entry(systemDisk, { verdict: "protected", reason: { reason: "system_disk", mounts: ["/"] } });
      await push(page, ok(list([protectedSd])));
      await expect(page.getByRole("button", { name: "Protected (1)" })).toBeVisible();
      await push(page, ok(list([entry(systemDisk, { verdict: "protected", reason: { reason: "system_disk", mounts: ["/"] } }), entry({ ...systemDisk, id: "vdb" }, { verdict: "protected", reason: { reason: "system_disk", mounts: ["/"] } })])));
      await expect(page.getByRole("button", { name: "Protected (2)" })).toBeVisible();
      await push(page, ok(list([])));
      await expect(page.getByRole("button", { name: /^Protected/ })).toHaveCount(0);
      expect((await durations(page)).filter((d) => d > 0)).toEqual([]);
    });
  });

  test.describe("reduce motion", () => {
    test.use({ reducedMotion: "reduce" });

    test("JS-driven transitions have no duration", async ({ page }) => {
      await recordAnimations(page);
      await page.goto("/?scenario=empty");
      await push(page, ok(list([entry(sandisk)])));
      await expect(page.getByRole("article")).toHaveCount(1);
      await push(page, ok(list([])));
      await expect(page.getByRole("article")).toHaveCount(0);
      expect((await durations(page)).filter((d) => d > 0)).toEqual([]);
    });
  });
});

// Stands in for the Tauri runtime: records calls, keeps the event callback, answers like the real plugin.
interface StubOptions {
  list?: DeviceList;
  listError?: string;
}

async function installTauriStub(page: Page, options: StubOptions) {
  await page.addInitScript((opts) => {
    interface Stub {
      calls: string[];
      listenedEvent?: string;
      handlerId?: number;
      unregistered: [string, number][];
      fire(payload: unknown): void;
    }
    const callbacks = new Map<number, (event: unknown) => void>();
    let nextId = 1;
    const stub: Stub = {
      calls: [],
      unregistered: [],
      fire(payload) {
        const handler = stub.handlerId === undefined ? undefined : callbacks.get(stub.handlerId);
        if (!handler) throw new Error("nothing is listening");
        handler({ event: stub.listenedEvent, id: 77, payload });
      },
    };
    const w = window as unknown as Record<string, unknown>;
    w["__stub"] = stub;
    w["__TAURI_EVENT_PLUGIN_INTERNALS__"] = {
      unregisterListener: (event: string, id: number) => stub.unregistered.push([event, id]),
    };
    w["__TAURI_INTERNALS__"] = {
      transformCallback: (callback: (event: unknown) => void) => {
        const id = nextId++;
        callbacks.set(id, callback);
        return id;
      },
      invoke: async (cmd: string, args: { event?: string; handler?: number }) => {
        stub.calls.push(cmd);
        if (cmd === "list_devices") {
          // The Rust side rejects with the Err(String) itself, not with an Error.
          if (opts.listError !== undefined) throw opts.listError;
          return opts.list;
        }
        // main.ts reads the settings before the first paint.
        if (cmd === "get_settings") return { settings: {}, notice: null };
        if (cmd === "plugin:event|listen") {
          // The window also listens to `batch_event` (the Erase sheet's simulated result); this stub fires devices only.
          if (args.event === "devices_changed") {
            stub.listenedEvent = args.event;
            stub.handlerId = args.handler;
          }
          return 77;
        }
        if (cmd === "plugin:event|unlisten") return undefined;
        // Timing is off (no BLANKSLATE_TIMING): the window asks once and then stops (bs-fuf3).
        if (cmd === "timing_mark") return false;
        throw new Error(`unexpected command ${cmd}`);
      },
    };
  }, options);
}

const fire = (page: Page, update: DevicesChanged) => page.evaluate((u) => (window as unknown as { __stub: { fire(p: unknown): void } }).__stub.fire(u), update);

test.describe("tauriBackend", () => {
  test.use({ reducedMotion: "reduce" });

  test("lists through list_devices, listens to devices_changed, and updates without a reload", async ({ page }) => {
    await installTauriStub(page, { list: list([entry(sandisk)]) });
    await page.goto("/?scenario=mixed");
    await expect(page.getByTestId("mock-banner")).toHaveCount(0);
    await expect(page.getByRole("article")).toHaveCount(1);
    const stub = () => page.evaluate(() => (window as unknown as { __stub: { calls: string[]; listenedEvent: string } }).__stub);
    expect((await stub()).listenedEvent).toBe("devices_changed");
    expect((await stub()).calls.sort()).toEqual(["get_settings", "list_devices", "plugin:event|listen", "plugin:event|listen", "timing_mark"]);

    await fire(page, ok(list([entry(sandisk), entry(builtInSd)])));
    await expect(page.getByRole("article")).toHaveCount(2);
    await fire(page, { status: "error", message: "boom" });
    await expect(page.getByText("may be out of date")).toBeVisible();
    await expect(page.getByRole("article")).toHaveCount(2);
  });

  test("the string a failing command rejects with becomes the error notice", async ({ page }) => {
    await installTauriStub(page, { listError: "I/O error: /proc/self/mountinfo: denied" });
    await page.goto("/");
    await expect(page.getByRole("alert")).toContainText("Couldn't read devices");
    await expect(page.getByRole("alert")).toContainText("mountinfo: denied");
    await expect(page.getByRole("article")).toHaveCount(0);
    await expect(page.getByText("Plug in a USB stick or SD card")).toHaveCount(0);
  });
});
