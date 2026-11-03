<script lang="ts">
  import { cubicOut } from "svelte/easing";
  import { Tween } from "svelte/motion";
  import { motionMs } from "./motion";

  /** `fraction` is 0..1. The ring eases to it, or jumps under reduce motion. `glow` is the completion flash. */
  let { fraction, glow = false, size = 72, label }: { fraction: number; glow?: boolean; size?: number; label: string } = $props();

  const shown = new Tween(0, { easing: cubicOut });
  $effect(() => {
    shown.set(Math.min(1, Math.max(0, fraction)), { duration: motionMs(250) });
  });

  const R = 15.9155; // circumference 100
  const percent = $derived(Math.round(Math.min(1, Math.max(0, fraction)) * 100));
</script>

<div class="progress-ring relative shrink-0" class:glow style={`width:${size}px;height:${size}px`} role="progressbar" aria-label={label} aria-valuemin="0" aria-valuemax="100" aria-valuenow={percent}>
  <svg viewBox="0 0 36 36" width={size} height={size} aria-hidden="true">
    <circle cx="18" cy="18" r={R} fill="none" stroke="var(--border)" stroke-width="3" />
    <circle
      cx="18"
      cy="18"
      r={R}
      fill="none"
      stroke="var(--accent)"
      stroke-width="3"
      stroke-linecap="round"
      stroke-dasharray={`${shown.current * 100} 100`}
      transform="rotate(-90 18 18)"
    />
  </svg>
  <span class="absolute inset-0 flex items-center justify-center text-sm font-semibold" data-testid="ring-percent">{percent}%</span>
</div>

<style>
  .glow {
    animation: glow var(--dur-slow) var(--ease) 2;
    border-radius: 9999px;
  }
  @keyframes glow {
    50% {
      box-shadow: 0 0 0 6px color-mix(in srgb, var(--accent) 35%, transparent);
    }
  }
  /* No glow under reduce motion (the setting, or the system's). */
  :global([data-reduce-motion="true"]) .glow {
    animation: none;
  }
  @media (prefers-reduced-motion: reduce) {
    .glow {
      animation: none;
    }
  }
</style>
