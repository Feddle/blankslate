<script lang="ts">
  import { getContext, onMount, tick, untrack } from "svelte";
  import { CommandError, type Backend } from "../ipc/backend";
  import type { BatchPlan, Method, Verify } from "../ipc/bindings";
  import { selection } from "../state/selection.svelte";
  import ConfirmInput from "./ConfirmInput.svelte";
  import { formatCapacity, partitionLabels } from "./display";
  import HoldButton from "./HoldButton.svelte";
  import MethodPicker from "./MethodPicker.svelte";
  import VerifyPicker from "./VerifyPicker.svelte";

  let { onclose, onstarted }: { onclose: () => void; onstarted: (simulated: boolean, batchId: number, plan: BatchPlan) => void } = $props();

  const backend = getContext<Backend>("backend");
  const HOLD_MS = 1500;

  let method = $state<Method>("zero");
  /** The user's (or Settings') choice; null is the method's own default, which the plan reports. */
  let verifyChoice = $state<Verify | null>(null);
  let ready = $state(false);
  let plan = $state<BatchPlan | null>(null);
  let planning = $state(true);
  let planError = $state<string | null>(null);
  let answer = $state("");
  let acks = $state<Record<number, string>>({});
  let simulate = $state(false);
  let startError = $state<string | null>(null);
  let starting = $state(false);
  let notice = $state<string | null>(null);
  let seq = 0;
  let keepNotice = false;
  let lastSignature: string | null = null;
  let dialog: HTMLDivElement | undefined = $state();

  onMount(() => {
    const opener = document.activeElement as HTMLElement | null;
    dialog?.focus();
    backend
      .getSettings()
      .then((loaded) => {
        method = loaded.settings.method ?? "zero";
        verifyChoice = loaded.settings.verify ?? null;
        if (loaded.notice) notice = `${loaded.notice} The defaults are in use.`;
      })
      .catch(() => {
        notice = "Your saved settings could not be read, so the default method and verification are in use.";
      })
      .finally(() => (ready = true));
    return () => opener?.focus();
  });

  $effect(() => {
    if (!ready) return;
    const ids = selection.byIds;
    const signature = selection.signature;
    const m = method;
    const v = verifyChoice;
    untrack(() => void replan(ids, signature, m, v));
  });

  async function replan(ids: string[], signature: string, m: Method, v: Verify | null) {
    const mine = ++seq;
    if (lastSignature !== null && signature !== lastSignature) {
      answer = "";
      acks = {};
      if (!keepNotice) notice = "The selection changed, so your confirmation was cleared. Check the list and confirm again.";
    }
    keepNotice = false;
    lastSignature = signature;
    startError = null;
    if (ids.length === 0) {
      onclose();
      return;
    }
    planning = true;
    try {
      const p = await backend.planBatch(ids, m, v);
      if (mine !== seq) return;
      plan = p;
      planError = null;
    } catch (e) {
      if (mine !== seq) return;
      if (e instanceof CommandError && e.detail.kind === "discard_unsupported") {
        method = "zero";
        return;
      }
      if (e instanceof CommandError && (e.detail.kind === "not_connected" || e.detail.kind === "not_wipeable")) {
        const tag = selection.dropById(e.detail.by_id);
        if (tag !== null) {
          // The selection changed, so the effect re-plans (or closes the sheet when nothing is left).
          notice = `${tag} is no longer available and was removed from the selection. Check the list and confirm again.`;
          answer = "";
          acks = {};
          keepNotice = true;
          return;
        }
      }
      plan = null;
      planError = e instanceof Error ? e.message : String(e);
    }
    planning = false;
  }

  const large = $derived(plan?.devices.filter((d) => d.large) ?? []);
  const verify = $derived(verifyChoice ?? plan?.verify ?? "full");
  const discardWhy = $derived.by(() => {
    if (plan === null) return null;
    const no = plan.devices.filter((d) => !d.discard_supported);
    if (no.length === 0) return null;
    return `Hardware discard is not offered: ${no.map((d) => d.device.display_tag).join(", ")} ${no.length === 1 ? "does" : "do"} not advertise it.`;
  });
  const prompt = $derived.by(() => {
    const n = plan?.devices.length ?? 0;
    return n === 1 ? "Type 1, or the last four characters of the tag, to erase 1 device" : `Type ${n} to erase ${n} devices`;
  });
  // The UI only enables the button, and only on the shape the prompt asks for (digits as long as the count, or four
  // characters for one device); whether the answer is right is the core's check, at `startBatch` (invariant 3).
  const answerShaped = $derived.by(() => {
    const n = plan?.devices.length ?? 0;
    const t = answer.trim();
    if (n === 1 && t.length === 4) return true;
    return /^\d+$/.test(t) && t.length === String(n).length;
  });
  const canStart = $derived(
    plan !== null && !planning && !starting && answerShaped && large.every((d) => (acks[d.job_id] ?? "").trim() !== ""),
  );

  async function begin() {
    if (plan === null || starting) return;
    starting = true;
    startError = null;
    try {
      const list = large.map((d) => ({ job_id: d.job_id, answer: acks[d.job_id] ?? "" }));
      const batchId = await backend.startBatch(plan.plan_id, answer, list, simulate);
      onstarted(simulate, batchId, plan);
    } catch (e) {
      startError = e instanceof Error ? e.message : String(e);
      if (e instanceof CommandError && (e.detail.kind === "devices_changed" || e.detail.kind === "plan_not_current")) {
        answer = "";
        acks = {};
        const message = startError;
        void replan(selection.byIds, selection.signature, method, verifyChoice);
        startError = message; // the re-plan clears the error; this one explains why the answer went
      }
    } finally {
      starting = false;
    }
    // A keyboard user who held Space or Enter keeps their place on the button after a refusal.
    await tick();
    if (startError !== null) dialog?.querySelector<HTMLElement>("[data-hold-button]:not([disabled])")?.focus();
  }

  function close() {
    if (!starting) onclose();
  }

  function onkeydown(e: KeyboardEvent) {
    if (e.key === "Escape") {
      e.preventDefault();
      close();
    } else if (e.key === "Tab" && dialog) {
      const items = [...dialog.querySelectorAll<HTMLElement>("button, input, [tabindex]:not([tabindex='-1'])")].filter((el) => !(el as HTMLButtonElement).disabled);
      const first = items[0];
      const last = items[items.length - 1];
      if (first === undefined || last === undefined) return;
      const here = document.activeElement;
      if (e.shiftKey && (here === first || here === dialog)) {
        e.preventDefault();
        last.focus();
      } else if (!e.shiftKey && here === last) {
        e.preventDefault();
        first.focus();
      }
    }
  }
</script>

<svelte:window {onkeydown} />

<div class="fixed inset-0 z-50 flex items-center justify-center bg-black/50 p-4">
  <div
    bind:this={dialog}
    role="dialog"
    aria-modal="true"
    aria-labelledby="erase-title"
    tabindex="-1"
    class="flex max-h-full w-full max-w-2xl flex-col rounded-lg border border-border bg-surface shadow-card"
  >
    <div class="flex flex-col gap-4 overflow-y-auto p-5">
      <h2 id="erase-title" class="text-xl font-semibold">{simulate ? "Simulate erasing" : "Erase"} {plan?.devices.length ?? selection.size} {(plan?.devices.length ?? selection.size) === 1 ? "device" : "devices"}</h2>

      {#if notice}<p class="rounded-sm bg-warn-bg px-3 py-2 text-sm text-warn-fg" role="status">{notice}</p>{/if}
      {#if planError}<p class="rounded-sm bg-warn-bg px-3 py-2 text-sm text-warn-fg" role="alert">{planError}</p>{/if}

      <ul class="flex flex-col gap-2" aria-label="Devices to erase">
        {#each plan?.devices ?? [] as d (d.job_id)}
          <li class="rounded-sm border border-border px-3 py-2 text-sm">
            <p class="font-medium">{d.device.display_tag}</p>
            <p class="text-muted">{formatCapacity(d.device.fingerprint.capacity_bytes)}</p>
            {#each partitionLabels(d.device) as label, i (i)}<p class="truncate">{label}</p>{/each}
          </li>
        {/each}
      </ul>

      {#if plan}
        <MethodPicker methods={plan.methods} bind:value={method} {discardWhy} />
        <VerifyPicker value={verify} onchange={(v) => (verifyChoice = v)} />
        <p class="text-sm text-muted">{plan.flash_note}</p>

        {#each large as d (d.job_id)}
          <div class="flex flex-col gap-1 rounded-sm bg-warn-bg p-3 text-warn-fg">
            <p class="text-sm">{d.device.display_tag}: This is larger than a typical stick — it may be an external drive.</p>
            <ConfirmInput id={`large-${d.job_id}`} prompt={`Type "large" to confirm erasing ${d.device.display_tag}`} bind:value={acks[d.job_id]} />
          </div>
        {/each}

        <div class="flex flex-col gap-1"><ConfirmInput id="confirm-answer" {prompt} bind:value={answer} /></div>

        <label class="flex items-center gap-2 text-sm">
          <input type="checkbox" bind:checked={simulate} />
          Simulate (nothing is opened, written or recorded)
        </label>
      {/if}

      {#if startError}<p class="rounded-sm bg-warn-bg px-3 py-2 text-sm font-medium text-warn-fg" role="alert">{startError}</p>{/if}
    </div>

    <div class="flex flex-wrap items-center justify-between gap-3 border-t border-border p-4">
      <p id="hold-help" class="text-sm text-muted">Hold the button, or hold Space or Enter, for 1.5 seconds.</p>
      <div class="flex gap-2">
        <button type="button" class="rounded-md border border-border-strong px-4 py-3 text-base" onclick={close} disabled={starting}>Cancel</button>
        <HoldButton label={simulate ? "Hold to simulate" : "Hold to erase"} disabled={!canStart} holdMs={HOLD_MS} describedBy="hold-help" onhold={begin} />
      </div>
    </div>
  </div>
</div>
