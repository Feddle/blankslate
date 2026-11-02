<script lang="ts">
  import type { Method, MethodText } from "../ipc/bindings";

  let {
    methods,
    value = $bindable(),
    discardWhy,
  }: { methods: MethodText[]; value: Method; discardWhy: string | null } = $props();
  // Hardware discard is offered only when every selected device advertises it; `discardWhy` then is null.
  const shown = $derived(methods.filter((m) => m.method !== "discard" || discardWhy === null));
</script>

<fieldset class="flex flex-col gap-2">
  <legend class="mb-1 text-sm font-semibold">Method</legend>
  {#each shown as m (m.method)}
    <label class="flex items-start gap-2 text-sm">
      <input type="radio" name="method" value={m.method} bind:group={value} class="mt-1" />
      <span>
        <span class="font-medium">{m.name}</span>: {m.text}
        {#if m.method === "multipass"}<span class="block text-muted">Not recommended for flash: it adds no safety and wears the device.</span>{/if}
      </span>
    </label>
  {/each}
  {#if discardWhy !== null}
    <p class="text-sm text-muted" data-testid="discard-why">{discardWhy}</p>
  {/if}
</fieldset>
