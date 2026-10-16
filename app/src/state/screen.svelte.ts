// Router-less screen state. Only Devices exists in M0; Erase, Progress, History and Settings join it later.
export type Screen = "devices";

export const screen = $state<{ current: Screen }>({ current: "devices" });
