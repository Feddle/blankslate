<script lang="ts">
  import { setContext, untrack } from "svelte";
  import { getBackend } from "./ipc";
  import type { DeviceList, DevicesChanged } from "./ipc/bindings";
  import { groupDevices } from "./lib/display";
  import DeviceGrid from "./lib/DeviceGrid.svelte";
  import EmptyState from "./lib/EmptyState.svelte";
  import EraseSheet from "./lib/EraseSheet.svelte";
  import BatchBar from "./lib/BatchBar.svelte";
  import CloseDialog from "./lib/CloseDialog.svelte";
  import Notice from "./lib/Notice.svelte";
  import ProtectedGroup from "./lib/ProtectedGroup.svelte";
  import HistoryScreen from "./lib/HistoryScreen.svelte";
  import SettingsScreen from "./lib/SettingsScreen.svelte";
  import TabNav from "./lib/TabNav.svelte";
  import SelectionBar from "./lib/SelectionBar.svelte";
  import { batch } from "./state/batch.svelte";
  import { deviceKey } from "./lib/display";
  import { screen } from "./state/screen.svelte";
  import { selection } from "./state/selection.svelte";
  import { sheet } from "./state/sheet.svelte";
  import { createTiming } from "./state/timing";

  const backend = getBackend();
  setContext("backend", backend);
  const timing = createTiming(backend);

  // `stale` is set when a refresh failed after the list was shown: the list stays, with a notice, until an ok update.
  type State =
    | { status: "loading" }
    | { status: "error"; message: string }
    | { status: "ready"; list: DeviceList; stale: string | null };
  let state = $state<State>({ status: "loading" });

  // Subscribe first, then list: events carry the full list, so one that lands while the list call is in flight is
  // newer than its result and wins.
  $effect(() => {
    let stop: (() => void) | undefined;
    let cancelled = false;
    let sawEvent = false;
    (async () => {
      try {
        stop = await backend.onDevicesChanged((update: DevicesChanged) => {
          if (cancelled) return;
          if (update.status === "ok") {
            sawEvent = true;
            state = { status: "ready", list: update.list, stale: null };
          } else if (state.status === "ready") {
            state = { ...state, stale: update.message };
          }
          // A failed refresh before the first list is ignored: the list call below reports its own failure.
        });
        if (cancelled) {
          stop();
          return;
        }
        const list = await backend.listDevices();
        if (!cancelled && !sawEvent) state = { status: "ready", list, stale: null };
      } catch (e) {
        if (!cancelled && !sawEvent) state = { status: "error", message: e instanceof Error ? e.message : String(e) };
      }
    })();
    return () => {
      cancelled = true;
      stop?.();
    };
  });

  // Erase sheet: what leaves or changes while ticked is dropped from the selection, with a line saying so.
  $effect(() => {
    if (state.status !== "ready") return;
    const notes = untrack(() => selection.reconcile((state as { list: DeviceList }).list));
    if (notes.length > 0) sheet.notes = [...sheet.notes, ...notes];
  });
  $effect(() => {
    let stop: (() => void) | undefined;
    backend.onBatchEvent((e) => {
      if (e.event === "simulated") sheet.simulated = true;
      batch.apply(e);
    }).then((u) => (stop = u));
    return () => stop?.();
  });

  const groups = $derived(state.status === "ready" ? groupDevices(state.list) : null);
  // A stick pulled mid-wipe leaves the list but keeps its card until Wipe again, so its outcome is not lost.
  const pulled = $derived.by(() => {
    if (state.status !== "ready") return [];
    const present = new Set(state.list.entries.map(deviceKey));
    return batch.vanished(present);
  });
  // What the Devices grid shows: the cards the timing log counts (the collapsed protected group is not drawn).
  const rendered = $derived(groups ? [...groups.removable, ...groups.greyed, ...pulled] : null);
  $effect(() => {
    if (rendered && screen.current === "devices") timing.observe(rendered.map(deviceKey));
  });
</script>

<div class="mx-auto flex min-h-screen max-w-5xl flex-col gap-6 px-6 py-6" inert={sheet.open || batch.closeAsked}>
  <header class="flex items-center justify-between gap-4">
    <h1 class="text-2xl font-semibold">blankslate</h1>
    <TabNav />
    {#if backend.kind === "mock"}
      <p class="rounded-sm bg-warn-bg px-3 py-1 text-sm font-medium text-warn-fg" role="status" data-testid="mock-banner">
        Mock data (scenario: {backend.label})
      </p>
    {/if}
  </header>

  <main class="flex flex-1 flex-col">
  <div class="flex flex-1 flex-col gap-4" role="tabpanel" id="screen-panel" aria-labelledby={`tab-${screen.current}`}>
    {#if screen.current === "devices"}
    <h2 class="text-lg font-medium">Devices</h2>
    {#if state.status === "loading"}
      <Notice kind="loading" title="Looking for devices" />
    {:else if state.status === "error"}
      <Notice kind="error" title="Couldn't read devices" detail={state.message} />
    {:else if groups && state.status === "ready"}
      {#if state.stale}
        <Notice kind="stale" title="The device list may be out of date" detail={state.stale} />
      {/if}
      {#each sheet.notes as note, i (i)}
        <Notice kind="stale" title={note} />
      {/each}
      {#if sheet.simulated}
        <Notice kind="stale" title="Simulated, no device was opened" detail="Nothing was written and nothing was recorded." />
      {/if}
      {#each batch.warnings as warning, i (i)}
        <Notice kind="stale" title={warning} />
      {/each}
      {#if batch.notice}
        <Notice kind="stale" title={batch.notice} />
      {/if}
      {#if state.list.updates_unavailable}
        <Notice kind="stale" title="Devices will not update on their own" detail={state.list.updates_unavailable} />
      {/if}
      {#if groups.removable.length === 0 && groups.greyed.length === 0}
        <EmptyState />
      {/if}
      <BatchBar />
      <!-- Always mounted, so the first stick plugged in gets its enter transition like every later one. -->
      <DeviceGrid entries={rendered ?? []} slots={state.list.empty_slots} />
      {#if groups.protectedEntries.length > 0}
        <ProtectedGroup entries={groups.protectedEntries} />
      {/if}
      <SelectionBar onerase={() => { sheet.notes = []; sheet.simulated = false; sheet.open = true; }} />
    {/if}
    {:else if screen.current === "history"}
      <HistoryScreen />
    {:else}
      <SettingsScreen />
    {/if}
  </div>
  </main>
</div>

{#if sheet.open}
  <EraseSheet
    onclose={() => (sheet.open = false)}
    onstarted={(simulated, batchId, plan) => {
      if (!simulated) {
        const entries = state.status === "ready" ? state.list.entries : [];
        batch.begin(batchId, plan.devices, entries, plan.verify, plan.outcomes);
      }
      sheet.open = false;
      selection.clear();
    }}
  />
{/if}
{#if batch.closeAsked}
  <CloseDialog />
{/if}
