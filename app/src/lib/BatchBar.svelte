<script lang="ts">
  import { getContext } from "svelte";
  import type { Backend } from "../ipc/backend";
  import { batch } from "../state/batch.svelte";

  const backend = getContext<Backend>("backend");
  const countdown = $derived(batch.secondsLeft !== null && !batch.started);
  const announce = $derived(batch.secondsLeft !== null && (batch.secondsLeft <= 3 || batch.secondsLeft === batch.firstSeconds));
  const percent = $derived(Math.round(batch.overall * 100));
  let asked = $state(false);

  async function cancelAll() {
    if (batch.batchId === null) return;
    asked = true;
    await backend.cancelAll(batch.batchId);
  }
  $effect(() => {
    if (!batch.active) asked = false;
  });
</script>

{#if batch.active}
  <section class="sticky top-2 z-10 flex flex-col gap-2 rounded-lg border border-border bg-surface px-4 py-3 shadow-card" aria-label="Batch">
    <div class="flex flex-wrap items-center justify-between gap-3">
      {#if countdown}
        <p class="font-medium" data-testid="countdown">Erasing starts in {batch.secondsLeft} s. Nothing has been written yet.</p>
        <!-- One polite line, not one per second: the first value and the last three seconds. -->
        <p class="sr-only" role="status">{announce ? `Erasing starts in ${batch.secondsLeft} seconds. Nothing has been written yet.` : ""}</p>
      {:else if !batch.started}
        <p class="font-medium" role="status">Getting ready…</p>
      {:else}
        <p class="font-medium" data-testid="batch-summary">{batch.doneCount} of {batch.jobCount} done · {percent}%</p>
      {/if}
      <button type="button" class="rounded-sm border border-border-strong px-3 py-2 text-sm font-medium disabled:opacity-60" disabled={asked} onclick={cancelAll}>
        {asked ? "Cancelling…" : "Cancel all"}
      </button>
    </div>
    {#if batch.started}
      <div class="h-2 overflow-hidden rounded-sm bg-border" role="progressbar" aria-label="Whole batch" aria-valuemin="0" aria-valuemax="100" aria-valuenow={percent}>
        <div class="h-full bg-accent" style={`width:${percent}%`}></div>
      </div>
    {/if}
  </section>
{/if}
