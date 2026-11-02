import { cubicOut } from "svelte/easing";
import type { TransitionConfig } from "svelte/transition";
import { settings } from "../state/settings.svelte";

/** JS-driven transitions and springs must consult this: they do not read the CSS --dur-* tokens. True when the Reduce motion setting or the system says so. */
export function prefersReducedMotion(): boolean {
  return settings.value.reduce_motion || window.matchMedia("(prefers-reduced-motion: reduce)").matches;
}

/** `ms`, or 0 under reduce motion. Read when a transition starts, so a changed setting applies at once. */
export function motionMs(ms: number): number {
  return prefersReducedMotion() ? 0 : ms;
}

/** A card slides up and fades in on plug (PRD 9.2). */
export function cardIn(_node: Element, { enabled = true }: { enabled?: boolean } = {}): TransitionConfig {
  return {
    duration: enabled ? motionMs(260) : 0,
    easing: cubicOut,
    css: (t) => `opacity: ${t}; transform: translateY(${(1 - t) * 12}px) scale(${0.97 + 0.03 * t});`,
  };
}

/** A card fades out on unplug. It keeps its grid cell until it is gone; the others then glide into place. */
export function cardOut(_node: Element, { enabled = true }: { enabled?: boolean } = {}): TransitionConfig {
  return {
    duration: enabled ? motionMs(180) : 0,
    easing: cubicOut,
    css: (t) => `opacity: ${t};`,
  };
}

/** Parameters for `animate:flip`, as a function so reduce motion is read when the reflow happens. */
export function reflowParams(): { duration: number } {
  return { duration: motionMs(220) };
}
