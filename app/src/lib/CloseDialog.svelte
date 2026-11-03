<script lang="ts">
  import { getContext, onMount } from "svelte";
  import type { Backend } from "../ipc/backend";
  import { batch } from "../state/batch.svelte";

  const backend = getContext<Backend>("backend");
  let dialog: HTMLDivElement | undefined = $state();
  let keep: HTMLButtonElement | undefined = $state();
  let closing = $state(false);

  onMount(() => {
    const opener = document.activeElement as HTMLElement | null;
    keep?.focus();
    return () => opener?.focus();
  });

  async function closeAndCancel() {
    closing = true;
    await backend.confirmClose();
  }

  function onkeydown(e: KeyboardEvent) {
    if (e.key === "Escape") {
      e.preventDefault();
      if (!closing) batch.dismissClose();
    } else if (e.key === "Tab" && dialog) {
      const items = [...dialog.querySelectorAll<HTMLElement>("button")].filter((b) => !(b as HTMLButtonElement).disabled);
      const first = items[0];
      const last = items[items.length - 1];
      if (first === undefined || last === undefined) return;
      if (e.shiftKey && document.activeElement === first) {
        e.preventDefault();
        last.focus();
      } else if (!e.shiftKey && document.activeElement === last) {
        e.preventDefault();
        first.focus();
      }
    }
  }
</script>

<svelte:window {onkeydown} />

<div class="fixed inset-0 z-50 flex items-center justify-center bg-black/50 p-4">
  <div bind:this={dialog} role="alertdialog" aria-modal="true" aria-labelledby="close-title" aria-describedby="close-text" class="flex w-full max-w-md flex-col gap-4 rounded-lg border border-border bg-surface p-5 shadow-card">
    <h2 id="close-title" class="text-xl font-semibold">A wipe is running</h2>
    <p id="close-text" class="text-sm">Closing the window cancels the wipe and leaves the devices partially erased. It may take a few seconds to stop and record each device.</p>
    <div class="flex flex-wrap justify-end gap-2">
      <button type="button" class="rounded-md border border-border-strong px-4 py-3 text-base disabled:opacity-60" disabled={closing} onclick={closeAndCancel}>
        {closing ? "Closing…" : "Close and cancel"}
      </button>
      <button bind:this={keep} type="button" class="rounded-md bg-text px-4 py-3 text-base font-semibold text-bg" disabled={closing} onclick={() => batch.dismissClose()}>Keep wiping</button>
    </div>
  </div>
</div>
