// Settings shared by the popup, the options page and the background worker.
// Everything stays in this browser profile; nothing is sent anywhere.
(function (global) {
  "use strict";

  const STORAGE_KEY = "night-settings";
  const DEFAULTS = Object.freeze({
    capture: true,
    minSizeMb: 0,
    fileTypes: [],
    alwaysSites: [],
    neverSites: [],
  });

  function parseList(value) {
    if (Array.isArray(value)) {
      return value.map((item) => String(item).trim()).filter(Boolean);
    }
    return String(value || "")
      .split(/[\n,]+/)
      .map((item) => item.trim())
      .filter(Boolean);
  }

  function normalizeSites(list) {
    const seen = new Set();
    const out = [];
    for (const raw of parseList(list)) {
      let host = raw.toLowerCase();
      host = host.replace(/^https?:\/\//, "").replace(/^\.?\*?\.?/, "");
      host = host.split("/")[0].split(":")[0];
      if (!host || host.length > 253 || /\s/.test(host)) continue;
      if (seen.has(host)) continue;
      seen.add(host);
      out.push(host);
      if (out.length >= 200) break;
    }
    return out;
  }

  function normalizeTypes(list) {
    const seen = new Set();
    const out = [];
    for (const raw of parseList(list)) {
      const type = raw.toLowerCase().replace(/^\*?\.?/, "");
      if (!type || type.length > 16 || /[^a-z0-9]/.test(type)) continue;
      if (seen.has(type)) continue;
      seen.add(type);
      out.push(type);
      if (out.length >= 200) break;
    }
    return out;
  }

  function normalize(raw) {
    const value = raw && typeof raw === "object" ? raw : {};
    let minSize = Number(value.minSizeMb);
    if (!Number.isFinite(minSize) || minSize < 0) minSize = DEFAULTS.minSizeMb;
    minSize = Math.min(minSize, 10240);
    const alwaysSites = normalizeSites(value.alwaysSites);
    return {
      capture: value.capture !== false,
      minSizeMb: Math.round(minSize * 10) / 10,
      fileTypes: normalizeTypes(value.fileTypes),
      alwaysSites,
      neverSites: normalizeSites(value.neverSites).filter(
        (site) => !alwaysSites.includes(site)
      ),
    };
  }

  async function load() {
    const data = await NightBrowser.storageGet(STORAGE_KEY);
    return normalize(data[STORAGE_KEY]);
  }

  async function save(settings) {
    const clean = normalize(settings);
    await NightBrowser.storageSet({ [STORAGE_KEY]: clean });
    return clean;
  }

  function hostOf(url) {
    try {
      return new URL(url).hostname.toLowerCase();
    } catch {
      return "";
    }
  }

  function matchesSite(host, pattern) {
    if (!host) return false;
    return host === pattern || host.endsWith("." + pattern);
  }

  function matchesAny(host, patterns) {
    return patterns.some((pattern) => matchesSite(host, pattern));
  }

  function siteRule(settings, host) {
    if (!host) return "auto";
    let best = { length: 0, rule: "auto" };
    for (const [rule, patterns] of [
      ["always", settings.alwaysSites],
      ["never", settings.neverSites],
    ]) {
      for (const pattern of patterns) {
        if (!matchesSite(host, pattern)) continue;
        // The most specific rule wins, so a single site can opt out of a
        // wider rule. A tie goes to "never", the quieter choice.
        if (pattern.length > best.length || (pattern.length === best.length && rule === "never")) {
          best = { length: pattern.length, rule };
        }
      }
    }
    return best.rule;
  }

  // Change one site's rule. Broader entries for other hosts stay as they are;
  // the longer pattern wins when both match.
  function withSiteRule(settings, host, rule) {
    const next = {
      ...settings,
      alwaysSites: settings.alwaysSites.filter((site) => site !== host),
      neverSites: settings.neverSites.filter((site) => site !== host),
    };
    if (rule === "always") next.alwaysSites.push(host);
    if (rule === "never") next.neverSites.push(host);
    return normalize(next);
  }

  function fileTypeOf(url) {
    try {
      const path = new URL(url).pathname;
      const name = path.slice(path.lastIndexOf("/") + 1);
      const dot = name.lastIndexOf(".");
      return dot > 0 ? name.slice(dot + 1).toLowerCase() : "";
    } catch {
      return "";
    }
  }

  function supported(url) {
    try {
      const scheme = new URL(url).protocol;
      return scheme === "http:" || scheme === "https:" || scheme === "ftp:";
    } catch {
      return false;
    }
  }

  // `size` is the size the browser already learned, or 0 while it is unknown.
  // An unknown size or an unknown file type is taken over: the app learns the
  // real name and size from the server and this is what makes signed links work.
  function shouldTakeOver(settings, url, size) {
    if (!supported(url)) return false;
    const host = hostOf(url);
    const rule = siteRule(settings, host);
    if (rule === "never") return false;
    if (rule === "always") return true;
    if (settings.fileTypes.length) {
      const type = fileTypeOf(url);
      if (type && !settings.fileTypes.includes(type)) return false;
    }
    if (settings.minSizeMb > 0 && size > 0 && size < settings.minSizeMb * 1024 * 1024) {
      return false;
    }
    return true;
  }

  global.NightSettings = {
    STORAGE_KEY,
    DEFAULTS,
    load,
    save,
    normalize,
    parseList,
    hostOf,
    matchesSite,
    matchesAny,
    siteRule,
    withSiteRule,
    fileTypeOf,
    supported,
    shouldTakeOver,
  };
})(globalThis);
