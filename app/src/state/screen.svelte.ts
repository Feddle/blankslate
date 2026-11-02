// Router-less screen state. Erase and Progress join these later.
export type Screen = "devices" | "history" | "settings";

export const screens: { id: Screen; label: string }[] = [
  { id: "devices", label: "Devices" },
  { id: "history", label: "History" },
  { id: "settings", label: "Settings" },
];

export const screen = $state<{ current: Screen }>({ current: "devices" });
