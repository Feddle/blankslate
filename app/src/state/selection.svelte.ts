import { SvelteMap } from "svelte/reactivity";
import type { DeviceEntry, DeviceList } from "../ipc/bindings";
import { deviceKey } from "../lib/display";
import { batch } from "./batch.svelte";

/**
 * Whether a card gets a selection control. This renders the core's verdict (invariant 3): a wipeable device, or one
 * that is blocked only until the over-512 GB acknowledgement the sheet collects. `plan_batch` decides again.
 */
export function isSelectable(entry: DeviceEntry): boolean {
  const v = entry.verdict;
  if (v.verdict === "wipeable") return true;
  return v.verdict === "blocked" && v.blocks.length > 0 && v.blocks.every((b) => b.block === "large_needs_ack");
}

interface Picked {
  tag: string;
  /** What `plan_batch` takes: the by-id path, else the sysfs path. */
  byId: string;
  /** The fingerprint as it was when the user ticked the card. */
  fingerprint: string;
}

const fingerprintOf = (entry: DeviceEntry) => JSON.stringify(entry.device.fingerprint);

/** The devices the user ticked, keyed by sysfs path. Nothing starts selected and there is no select-all. */
class Selection {
  #picked = new SvelteMap<string, Picked>();

  get size(): number {
    return this.#picked.size;
  }

  has(entry: DeviceEntry): boolean {
    return this.#picked.has(deviceKey(entry));
  }

  toggle(entry: DeviceEntry): void {
    const key = deviceKey(entry);
    if (this.#picked.has(key)) {
      this.#picked.delete(key);
      return;
    }
    // While a batch runs nothing new is selectable (the card says why).
    if (!isSelectable(entry) || batch.active) return;
    this.#picked.set(key, {
      tag: entry.device.display_tag,
      byId: entry.device.fingerprint.by_id ?? entry.device.fingerprint.sysfs_path,
      fingerprint: fingerprintOf(entry),
    });
  }

  get byIds(): string[] {
    return [...this.#picked.values()].map((p) => p.byId);
  }

  get tags(): string[] {
    return [...this.#picked.values()].map((p) => p.tag);
  }

  /** Changes whenever the set or one device's fingerprint changes; the sheet re-plans and clears its answer on it. */
  get signature(): string {
    return [...this.#picked.entries()].map(([k, p]) => `${k}=${p.fingerprint}`).join("|");
  }

  clear(): void {
    this.#picked.clear();
  }

  /** Drops the device `plan_batch` named (by its by-id) as no longer connected or wipeable; true if it was selected. */
  dropById(byId: string): string | null {
    for (const [key, picked] of this.#picked) {
      if (picked.byId === byId) {
        this.#picked.delete(key);
        return picked.tag;
      }
    }
    return null;
  }

  /** Drops what left or changed since it was ticked, and says so (one line per device). */
  reconcile(list: DeviceList): string[] {
    const notes: string[] = [];
    for (const [key, picked] of this.#picked) {
      const now = list.entries.find((e) => deviceKey(e) === key);
      if (now === undefined) {
        this.#picked.delete(key);
        notes.push(`${picked.tag} was unplugged and removed from the selection.`);
      } else if (fingerprintOf(now) !== picked.fingerprint || !isSelectable(now)) {
        this.#picked.delete(key);
        notes.push(`${picked.tag} changed and was removed from the selection. Select it again to confirm it.`);
      }
    }
    return notes;
  }
}

export const selection = new Selection();
