<script lang="ts">
  import Check from "lucide-svelte/icons/check";
  import ChevronDown from "lucide-svelte/icons/chevron-down";
  import Lock from "lucide-svelte/icons/lock";
  import { getContext } from "svelte";
  import type { Backend } from "../ipc/backend";
  import type { DeviceEntry } from "../ipc/bindings";
  import { blockFixText, blockLines, fixText, isGreyed, formatCapacity, mediaLabel, mountPoints, partitionLabels, transportLabel, verdictBadge } from "./display";
  import MediaIcon from "./MediaIcon.svelte";
  import { isSelectable, selection } from "../state/selection.svelte";

  let { entry }: { entry: DeviceEntry } = $props();

  const device = $derived(entry.device);
  const verdict = $derived(entry.verdict);
  const badge = $derived(verdictBadge(verdict));
  const labels = $derived(partitionLabels(device));
  const mounts = $derived(mountPoints(device));
  const capacity = $derived(formatCapacity(device.fingerprint.capacity_bytes));
  const badgeClass = $derived(
    badge.tone === "ok" ? "bg-ok-bg text-ok-fg" : badge.tone === "warn" ? "bg-warn-bg text-warn-fg" : "bg-grey-bg text-grey-fg",
  );
  const greyed = $derived(isGreyed(entry));
  const detailsId = $derived(`why-${device.fingerprint.sysfs_path.replace(/[^a-zA-Z0-9]/g, "-")}`);
  let explained = $state(false);

  const backend = getContext<Backend>("backend");
  const byId = $derived(device.fingerprint.by_id);
  // Whether to offer the fix is the core's block, not a guess from the device: only a `mounted` block gets *Unmount*.
  const canUnmount = $derived(verdict.verdict === "blocked" && verdict.blocks.some((b) => b.block === "mounted") && byId !== null);
  let unmounting = $state(false);
  let unmountError = $state<string | null>(null);

  async function unmount() {
    if (byId === null) return;
    unmounting = true;
    unmountError = null;
    try {
      await backend.unmount(byId);
      // The card updates from the `devices_changed` event the unmount causes.
    } catch (e) {
      unmountError = e instanceof Error ? e.message : String(e);
    } finally {
      unmounting = false;
    }
  }
</script>

<article
  class={`card flex min-w-0 flex-col gap-3 rounded-lg border bg-surface p-4 shadow-card ${greyed ? "border-dashed border-border-strong text-muted" : "border-border"}`}
  data-greyed={greyed}
  aria-label={`${device.display_tag}, ${capacity}, ${badge.label}`}
>
  <div class="flex min-w-0 items-center gap-3">
    <span class="text-muted" title={mediaLabel(device.media)}><MediaIcon media={device.media} /></span>
    <div class="min-w-0 flex-1">
      <h3 class="text-base font-semibold [overflow-wrap:anywhere]">{device.display_tag}</h3>
      <p class="truncate text-sm text-muted">
        {capacity} · {transportLabel(device.fingerprint.transport)}
      </p>
    </div>
    {#if isSelectable(entry)}
      <input
        type="checkbox"
        class="size-5 shrink-0"
        aria-label={`Select ${device.display_tag}`}
        checked={selection.has(entry)}
        onchange={() => selection.toggle(entry)}
      />
    {/if}
  </div>
  {#if labels.length > 0}
    <ul class="flex min-w-0 flex-col gap-1 text-sm" aria-label="Partitions">
      {#each labels as label, i (i)}
        <li class="truncate" title={label}>{label}</li>
      {/each}
    </ul>
  {/if}
  {#if mounts.length > 0}
    <p class="truncate text-sm text-muted" title={mounts.join(", ")}>Mounted at {mounts.join(", ")}</p>
  {/if}
  {#if verdict.verdict !== "wipeable"}
    <button
      type="button"
      class={`inline-flex w-fit max-w-full items-center gap-1.5 rounded-sm px-2 py-1 text-sm font-medium ${badgeClass}`}
      aria-expanded={explained}
      aria-controls={detailsId}
      onclick={() => (explained = !explained)}
    >
      <Lock size={16} aria-hidden="true" />
      <span class="truncate">{badge.label}: {badge.detail}</span>
      <ChevronDown size={16} aria-hidden="true" class={explained ? "chevron open" : "chevron"} />
    </button>
    <div id={detailsId} hidden={!explained} class="rounded-sm bg-grey-bg px-3 py-2 text-sm text-grey-fg">
      {#if verdict.verdict === "blocked"}
        <ul class="list-disc pl-4" aria-label="Blocks">
          {#each blockLines(verdict.blocks) as line, i (i)}
            <li>{line}</li>
          {/each}
        </ul>
      {:else}
        <p class="font-medium">{badge.detail}</p>
      {/if}
      <p>{verdict.verdict === "protected" ? fixText(verdict.reason) : blockFixText(verdict.blocks)}</p>
      {#if canUnmount}
        <button
          type="button"
          class="mt-2 rounded-sm border border-border-strong bg-surface px-3 py-1 text-sm font-medium text-text disabled:opacity-60"
          disabled={unmounting}
          onclick={unmount}
        >
          {unmounting ? "Unmounting…" : "Unmount"}
        </button>
        {#if unmountError}
          <p class="mt-2 font-medium" role="alert">{unmountError}</p>
        {/if}
      {/if}
    </div>
  {:else}
    <p class={`inline-flex w-fit max-w-full items-center gap-1.5 rounded-sm px-2 py-1 text-sm font-medium ${badgeClass}`}>
      <Check size={16} aria-hidden="true" />
      <span class="truncate">{badge.label}</span>
    </p>
  {/if}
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
