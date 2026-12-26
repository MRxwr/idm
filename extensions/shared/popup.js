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
for (const type of ["pick", "videos"]) {
  $(type).onclick = async () => {
    const [tab] = await api.tabs.query({ active: true, currentWindow: true });
    const reply = await api.runtime.sendMessage({ type, tabId: tab.id });
    show(reply, "Opening list…");
    if (reply?.ok) window.close();
  };
}
