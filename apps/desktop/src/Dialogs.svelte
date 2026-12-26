<script lang="ts">
  import { open } from "@tauri-apps/plugin-dialog";

  interface Row {
    id: number;
    name: string;
    folder: string;
    status: string;
    sha256: string | null;
  }
  let {
    pending,
    removing,
    relinking,
    limiting,
    t,
    run,
    done,
    error,
  }: {
    pending: Row | null;
    removing: Row | null;
    relinking: Row | null;
    limiting: (Row & { speed_limit: number }) | null;
    t: (s: string) => string;
    run: (command: string, args: Record<string, unknown>) => Promise<void>;
    done: () => void;
    error: string;
  } = $props();

  let name = $state("");
  let folder = $state("");
  let sha256 = $state("");
  let link = $state("");
  let kib = $state(0);
  const limited = $derived(limiting?.id);
  $effect(() => {
    if (limited !== undefined) kib = limiting?.speed_limit ?? 0;
  });

  async function setLimit() {
    if (limiting) await run("limit", { id: limiting.id, kib: Math.max(0, Math.floor(kib || 0)) });
    done();
  }

  // Fill the form when a different item starts waiting, not on every refresh.
  const waiting = $derived(pending?.id);
  $effect(() => {
    if (waiting === undefined) return;
    name = pending?.name ?? "";
    folder = pending?.folder ?? "";
    sha256 = pending?.sha256 ?? "";
  });

  const accept = (later: boolean) => pending && run("start", { id: pending.id, name, folder, sha256, later });

  async function choose() {
    const picked = await open({ directory: true, defaultPath: folder });
    if (typeof picked === "string") folder = picked;
  }

  async function remove(deleteFiles: boolean) {
    if (removing) await run("remove", { id: removing.id, deleteFiles });
    done();
  }

  async function relink() {
    if (relinking) await run("set_url", { id: relinking.id, url: link });
    link = "";
    done();
  }
</script>

{#if pending}
  <div class="overlay">
    <form class="dialog" onsubmit={(e) => (e.preventDefault(), accept(false))}>
      <h2>{t("New download")}</h2>
      <label><span>{t("Name")}</span><input type="text" dir="ltr" bind:value={name} /></label>
      <label>
        <span>{t("Save to")}</span>
        <bdi class="path" title={folder}>{folder}</bdi>
        <button type="button" onclick={choose}>{t("Change folder")}</button>
      </label>
      <label><span>SHA-256</span><input type="text" dir="ltr" placeholder={t("Checksum (optional)")} bind:value={sha256} /></label>
      {#if error}<p class="error">{error}</p>{/if}
      <div class="buttons">
        <button type="button" onclick={() => run("remove", { id: pending.id, deleteFiles: false })}>{t("Cancel")}</button>
        <button type="button" onclick={() => accept(true)}>{t("Later")}</button>
        <button class="primary" type="submit">{t("Download")}</button>
      </div>
    </form>
  </div>
{:else if removing}
  <div class="overlay">
    <div class="dialog">
      <h2>{t("Remove")}</h2>
      <bdi class="path">{removing.name}</bdi>
      <div class="buttons">
        <button onclick={done}>{t("Cancel")}</button>
        <button onclick={() => remove(false)}>{t("Remove from list")}</button>
        <button class="danger" onclick={() => remove(true)}>{t("Delete file too")}</button>
      </div>
    </div>
  </div>
{:else if limiting}
  <div class="overlay">
    <form class="dialog" onsubmit={(e) => (e.preventDefault(), setLimit())}>
      <h2>{t("Limit")}</h2>
      <bdi class="path">{limiting.name}</bdi>
      <label><span>{t("Speed limit in KB/s (0 = none)")}</span><input type="number" min="0" bind:value={kib} /></label>
      <div class="buttons">
        <button type="button" onclick={done}>{t("Cancel")}</button>
        <button class="primary" type="submit">{t("Save")}</button>
      </div>
    </form>
  </div>
{:else if relinking}
  <div class="overlay">
    <form class="dialog" onsubmit={(e) => (e.preventDefault(), relink())}>
      <h2>{t("New link")}</h2>
      <bdi class="path">{relinking.name}</bdi>
      <input type="url" dir="ltr" required placeholder="https://" bind:value={link} />
      <div class="buttons">
        <button type="button" onclick={done}>{t("Cancel")}</button>
        <button class="primary" type="submit">{t("Resume")}</button>
      </div>
    </form>
  </div>
{/if}
