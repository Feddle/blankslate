import type { Backend } from "../ipc/backend";
import type { Method, Settings, Theme, Verify } from "../ipc/bindings";

/** Every field present: the core fills in the defaults before they reach the window. */
export interface Resolved {
  theme: Theme;
  method: Method;
  /** `null`: the method's own default. */
  verify: Verify | null;
  reduce_motion: boolean;
}

/** Shown only until the core's settings arrive, or when they cannot be read. The values the core uses are its own (settings.rs); none are decided here. */
const unloaded: Resolved = { theme: "system", method: "zero", verify: null, reduce_motion: false };

/** The core always sends every field; one missing is a broken answer, not something to fill in. */
function resolve(s: Settings): Resolved {
  if (s.theme === undefined || s.method === undefined || s.verify === undefined || s.reduce_motion === undefined) {
    throw new Error("the core's answer is missing a setting");
  }
  return { theme: s.theme, method: s.method, verify: s.verify, reduce_motion: s.reduce_motion };
}

export const settings = $state<{ value: Resolved }>({ value: { ...unloaded } });

// Set by `loadSettings` when the file was damaged; `takeNotice` hands it out once.
let pendingNotice: string | null = null;

/** Mirrors the settings onto <html>. System has no `data-theme`, so the media query in tokens.css decides, live. */
export function applySettings(root: HTMLElement = document.documentElement) {
  const { theme, reduce_motion } = settings.value;
  if (theme === "system") root.removeAttribute("data-theme");
  else root.setAttribute("data-theme", theme);
  if (reduce_motion) root.setAttribute("data-reduce-motion", "true");
  else root.removeAttribute("data-reduce-motion");
}

/** Loads and applies the stored settings. Never rejects: a failed read leaves the defaults and a notice. */
export async function loadSettings(backend: Backend) {
  try {
    const loaded = await backend.getSettings();
    settings.value = resolve(loaded.settings);
    saved = settings.value;
    pendingNotice = loaded.notice;
  } catch (e) {
    settings.value = { ...unloaded };
    saved = null;
    pendingNotice = `Settings could not be read (${e instanceof Error ? e.message : String(e)}); defaults are in use.`;
  }
  applySettings();
}

/** The corrupt-file notice, once. */
export function takeNotice(): string | null {
  const n = pendingNotice;
  pendingNotice = null;
  return n;
}

// The last value the backend confirmed, and the tail of the save queue. Saves run one at a time, in call order,
// so two quick changes cannot write the file out of order.
let saved: Resolved | null = null;
let queue: Promise<void> = Promise.resolve();

/**
 * Applies a change at once and saves it. On a failed save only this change's fields go back (and only if nothing
 * newer has changed them since); a later change is kept. The error is thrown.
 */
export function saveSettings(backend: Backend, patch: Partial<Resolved>): Promise<void> {
  settings.value = { ...settings.value, ...patch };
  applySettings();
  const keys = Object.keys(patch) as (keyof Resolved)[];
  const run = async () => {
    // Built from the last confirmed value, so an earlier failed change is not written along with this one.
    const base = saved ?? settings.value;
    const body: Resolved = { ...base, ...patch };
    try {
      await backend.setSettings(body);
      saved = body;
    } catch (e) {
      const back: Record<string, unknown> = {};
      for (const k of keys) if (settings.value[k] === patch[k]) back[k] = base[k];
      settings.value = { ...settings.value, ...back };
      applySettings();
      throw e;
    }
  };
  const result = queue.then(run);
  queue = result.catch(() => {});
  return result;
}
