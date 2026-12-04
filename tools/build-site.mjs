// Builds the static Pages artifact. The source page is already plain HTML;
// this step copies docs/ and injects the release version from latest.json into
// the JSON-LD, then stamps the sitemap with the release date.
//
// Usage:
//   node tools/build-site.mjs
//   node tools/build-site.mjs --out _site

import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const root = path.resolve(here, "..");
const docs = path.join(root, "docs");

const outIndex = process.argv.indexOf("--out");
const out = path.resolve(root, outIndex >= 0 ? process.argv[outIndex + 1] : "_site");

if (out === docs) {
  throw new Error("Refusing to build over docs/. Choose another --out directory.");
}

const latestFile = path.join(docs, "latest.json");
if (!fs.existsSync(latestFile)) {
  throw new Error("docs/latest.json is missing. Run tools/make-latest-json.mjs first.");
}
const latest = JSON.parse(fs.readFileSync(latestFile, "utf8"));
if (typeof latest.version !== "string" || !latest.version) {
  throw new Error("docs/latest.json does not contain a version.");
}

fs.rmSync(out, { recursive: true, force: true });
fs.mkdirSync(out, { recursive: true });
fs.cpSync(docs, out, { recursive: true });

const indexFile = path.join(out, "index.html");
let html = fs.readFileSync(indexFile, "utf8");
const ldPattern = /<script type="application\/ld\+json">([\s\S]*?)<\/script>/i;
const ldMatch = html.match(ldPattern);
if (!ldMatch) {
  throw new Error("index.html has no JSON-LD block.");
}

const ld = JSON.parse(ldMatch[1]);
const application = Array.isArray(ld)
  ? ld.find((item) => item["@type"] === "SoftwareApplication")
  : ld;

if (!application || application["@type"] !== "SoftwareApplication") {
  throw new Error("index.html has no SoftwareApplication JSON-LD object.");
}

application.softwareVersion = latest.version;
application.downloadUrl =
  latest.installer?.url || application.downloadUrl;
if (latest.publishedAt) {
  application.datePublished = latest.publishedAt.slice(0, 10);
}

const serialised = JSON.stringify(ld, null, 2).replace(/^/gm, "  ");
html = html.replace(
  ldPattern,
  `<script type="application/ld+json">\n${serialised}\n  </script>`
);
fs.writeFileSync(indexFile, html);

const sitemapFile = path.join(out, "sitemap.xml");
if (latest.publishedAt && fs.existsSync(sitemapFile)) {
  const lastmod = latest.publishedAt.slice(0, 10);
  const sitemap = fs
    .readFileSync(sitemapFile, "utf8")
    .replace(/<lastmod>[^<]*<\/lastmod>/, `<lastmod>${lastmod}</lastmod>`);
  fs.writeFileSync(sitemapFile, sitemap);
}

console.log(`Built ${path.relative(root, out)} with version ${latest.version}.`);
