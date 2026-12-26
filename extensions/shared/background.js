/* global DEFAULTS, shouldCapture, isWeb */
if (typeof importScripts === "function") importScripts("filters.js");

const HOST = "com.mrxwr.downloadmanager";
const api = globalThis.browser ?? globalThis.chrome;

const settings = async () => ({ ...DEFAULTS, ...(await api.storage.local.get(DEFAULTS)) });

async function native(message) {
  try {
    return await api.runtime.sendNativeMessage(HOST, message);
  } catch (e) {
    return { ok: false, error: "The Download Manager app is not available. " + e.message };
  }
}

// Cookies are read only for the link being downloaded and are never stored by the extension.
async function headersFor(url, referrer) {
  const headers = { userAgent: navigator.userAgent };
  if (isWeb(referrer)) headers.referer = referrer;
  if ((await settings()).sendCookies) {
    const cookies = await api.cookies.getAll({ url });
    if (cookies.length) headers.cookie = cookies.map((c) => `${c.name}=${c.value}`).join("; ");
  }
  return headers;
}

async function send(url, referrer, fileName) {
  const message = { type: "add", url, ...(await headersFor(url, referrer)) };
  if (fileName) message.fileName = fileName;
  return native(message);
}

function flash(ok) {
  api.action.setBadgeText({ text: ok ? "✓" : "!" });
  api.action.setBadgeBackgroundColor({ color: ok ? "#0f766e" : "#b42318" });
  setTimeout(() => api.action.setBadgeText({ text: "" }), 3000);
}

api.downloads.onCreated.addListener(async (item) => {
  if (!shouldCapture(item, await settings())) return;
  try {
    await api.downloads.pause(item.id);
  } catch {
    return; // Already finished: leave it with the browser.
  }
  let reply;
  try {
    const name = item.filename ? item.filename.split(/[\\/]/).pop() : undefined;
    reply = await send(item.finalUrl || item.url, item.referrer, name);
  } catch (e) {
    reply = { ok: false, error: e.message };
  }
  // The browser download is cancelled only after the app has accepted it.
  if (reply?.ok) {
    await api.downloads.cancel(item.id);
    await api.downloads.erase({ id: item.id });
  } else {
    await api.downloads.resume(item.id);
  }
  flash(!!reply?.ok);
});

api.runtime.onInstalled.addListener(() => {
  api.contextMenus.create({
    id: "one",
    title: "Download with Download Manager",
    contexts: ["link", "image", "video", "audio"],
  });
  api.contextMenus.create({ id: "many", title: "Download links on this page…", contexts: ["page"] });
});

// Only videos that are plain files. Streamed players (blob:, HLS, DASH) are not supported.
async function pickLinks(tabId, videos = false) {
  const [result] = await api.scripting.executeScript({
    target: { tabId },
    args: [videos],
    func: (videos) => {
      const found = videos
        ? [...document.querySelectorAll("video, video source")].map((v) => v.currentSrc || v.src)
        : [...document.querySelectorAll("a[href]")].map((a) => a.href);
      return [...new Set(found)];
    },
  });
  await api.storage.local.set({ picked: result.result.filter((u) => /^https?:/i.test(u)).slice(0, 500) });
  if (videos && !result.result.some((u) => /^https?:/i.test(u))) {
    return { ok: false, error: "No downloadable video file on this page." };
  }
  await api.tabs.create({ url: api.runtime.getURL("links.html") });
  return { ok: true };
}

api.contextMenus.onClicked.addListener(async (info, tab) => {
  if (info.menuItemId === "many") return pickLinks(tab.id);
  const url = info.linkUrl || info.srcUrl;
  if (isWeb(url)) flash((await send(url, info.pageUrl)).ok);
});

// Messages from our own pages only.
api.runtime.onMessage.addListener((message, sender, respond) => {
  if (sender.id !== api.runtime.id) return false;
  const work = {
    ping: () => native({ type: "ping" }),
    add: () => send(message.url),
    addMany: () => native({ type: "addMany", urls: message.urls }),
    pick: () => pickLinks(message.tabId),
    videos: () => pickLinks(message.tabId, true),
  }[message.type];
  if (!work) return false;
  work().then(respond, (e) => respond({ ok: false, error: e.message }));
  return true;
});
