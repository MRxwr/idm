<script lang="ts">
  import { invoke } from "@tauri-apps/api/core";
  import { open } from "@tauri-apps/plugin-dialog";
  import { onMount } from "svelte";
  import { duration, links, size } from "./format";

  type Status = "queued" | "downloading" | "pausing" | "paused" | "completed" | "failed";
  interface Item {
    id: number;
    name: string;
    status: Status;
    downloaded: number;
    total: number | null;
    connections: number;
    error: string | null;
  }
  type Filter = "all" | "active" | "completed" | "paused" | "failed";

  const filters: [Filter, string][] = [
    ["all", "All downloads"],
    ["active", "Active"],
    ["completed", "Completed"],
    ["paused", "Paused"],
    ["failed", "Failed"],
  ];

  let items = $state<Item[]>([]);
  let speeds = $state<Record<number, number>>({});
  let filter = $state<Filter>("all");
  let search = $state("");
  let input = $state("");
  let folder = $state("");
  let message = $state("");
  let box: HTMLTextAreaElement;

  const matches = (i: Item, f: Filter) =>
    f === "all" ||
    (f === "active" ? ["queued", "downloading", "pausing"].includes(i.status) : i.status === f);
  const shown = $derived(
    items.filter((i) => matches(i, filter) && i.name.toLowerCase().includes(search.toLowerCase())),
  );
  const totalSpeed = $derived(Object.values(speeds).reduce((a, b) => a + b, 0));

  let last: Record<number, { bytes: number; at: number }> = {};
  async function refresh() {
    const next = await invoke<Item[]>("list");
    const now = performance.now();
    const rates: Record<number, number> = {};
    for (const i of next) {
      const prev = last[i.id];
      if (i.status === "downloading" && prev && prev.bytes > 0) {
        const rate = Math.max(0, i.downloaded - prev.bytes) / ((now - prev.at) / 1000);
        // Smoothed so the number does not jump.
        rates[i.id] = speeds[i.id] ? speeds[i.id] * 0.6 + rate * 0.4 : rate;
      }
      last[i.id] = { bytes: i.downloaded, at: now };
    }
    speeds = rates;
    items = next;
  }

  async function run(command: string, args: Record<string, unknown>) {
    try {
      await invoke(command, args);
      message = "";
    } catch (e) {
      message = String(e);
    }
    await refresh();
  }

  async function add(text = input) {
    const urls = links(text);
    if (!urls.length) {
      message = "Paste a link that starts with http:// or https://";
      return;
    }
    await run("add", { urls, folder });
    if (!message) input = "";
  }

  async function chooseFolder() {
    const picked = await open({ directory: true, defaultPath: folder });
    if (typeof picked === "string") folder = picked;
  }

  function drop(e: DragEvent) {
    e.preventDefault();
    const text = e.dataTransfer?.getData("text/uri-list") || e.dataTransfer?.getData("text/plain");
    if (text) add(text);
  }

  function keys(e: KeyboardEvent) {
    if (e.ctrlKey && e.key.toLowerCase() === "n") {
      e.preventDefault();
      box.focus();
    }
  }

  onMount(() => {
    invoke<string>("default_folder").then((f) => (folder = f));
    refresh();
    const timer = setInterval(refresh, 500);
    return () => clearInterval(timer);
  });
</script>

<svelte:window ondrop={drop} ondragover={(e) => e.preventDefault()} onkeydown={keys} />

<div class="shell">
  <aside>
    <h1>Download Manager</h1>
    <nav>
      {#each filters as [key, label]}
        <button class:on={filter === key} onclick={() => (filter = key)}>
          <span>{label}</span>
          <span class="count">{items.filter((i) => matches(i, key)).length}</span>
        </button>
      {/each}
    </nav>
    <p class="speed">{size(totalSpeed)}/s</p>
  </aside>

  <main>
    <form onsubmit={(e) => (e.preventDefault(), add())}>
      <textarea
        bind:this={box}
        bind:value={input}
        rows="2"
        placeholder="Paste one or more links, or drag a link here"
        onkeydown={(e) => {
          if (e.key === "Enter" && !e.shiftKey) {
            e.preventDefault();
            add();
          }
        }}
      ></textarea>
      <button class="primary" type="submit">Download</button>
    </form>
    <div class="row">
      <span class="muted path" title={folder}>Save to {folder}</span>
      <button onclick={chooseFolder}>Change folder</button>
      <input type="search" placeholder="Search" bind:value={search} />
    </div>
    {#if message}<p class="error" role="alert">{message}</p>{/if}

    <ul>
      {#each shown as i (i.id)}
        {@const percent = i.total ? Math.min(100, (i.downloaded / i.total) * 100) : 0}
        <li>
          <div class="info">
            <strong title={i.name}>{i.name}</strong>
            <div
              class="bar"
              class:done={i.status === "completed"}
              class:bad={i.status === "failed"}
              role="progressbar"
              aria-valuenow={Math.round(percent)}
            >
              <div style:width="{i.status === 'completed' ? 100 : percent}%"></div>
            </div>
            <span class="muted">
              {#if i.status === "failed"}
                <span class="error">{i.error}</span>
              {:else}
                {size(i.downloaded)}{i.total ? ` of ${size(i.total)} (${Math.floor(percent)}%)` : ""}
                {#if i.status === "downloading"}
                  · {size(speeds[i.id] ?? 0)}/s · {i.connections} connections
                  {#if i.total && speeds[i.id]}· {duration((i.total - i.downloaded) / speeds[i.id])} left{/if}
                {:else}
                  · {i.status}
                {/if}
              {/if}
            </span>
          </div>
          <div class="actions">
            {#if i.status === "downloading" || i.status === "queued"}
              <button onclick={() => run("pause", { id: i.id })}>Pause</button>
            {:else if i.status === "paused" || i.status === "failed"}
              <button onclick={() => run("resume", { id: i.id })}>
                {i.status === "failed" ? "Retry" : "Resume"}
              </button>
            {:else if i.status === "completed"}
              <button onclick={() => run("show_in_folder", { id: i.id })}>Show in folder</button>
            {/if}
            <button onclick={() => run("remove", { id: i.id })}>Remove</button>
          </div>
        </li>
      {:else}
        <li class="empty muted">
          {items.length ? "Nothing matches." : "No downloads yet. Paste a link above to start."}
        </li>
      {/each}
    </ul>
  </main>
</div>
