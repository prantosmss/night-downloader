// Watches browser downloads and hands them to the app. Friendly messages
// only: the app's internals never appear here.
if (typeof importScripts === "function") {
  importScripts("browser-api.js", "settings.js");
}

const api = NightBrowser.api;
const HOST = "night.downloader.host";
const LAST_KEY = "night-last";
const MAX_COOKIE_HEADER = 32 * 1024;

async function ensureDefaults() {
  const data = await NightBrowser.storageGet(NightSettings.STORAGE_KEY);
  if (!data[NightSettings.STORAGE_KEY]) {
    await NightSettings.save(NightSettings.DEFAULTS);
  }
}

function badge(text, title) {
  NightBrowser.setBadgeText({ text }).catch(() => {});
  NightBrowser.setBadgeBackgroundColor({ color: "#080808" }).catch(() => {});
  NightBrowser.setTitle({ title: title || "Night Downloader" }).catch(() => {});
}

async function remember(result) {
  await NightBrowser.storageSet({ [LAST_KEY]: result });
}

async function sendToApp(message) {
  try {
    const reply = await NightBrowser.sendNativeMessage(HOST, message);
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
    const cookies = await NightBrowser.cookiesGetAll({ url });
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
    return name || NightSettings.hostOf(url) || "download";
  } catch {
    return "download";
  }
}

async function handOver(request) {
  const ok = await sendToApp(request);
  if (ok) {
    badge("", "Night Downloader");
    await remember({ ok: true, at: Date.now(), name: noticeName(request.url) });
    return true;
  }
  badge("!", "The last download could not be handed over. Open Night Downloader and try again.");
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
  const settings = await NightSettings.load();
  if (!settings.capture) return false;
  return NightSettings.shouldTakeOver(settings, item.url, item.fileSize || 0);
}

async function stillRunning(item) {
  let current = null;
  try {
    [current] = await NightBrowser.downloadsSearch({ id: item.id });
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
    await NightBrowser.downloadsCancel(item.id);
  } catch {
    return false;
  }
  await NightBrowser.downloadsErase({ id: item.id }).catch(() => {});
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
  if (!NightSettings.supported(url)) {
    badge("!", "That link cannot be downloaded by Night Downloader.");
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
  NightBrowser.resetMenus(() => {
    NightBrowser.createMenu({
      id: "night-download",
      title: "Download with Night Downloader",
      contexts: ["link", "image", "video", "audio"],
    });
    NightBrowser.createMenu({
      id: "night-open",
      title: "Open Night Downloader",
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
  if (details.reason === "install") NightBrowser.openOptionsPage();
});

api.runtime.onStartup.addListener(ensureDefaults);

// Chrome only. The wrapper returns false on browsers without this event.
const watchesFilenames = NightBrowser.onDownloadDeterminingFilename((item, suggest) => {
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
  if (info.menuItemId === "night-download") {
    downloadFromTab(info, tab).catch(() => {});
  } else if (info.menuItemId === "night-open") {
    activateApp();
  }
});
