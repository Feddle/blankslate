<script lang="ts">
  import { getContext, onMount } from "svelte";
  import type { Backend } from "../ipc/backend";
  import type { HistoryPage } from "../ipc/bindings";
  import { formatCapacity } from "./display";
  import { formatDuration, formatTime, methodName, outcomeText, verifyText } from "./history";
  import Notice from "./Notice.svelte";

  const backend = getContext<Backend>("backend");

  let query = $state("");
  let page = $state<HistoryPage | null>(null);
  let error = $state<string | null>(null);
  let seq = 0;
  let timer: ReturnType<typeof setTimeout> | undefined;

  // The newest request wins: a slow answer to an older query must not overwrite a newer one.
  async function load() {
    const mine = ++seq;
    try {
      const result = await backend.readHistory(query);
      if (mine !== seq) return;
      page = result;
      error = null;
    } catch (e) {
      if (mine !== seq) return;
      error = e instanceof Error ? e.message : String(e);
    }
  }

  function oninput() {
    clearTimeout(timer);
    timer = setTimeout(load, 200);
  }

  // Refreshed when shown (mount) and when a batch ends.
  onMount(() => {
    load();
    let stop: (() => void) | undefined;
    let gone = false;
    backend
      .onBatchEvent((e) => {
        if (e.event === "ended") load();
      })
      .then((un) => (gone ? un() : (stop = un)))
      .catch(() => {});
    return () => {
      gone = true;
      clearTimeout(timer);
      stop?.();
    };
  });

  const skipped = $derived(page?.skipped ?? 0);
</script>

<h2 class="text-lg font-medium">History</h2>

<div class="flex flex-col gap-1">
  <label for="history-search" class="text-sm text-muted">Search by device tag or serial</label>
  <input
    id="history-search"
    type="search"
    bind:value={query}
    {oninput}
    autocomplete="off"
    class="w-full max-w-md rounded-sm border border-border-strong bg-surface px-3 py-2 text-text"
  />
</div>

{#if error}
  <Notice kind="error" title="Couldn't read the history" detail={error} />
{/if}
{#if skipped > 0}
  <Notice
    kind="stale"
    title={`${skipped} ${skipped === 1 ? "line" : "lines"} could not be read`}
    detail="They are in the history file but are damaged or written by another version. They are left as they are."
  />
{/if}

{#if page === null && error === null}
  <Notice kind="loading" title="Reading the history" />
{:else if page !== null && page.records.length === 0}
  <div class="py-12 text-center text-muted" data-testid="history-empty">
    <p class="text-lg text-text">{query.trim() === "" ? "No wipes recorded yet" : "Nothing matches"}</p>
    <p class="text-sm">
      {query.trim() === "" ? "Every wipe, from the app or the command line, is listed here." : "Try a tag suffix or a serial number."}
    </p>
  </div>
{:else if page !== null}
  <ul class="flex flex-col gap-3" aria-label="Past wipes" data-testid="history-list">
    {#each page.records as r, i (`${r.started}-${r.job_id}-${i}`)}
      {@const out = outcomeText(r.outcome)}
      <li class="rounded-md border border-border bg-surface p-4 shadow-card" data-testid="history-row">
        <div class="flex flex-wrap items-start justify-between gap-2">
          <p class="min-w-0 break-words font-medium">{r.display_tag}</p>
          <p
            class={`rounded-sm px-2 py-0.5 text-sm font-medium ${out.tone === "ok" ? "bg-ok-bg text-ok-fg" : out.tone === "warn" ? "bg-warn-bg text-warn-fg" : "bg-grey-bg text-grey-fg"}`}
          >
            {out.label}
          </p>
        </div>
        {#if r.reason}<p class="text-sm text-muted">{r.reason}</p>{/if}
        <dl class="mt-2 grid grid-cols-1 gap-x-6 gap-y-1 text-sm sm:grid-cols-2">
          <div class="flex gap-2"><dt class="text-muted">Method</dt><dd>{methodName[r.method]}</dd></div>
          <div class="flex gap-2"><dt class="text-muted">Verify</dt><dd>{verifyText(r.verify, r.verify_result)}</dd></div>
          <div class="flex gap-2"><dt class="text-muted">Started</dt><dd title={r.started}>{formatTime(r.started)}</dd></div>
          <div class="flex gap-2"><dt class="text-muted">Ended</dt><dd title={r.ended}>{formatTime(r.ended)}</dd></div>
          <div class="flex gap-2"><dt class="text-muted">Duration</dt><dd>{formatDuration(r.started, r.ended)}</dd></div>
          <div class="flex gap-2">
            <dt class="text-muted">Written</dt>
            <dd>{r.bytes_written === null ? "Nothing" : formatCapacity(r.bytes_written)}</dd>
          </div>
          <div class="flex gap-2">
            <dt class="text-muted">Bad ranges</dt>
            <dd title={r.bad_ranges.map((b) => `offset ${b.off ?? "unknown"}, ${b.len ?? "unknown"} bytes`).join("; ")} data-testid="bad-ranges">
              {r.bad_ranges.length === 0 ? "None" : r.bad_ranges.length}
            </dd>
          </div>
        </dl>
      </li>
    {/each}
  </ul>
{/if}
