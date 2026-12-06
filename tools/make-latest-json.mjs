// Writes docs/latest.json, the one source of truth for the landing page and
// README badges. The release workflow runs this after packaging.
//
// Usage with a packaged dist folder (hashes and sizes are read from disk):
//   node tools/make-latest-json.mjs --dist dist --published-at 2026-12-04T08:52:12Z
//
// Usage with explicit values:
//   node tools/make-latest-json.mjs --version 0.11.0-alpha --tag v0.11.0-alpha \
//     --published-at 2026-12-04T08:52:12Z \
//     --installer-size 9876035 --installer-sha256 02a9... \
//     --portable-size 10458359 --portable-sha256 d0b5...
//
// Add --notes-file <file> to include the short lines shown under the app's
// "What's changed?" tooltip.

import crypto from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const root = path.resolve(here, "..");
const repo = "https://github.com/prantosmss/night-downloader";
const releases = `${repo}/releases`;

function usage() {
  console.log(`Usage:
  node tools/make-latest-json.mjs [options]

Options:
  --dist <dir>                 Read stable-named files from a packaged dist folder.
  --version <version>          Defaults to the workspace version in Cargo.toml.
  --tag <tag>                  Defaults to v<version>.
  --published-at <iso-date>    Defaults to the current time.
  --installer-size <bytes>     Required when --dist is not used.
  --installer-sha256 <hash>    Required when --dist is not used.
  --portable-size <bytes>      Required when --dist is not used.
  --portable-sha256 <hash>     Required when --dist is not used.
  --out <file>                 Defaults to docs/latest.json.
  --release-url <url>          Defaults to the tagged release page.
  --notes-url <url>            Defaults to the release URL.
  --notes-file <file>          Plain bullet notes shown under "What's changed?".
  --checksums-url <url>        Defaults to releases/latest/download/SHA256SUMS.txt.
`);
}

function parseArgs(argv) {
  const args = {};
  for (let i = 0; i < argv.length; i += 1) {
    const item = argv[i];
    if (item === "--help" || item === "-h") {
      args.help = true;
      continue;
    }
    if (!item.startsWith("--")) {
      throw new Error(`Unexpected argument: ${item}`);
    }
    const key = item.slice(2);
    const value = argv[i + 1];
    if (value === undefined || value.startsWith("--")) {
      throw new Error(`Missing value for --${key}.`);
    }
    args[key] = value;
    i += 1;
  }
  return args;
}

function workspaceVersion() {
  const cargo = fs.readFileSync(path.join(root, "Cargo.toml"), "utf8");
  const match = cargo.match(/^version\s*=\s*"([^"]+)"/m);
  if (!match) throw new Error("Could not read the workspace version from Cargo.toml.");
  return match[1];
}

function readStableAsset(dist, name) {
  const file = path.join(dist, name);
  if (!fs.existsSync(file)) {
    throw new Error(`Missing stable-named release asset: ${path.relative(root, file)}`);
  }
  const bytes = fs.readFileSync(file);
  return {
    size: bytes.length,
    sha256: crypto.createHash("sha256").update(bytes).digest("hex"),
  };
}

function verifyChecksums(dist, assets) {
  const file = path.join(dist, "SHA256SUMS.txt");
  if (!fs.existsSync(file)) return;
  const sums = new Map();
  for (const line of fs.readFileSync(file, "utf8").split(/\r?\n/)) {
    const match = line.match(/^([0-9a-f]{64})\s+\*?(.+)$/i);
    if (match) sums.set(match[2], match[1].toLowerCase());
  }
  for (const [name, asset] of Object.entries(assets)) {
    const recorded = sums.get(name);
    if (recorded && recorded !== asset.sha256) {
      throw new Error(`SHA256SUMS.txt does not match ${name}.`);
    }
  }
}

function sizeLabel(bytes) {
  const mib = bytes / (1024 * 1024);
  return `${mib.toFixed(1)} MB`;
}

// GitHub's generated notes are Markdown. The app shows a small tooltip, so
// keep only short plain bullet lines and drop headings, author links and the
// new-contributor thank-yous.
function cleanNotes(text) {
  const notes = [];
  let skipSection = false;
  for (const line of text.replace(/^\uFEFF/, "").split(/\r?\n/)) {
    const trimmed = line.trim();
    if (/^#{1,6}\s/.test(trimmed)) {
      skipSection = /new contributors/i.test(trimmed);
      continue;
    }
    if (skipSection) continue;
    const match = trimmed.match(/^[*-]\s+(.+)$/);
    if (!match) continue;
    let note = match[1]
      .replace(/\[([^\]]+)\]\([^)]*\)/g, "$1")
      .replace(/\s+by\s+@[^\s]+(?:\s+in\s+https?:\/\/\S+)?$/i, "")
      .replace(/https?:\/\/\S+/g, "")
      .replace(/[*_`]/g, "")
      .replace(/\s+/g, " ")
      .trim();
    if (!note) continue;
    if (/made their first contribution/i.test(note)) continue;
    if (note.length > 180) note = `${note.slice(0, 179).trimEnd()}…`;
    if (!notes.includes(note)) notes.push(note);
    if (notes.length === 6) break;
  }
  return notes;
}

function normaliseHash(value, label) {
  if (!/^[0-9a-f]{64}$/i.test(value || "")) {
    throw new Error(`${label} must be a 64-character SHA-256 hash.`);
  }
  return value.toLowerCase();
}

function positiveInteger(value, label) {
  const number = Number(value);
  if (!Number.isSafeInteger(number) || number <= 0) {
    throw new Error(`${label} must be a positive whole number of bytes.`);
  }
  return number;
}

const args = parseArgs(process.argv.slice(2));
if (args.help) {
  usage();
  process.exit(0);
}

const version = args.version || workspaceVersion();
const tag = args.tag || `v${version}`;

if (!/^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?$/.test(version)) {
  throw new Error(`Version "${version}" is not a valid release version.`);
}
if (tag !== `v${version}`) {
  throw new Error(`Tag "${tag}" must match v${version}.`);
}

let setup = {
  size: args["installer-size"] ? positiveInteger(args["installer-size"], "installer size") : null,
  sha256: args["installer-sha256"]
    ? normaliseHash(args["installer-sha256"], "installer SHA-256")
    : null,
};
let portable = {
  size: args["portable-size"] ? positiveInteger(args["portable-size"], "portable size") : null,
  sha256: args["portable-sha256"]
    ? normaliseHash(args["portable-sha256"], "portable SHA-256")
    : null,
};

if (args.dist) {
  const dist = path.resolve(root, args.dist);
  setup = readStableAsset(dist, "Night-Downloader-Setup.exe");
  portable = readStableAsset(dist, "Night-Downloader.zip");
  verifyChecksums(dist, {
    "Night-Downloader-Setup.exe": setup,
    "Night-Downloader.zip": portable,
  });
}

if (!setup.size || !setup.sha256) {
  throw new Error("Installer size and SHA-256 are required. Pass --dist or both installer values.");
}
if (!portable.size || !portable.sha256) {
  throw new Error("Portable size and SHA-256 are required. Pass --dist or both portable values.");
}

const publishedAt = new Date(args["published-at"] || Date.now());
if (Number.isNaN(publishedAt.getTime())) {
  throw new Error("The published date is not a valid date.");
}

let notes = [];
if (args["notes-file"]) {
  const notesFile = path.resolve(root, args["notes-file"]);
  if (!fs.existsSync(notesFile)) {
    throw new Error(`Missing release notes file: ${path.relative(root, notesFile)}`);
  }
  notes = cleanNotes(fs.readFileSync(notesFile, "utf8"));
}

const data = {
  schemaVersion: 1,
  version,
  tag,
  publishedAt: publishedAt.toISOString(),
  releaseUrl: args["release-url"] || `${releases}/tag/${tag}`,
  notesUrl: args["notes-url"] || `${releases}/tag/${tag}`,
  notes,
  installer: {
    name: "Night-Downloader-Setup.exe",
    url: `${releases}/latest/download/Night-Downloader-Setup.exe`,
    size: setup.size,
    sizeLabel: sizeLabel(setup.size),
    sha256: setup.sha256,
  },
  portable: {
    name: "Night-Downloader.zip",
    url: `${releases}/latest/download/Night-Downloader.zip`,
    size: portable.size,
    sizeLabel: sizeLabel(portable.size),
    sha256: portable.sha256,
  },
  checksumsUrl: args["checksums-url"] || `${releases}/latest/download/SHA256SUMS.txt`,
};

const out = path.resolve(root, args.out || path.join("docs", "latest.json"));
fs.mkdirSync(path.dirname(out), { recursive: true });
fs.writeFileSync(out, `${JSON.stringify(data, null, 2)}\n`);

console.log(
  `Wrote ${path.relative(root, out)} for ${version} (${data.installer.sizeLabel} installer).`
);
