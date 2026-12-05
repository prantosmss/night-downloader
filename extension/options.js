// Options: every change saves on its own, then the fields show the cleaned
// version so a typo disappears instead of being stored.
const HOST = "night.downloader.host";

const $ = (id) => document.getElementById(id);
let settings = null;
let savedTimer = 0;
let resetTimer = 0;

function flashSaved() {
  $("saved").classList.add("show");
  window.clearTimeout(savedTimer);
  savedTimer = window.setTimeout(() => $("saved").classList.remove("show"), 1400);
}

function paintCapture() {
  $("capture").setAttribute("aria-checked", settings.capture ? "true" : "false");
  $("dot").classList.toggle("off", !settings.capture);
  $("status").textContent = settings.capture
    ? "Ready to hand downloads over."
    : "Downloads stay in this browser.";
}

function paintFields() {
  $("min-size").value = String(settings.minSizeMb);
  $("file-types").value = settings.fileTypes.join(", ");
  $("always-sites").value = settings.alwaysSites.join("\n");
  $("never-sites").value = settings.neverSites.join("\n");
}

async function save(patch, { repaint = false } = {}) {
  settings = await NightSettings.save({ ...settings, ...patch });
  paintCapture();
  if (repaint) paintFields();
  flashSaved();
}

function debounce(callback, delay) {
  let timer = 0;
  return (...args) => {
    window.clearTimeout(timer);
    timer = window.setTimeout(() => callback(...args), delay);
  };
}

async function openApp() {
  const button = $("open");
  button.disabled = true;
  button.textContent = "Opening…";
  let ok = false;
  try {
    const reply = await NightBrowser.sendNativeMessage(HOST, { type: "activate" });
    ok = Boolean(reply && reply.ok);
  } catch {
    ok = false;
  }
  button.disabled = false;
  button.textContent = ok ? "Opened" : "Couldn't open the app";
  window.setTimeout(() => {
    button.textContent = "Open Night Downloader";
  }, 2200);
}

async function init() {
  settings = await NightSettings.load();
  paintCapture();
  paintFields();

  $("capture").addEventListener("click", () => {
    save({ capture: !settings.capture }).catch(() => {});
  });

  const saveTypeField = debounce((id) => {
    const value = $(id).value;
    const patch =
      id === "file-types"
        ? { fileTypes: value }
        : id === "always-sites"
          ? { alwaysSites: value }
          : { neverSites: value };
    save(patch).catch(() => {});
  }, 400);

  for (const id of ["file-types", "always-sites", "never-sites"]) {
    $(id).addEventListener("input", () => saveTypeField(id));
    $(id).addEventListener("blur", async () => {
      // Show exactly what was kept once the user moves on.
      settings = await NightSettings.load();
      paintFields();
    });
  }

  $("min-size").addEventListener("change", () => {
    save({ minSizeMb: $("min-size").value }, { repaint: true }).catch(() => {});
  });

  $("reset").addEventListener("click", async () => {
    if (!resetTimer) {
      $("reset").textContent = "Click again to reset";
      resetTimer = window.setTimeout(() => {
        resetTimer = 0;
        $("reset").textContent = "Reset all browser settings";
      }, 3000);
      return;
    }
    window.clearTimeout(resetTimer);
    resetTimer = 0;
    $("reset").textContent = "Reset all browser settings";
    settings = await NightSettings.save(NightSettings.DEFAULTS);
    paintCapture();
    paintFields();
    flashSaved();
  });

  $("open").addEventListener("click", openApp);
}

document.addEventListener("DOMContentLoaded", () => {
  init().catch(() => {
    $("dot").classList.add("error");
    $("status").classList.add("error");
    $("status").textContent = "Something went wrong. Reload this page and try again.";
  });
});
