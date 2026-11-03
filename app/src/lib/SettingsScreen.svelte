<script lang="ts">
  import { getContext, onMount } from "svelte";
  import type { Backend } from "../ipc/backend";
  import type { Method, Theme, Verify } from "../ipc/bindings";
  import { methodName } from "./history";
  import Notice from "./Notice.svelte";
  import { saveSettings, settings, takeNotice, type Resolved } from "../state/settings.svelte";

  const backend = getContext<Backend>("backend");

  let notice = $state<string | null>(null);
  let failure = $state<string | null>(null);
  onMount(() => {
    notice = takeNotice();
  });

  async function change(patch: Partial<Resolved>) {
    // Cleared when a change starts, not when it succeeds: a later save's success must not hide an earlier one's failure.
    failure = null;
    try {
      await saveSettings(backend, patch);
    } catch (e) {
      failure = e instanceof Error ? e.message : String(e);
    }
  }

  const themes: { id: Theme; label: string }[] = [
    { id: "system", label: "System" },
    { id: "light", label: "Light" },
    { id: "dark", label: "Dark" },
  ];
  const verifies: { id: Verify | "default"; label: string }[] = [
    { id: "default", label: "The method's own default" },
    { id: "none", label: "No verify" },
    { id: "sampled", label: "Sampled" },
    { id: "full", label: "Full" },
  ];
  const methods = Object.keys(methodName) as Method[];
</script>

<h2 class="text-lg font-medium">Settings</h2>

{#if notice}
  <Notice kind="stale" title="Your settings file could not be read" detail={notice} />
{/if}
{#if failure}
  <Notice kind="error" title="The setting was not saved" detail={failure} />
{/if}

<div class="flex max-w-xl flex-col gap-6">
  <fieldset class="flex flex-col gap-2">
    <legend class="mb-1 font-medium">Theme</legend>
    {#each themes as t (t.id)}
      <label class="flex items-center gap-2">
        <input type="radio" name="theme" value={t.id} checked={settings.value.theme === t.id} onchange={() => change({ theme: t.id })} />
        {t.label}
      </label>
    {/each}
  </fieldset>

  <fieldset class="flex flex-col gap-2">
    <legend class="mb-1 font-medium">Default method</legend>
    {#each methods as m (m)}
      <label class="flex items-center gap-2">
        <input type="radio" name="method" value={m} checked={settings.value.method === m} onchange={() => change({ method: m })} />
        {methodName[m]}
      </label>
    {/each}
    <p class="text-sm text-muted">Preselected in the Erase sheet. You still confirm every wipe.</p>
  </fieldset>

  <fieldset class="flex flex-col gap-2">
    <legend class="mb-1 font-medium">Default verify</legend>
    {#each verifies as v (v.id)}
      <label class="flex items-center gap-2">
        <input
          type="radio"
          name="verify"
          value={v.id}
          checked={(settings.value.verify ?? "default") === v.id}
          onchange={() => change({ verify: v.id === "default" ? null : v.id })}
        />
        {v.label}
      </label>
    {/each}
  </fieldset>

  <div class="flex flex-col gap-1">
    <label class="flex items-center gap-2 font-medium">
      <input type="checkbox" checked={settings.value.reduce_motion} onchange={(e) => change({ reduce_motion: e.currentTarget.checked })} />
      Reduce motion
    </label>
    <p class="text-sm text-muted">Turns off sliding and fading. It is also on whenever your system asks for less motion.</p>
  </div>

  <section class="flex flex-col gap-1" aria-labelledby="large-heading" data-testid="large-devices">
    <h3 id="large-heading" class="font-medium">Large devices</h3>
    <p class="text-sm text-muted">
      A device over 512 GB needs an extra confirmation before it can be wiped, because it may be an external drive. A device over 4 TB is not offered at all. These
      limits are fixed and cannot be changed here.
    </p>
  </section>
</div>
