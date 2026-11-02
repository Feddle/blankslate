<script lang="ts">
  import { selection } from "../state/selection.svelte";

  let { onerase }: { onerase: () => void } = $props();
</script>

{#if selection.size > 0}
  <div class="sticky bottom-4 flex items-center justify-between gap-3 rounded-lg border border-border bg-surface px-4 py-3 shadow-card" role="region" aria-label="Selection">
    <p class="text-sm">{selection.size} selected</p>
    <div class="flex gap-2">
      <button type="button" class="rounded-sm border border-border-strong px-3 py-2 text-sm" onclick={() => selection.clear()}>Clear</button>
      <button type="button" class="rounded-sm bg-destructive px-4 py-2 text-sm font-semibold text-on-destructive" onclick={onerase}>
        Erase {selection.size} {selection.size === 1 ? "device" : "devices"}
      </button>
    </div>
  </div>
{/if}
