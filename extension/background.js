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

async function maybeTakeOver(item) {
  if (!item || item.byExtensionId === api.runtime.id) return;
  if (!item.url || item.url.startsWith("blob:") || item.url.startsWith("data:")) return;

  const settings = await NHSettings.load();
  if (!settings.capture) return;
  if (!NHSettings.shouldTakeOver(settings, item.url, item.fileSize || 0)) return;

  // Let a download that already finished stay in the browser; cancelling it
  // now would leave a file nobody owns.
  let current = null;
  try {
    [current] = await NHBrowser.downloadsSearch({ id: item.id });
  } catch {
    return;
  }
  if (!current || current.state !== "in_progress") return;

  try {
    await NHBrowser.downloadsCancel(item.id);
    await NHBrowser.downloadsErase({ id: item.id });
  } catch {
    return;
  }

  await handOver(
    await buildAddRequest(item.finalUrl || item.url, {
      referrer: item.referrer || "",
      filename: "",
    })
  );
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

api.downloads.onCreated.addListener((item) => {
  maybeTakeOver(item).catch(() => {});
});

api.contextMenus.onClicked.addListener((info, tab) => {
  if (info.menuItemId === "nh-download") {
    downloadFromTab(info, tab).catch(() => {});
  } else if (info.menuItemId === "nh-open") {
    activateApp();
  }
});
