import type { Scenario } from "../mockBackend";
import { batchScript, list } from "../scenarioKit";

// The settings file was damaged: the defaults are in use and the core says so once.
export default {
  list: list([]),
  batch: batchScript({ settingsNotice: "settings.json is not valid JSON (line 1); the defaults are in use. It is replaced on your next change." }),
} satisfies Scenario;
