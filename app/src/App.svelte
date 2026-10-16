<script lang="ts">
  import { getBackend } from "./ipc";
  import type { DeviceList } from "./ipc/types";
  import { groupDevices } from "./lib/display";
  import DeviceGrid from "./lib/DeviceGrid.svelte";
  import EmptyState from "./lib/EmptyState.svelte";
  import Notice from "./lib/Notice.svelte";
  import ProtectedGroup from "./lib/ProtectedGroup.svelte";
  import { screen } from "./state/screen.svelte";

  const backend = getBackend();

  type State = { status: "loading" } | { status: "error"; message: string } | { status: "ready"; list: DeviceList };
  let state = $state<State>({ status: "loading" });

  // Subscribe first, then list: events carry the full list, so one that lands while the list call is in flight is
  // newer than its result and wins.
  $effect(() => {
    let stop: (() => void) | undefined;
    let cancelled = false;
    let sawEvent = false;
    (async () => {
      try {
        stop = await backend.onDevicesChanged((next) => {
          sawEvent = true;
          if (!cancelled) state = { status: "ready", list: next };
        });
        if (cancelled) {
          stop();
          return;
        }
        const list = await backend.listDevices();
        if (!cancelled && !sawEvent) state = { status: "ready", list };
      } catch (e) {
        if (!cancelled && !sawEvent) state = { status: "error", message: e instanceof Error ? e.message : String(e) };
      }
    })();
    return () => {
      cancelled = true;
      stop?.();
    };
  });

  const groups = $derived(state.status === "ready" ? groupDevices(state.list) : null);
</script>

<div class="mx-auto flex min-h-screen max-w-5xl flex-col gap-6 px-6 py-6">
  <header class="flex items-center justify-between gap-4">
    <h1 class="text-2xl font-semibold">blankslate</h1>
    {#if backend.kind === "mock"}
      <p class="rounded-sm bg-warn-bg px-3 py-1 text-sm font-medium text-warn-fg" role="status" data-testid="mock-banner">
        Mock data (scenario: {backend.label})
      </p>
    {/if}
  </header>

  <main class="flex flex-1 flex-col gap-4">
    {#if screen.current === "devices"}
    <h2 class="text-lg font-medium">Devices</h2>
    {#if state.status === "loading"}
      <Notice kind="loading" title="Looking for devices" />
    {:else if state.status === "error"}
      <Notice kind="error" title="Couldn't read devices" detail={state.message} />
    {:else if groups}
      {#if groups.removable.length === 0}
        <EmptyState />
      {:else}
        <DeviceGrid entries={groups.removable} />
      {/if}
      {#if groups.protectedEntries.length > 0}
        <ProtectedGroup entries={groups.protectedEntries} />
      {/if}
    {/if}
    {/if}
  </main>
</div>
