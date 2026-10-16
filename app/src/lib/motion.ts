/** JS-driven transitions and springs (U2) must consult this: they do not read the CSS --dur-* tokens. */
export function prefersReducedMotion(): boolean {
  return window.matchMedia("(prefers-reduced-motion: reduce)").matches;
}
