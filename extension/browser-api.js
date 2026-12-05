// One small compatibility layer so the same files run in Chrome, Edge, Brave
// and Firefox. Chrome takes callbacks; Firefox returns promises.
(function (global) {
  "use strict";

  const native = global.browser && global.browser.runtime ? global.browser : null;
  const chromeApi = global.chrome;
  const api = native || chromeApi;

  function promisify(chromeCall, browserCall) {
    if (native) {
      return (...args) => {
        try {
          return Promise.resolve(browserCall(native, ...args));
        } catch (error) {
          return Promise.reject(error);
        }
      };
    }
    return (...args) =>
      new Promise((resolve, reject) => {
        try {
          chromeCall(...args, (result) => {
            const error = chromeApi.runtime.lastError;
            if (error) reject(new Error(error.message));
            else resolve(result);
          });
        } catch (error) {
          reject(error);
        }
      });
  }

  global.NightBrowser = {
    api,
    isFirefox: Boolean(native),

    storageGet: promisify(
      (key, done) => chromeApi.storage.local.get(key, done),
      (browser, key) => browser.storage.local.get(key)
    ),
    storageSet: promisify(
      (value, done) => chromeApi.storage.local.set(value, done),
      (browser, value) => browser.storage.local.set(value)
    ),
    sendNativeMessage: promisify(
      (host, message, done) => chromeApi.runtime.sendNativeMessage(host, message, done),
      (browser, host, message) => browser.runtime.sendNativeMessage(host, message)
    ),
    tabsQuery: promisify(
      (query, done) => chromeApi.tabs.query(query, done),
      (browser, query) => browser.tabs.query(query)
    ),
    downloadsSearch: promisify(
      (query, done) => chromeApi.downloads.search(query, done),
      (browser, query) => browser.downloads.search(query)
    ),
    downloadsCancel: promisify(
      (id, done) => chromeApi.downloads.cancel(id, done),
      (browser, id) => browser.downloads.cancel(id)
    ),
    downloadsErase: promisify(
      (query, done) => chromeApi.downloads.erase(query, done),
      (browser, query) => browser.downloads.erase(query)
    ),
    // Chrome has a filename phase before a download starts; Firefox does not.
    // Callers must fall back to onCreated when this returns false.
    onDownloadDeterminingFilename(listener) {
      const downloads = api.downloads;
      if (!downloads || !downloads.onDeterminingFilename) return false;
      downloads.onDeterminingFilename.addListener(listener);
      return true;
    },
    cookiesGetAll: promisify(
      (query, done) => chromeApi.cookies.getAll(query, done),
      (browser, query) => browser.cookies.getAll(query)
    ),
    setBadgeText: promisify(
      (details, done) => chromeApi.action.setBadgeText(details, done),
      (browser, details) => browser.action.setBadgeText(details)
    ),
    setBadgeBackgroundColor: promisify(
      (details, done) => chromeApi.action.setBadgeBackgroundColor(details, done),
      (browser, details) => browser.action.setBadgeBackgroundColor(details)
    ),
    setTitle: promisify(
      (details, done) => chromeApi.action.setTitle(details, done),
      (browser, details) => browser.action.setTitle(details)
    ),
    openOptionsPage() {
      api.runtime.openOptionsPage();
    },
    resetMenus(callback) {
      if (native) {
        native.contextMenus.removeAll().then(callback, callback);
      } else {
        chromeApi.contextMenus.removeAll(callback);
      }
    },
    createMenu(options) {
      api.contextMenus.create(options);
    },
  };
})(globalThis);
