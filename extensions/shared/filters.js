// Pure decisions about which downloads to take over. Tested with `node --test`.
const DEFAULTS = { enabled: true, minSizeMB: 0, extensions: "", excluded: "", sendCookies: true };

function words(text) {
  return String(text).toLowerCase().split(/[\s,]+/).filter(Boolean);
}

function isWeb(url) {
  return /^https?:\/\//i.test(url || "");
}

function hostOf(url) {
  try {
    return new URL(url).hostname.toLowerCase();
  } catch {
    return "";
  }
}

function isExcluded(url, excluded) {
  const host = hostOf(url);
  return words(excluded).some((site) => host === site || host.endsWith("." + site));
}

function shouldCapture(item, settings) {
  const url = item.finalUrl || item.url;
  if (!settings.enabled || item.byExtensionId || item.incognito || !isWeb(url)) return false;
  if (item.state && item.state !== "in_progress") return false;
  if (isExcluded(url, settings.excluded) || isExcluded(item.referrer, settings.excluded)) return false;
  const size = item.totalBytes > 0 ? item.totalBytes : item.fileSize;
  // An unknown size is not filtered out.
  if (size > 0 && size < settings.minSizeMB * 1024 * 1024) return false;
  const wanted = words(settings.extensions).map((e) => e.replace(/^\./, ""));
  if (wanted.length) {
    const name = (item.filename || new URL(url).pathname).toLowerCase();
    if (!wanted.some((e) => name.endsWith("." + e))) return false;
  }
  return true;
}

if (typeof module !== "undefined") module.exports = { DEFAULTS, shouldCapture, isExcluded, isWeb };
