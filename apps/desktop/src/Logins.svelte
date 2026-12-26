<script lang="ts">
  import { onMount } from "svelte";
  import { engine } from "./engine";

  let { t }: { t: (s: string) => string } = $props();

  let saved = $state<[string, string][]>([]);
  let site = $state("");
  let user = $state("");
  let password = $state("");
  let message = $state("");

  const refresh = async () => (saved = await engine<[string, string][]>("logins"));
  onMount(() => void refresh().catch((e) => (message = String(e))));

  async function change(command: string, args: Record<string, unknown>) {
    try {
      await engine(command, args);
      message = "";
      await refresh();
      return true;
    } catch (e) {
      message = String(e);
      return false;
    }
  }

  async function add() {
    if (await change("save_login", { site, user, password })) site = user = password = "";
  }

  // These fields sit inside the settings form, so Enter must not save the settings.
  function enter(e: KeyboardEvent) {
    if (e.key === "Enter") {
      e.preventDefault();
      add();
    }
  }
</script>

<fieldset>
  <legend>{t("Site logins")}</legend>
  {#each saved as [host, name]}
    <div class="row">
      <bdi class="path">{host} · {name}</bdi>
      <button type="button" onclick={() => change("delete_login", { host })}>{t("Remove")}</button>
    </div>
  {/each}
  <input type="text" dir="ltr" placeholder="example.com" bind:value={site} onkeydown={enter} />
  <input type="text" dir="ltr" autocomplete="off" placeholder={t("User name")} bind:value={user} onkeydown={enter} />
  <input type="password" dir="ltr" autocomplete="new-password" placeholder={t("Password")} bind:value={password} onkeydown={enter} />
  <button type="button" onclick={add}>{t("Add login")}</button>
  {#if message}<p class="error">{message}</p>{/if}
</fieldset>
