<script lang="ts">
  let { value = $bindable(), prompt, id }: { value?: string | undefined; prompt: string; id: string } = $props();
</script>

<label for={id} class="text-sm font-medium">{prompt}</label>
<input
  {id}
  type="text"
  bind:value
  autocomplete="off"
  autocapitalize="off"
  spellcheck="false"
  class="rounded-sm border border-border-strong bg-surface px-3 py-2 text-base"
/>
