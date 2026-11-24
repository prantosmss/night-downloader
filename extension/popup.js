// Popup: a calm status line, the capture switch, and a per-site rule.
const HOST = "com.nhdownloader.host";
const LAST_KEY = "nh-last";

const $ = (id) => document.getElementById(id);
let settings = null;
let siteHost = "";

function paintCapture() {
  $("capture").setAttribute("aria-checked", settings.capture ? "true" : "false");
  $("dot").classList.toggle("off", !settings.capture);
  $("status").textContent = settings.capture
    ? "Browser downloads go to the app."
    : "Downloads stay in this browser.";
  $("capture-hint").textContent = settings.capture
    ? "New downloads are handed to the app."
    : "Turn this on to hand new downloads over.";
}

function paintSite() {
  const rule = siteHost ? NHSettings.siteRule(settings, siteHost) : "auto";
  for (const button of $("site-rule").querySelectorAll("button")) {
    button.setAttribute("aria-pressed", button.dataset.rule === rule ? "true" : "false");
    button.disabled = !siteHost;
  }
}

function paintLast(last) {
  if (!last || last.ok || Date.now() - last.at > 24 * 60 * 60 * 1000) return;
  $("notice").hidden = false;
  $("notice").textContent =
    "The last download couldn't be handed over. Open the app, then try the link again.";
}

async function openApp() {
  $("open").disabled = true;
  $("open").textContent = "Opening…";
  let ok = false;
  try {
    const reply = await NHBrowser.sendNativeMessage(HOST, { type: "activate" });
    ok = Boolean(reply && reply.ok);
  } catch {
    ok = false;
  }
  if (ok) {
    window.close();
    return;
  }
  $("open").disabled = false;
  $("open").textContent = "Open NH Downloader";
  $("notice").hidden = false;
  $("notice").textContent =
    "The app couldn't be opened. Run the installer again, or open NH Downloader from the Start menu.";
}

async function init() {
  settings = await NHSettings.load();
  paintCapture();

  const [tab] = await NHBrowser.tabsQuery({ active: true, currentWindow: true });
  siteHost = NHSettings.hostOf((tab && tab.url) || "");
  $("site-host").textContent = siteHost || "This page";
  paintSite();

  const stored = await NHBrowser.storageGet(LAST_KEY);
  paintLast(stored[LAST_KEY]);
  // Seeing the popup counts as reading the warning.
  NHBrowser.setBadgeText({ text: "" }).catch(() => {});

  $("capture").addEventListener("click", async () => {
    settings = await NHSettings.save({ ...settings, capture: !settings.capture });
    paintCapture();
  });

  $("site-rule").addEventListener("click", async (event) => {
    const button = event.target.closest("button[data-rule]");
    if (!button || !siteHost) return;
    settings = await NHSettings.save(NHSettings.withSiteRule(settings, siteHost, button.dataset.rule));
    paintSite();
  });

  $("open").addEventListener("click", openApp);
  $("settings").addEventListener("click", () => NHBrowser.openOptionsPage());
}

document.addEventListener("DOMContentLoaded", () => {
  init().catch(() => {
    $("dot").classList.add("error");
    $("status").classList.add("error");
    $("status").textContent = "Something went wrong. Reload this window and try again.";
  });
});
