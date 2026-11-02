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

const defaults: Resolved = { theme: "system", method: "zero", verify: null, reduce_motion: false };

function resolve(s: Settings): Resolved {
  return {
    theme: s.theme ?? defaults.theme,
    method: s.method ?? defaults.method,
    verify: s.verify ?? defaults.verify,
    reduce_motion: s.reduce_motion ?? defaults.reduce_motion,
  };
}

export const settings = $state<{ value: Resolved }>({ value: { ...defaults } });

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
    pendingNotice = loaded.notice;
  } catch (e) {
    settings.value = { ...defaults };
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

/** Applies a change at once and saves it; on a failed save the previous value comes back and the error is thrown. */
export async function saveSettings(backend: Backend, patch: Partial<Resolved>) {
  const previous = settings.value;
  const next = { ...previous, ...patch };
  settings.value = next;
  applySettings();
  try {
    await backend.setSettings(next);
  } catch (e) {
    settings.value = previous;
    applySettings();
    throw e;
  }
}
