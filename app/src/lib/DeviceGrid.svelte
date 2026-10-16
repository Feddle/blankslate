<script lang="ts">
  import { flip } from "svelte/animate";
  import type { DeviceEntry, EmptySlot } from "../ipc/bindings";
  import { cardIn, cardOut, reflowParams } from "./motion";
  import { deviceKey, slotKey } from "./display";
  import DeviceCard from "./DeviceCard.svelte";
  import EmptySlotCard from "./EmptySlotCard.svelte";

  let {
    entries,
    slots = [],
    id,
    hidden = false,
    animated = true,
  }: { entries: DeviceEntry[]; slots?: EmptySlot[]; id?: string; hidden?: boolean; animated?: boolean } = $props();

  // A collapsed grid is display:none, so its cards neither move nor fade: the transitions are skipped there.
  const noMotion = () => ({ duration: 0 });
</script>

<div {id} {hidden} class="grid grid-cols-[repeat(auto-fill,minmax(16rem,1fr))] gap-4">
  {#each entries as entry (deviceKey(entry))}
    <div class="min-w-0" in:cardIn={{ enabled: animated }} out:cardOut={{ enabled: animated }} animate:flip={animated ? reflowParams() : noMotion()}>
      <DeviceCard {entry} />
    </div>
  {/each}
  {#each slots as slot (slotKey(slot))}
    <div class="min-w-0" in:cardIn={{ enabled: animated }} out:cardOut={{ enabled: animated }} animate:flip={animated ? reflowParams() : noMotion()}>
      <EmptySlotCard {slot} />
    </div>
  {/each}
</div>
