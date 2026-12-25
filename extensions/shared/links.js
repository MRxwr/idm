const api = globalThis.browser ?? globalThis.chrome;
const $ = (id) => document.getElementById(id);
const boxes = () => [...$("list").querySelectorAll("input")];

api.storage.local.get({ picked: [] }).then(({ picked }) => {
  for (const url of picked) {
    const label = document.createElement("label");
    const box = document.createElement("input");
    box.type = "checkbox";
    box.value = url;
    label.append(box, url);
    $("list").append(label);
  }
  api.storage.local.remove("picked");
});
$("filter").oninput = () => {
  const q = $("filter").value.toLowerCase();
  boxes().forEach((b) => (b.parentElement.hidden = !b.value.toLowerCase().includes(q)));
};
$("all").onchange = () => boxes().forEach((b) => !b.parentElement.hidden && (b.checked = $("all").checked));
$("go").onclick = async () => {
  const urls = boxes().filter((b) => b.checked).map((b) => b.value);
  if (!urls.length) return;
  const reply = await api.runtime.sendMessage({ type: "addMany", urls });
  $("done").textContent = reply.ok ? `Added ${urls.length}` : reply.error;
};
