<script lang="ts">
  import CardSim from "lucide-svelte/icons/card-sim";
  import HardDrive from "lucide-svelte/icons/hard-drive";
  import MemoryStick from "lucide-svelte/icons/memory-stick";
  import Usb from "lucide-svelte/icons/usb";
  import type { Media } from "../ipc/types";

  let { media }: { media: Media } = $props();
</script>

{#if media === "stick"}
  <Usb size={28} aria-hidden="true" />
{:else if media === "sd"}
  <MemoryStick size={28} aria-hidden="true" />
{:else if media === "microSd"}
  <CardSim size={28} aria-hidden="true" />
{:else}
  <HardDrive size={28} aria-hidden="true" />
{/if}
