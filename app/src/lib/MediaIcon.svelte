<script lang="ts">
  import Disc from "lucide-svelte/icons/disc";
  import HardDrive from "lucide-svelte/icons/hard-drive";
  import MemoryStick from "lucide-svelte/icons/memory-stick";
  import Usb from "lucide-svelte/icons/usb";
  import type { Media } from "../ipc/bindings";

  let { media }: { media: Media } = $props();
</script>

{#if media === "usb_stick"}
  <Usb size={28} aria-hidden="true" />
{:else if media === "sd_card"}
  <MemoryStick size={28} aria-hidden="true" />
{:else if media === "optical"}
  <Disc size={28} aria-hidden="true" />
{:else}
  <HardDrive size={28} aria-hidden="true" />
{/if}
