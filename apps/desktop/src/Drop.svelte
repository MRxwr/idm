<script lang="ts">
  import { engine } from "./engine";
  import { links } from "./format";

  let state = $state<"idle" | "over" | "ok" | "bad">("idle");

  async function drop(e: DragEvent) {
    e.preventDefault();
    const text = e.dataTransfer?.getData("text/uri-list") || e.dataTransfer?.getData("text/plain") || "";
    const urls = links(text);
    try {
      if (!urls.length) throw new Error("no link");
      await engine("add", { urls, folder: null, startAt: null, sha256: null });
      state = "ok";
    } catch {
      state = "bad";
    }
    setTimeout(() => (state = "idle"), 1500);
  }

  function over(e: DragEvent) {
    e.preventDefault();
    state = "over";
  }
</script>

<svelte:window ondrop={drop} ondragover={over} ondragleave={() => (state = "idle")} />

<div class="box {state}" data-tauri-drag-region title="Drag a link here">
  <span data-tauri-drag-region>{state === "ok" ? "✓" : state === "bad" ? "✕" : "↓"}</span>
</div>

<style>
  .box {
    display: grid;
    place-items: center;
    height: 100vh;
    font-size: 40px;
    cursor: move;
    user-select: none;
    background: var(--accent);
    color: var(--on-accent);
  }
  .over { filter: brightness(1.25); }
  .bad { background: var(--bad); }
</style>
