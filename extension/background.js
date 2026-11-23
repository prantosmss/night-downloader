// Starting point. Chrome/Edge/Brave first; Firefox needs its own manifest (background.scripts).
// TODO: gather cookies and headers, apply capture rules (file type, size, site lists),
// and show friendly messages only. Never mention technical terms to users.
const HOST = "com.nhdownloader.host";

function sendToApp(payload) {
  return new Promise((resolve) => {
    chrome.runtime.sendNativeMessage(HOST, payload, (reply) => {
      if (chrome.runtime.lastError || !reply || !reply.ok) resolve(false);
      else resolve(true);
    });
  });
}

chrome.downloads.onCreated.addListener(async (item) => {
  const url = item.finalUrl || item.url;
  if (!/^https?:/i.test(url)) return;
  const handled = await sendToApp({ type: "add", url, referrer: item.referrer || "", filename: item.filename || "" });
  if (handled) {
    chrome.downloads.cancel(item.id, () => chrome.downloads.erase({ id: item.id }));
  } // otherwise let the browser download normally
});

chrome.runtime.onInstalled.addListener(() => {
  chrome.contextMenus.create({ id: "nh-link", title: "Download with NH", contexts: ["link", "video", "audio"] });
});

chrome.contextMenus.onClicked.addListener((info) => {
  const url = info.linkUrl || info.srcUrl;
  if (url) sendToApp({ type: "add", url, referrer: info.pageUrl || "" });
});
