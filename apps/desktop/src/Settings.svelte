<script lang="ts">
  import Logins from "./Logins.svelte";
  import type { Config } from "./types";

  let {
    config,
    t,
    save,
    close,
  }: { config: Config; t: (s: string) => string; save: (c: Config) => void; close: () => void } =
    $props();

  // A copy, so that Cancel discards the edits.
  // svelte-ignore state_referenced_locally
  let draft = $state({ ...config });

  const clock = (m: number) => `${String(Math.floor(m / 60)).padStart(2, "0")}:${String(m % 60).padStart(2, "0")}`;
  const minutes = (v: string) => v.split(":").reduce((h, m) => h * 60 + Number(m), 0);

  const numbers = [
    ["max_active", "Downloads at the same time", 1, 10],
    ["connections", "Connections per file", 1, 32],
    ["speed_limit", "Speed limit in KB/s (0 = none)", 0, 10000000],
  ] as const;
  const toggles = [
    ["category_folders", "Sort new files into category folders"],
    ["resume_on_start", "Resume unfinished downloads on start"],
    ["close_to_tray", "Keep downloading in the background when closed"],
    ["notifications", "Notifications"],
    ["start_with_windows", "Start with Windows"],
    ["confirm_downloads", "Ask before starting a download"],
    ["clipboard_watch", "Offer to download copied links"],
    ["keep_awake", "Keep the PC awake while downloading"],
    ["scan_downloads", "Scan finished files with Windows Defender"],
    ["auto_extract", "Unpack ZIP files after downloading"],
    ["floating_box", "Floating box for dragging links"],
    ["schedule_enabled", "Different speed limit at certain hours"],
  ] as const;
</script>

<svelte:window onkeydown={(e) => e.key === "Escape" && close()} />

<div class="overlay">
  <form class="dialog" onsubmit={(e) => (e.preventDefault(), save($state.snapshot(draft)))}>
    <h2>{t("Settings")}</h2>
    {#each numbers as [key, label, min, max]}
      <label>
        <span>{t(label)}</span>
        <input type="number" {min} {max} required bind:value={draft[key]} />
      </label>
    {/each}
    {#each toggles as [key, label]}
      <label>
        <span>{t(label)}</span>
        <input type="checkbox" bind:checked={draft[key]} />
      </label>
    {/each}
    {#if draft.schedule_enabled}
      <label>
        <span>{t("From")}</span>
        <input type="time" value={clock(draft.schedule_from)} onchange={(e) => (draft.schedule_from = minutes(e.currentTarget.value))} />
      </label>
      <label>
        <span>{t("To")}</span>
        <input type="time" value={clock(draft.schedule_to)} onchange={(e) => (draft.schedule_to = minutes(e.currentTarget.value))} />
      </label>
      <label>
        <span>{t("Limit in those hours, KB/s (0 = none)")}</span>
        <input type="number" min="0" required bind:value={draft.schedule_limit} />
      </label>
    {/if}
    <label>
      <span>{t("Proxy")}</span>
      <input type="text" dir="ltr" placeholder="http://host:port" bind:value={draft.proxy} />
    </label>
    <label>
      <span>{t("Language")}</span>
      <select bind:value={draft.language}>
        <option value="en">English</option>
        <option value="ar">العربية</option>
      </select>
    </label>
    <Logins {t} />
    <div class="buttons">
      <button type="button" onclick={close}>{t("Cancel")}</button>
      <button class="primary" type="submit">{t("Save")}</button>
    </div>
  </form>
</div>
