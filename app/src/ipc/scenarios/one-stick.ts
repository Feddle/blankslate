import type { Scenario } from "../mockBackend";
import { entry, list, sandisk } from "../scenarioKit";

export default { list: list([entry(sandisk)]) } satisfies Scenario;
