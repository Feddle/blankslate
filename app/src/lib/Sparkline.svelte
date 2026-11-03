<script lang="ts">
  import { SPARK_WINDOW_MS, type Sample } from "../state/batch.svelte";

  /** The speed over the last 30 s, at most 120 points. Decoration: the numbers are written beside it. */
  let { samples, width = 120, height = 28 }: { samples: Sample[]; width?: number; height?: number } = $props();

  const points = $derived.by(() => {
    const last = samples[samples.length - 1];
    if (last === undefined) return "";
    const max = Math.max(...samples.map((s) => s.bps), 1);
    const t0 = last.t - SPARK_WINDOW_MS;
    return samples.map((s) => `${(((s.t - t0) / SPARK_WINDOW_MS) * width).toFixed(1)},${(height - 2 - (s.bps / max) * (height - 4)).toFixed(1)}`).join(" ");
  });
</script>

<svg viewBox={`0 0 ${width} ${height}`} {width} {height} aria-hidden="true" data-testid="sparkline" data-points={samples.length}>
  <polyline {points} fill="none" stroke="var(--accent)" stroke-width="1.5" stroke-linejoin="round" />
</svg>
