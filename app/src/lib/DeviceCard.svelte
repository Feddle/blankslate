<script lang="ts">
  import Check from "lucide-svelte/icons/check";
  import Lock from "lucide-svelte/icons/lock";
  import type { DeviceEntry } from "../ipc/types";
  import { formatCapacity, mediaLabel, partitionLabels, transportLabel, verdictBadge } from "./display";
  import MediaIcon from "./MediaIcon.svelte";

  let { entry }: { entry: DeviceEntry } = $props();

  const device = $derived(entry.device);
  const badge = $derived(verdictBadge(entry.verdict));
  const labels = $derived(partitionLabels(device));
  const badgeClass = $derived(badge.tone === "ok" ? "bg-ok-bg text-ok-fg" : "bg-grey-bg text-grey-fg");
</script>

<article
  class="card flex min-w-0 flex-col gap-3 rounded-lg border border-border bg-surface p-4 shadow-card"
  aria-label={`${device.displayTag}, ${formatCapacity(device.capacity)}, ${badge.label}`}
>
  <div class="flex min-w-0 items-center gap-3">
    <span class="text-muted" title={mediaLabel(device.media)}><MediaIcon media={device.media} /></span>
    <div class="min-w-0">
      <h3 class="truncate text-base font-semibold" title={device.displayTag}>{device.displayTag}</h3>
      <p class="truncate text-sm text-muted">
        {formatCapacity(device.capacity)} · {transportLabel(device.transport)}
      </p>
    </div>
  </div>
  {#if device.media === "microSd"}
    <span class="w-fit rounded-sm bg-grey-bg px-2 py-0.5 text-xs text-grey-fg">microSD</span>
  {/if}
  {#if labels.length > 0}
    <ul class="flex min-w-0 flex-col gap-1 text-sm" aria-label="Partitions">
      {#each labels as label (label)}
        <li class="truncate" title={label}>{label}</li>
      {/each}
    </ul>
  {/if}
  <p class={`inline-flex w-fit max-w-full items-center gap-1.5 rounded-sm px-2 py-1 text-sm font-medium ${badgeClass}`}>
    {#if badge.icon === "check"}<Check size={16} aria-hidden="true" />{:else}<Lock size={16} aria-hidden="true" />{/if}
    <span class="truncate">{badge.label}{badge.detail ? `: ${badge.detail}` : ""}</span>
  </p>
</article>

<style>
  .card {
    transition:
      box-shadow var(--dur-base) var(--ease),
      transform var(--dur-base) var(--ease);
  }
  .card:hover {
    transform: translateY(-1px);
    box-shadow: 0 2px 4px rgb(0 0 0 / 12%), 0 8px 20px rgb(0 0 0 / 10%);
  }
</style>
