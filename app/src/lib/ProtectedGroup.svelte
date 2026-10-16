<script lang="ts">
  import ChevronDown from "lucide-svelte/icons/chevron-down";
  import type { DeviceEntry } from "../ipc/bindings";
  import DeviceGrid from "./DeviceGrid.svelte";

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
  <div class="mt-3"><DeviceGrid {entries} id="protected-devices" hidden={!open} animated={open} /></div>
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
