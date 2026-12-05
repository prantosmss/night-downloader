// Validates the static landing page, the generated release metadata, and (with
// --remote) the live download links. No dependencies.
//
// Usage:
//   node tools/check-site.mjs --local
//   node tools/check-site.mjs --built _site
//   node tools/check-site.mjs --remote
//   node tools/check-site.mjs --local --remote
//
// The local check is safe for pull requests. The remote check needs a published
// normal (not pre-release) GitHub release with the stable-named assets.

import fs from "node:fs";
import path from "node:path";
import { spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const root = path.resolve(here, "..");
const docs = path.join(root, "docs");

const args = process.argv.slice(2);
const runLocal = args.length === 0 || args.includes("--local");
const builtIndex = args.indexOf("--built");
const builtDir = builtIndex >= 0 ? path.resolve(root, args[builtIndex + 1]) : "";
const runRemote = args.includes("--remote");

const failures = [];
let checks = 0;

function check(label, condition, detail = "") {
  checks += 1;
  if (!condition) {
    failures.push(detail ? `${label}: ${detail}` : label);
  }
}

function read(file) {
  return fs.existsSync(file) ? fs.readFileSync(file, "utf8") : "";
}

function normalise(text) {
  return text.replace(/\s+/g, " ").trim();
}

function decode(text) {
  return text
    .replace(/&nbsp;/gi, " ")
    .replace(/&amp;/gi, "&")
    .replace(/&lt;/gi, "<")
    .replace(/&gt;/gi, ">")
    .replace(/&quot;/gi, '"')
    .replace(/&#39;/gi, "'");
}

function textOf(html) {
  return normalise(
    decode(
      html
        .replace(/<script[\s\S]*?<\/script>/gi, " ")
        .replace(/<style[\s\S]*?<\/style>/gi, " ")
        .replace(/<!--[\s\S]*?-->/g, " ")
        .replace(/<[^>]+>/g, " ")
    )
  );
}

function attr(tag, name) {
  const match = tag.match(new RegExp(`\\b${name}\\s*=\\s*"([^"]*)"`, "i"));
  return match ? match[1] : "";
}

function meta(html, key, value) {
  const tags = html.match(/<meta\b[^>]*>/gi) || [];
  const tag = tags.find((item) => attr(item, key).toLowerCase() === value.toLowerCase());
  return tag ? attr(tag, "content") : "";
}

function jsonLd(html) {
  const match = html.match(/<script type="application\/ld\+json">([\s\S]*?)<\/script>/i);
  if (!match) return null;
  try {
    return JSON.parse(match[1]);
  } catch {
    return null;
  }
}

function sourceText(html) {
  const body = (html.match(/<body\b[^>]*>([\s\S]*?)<\/body>/i) || [, html])[1];
  const alts = (body.match(/\balt="([^"]*)"/gi) || []).join(" ");
  return `${textOf(body)} ${decode(alts)}`;
}

function listReferences(html) {
  const refs = [];
  const push = (value) => {
    const first = value.split(",")[0].trim().split(/\s+/)[0];
    if (first) refs.push(first);
  };

  for (const match of html.matchAll(/\b(?:href|src|imagesrcset|srcset)="([^"]*)"/gi)) {
    if (match[0].toLowerCase().startsWith("srcset=") || match[0].toLowerCase().startsWith("imagesrcset=")) {
      for (const candidate of match[1].split(",")) push(candidate);
    } else {
      push(match[1]);
    }
  }
  return refs;
}

function resolveReference(ref, baseDir) {
  if (!ref || ref.startsWith("#")) return null;
  if (/^(?:https?:|mailto:|tel:|data:|javascript:|\/\/)/i.test(ref)) return null;

  let clean = ref.split("#")[0].split("?")[0];
  if (!clean) return null;
  clean = decodeURIComponent(clean);

  let relative = clean;
  if (relative.startsWith("/night-downloader/")) {
    relative = relative.slice("/night-downloader/".length);
  } else if (relative.startsWith("/")) {
    relative = relative.slice(1);
  }

  const target = path.resolve(baseDir, `.${path.sep}${relative || "."}`);
  const relativeToBase = path.relative(baseDir, target);
  if (relativeToBase.startsWith("..") || path.isAbsolute(relativeToBase)) {
    return { outside: true, target };
  }

  let final = target;
  if (fs.existsSync(target) && fs.statSync(target).isDirectory()) {
    final = path.join(target, "index.html");
  } else if (clean.endsWith("/")) {
    final = path.join(target, "index.html");
  }
  return { outside: false, target: final };
}

function checkReferences(html, baseDir, label) {
  const missing = [];
  for (const ref of listReferences(html)) {
    const resolved = resolveReference(ref, baseDir);
    if (!resolved) continue;
    if (resolved.outside) {
      missing.push(`${ref} (outside the site root)`);
    } else if (!fs.existsSync(resolved.target)) {
      missing.push(ref);
    }
  }
  check(`${label} local links and images`, missing.length === 0, missing.join(", "));
}

function checkLatest(data, label) {
  check(`${label} version`, /^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?$/.test(data.version || ""), data.version);
  check(`${label} tag matches version`, data.tag === `v${data.version}`, String(data.tag));
  check(`${label} published date`, !Number.isNaN(new Date(data.publishedAt).getTime()), String(data.publishedAt));

  for (const [name, expectedName] of [
    ["installer", "Night-Downloader-Setup.exe"],
    ["portable", "Night-Downloader.zip"],
  ]) {
    const asset = data[name] || {};
    check(`${label} ${name} name`, asset.name === expectedName, String(asset.name));
    check(`${label} ${name} size`, Number.isSafeInteger(asset.size) && asset.size > 0, String(asset.size));
    check(`${label} ${name} size label`, /^\d+\.\d MB$/.test(asset.sizeLabel || ""), String(asset.sizeLabel));
    check(`${label} ${name} checksum`, /^[0-9a-f]{64}$/.test(asset.sha256 || ""), String(asset.sha256));

    let parsed = null;
    try {
      parsed = new URL(asset.url);
    } catch {
      parsed = null;
    }
    check(`${label} ${name} https url`, parsed?.protocol === "https:", String(asset.url));
    check(
      `${label} ${name} release path`,
      parsed?.hostname === "github.com" &&
        parsed?.pathname === `/prantosmss/night-downloader/releases/latest/download/${expectedName}`,
      String(asset.url)
    );
  }

  for (const key of ["releaseUrl", "notesUrl", "checksumsUrl"]) {
    let parsed = null;
    try {
      parsed = new URL(data[key]);
    } catch {
      parsed = null;
    }
    check(`${label} ${key}`, parsed?.protocol === "https:", String(data[key]));
  }
  check(
    `${label} checksums url`,
    String(data.checksumsUrl).endsWith("/releases/latest/download/SHA256SUMS.txt"),
    String(data.checksumsUrl)
  );
  if (data.notes !== undefined) {
    check(
      `${label} short plain notes`,
      Array.isArray(data.notes) &&
        data.notes.length <= 6 &&
        data.notes.every((note) => typeof note === "string" && note.length > 0 && note.length <= 200),
      JSON.stringify(data.notes)
    );
  }
}

function checkLocal() {
  const index = read(path.join(docs, "index.html"));
  const notFound = read(path.join(docs, "404.html"));
  const style = read(path.join(docs, "style.css"));
  const script = read(path.join(docs, "script.js"));
  const robots = read(path.join(docs, "robots.txt"));
  const sitemap = read(path.join(docs, "sitemap.xml"));
  const latestSource = read(path.join(docs, "latest.json"));
  const readme = read(path.join(root, "README.md"));

  check("index.html exists", index.length > 0);
  check("404.html exists", notFound.length > 0);
  check("style.css exists", style.length > 0);
  check("script.js exists", script.length > 0);
  check("latest.json exists", latestSource.length > 0);

  const h1s = index.match(/<h1\b[^>]*>([\s\S]*?)<\/h1>/gi) || [];
  check("exactly one h1", h1s.length === 1, `${h1s.length} found`);
  const h1 = h1s.length ? textOf(h1s[0]) : "";
  check(
    "h1 tagline",
    h1 === "A download manager that cares about you",
    h1
  );

  const titleMatch = index.match(/<title>([\s\S]*?)<\/title>/i);
  check(
    "page title",
    titleMatch &&
      normalise(titleMatch[1]) === "Night Downloader: A download manager that cares about you",
    titleMatch ? normalise(titleMatch[1]) : "missing"
  );

  check("lang is en", /<html\b[^>]*\blang="en"/i.test(index));
  check("one main landmark", (index.match(/<main\b/gi) || []).length === 1);
  check("header landmark", /<header\b/i.test(index));
  check("footer landmark", /<footer\b/i.test(index));
  check("skip link", /class="skip-link"[^>]*href="#main"/i.test(index));
  check("main id", /<main\b[^>]*\bid="main"/i.test(index));

  const description = meta(index, "name", "description");
  check("meta description length", description.length >= 60 && description.length <= 180, `${description.length} chars`);
  check("canonical", meta(index, "rel", "canonical") === "" && /rel="canonical" href="https:\/\/prantosmss\.github\.io\/night-downloader\/"/i.test(index));
  check("robots index", /name="robots" content="index,follow"/i.test(index));
  check("og type", meta(index, "property", "og:type") === "website");
  check("og title", meta(index, "property", "og:title") === "Night Downloader: A download manager that cares about you");
  check("og image", meta(index, "property", "og:image") === "https://prantosmss.github.io/night-downloader/assets/og-card.png");
  check("og image dimensions", meta(index, "property", "og:image:width") === "1200" && meta(index, "property", "og:image:height") === "630");
  check("twitter card", meta(index, "name", "twitter:card") === "summary_large_image");
  check("twitter image", meta(index, "name", "twitter:image") === "https://prantosmss.github.io/night-downloader/assets/og-card.png");
  check("og card exists", fs.existsSync(path.join(docs, "assets", "og-card.png")));

  const ld = jsonLd(index);
  check("JSON-LD parses", ld !== null);
  const application = Array.isArray(ld) ? ld.find((item) => item["@type"] === "SoftwareApplication") : ld;
  check("SoftwareApplication JSON-LD", Boolean(application && application["@type"] === "SoftwareApplication"));
  check("JSON-LD has no source version", !application?.softwareVersion);
  check("JSON-LD download url", application?.downloadUrl === "https://github.com/prantosmss/night-downloader/releases/latest/download/Night-Downloader-Setup.exe");
  check("JSON-LD price", application?.offers?.price === "0");

  for (const id of ["features", "screenshots", "faq"]) {
    check(`section #${id}`, new RegExp(`id="${id}"`, "i").test(index));
  }
  for (const href of ["#features", "#screenshots", "#faq"]) {
    check(`nav link ${href}`, new RegExp(`href="${href}"`, "i").test(index));
  }
  check("GitHub header link", index.includes("https://github.com/prantosmss/night-downloader"));
  check(
    "stable installer link in HTML",
    index.includes("https://github.com/prantosmss/night-downloader/releases/latest/download/Night-Downloader-Setup.exe")
  );
  check("trust strip", /class="trust"/i.test(index));
  const benefits = (index.match(/class="benefit(?:\s[^"]*)?"/g) || []).length;
  check("4 to 5 benefit sections", benefits >= 4 && benefits <= 5, `${benefits} found`);
  check("FAQ details", (index.match(/<details\b/gi) || []).length >= 4);
  check("hero fetchpriority", /<img\b[^>]*fetchpriority="high"/i.test(index));
  check("hero preload", /rel="preload"[^>]*as="image"/i.test(index));
  check("font preloads", (index.match(/rel="preload"[^>]*as="font"/gi) || []).length === 2);
  check("no external scripts", !/<script\b[^>]*src="https?:/i.test(index));
  check("no external stylesheets", !/<link\b[^>]*rel="stylesheet"[^>]*href="https?:/i.test(index));
  check("no inline event handlers", !/\son[a-z]+\s*=/i.test(index));
  check("no inline styles", !/\sstyle\s*=/i.test(index));

  const images = index.match(/<img\b[^>]*>/gi) || [];
  check("images have alt", images.every((tag) => /\balt="[^"]*"/i.test(tag)));
  check("images have dimensions", images.every((tag) => /\bwidth="\d+"/i.test(tag) && /\bheight="\d+"/i.test(tag)));
  check("lazy below-fold images", (index.match(/\bloading="lazy"/gi) || []).length >= 6);
  check("responsive srcset counts", (index.match(/\bsrcset="/gi) || []).length >= 7);

  checkReferences(index, docs, "index.html");
  checkReferences(notFound, docs, "404.html");

  const bodyText = sourceText(index);
  const banned = [
    "aria2",
    "\\brpc\\b",
    "\\bsidecar\\b",
    "native messaging",
    "\\bfalloc\\b",
    "\\bprealloc\\b",
    "\\btrunc\\b",
    "\\bsplit\\b",
    "\\bsegment\\b",
    "\\bdaemon\\b",
    "\\bconf\\b",
    "\\btls\\b",
    "\\bssl\\b",
    "\\bprotocol\\b",
    "\\bpieces?\\b",
    "download engine",
    "(^|\\s)--[a-z]",
  ];
  const foundBanned = banned.filter((term) => new RegExp(term, "i").test(bodyText));
  check("no technical jargon in visible copy", foundBanned.length === 0, foundBanned.join(", "));

  const care = bodyText.match(/\bcare(?:s|d)?\b/gi) || [];
  check("tagline word used once", care.length === 1, `${care.length} uses`);

  const comparisons = [
    "internet download manager",
    "\\bidm\\b",
    "faster than",
    "better than",
    "unlike other",
    "compared to",
  ].filter((term) => new RegExp(term, "i").test(bodyText));
  check("no comparisons", comparisons.length === 0, comparisons.join(", "));

  check("no static file sizes", !/\b\d+(?:\.\d+)?\s*(?:MB|GB)\b/i.test(bodyText));

  let latest = null;
  try {
    latest = JSON.parse(latestSource);
  } catch {
    latest = null;
  }
  check("latest.json parses", latest !== null);
  if (latest) {
    checkLatest(latest, "latest.json");
    check("latest.json version absent from index", !index.includes(latest.version));
    check("latest.json base version absent from index", !index.includes(latest.version.split("-")[0]));
    check("latest.json version absent from README", !readme.includes(latest.version));
    check("versioned setup name absent from README", !readme.includes(`Night-Downloader-${latest.version}-Setup.exe`));
  }

  check("README stable installer link", readme.includes("https://github.com/prantosmss/night-downloader/releases/latest/download/Night-Downloader-Setup.exe"));
  check("README dynamic version badge", readme.includes("img.shields.io/badge/dynamic/json") && readme.includes("%24.version"));
  check("README dynamic size badge", readme.includes("%24.installer.sizeLabel"));
  check("README tagline", readme.includes("A download manager that cares about you"));

  check("404 noindex", /name="robots" content="noindex/i.test(notFound));
  check("404 has one h1", (notFound.match(/<h1\b/gi) || []).length === 1);
  check("404 links home", notFound.includes('href="/night-downloader/"'));
  check("404 shares stylesheet", notFound.includes('href="/night-downloader/style.css"'));
  check("404 has no canonical", !/rel="canonical"/i.test(notFound));

  check("robots sitemap", robots.includes("Sitemap: https://prantosmss.github.io/night-downloader/sitemap.xml"));
  check("sitemap homepage", sitemap.includes("<loc>https://prantosmss.github.io/night-downloader/</loc>"));
  check("sitemap lastmod", /<lastmod>\d{4}-\d{2}-\d{2}<\/lastmod>/.test(sitemap));
  check(".nojekyll", fs.existsSync(path.join(docs, ".nojekyll")));
  check("self-hosted fonts", fs.existsSync(path.join(docs, "assets", "fonts", "inter-latin.woff2")) && fs.existsSync(path.join(docs, "assets", "fonts", "jetbrains-mono-latin.woff2")));
  check("script loads latest.json", script.includes("latest.json"));
  check("reduced motion css", style.includes("prefers-reduced-motion"));
  check("focus-visible css", style.includes(":focus-visible"));
  check("no gradients", !/gradient\s*\(/i.test(style));
  check("no glow", !/box-shadow/i.test(style));
  check("no raw hex colours in style.css", !/#[0-9a-f]{3,8}\b/i.test(style));
  check("design token usage", (style.match(/var\(--night-/g) || []).length >= 40);

  const tokensCheck = spawnSync(process.execPath, [path.join(here, "gen-site-tokens.mjs"), "--check"], {
    cwd: root,
    encoding: "utf8",
    windowsHide: true,
  });
  check("generated tokens are current", tokensCheck.status === 0, (tokensCheck.stderr || tokensCheck.stdout || "").trim());
}

function checkBuilt() {
  const indexFile = path.join(builtDir, "index.html");
  const latestFile = path.join(builtDir, "latest.json");
  check("built index exists", fs.existsSync(indexFile));
  check("built latest.json exists", fs.existsSync(latestFile));
  if (!fs.existsSync(indexFile) || !fs.existsSync(latestFile)) return;

  const html = read(indexFile);
  const latest = JSON.parse(read(latestFile));
  const ld = jsonLd(html);
  const application = Array.isArray(ld) ? ld.find((item) => item["@type"] === "SoftwareApplication") : ld;

  check("built JSON-LD parses", ld !== null);
  check("built softwareVersion", application?.softwareVersion === latest.version, String(application?.softwareVersion));
  check("built datePublished", application?.datePublished === latest.publishedAt.slice(0, 10));
  check("built downloadUrl", application?.downloadUrl === latest.installer.url);
  check("built no placeholder", !html.includes("__NIGHT_VERSION__"));
  checkReferences(html, builtDir, "built index.html");
  checkReferences(read(path.join(builtDir, "404.html")), builtDir, "built 404.html");

  const sitemap = read(path.join(builtDir, "sitemap.xml"));
  check(
    "built sitemap date",
    sitemap.includes(`<lastmod>${latest.publishedAt.slice(0, 10)}</lastmod>`)
  );
}

async function remote(url, expectedSize) {
  const response = await fetch(url, {
    redirect: "follow",
    headers: {
      Range: "bytes=0-0",
      "User-Agent": "Night-Downloader-Site-Check",
    },
    signal: AbortSignal.timeout(30000),
  });

  if (response.status === 404) {
    await response.body?.cancel();
    throw new Error(
      "404. Publish the alpha as a normal GitHub release (not a pre-release) and upload the stable-named assets. See design/notes.md."
    );
  }
  if (!response.ok && response.status !== 206) {
    await response.body?.cancel();
    throw new Error(`HTTP ${response.status}`);
  }

  if (expectedSize) {
    const range = response.headers.get("content-range") || "";
    const total = range.match(/\/(\d+)$/)?.[1];
    const length = response.headers.get("content-length");
    const reported = total ? Number(total) : response.status === 200 && length ? Number(length) : 0;
    if (reported && reported !== expectedSize) {
      await response.body?.cancel();
      throw new Error(`size is ${reported} bytes, latest.json says ${expectedSize}`);
    }
  }

  await response.body?.cancel();
}

async function checkRemote() {
  let latest = null;
  try {
    latest = JSON.parse(read(path.join(docs, "latest.json")));
  } catch {
    latest = null;
  }
  check("remote latest.json", latest !== null);
  if (!latest) return;

  const targets = [
    ["installer", latest.installer.url, latest.installer.size],
    ["portable", latest.portable.url, latest.portable.size],
    ["checksums", latest.checksumsUrl, 0],
    ["release notes", latest.notesUrl, 0],
  ];

  for (const [label, url, size] of targets) {
    checks += 1;
    try {
      await remote(url, size);
      console.log(`ok   ${label} ${url}`);
    } catch (error) {
      failures.push(`remote ${label}: ${error.message}`);
      console.log(`FAIL ${label} ${url}`);
    }
  }
}

if (runLocal) checkLocal();
if (builtDir) checkBuilt();
if (runRemote) {
  await checkRemote();
}

if (failures.length) {
  console.error(`\n${failures.length} of ${checks} checks failed:`);
  for (const failure of failures) console.error(`- ${failure}`);
  process.exitCode = 1;
} else {
  console.log(`\nAll ${checks} site checks passed.`);
}
