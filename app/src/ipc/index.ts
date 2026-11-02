import type { Backend } from "./backend";
import { mockBackend } from "./mockBackend";
import { tauriBackend } from "./tauriBackend";

/**
 * The real backend inside the Tauri window; the mock everywhere else (Vite dev server, Playwright). `?scenario=`
 * only selects a mock scenario and is ignored when the Tauri internals are present.
 */
let backend: Backend | undefined;

/** One per page: main.ts loads the settings through it, and the app uses the same mock state. */
export function getBackend(): Backend {
  backend ??= "__TAURI_INTERNALS__" in window ? tauriBackend : mockBackend(new URLSearchParams(window.location.search).get("scenario"));
  return backend;
}
