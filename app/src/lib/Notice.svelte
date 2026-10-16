<script lang="ts">
  import Loader from "lucide-svelte/icons/loader";
  import TriangleAlert from "lucide-svelte/icons/triangle-alert";

  let {
    kind,
    title,
    detail = "",
  }: { kind: "loading" | "error" | "stale"; title: string; detail?: string } = $props();
</script>

<div
  class={`flex items-start gap-3 rounded-md px-4 py-3 ${kind === "loading" ? "text-muted" : "bg-warn-bg text-warn-fg"}`}
  role={kind === "error" ? "alert" : "status"}
>
  {#if kind !== "loading"}<TriangleAlert size={20} aria-hidden="true" />{:else}<Loader size={20} aria-hidden="true" />{/if}
  <div>
    <p class="font-medium">{title}</p>
    {#if detail}<p class="text-sm">{detail}</p>{/if}
  </div>
</div>
