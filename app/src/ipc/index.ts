import type { Backend } from "./backend";
import { mockBackend } from "./mockBackend";
import { tauriBackend } from "./tauriBackend";

/**
 * The real backend inside the Tauri window; the mock everywhere else (Vite dev server, Playwright). `?scenario=`
 * only selects a mock scenario and is ignored when the Tauri internals are present.
 */
export function getBackend(): Backend {
  if ("__TAURI_INTERNALS__" in window) return tauriBackend;
  return mockBackend(new URLSearchParams(window.location.search).get("scenario"));
}
