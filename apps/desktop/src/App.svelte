<script lang="ts">
  import { invoke } from "@tauri-apps/api/core";
  import { getCurrentWindow } from "@tauri-apps/api/window";
  import { engine } from "./engine";
  import { open } from "@tauri-apps/plugin-dialog";
  import { onMount } from "svelte";
  import { duration, links, size } from "./format";
  import { translate, translateNote } from "./i18n";
  import Settings from "./Settings.svelte";
  import Dialogs from "./Dialogs.svelte";
  import type { Config } from "./types";

  type Status = "confirm" | "scheduled" | "queued" | "downloading" | "pausing" | "paused" | "completed" | "failed";
  interface Item {
    id: number;
    name: string;
    status: Status;
    downloaded: number;
    total: number | null;
    connections: number;
    error: string | null;
    category: string;
    segments: [number, number, number][];
    added_at: number;
    start_at: number | null;
    folder: string;
    sha256: string | null;
    speed_limit: number;
    note: string | null;
  }
  type Filter = string;

  const filters: [Filter, string][] = [
    ["all", "All downloads"],
    ["active", "Active"],
    ["completed", "Completed"],
    ["paused", "Paused"],
    ["failed", "Failed"],
    ["scheduled", "Scheduled"],
  ];
  const categories = ["Archives", "Videos", "Music", "Documents", "Programs", "Images", "Other"];

  let items = $state<Item[]>([]);
  let speeds = $state<Record<number, number>>({});
  let filter = $state<Filter>("all");
  let search = $state("");
  let input = $state("");
  let folder = $state("");
  let config = $state<Config | null>(null);
  let showSettings = $state(false);
  let later = $state("");
  let sort = $state("queue");
  let checksum = $state("");
  let removing = $state<Item | null>(null);
  let relinking = $state<Item | null>(null);
  let limiting = $state<Item | null>(null);
  let power = $state<{ action: string; deadline: number | null }>({ action: "none", deadline: null });
  let clock = $state(Date.now());
  const pending = $derived(items.find((i) => i.status === "confirm") ?? null);
  let history = $state<number[]>(Array(120).fill(0));
  const t = (text: string) => translate(config?.language ?? "en", text);
  let message = $state("");
  let box: HTMLTextAreaElement;

  const matches = (i: Item, f: Filter) =>
    f === "all" ||
    i.category === f ||
    (f === "active" ? ["queued", "downloading", "pausing"].includes(i.status) : i.status === f);
  const order: Record<string, (a: Item, b: Item) => number> = {
    queue: () => 0,
    newest: (a, b) => b.id - a.id,
    name: (a, b) => a.name.localeCompare(b.name),
    size: (a, b) => (b.total ?? 0) - (a.total ?? 0),
    progress: (a, b) => b.downloaded / (b.total || 1) - a.downloaded / (a.total || 1),
  };
  const shown = $derived(
    items
      .filter((i) => matches(i, filter) && i.name.toLowerCase().includes(search.toLowerCase()))
      .sort(order[sort]),
  );
  const graph = $derived.by(() => {
    const max = Math.max(...history, 1);
    return history.map((v, x) => `${x},${30 - (v / max) * 28}`).join(" ");
  });
  const totalSpeed = $derived(Object.values(speeds).reduce((a, b) => a + b, 0));

  let connected = false;
  let last: Record<number, { bytes: number; at: number }> = {};
  async function refresh() {
    let next: Item[];
    try {
      next = await engine<Item[]>("list");
      // Drop the "not running" note shown while the engine was still starting.
      if (!connected) message = "";
      connected = true;
    } catch (e) {
      // Quit was chosen in the tray: close the window too.
      if (connected) await getCurrentWindow().close();
      message = String(e);
      return;
    }
    config ??= await engine<Config>("settings");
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
    power = await engine<typeof power>("power").catch(() => power);
    clock = Date.now();
    history = [...history.slice(1), Object.values(rates).reduce((a, b) => a + b, 0)];
  }

  async function run(command: string, args: Record<string, unknown>) {
    try {
      if (command === "show_in_folder") await invoke(command, args);
      else await engine(command, args);
      message = "";
    } catch (e) {
      message = String(e);
    }
    await refresh();
  }

  async function add(text = input) {
    const urls = links(text);
    if (!urls.length) {
      message = t("Paste a link that starts with http:// or https://");
      return;
    }
    const startAt = later ? Math.floor(new Date(later).getTime() / 1000) : null;
    await run("add", { urls, folder: folder || null, startAt, sha256: checksum || null });
    if (!message) {
      input = "";
      later = "";
      checksum = "";
    }
  }

  async function chooseFolder() {
    const picked = await open({ directory: true, defaultPath: folder || config?.folder });
    if (typeof picked === "string") folder = picked;
  }

  async function save(next: Config) {
    await run("save_settings", { settings: next });
    if (!message) {
      config = next;
      folder = "";
      showSettings = false;
    }
  }

  $effect(() => {
    document.documentElement.dir = config?.language === "ar" ? "rtl" : "ltr";
    document.documentElement.lang = config?.language ?? "en";
  });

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
    refresh();
    const timer = setInterval(refresh, 500);
    return () => clearInterval(timer);
  });
</script>

<svelte:window ondrop={drop} ondragover={(e) => e.preventDefault()} onkeydown={keys} />

<div class="shell">
  <aside>
    <h1>{t("Download Manager")}</h1>
    <nav>
      {#each filters as [key, label]}
        <button class:on={filter === key} onclick={() => (filter = key)}>
          <span>{t(label)}</span>
          <span class="count">{items.filter((i) => matches(i, key)).length}</span>
        </button>
      {/each}
      <h2>{t("Categories")}</h2>
      {#each categories.filter((c) => items.some((i) => i.category === c)) as c}
        <button class:on={filter === c} onclick={() => (filter = c)}>
          <span>{t(c)}</span>
          <span class="count">{items.filter((i) => i.category === c).length}</span>
        </button>
      {/each}
    </nav>
    <div class="foot">
      <svg viewBox="0 0 119 30" preserveAspectRatio="none" aria-hidden="true">
        <polyline points={graph} />
      </svg>
      <p class="speed" dir="ltr">{size(totalSpeed)}/s</p>
      <label class="muted when">
        {t("When finished")}
        <select value={power.action} onchange={(e) => run("when_finished", { action: e.currentTarget.value })}>
          <option value="none">{t("Do nothing")}</option>
          <option value="sleep">{t("Sleep")}</option>
          <option value="shutdown">{t("Shut down")}</option>
        </select>
      </label>
      <button onclick={() => (showSettings = true)}>{t("Settings")}</button>
    </div>
  </aside>

  <main>
    <form onsubmit={(e) => (e.preventDefault(), add())}>
      <textarea
        bind:this={box}
        bind:value={input}
        rows="2"
        placeholder={t("Paste one or more links, or drag a link here")}
        onkeydown={(e) => {
          if (e.key === "Enter" && !e.shiftKey) {
            e.preventDefault();
            add();
          }
        }}
      ></textarea>
      <button class="primary" type="submit">{t("Download")}</button>
    </form>
    <div class="row">
      <span class="muted path" title={folder || config?.folder}
        >{t("Save to")} <bdi>{folder || config?.folder}</bdi></span
      >
      <button onclick={chooseFolder}>{t("Change folder")}</button>
    </div>
    <div class="row">
      <label class="muted">{t("Start later at")} <input type="datetime-local" bind:value={later} /></label>
      <input class="sum" dir="ltr" placeholder="SHA-256" title={t("Checksum (optional)")} bind:value={checksum} />
      <span class="grow"></span>
      <select bind:value={sort} aria-label={t("Sort by")}>
        <option value="queue">{t("Queue order")}</option>
        <option value="newest">{t("Newest")}</option>
        <option value="name">{t("Name")}</option>
        <option value="size">{t("Size")}</option>
        <option value="progress">{t("Progress")}</option>
      </select>
      <input type="search" placeholder={t("Search")} bind:value={search} />
    </div>
    {#if message}<p class="error" role="alert">{message}</p>{/if}
    {#if power.deadline}
      <div class="banner" role="alert">
        <span>
          {t(power.action === "sleep" ? "The PC will sleep in" : "The PC will shut down in")}
          <bdi>{Math.max(0, Math.round(power.deadline - clock / 1000))}s</bdi>
        </span>
        <button class="primary" onclick={() => run("when_finished", { action: "none" })}>{t("Cancel")}</button>
      </div>
    {/if}

    <ul>
      {#each shown as i (i.id)}
        {@const percent = i.total ? Math.min(100, (i.downloaded / i.total) * 100) : 0}
        <li>
          <div class="info">
            <strong title={i.name}>{i.name}</strong>
            <div
              dir={i.segments.length > 1 ? "ltr" : undefined}
              class="bar"
              class:done={i.status === "completed"}
              class:bad={i.status === "failed"}
              role="progressbar"
              aria-valuenow={Math.round(percent)}
            >
              {#if i.status === "downloading" && i.total && i.segments.length > 1}
                {#each i.segments as [start, , done]}
                  <div
                    class="segment"
                    style:left="{(start / i.total) * 100}%"
                    style:width="{(done / i.total) * 100}%"
                  ></div>
                {/each}
              {:else}
                <div style:width="{i.status === 'completed' ? 100 : percent}%"></div>
              {/if}
            </div>
            <span class="muted">
              {#if i.status === "failed"}
                <span class="error">{i.error}</span>
              {:else}
                {#if i.note}<strong class="note">{translateNote(config?.language ?? "en", i.note)}</strong> ·{/if}
                <bdi>{size(i.downloaded)}</bdi>
                {#if i.total}{t("of")} <bdi>{size(i.total)}</bdi> ({Math.floor(percent)}%){/if}
                {#if i.status === "downloading"}
                  · <bdi>{size(speeds[i.id] ?? 0)}/s</bdi> · {i.connections} {t("connections")}
                  {#if i.total && speeds[i.id]}
                    · <bdi>{duration((i.total - i.downloaded) / speeds[i.id])}</bdi> {t("left")}
                  {/if}
                {:else}
                  · {t(i.status)}
                  {#if i.status === "scheduled" && i.start_at}
                    · <bdi>{new Date(i.start_at * 1000).toLocaleString()}</bdi>
                  {/if}
                {/if}
              {/if}
            </span>
          </div>
          <div class="actions">
            {#if i.status === "downloading" || i.status === "queued"}
              <button onclick={() => run("pause", { id: i.id })}>{t("Pause")}</button>
            {:else if i.status === "paused" || i.status === "failed" || i.status === "scheduled"}
              <button onclick={() => run("resume", { id: i.id })}>
                {t(i.status === "failed" ? "Retry" : i.status === "scheduled" ? "Start now" : "Resume")}
              </button>
            {:else if i.status === "completed"}
              <button onclick={() => run("show_in_folder", { id: i.id })}>{t("Show in folder")}</button>
            {/if}
            {#if i.status === "failed" || i.status === "paused"}
              <button onclick={() => (relinking = i)}>{t("New link")}</button>
            {/if}
            {#if i.status !== "completed"}
              <button onclick={() => (limiting = i)}>
                {i.speed_limit ? `≤ ${i.speed_limit} KB/s` : t("Limit")}
              </button>
            {/if}
            {#if sort === "queue" && filter === "all" && !search}
              <button aria-label={t("Move up")} title={t("Move up")} onclick={() => run("shift", { id: i.id, up: true })}>↑</button>
              <button aria-label={t("Move down")} title={t("Move down")} onclick={() => run("shift", { id: i.id, up: false })}>↓</button>
            {/if}
            <button onclick={() => (removing = i)}>{t("Remove")}</button>
          </div>
        </li>
      {:else}
        <li class="empty muted">
          {t(items.length ? "Nothing matches." : "No downloads yet. Paste a link above to start.")}
        </li>
      {/each}
    </ul>
  </main>
</div>

<Dialogs
  {pending}
  {removing}
  {relinking}
  {limiting}
  {t}
  {run}
  done={() => {
    removing = null;
    relinking = null;
    limiting = null;
  }}
  error={message}
/>

{#if showSettings && config}
  <Settings {config} {t} {save} close={() => (showSettings = false)} />
{/if}
