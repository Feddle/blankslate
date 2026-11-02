import { readdirSync, readFileSync, statSync } from "node:fs";
import { join, relative } from "node:path";
import { expect, test, type Page } from "@playwright/test";

// [foreground token, background token, minimum ratio]: 4.5 for text, 3 for focus rings, borders and icons.
const pairs: [string, string, number][] = [
  ["--text", "--bg", 4.5],
  ["--text", "--surface", 4.5],
  ["--muted", "--bg", 4.5],
  ["--muted", "--surface", 4.5],
  ["--on-accent", "--accent", 4.5],
  ["--ok-fg", "--ok-bg", 4.5],
  ["--warn-fg", "--warn-bg", 4.5],
  ["--grey-fg", "--grey-bg", 4.5],
  ["--on-destructive", "--destructive", 4.5],
  ["--destructive", "--surface", 4.5],
  ["--focus", "--bg", 3],
  ["--focus", "--surface", 3],
  ["--border-strong", "--bg", 3],
  ["--border-strong", "--surface", 3],
];
const tokens = [...new Set(pairs.flatMap(([f, b]) => [f, b]))];

type Mode = { name: string; scheme: "light" | "dark"; attribute: string | null };
const modes: Mode[] = [
  { name: "light (system)", scheme: "light", attribute: null },
  { name: "light (data-theme)", scheme: "dark", attribute: "light" },
  { name: "dark (system)", scheme: "dark", attribute: null },
  { name: "dark (data-theme)", scheme: "light", attribute: "dark" },
];

function luminance([r, g, b]: number[]): number {
  const lin = (c: number) => {
    const s = c / 255;
    return s <= 0.03928 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
  };
  return 0.2126 * lin(r as number) + 0.7152 * lin(g as number) + 0.0722 * lin(b as number);
}

export function ratio(a: number[], b: number[]): number {
  const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x) as [number, number];
  return (hi + 0.05) / (lo + 0.05);
}

/** Raw declared value and the colour the browser resolves for it, per token. */
async function resolve(page: Page, mode: Mode) {
  await page.emulateMedia({ colorScheme: mode.scheme });
  await page.goto("/?scenario=empty");
  if (mode.attribute) await page.evaluate((v) => document.documentElement.setAttribute("data-theme", v), mode.attribute);
  return page.evaluate((names) => {
    const out: Record<string, { raw: string; rgba: number[] | null }> = {};
    const probe = document.createElement("span");
    document.body.append(probe);
    for (const name of names) {
      probe.style.color = "";
      probe.style.color = `var(${name})`;
      const raw = getComputedStyle(document.documentElement).getPropertyValue(name).trim();
      const m = /^rgba?\(([^)]+)\)$/.exec(getComputedStyle(probe).color);
      out[name] = { raw, rgba: m ? (m[1] as string).split(/[ ,/]+/).map(Number) : null };
    }
    probe.remove();
    return out;
  }, tokens);
}

const resolved: Record<string, Awaited<ReturnType<typeof resolve>>> = {};

for (const mode of modes) {
  test(`every declared pair meets WCAG AA: ${mode.name}`, async ({ page }) => {
    const values = (resolved[mode.name] = await resolve(page, mode));
    for (const name of tokens) {
      const v = values[name] as { raw: string; rgba: number[] | null };
      expect(v.raw, `${name} must be an opaque hex colour (the minifier may shorten it)`).toMatch(/^#([0-9a-f]{3}|[0-9a-f]{6})$/i);
      expect(v.rgba, `${name} must resolve to a colour`).not.toBeNull();
      expect((v.rgba as number[]).length === 3 || (v.rgba as number[])[3] === 1, `${name} must be opaque`).toBe(true);
    }
    for (const [fg, bg, min] of pairs) {
      const r = ratio((values[fg] as { rgba: number[] }).rgba, (values[bg] as { rgba: number[] }).rgba);
      expect(r, `${fg} on ${bg} in ${mode.name}`).toBeGreaterThanOrEqual(min);
    }
  });
}

test("the two ways to get the dark theme agree, and the themes differ", async ({ page }) => {
  const system = await resolve(page, modes[2] as Mode);
  const attribute = await resolve(page, modes[3] as Mode);
  const light = await resolve(page, modes[0] as Mode);
  expect(attribute).toEqual(system);
  expect(light["--bg"]).not.toEqual(system["--bg"]);
  expect((await resolve(page, modes[1] as Mode))["--bg"]).toEqual(light["--bg"]);
});

test("the destructive colour is reserved for the erase action: only these files use it", () => {
  const root = join(process.cwd(), "src");
  // The tokens, their Tailwind aliases, and the components that are the erase action itself (PRD 9.2).
  const allowed = new Set(["styles/tokens.css", "app.css", "lib/SelectionBar.svelte", "lib/EraseSheet.svelte", "lib/HoldButton.svelte"]);
  const hits: string[] = [];
  const walk = (dir: string) => {
    for (const entry of readdirSync(dir)) {
      const path = join(dir, entry);
      if (statSync(path).isDirectory()) walk(path);
      else if (/\.(svelte|ts|css)$/.test(entry) && !allowed.has(relative(root, path)) && /destructive/i.test(readFileSync(path, "utf8"))) {
        hits.push(relative(root, path));
      }
    }
  };
  walk(root);
  expect(hits).toEqual([]);
});
