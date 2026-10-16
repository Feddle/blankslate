<script lang="ts">
  import CardSim from "lucide-svelte/icons/card-sim";
  import type { EmptySlot } from "../ipc/bindings";
  import { transportLabel } from "./display";

  let { slot }: { slot: EmptySlot } = $props();
</script>

<!-- A slot is not a device: no article, no badge, nothing to select (PRD 4.3). -->
<div
  role="group"
  aria-label={`Empty card reader slot: ${slot.label}`}
  class="flex min-w-0 items-center gap-3 rounded-lg border border-dashed border-border p-4 text-muted"
>
  <CardSim size={28} aria-hidden="true" />
  <div class="min-w-0">
    <p class="truncate text-base font-medium" title={slot.label}>{slot.label}</p>
    <p class="truncate text-sm">No card inserted · {transportLabel(slot.transport)}</p>
  </div>
</div>
