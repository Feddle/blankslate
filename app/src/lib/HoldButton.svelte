<script lang="ts">
  import { onDestroy } from "svelte";
  import { prefersReducedMotion } from "./motion";

  let {
    label,
    disabled = false,
    onhold,
    holdMs = 1500,
    describedBy,
  }: { label: string; disabled?: boolean; onhold: () => void; holdMs?: number; describedBy?: string } = $props();

  const STEPS = 6;
  let holding = $state(false);
  let step = $state(0);
  let stepped = $state(false);
  let done: ReturnType<typeof setTimeout> | undefined;
  let ticker: ReturnType<typeof setInterval> | undefined;

  function stop() {
    clearTimeout(done);
    clearInterval(ticker);
    holding = false;
    step = 0;
  }

  function begin() {
    if (disabled || holding) return;
    stepped = prefersReducedMotion();
    holding = true;
    if (stepped) ticker = setInterval(() => (step = Math.min(STEPS, step + 1)), holdMs / STEPS);
    done = setTimeout(() => {
      stop();
      onhold();
    }, holdMs);
  }

  $effect(() => {
    if (disabled) stop();
  });
  onDestroy(stop);

  const isKey = (e: KeyboardEvent) => e.key === " " || e.key === "Enter";
  const fill = $derived(stepped ? `transform: scaleX(${step / STEPS});` : holding ? `transform: scaleX(1); transition: transform ${holdMs}ms linear;` : "transform: scaleX(0);");
</script>

<button
  type="button"
  class="relative overflow-hidden rounded-md bg-destructive px-5 py-3 text-base font-semibold text-on-destructive select-none disabled:opacity-50"
  {disabled}
  aria-describedby={describedBy}
  data-holding={holding}
  data-hold-button
  onpointerdown={(e) => e.button === 0 && begin()}
  onpointerup={stop}
  onpointerleave={stop}
  onpointercancel={stop}
  onkeydown={(e) => {
    if (!isKey(e)) return;
    e.preventDefault();
    if (!e.repeat) begin();
  }}
  onkeyup={(e) => isKey(e) && stop()}
  onblur={stop}
  oncontextmenu={(e) => e.preventDefault()}
>
  <span class="absolute inset-0 origin-left bg-black/30" style={fill} aria-hidden="true" data-testid="hold-fill"></span>
  <span class="relative">{label}</span>
</button>
