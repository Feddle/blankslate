<script lang="ts">
  import type { DeviceEntry } from "../ipc/types";
  import DeviceCard from "./DeviceCard.svelte";

  let { entries, id, hidden = false }: { entries: DeviceEntry[]; id?: string; hidden?: boolean } = $props();
</script>

<div {id} {hidden} class="grid grid-cols-[repeat(auto-fill,minmax(16rem,1fr))] gap-4">
  {#each entries as entry (entry.device.fingerprint)}
    <DeviceCard {entry} />
  {/each}
</div>
