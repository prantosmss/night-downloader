// Watches browser downloads and hands them to the app. Friendly messages
// only: the app's internals never appear here.
if (typeof importScripts === "function") {
  importScripts("browser-api.js", "settings.js");
}

const api = NHBrowser.api;
const HOST = "com.nhdownloader.host";
const LAST_KEY = "nh-last";
const MAX_COOKIE_HEADER = 32 * 1024;

async function ensureDefaults() {
  const data = await NHBrowser.storageGet(NHSettings.STORAGE_KEY);
  if (!data[NHSettings.STORAGE_KEY]) {
    await NHSettings.save(NHSettings.DEFAULTS);
  }
}

function badge(text, title) {
  NHBrowser.setBadgeText({ text }).catch(() => {});
  NHBrowser.setBadgeBackgroundColor({ color: "#080808" }).catch(() => {});
  NHBrowser.setTitle({ title: title || "NH Downloader" }).catch(() => {});
}

async function remember(result) {
  await NHBrowser.storageSet({ [LAST_KEY]: result });
}

async function sendToApp(message) {
  try {
    const reply = await NHBrowser.sendNativeMessage(HOST, message);
    return Boolean(reply && reply.ok);
  } catch {
    return false;
  }
}

function activateApp() {
  return sendToApp({ type: "activate" });
}

async function cookieHeader(url) {
  try {
    const cookies = await NHBrowser.cookiesGetAll({ url });
    const header = cookies
      .map((cookie) => `${cookie.name}=${cookie.value}`)
      .join("; ");
    return header.length > MAX_COOKIE_HEADER ? header.slice(0, MAX_COOKIE_HEADER) : header;
  } catch {
    return "";
  }
}

function baseName(path) {
  if (!path) return "";
  const name = path.split(/[\\/]/).pop() || "";
  return name.length > 200 ? "" : name;
}

async function buildAddRequest(url, options = {}) {
  const request = { type: "add", url, userAgent: navigator.userAgent };
  if (options.referrer) request.referrer = options.referrer;
  if (options.filename) request.filename = options.filename;
  const cookies = await cookieHeader(url);
  if (cookies) request.cookies = cookies;
  return request;
}

function noticeName(url) {
  try {
    const name = baseName(new URL(url).pathname);
    return name || NHSettings.hostOf(url) || "download";
  } catch {
    return "download";
  }
}

async function handOver(request) {
  const ok = await sendToApp(request);
  if (ok) {
    badge("", "NH Downloader");
    await remember({ ok: true, at: Date.now(), name: noticeName(request.url) });
    return true;
  }
  badge("!", "The last download could not be handed over. Open NH Downloader and try again.");
  await remember({ ok: false, at: Date.now(), name: noticeName(request.url) });
  return false;
}

// Chrome reports a download's filename before it starts, which is the only
// point where cancelling also stops the browser's save prompt. Firefox has no
// such event, so onCreated stays as the fallback. Both can fire for one
// download, so each id is handled once.
const busy = new Set();
const settled = new Set();

function settle(id) {
  busy.delete(id);
  settled.add(id);
  setTimeout(() => settled.delete(id), 60_000);
}

async function allowed(item) {
  if (!item || item.byExtensionId === api.runtime.id) return false;
  if (!item.url || item.url.startsWith("blob:") || item.url.startsWith("data:")) {
    return false;
  }
  const settings = await NHSettings.load();
  if (!settings.capture) return false;
  return NHSettings.shouldTakeOver(settings, item.url, item.fileSize || 0);
}

async function stillRunning(item) {
  let current = null;
  try {
    [current] = await NHBrowser.downloadsSearch({ id: item.id });
  } catch {
    return false;
  }
  return Boolean(current && current.state === "in_progress");
}

async function handOverItem(item) {
  return handOver(
    await buildAddRequest(item.finalUrl || item.url, {
      referrer: item.referrer || "",
      filename: baseName(item.filename),
    })
  );
}

async function cancelInBrowser(item) {
  try {
    await NHBrowser.downloadsCancel(item.id);
  } catch {
    return false;
  }
  await NHBrowser.downloadsErase({ id: item.id }).catch(() => {});
  return true;
}

async function takeOverBeforeStart(item, suggest) {
  try {
    if (await allowed(item)) {
      // Hand over while Chrome is still waiting for the filename, so the app
      // has the link even if the browser cannot cancel it. The save prompt
      // cannot appear until suggest() below.
      const handed = await handOverItem(item);
      if (handed) await cancelInBrowser(item);
    }
  } catch {
    // If anything goes wrong, let the browser keep the download.
  } finally {
    settle(item.id);
    suggest();
  }
}

async function maybeTakeOver(item) {
  if (!item || item.byExtensionId === api.runtime.id) return;
  if (busy.has(item.id) || settled.has(item.id)) return;

  busy.add(item.id);
  try {
    const take = await allowed(item);
    if (take && (await stillRunning(item))) {
      const handed = await handOverItem(item);
      if (handed) await cancelInBrowser(item);
    }
  } catch {
    // Leave the browser download alone.
  } finally {
    settle(item.id);
  }
}

async function downloadFromTab(info, tab) {
  const url = info.linkUrl || info.srcUrl;
  if (!url) return;
  if (!NHSettings.supported(url)) {
    badge("!", "That link cannot be downloaded by NH Downloader.");
    return;
  }
  await handOver(
    await buildAddRequest(url, {
      referrer: (tab && tab.url) || info.pageUrl || "",
      filename: "",
    })
  );
}

function createMenus() {
  NHBrowser.resetMenus(() => {
    NHBrowser.createMenu({
      id: "nh-download",
      title: "Download with NH Downloader",
      contexts: ["link", "image", "video", "audio"],
    });
    NHBrowser.createMenu({
      id: "nh-open",
      title: "Open NH Downloader",
      contexts: ["page"],
    });
  });
}

api.runtime.onInstalled.addListener(async (details) => {
  await ensureDefaults();
  createMenus();
  // Tell the app the add-on is loaded so its setup window can show "Connected".
  // This is the only time the add-on starts the app on its own.
  await sendToApp({ type: "hello" });
  if (details.reason === "install") NHBrowser.openOptionsPage();
});

api.runtime.onStartup.addListener(ensureDefaults);

// Chrome only. The wrapper returns false on browsers without this event.
const watchesFilenames = NHBrowser.onDownloadDeterminingFilename((item, suggest) => {
  if (!item || item.byExtensionId === api.runtime.id) {
    suggest();
    return false;
  }
  if (busy.has(item.id) || settled.has(item.id)) {
    suggest();
    return false;
  }
  busy.add(item.id);
  takeOverBeforeStart(item, suggest).catch(() => {});
  return true;
});

api.downloads.onCreated.addListener((item) => {
  // When the filename event exists, give it the first chance so a created
  // event cannot race ahead and let the save prompt through.
  if (watchesFilenames) {
    setTimeout(() => maybeTakeOver(item).catch(() => {}), 50);
  } else {
    maybeTakeOver(item).catch(() => {});
  }
});

api.contextMenus.onClicked.addListener((info, tab) => {
  if (info.menuItemId === "nh-download") {
    downloadFromTab(info, tab).catch(() => {});
  } else if (info.menuItemId === "nh-open") {
    activateApp();
  }
});
