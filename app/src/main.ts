import { mount } from "svelte";
import "./app.css";
import App from "./App.svelte";
import { getBackend } from "./ipc";
import { loadSettings } from "./state/settings.svelte";

const target = document.getElementById("app");
if (!target) throw new Error("missing #app");

// Settings first, so the theme and reduced motion are on <html> before anything is painted.
await loadSettings(getBackend());

export default mount(App, { target });
