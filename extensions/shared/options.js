/* global DEFAULTS */
const api = globalThis.browser ?? globalThis.chrome;
const $ = (id) => document.getElementById(id);
const fields = ["minSizeMB", "extensions", "excluded", "sendCookies"];
const prop = (id) => ($(id).type === "checkbox" ? "checked" : "value");

api.storage.local.get(DEFAULTS).then((s) => fields.forEach((id) => ($(id)[prop(id)] = s[id])));
$("save").onclick = async () => {
  const values = Object.fromEntries(fields.map((id) => [id, $(id)[prop(id)]]));
  values.minSizeMB = Math.max(0, Number(values.minSizeMB) || 0);
  await api.storage.local.set(values);
  $("done").textContent = "Saved";
};
