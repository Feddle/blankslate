<script lang="ts">
  import type { Verify } from "../ipc/bindings";

  let { value, onchange }: { value: Verify; onchange: (v: Verify) => void } = $props();
  const options: { v: Verify; name: string; text: string }[] = [
    { v: "full", name: "Full", text: "read everything back and compare" },
    { v: "sampled", name: "Sampled", text: "read back samples across the device" },
    { v: "none", name: "None", text: "do not read back" },
  ];
</script>

<fieldset class="flex flex-col gap-2">
  <legend class="mb-1 text-sm font-semibold">Verify</legend>
  {#each options as o (o.v)}
    <label class="flex items-start gap-2 text-sm">
      <input type="radio" name="verify" value={o.v} checked={value === o.v} onchange={() => onchange(o.v)} class="mt-1" />
      <span><span class="font-medium">{o.name}</span>: {o.text}</span>
    </label>
  {/each}
</fieldset>
