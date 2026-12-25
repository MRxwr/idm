const api = globalThis.browser ?? globalThis.chrome;
const $ = (id) => document.getElementById(id);
const show = (reply, good) => ($("status").textContent = reply?.ok ? good : reply?.error || "Not connected");

api.runtime.sendMessage({ type: "ping" }).then((r) => show(r, "Connected to Download Manager"));
api.storage.local.get({ enabled: true }).then((s) => ($("enabled").checked = s.enabled));
$("enabled").onchange = (e) => api.storage.local.set({ enabled: e.target.checked });
$("options").onclick = () => api.runtime.openOptionsPage();
$("add").onsubmit = async (e) => {
  e.preventDefault();
  show(await api.runtime.sendMessage({ type: "add", url: $("url").value }), "Added");
};
$("pick").onclick = async () => {
  const [tab] = await api.tabs.query({ active: true, currentWindow: true });
  show(await api.runtime.sendMessage({ type: "pick", tabId: tab.id }), "Opening list…");
  window.close();
};
