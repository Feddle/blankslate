<script lang="ts">
  import { screen, screens, type Screen } from "../state/screen.svelte";

  let tabs: HTMLButtonElement[] = [];

  function select(id: Screen, focus = false) {
    screen.current = id;
    if (focus) tabs[screens.findIndex((s) => s.id === id)]?.focus();
  }

  // Automatic activation: arrows move focus and select, as in the ARIA tabs pattern.
  function onkeydown(e: KeyboardEvent) {
    const i = screens.findIndex((s) => s.id === screen.current);
    let to = -1;
    if (e.key === "ArrowRight") to = (i + 1) % screens.length;
    else if (e.key === "ArrowLeft") to = (i - 1 + screens.length) % screens.length;
    else if (e.key === "Home") to = 0;
    else if (e.key === "End") to = screens.length - 1;
    if (to < 0) return;
    e.preventDefault();
    select(screens[to]!.id, true);
  }
</script>

<div role="tablist" aria-label="Screens" class="flex gap-1" {onkeydown} tabindex="-1">
  {#each screens as s, i (s.id)}
    <button
      bind:this={tabs[i]}
      type="button"
      role="tab"
      id={`tab-${s.id}`}
      aria-selected={screen.current === s.id}
      aria-controls="screen-panel"
      tabindex={screen.current === s.id ? 0 : -1}
      class={`rounded-sm px-3 py-1.5 text-sm font-medium ${screen.current === s.id ? "bg-accent text-[var(--on-accent)]" : "text-muted hover:text-text"}`}
      onclick={() => select(s.id)}
    >
      {s.label}
    </button>
  {/each}
</div>
