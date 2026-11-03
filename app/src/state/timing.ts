// The opt-in timing log (BLANKSLATE_TIMING=1, bs-fuf3): reports when the first list and each card were painted. The
// core stamps the arrival and writes the line; this module only decides which events there are. With timing off the
// first call is answered `false` and nothing more is measured or sent.

import type { Backend } from "../ipc/backend";
import type { TimingKind } from "../ipc/bindings";

/** The kernel name of a card: the last segment of its sysfs path (`/sys/devices/.../block/sdb` gives `sdb`). */
export function kernelName(key: string): string {
  return key.split("/").filter(Boolean).pop() ?? key;
}

/** The events one change of the rendered card set makes. `previous` is null before the first list. Pure. */
export function diffCards(previous: ReadonlySet<string> | null, keys: readonly string[]): { kind: TimingKind; name: string | null; count: number | null }[] {
  if (previous === null) return [{ kind: "list_drawn", name: null, count: keys.length }];
  const now = new Set(keys);
  return [
    ...keys.filter((k) => !previous.has(k)).map((k) => ({ kind: "card_drawn" as const, name: kernelName(k), count: null })),
    ...[...previous].filter((k) => !now.has(k)).map((k) => ({ kind: "card_removed" as const, name: kernelName(k), count: null })),
  ];
}

export function createTiming(backend: Backend, frame: (cb: () => void) => void = (cb) => requestAnimationFrame(cb)) {
  let previous: Set<string> | null = null;
  let off = false;
  // The first answer decides; later marks wait for it, so with timing off exactly one call is made.
  let gate: Promise<boolean> | null = null;

  async function send(e: { kind: TimingKind; name: string | null; count: number | null }) {
    if (off) return;
    try {
      if (gate === null) {
        gate = backend.timingMark(e.kind, e.name, e.count);
        off = !(await gate);
        return;
      }
      if (!(await gate)) return;
      await backend.timingMark(e.kind, e.name, e.count);
    } catch {
      off = true;
    }
  }

  return {
    /**
     * Call when the rendered card set changed (keys in the order shown). The diff is taken now; the stamp is taken
     * at the first painted frame after it, the second `requestAnimationFrame`. The card's own 260 ms intro and 180 ms
     * outro run after that, so the figure is a lower bound by up to that much (none with reduce motion).
     * `visible` is false while the Devices grid is not on screen (History, Settings): the set is still tracked, so a
     * change made meanwhile is never reported later as if it had just happened, but nothing is stamped for it.
     */
    observe(keys: readonly string[], visible = true) {
      if (off) return;
      const events = diffCards(previous, keys);
      previous = new Set(keys);
      if (!visible || events.length === 0) return;
      frame(() => frame(() => events.forEach((e) => void send(e))));
    },
  };
}
