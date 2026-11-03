<script lang="ts">
  import Ban from "lucide-svelte/icons/ban";
  import Check from "lucide-svelte/icons/check";
  import CircleCheck from "lucide-svelte/icons/circle-check";
  import CircleX from "lucide-svelte/icons/circle-x";
  import RotateCcw from "lucide-svelte/icons/rotate-ccw";
  import TriangleAlert from "lucide-svelte/icons/triangle-alert";
  import ChevronDown from "lucide-svelte/icons/chevron-down";
  import Lock from "lucide-svelte/icons/lock";
  import { getContext } from "svelte";
  import type { Backend } from "../ipc/backend";
  import type { DeviceEntry } from "../ipc/bindings";
  import { badRangesLine, blockFixText, blockLines, deviceKey, fixText, formatEta, formatSpeed, isGreyed, formatCapacity, phaseLabel, mediaLabel, mountPoints, partitionLabels, transportLabel, verdictBadge } from "./display";
  import MediaIcon from "./MediaIcon.svelte";
  import { isSelectable, selection } from "../state/selection.svelte";
  import { batch, isPartial } from "../state/batch.svelte";
  import ProgressRing from "./ProgressRing.svelte";
  import Sparkline from "./Sparkline.svelte";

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
  const run = $derived(batch.run(deviceKey(entry)));
  const locked = $derived(batch.active && run === undefined);
  const lockedId = $derived(`locked-${device.fingerprint.sysfs_path.replace(/[^a-zA-Z0-9]/g, "-")}`);
  const completed = $derived(run?.kind === "done" && (run.outcome === "completed" || run.outcome === "completed_bad_ranges"));
  let cancelling = $state(false);
  $effect(() => {
    if (run?.kind !== "running") cancelling = false;
  });

  async function cancel() {
    const id = batch.jobOf(deviceKey(entry));
    if (batch.batchId === null || id === null) return;
    cancelling = true;
    await backend.cancelJob(batch.batchId, id);
  }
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
    {#if run === undefined && isSelectable(entry)}
      <input
        type="checkbox"
        class="size-5 shrink-0"
        aria-label={`Select ${device.display_tag}`}
        aria-describedby={locked ? lockedId : undefined}
        disabled={locked}
        checked={selection.has(entry)}
        onchange={() => selection.toggle(entry)}
      />
    {/if}
  </div>
  {#if locked && isSelectable(entry)}
    <p id={lockedId} class="text-sm text-muted">A wipe is running</p>
  {/if}
  {#if run?.kind === "running"}
    <div class="flex flex-col gap-2" data-state={run.started ? "running" : "countdown"}>
      {#if !run.started}
        <p class="text-sm font-medium" role="status">
          {batch.secondsLeft === null ? "Getting ready…" : `Erasing starts in ${batch.secondsLeft} s`}
        </p>
      {:else}
        <div class="flex items-center gap-3">
          <ProgressRing fraction={run.overall} size={64} label={`${device.display_tag} progress`} />
          <div class="min-w-0 text-sm">
            <p class="font-medium" data-testid="phase">{phaseLabel(run.phase)}</p>
            <p class="text-muted" data-testid="speed">{formatSpeed(run.speed)}</p>
            <p class="text-muted" data-testid="eta">ETA {formatEta(run.eta)}</p>
          </div>
        </div>
        <Sparkline samples={run.samples} />
      {/if}
      <button type="button" class="w-fit rounded-sm border border-border-strong px-3 py-1 text-sm font-medium disabled:opacity-60" disabled={cancelling || run.cancelRequested} onclick={cancel}>
        {cancelling || run.cancelRequested ? "Cancelling…" : `Cancel ${device.display_tag}`}
      </button>
    </div>
  {:else if run?.kind === "done"}
    <div class="flex flex-col gap-2" data-state="done" data-outcome={run.outcome} role="status">
      <div class="flex items-center gap-3">
        {#if completed}
          <ProgressRing fraction={1} size={48} glow label={`${device.display_tag} progress`} />
        {/if}
        <p class={`inline-flex items-center gap-1.5 rounded-sm px-2 py-1 text-sm font-medium ${run.outcome === "completed" ? "bg-ok-bg text-ok-fg" : "bg-warn-bg text-warn-fg"}`} data-testid="outcome">
          {#if run.outcome === "completed"}<CircleCheck size={16} aria-hidden="true" />
          {:else if run.outcome === "cancelled" || run.outcome === "refused_by_helper" || run.outcome === "refused_before_helper"}<Ban size={16} aria-hidden="true" />
          {:else if run.outcome === "completed_bad_ranges"}<TriangleAlert size={16} aria-hidden="true" />
          {:else}<CircleX size={16} aria-hidden="true" />{/if}
          <span>{batch.texts(run.outcome)}</span>
        </p>
      </div>
      {#if isPartial(run)}
        <p class="text-sm font-medium text-warn-fg" data-testid="partial">Partially erased</p>
      {:else if !run.wroteSome && (run.outcome === "cancelled" || run.outcome === "refused_by_helper" || run.outcome === "refused_before_helper")}
        <p class="text-sm text-muted">Nothing was written</p>
      {/if}
      {#if run.reason}<p class="text-sm" data-testid="reason">{run.reason}</p>{/if}
      {#if run.hint}<p class="text-sm font-medium" data-testid="hint">{run.hint}</p>{/if}
      {#if run.badRanges.length > 0}<p class="text-sm" data-testid="bad-ranges">{badRangesLine(run.badRanges)}</p>{/if}
      {#if run.verify?.result === "failed" && run.verify.mismatched_bytes !== null}
        <p class="text-sm" data-testid="verify-detail">Verification found {run.verify.mismatched_bytes} {run.verify.mismatched_bytes === 1 ? "byte" : "bytes"} that differ.</p>
      {/if}
      <button type="button" class="inline-flex w-fit items-center gap-1.5 rounded-sm border border-border-strong px-3 py-1 text-sm font-medium" onclick={() => batch.clear(deviceKey(entry))}>
        <RotateCcw size={16} aria-hidden="true" />
        Wipe again
      </button>
    </div>
  {/if}
  {#if run === undefined && labels.length > 0}
    <ul class="flex min-w-0 flex-col gap-1 text-sm" aria-label="Partitions">
      {#each labels as label, i (i)}
        <li class="truncate" title={label}>{label}</li>
      {/each}
    </ul>
  {/if}
  {#if run === undefined && mounts.length > 0}
    <p class="truncate text-sm text-muted" title={mounts.join(", ")}>Mounted at {mounts.join(", ")}</p>
  {/if}
  {#if run !== undefined}
    <!-- The batch result replaces the verdict until Wipe again. -->
  {:else if verdict.verdict !== "wipeable"}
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
