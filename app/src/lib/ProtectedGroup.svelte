<script lang="ts">
  import ChevronDown from "lucide-svelte/icons/chevron-down";
  import type { DeviceEntry } from "../ipc/types";
  import DeviceCard from "./DeviceCard.svelte";

  let { entries }: { entries: DeviceEntry[] } = $props();
  let open = $state(false);
</script>

<section class="mt-8">
  <button
    type="button"
    class="flex items-center gap-2 rounded-sm text-sm font-medium text-muted"
    aria-expanded={open}
    aria-controls="protected-devices"
    onclick={() => (open = !open)}
  >
    <ChevronDown size={16} aria-hidden="true" class={open ? "chevron open" : "chevron"} />
    Protected ({entries.length})
  </button>
  <div id="protected-devices" hidden={!open} class="mt-3 grid grid-cols-[repeat(auto-fill,minmax(16rem,1fr))] gap-4">
    {#each entries as entry (entry.device.fingerprint)}
      <DeviceCard {entry} />
    {/each}
  </div>
</section>

<style>
  :global(.chevron) {
    transition: transform var(--dur-base) var(--ease);
    transform: rotate(-90deg);
  }
  :global(.chevron.open) {
    transform: none;
  }
</style>
