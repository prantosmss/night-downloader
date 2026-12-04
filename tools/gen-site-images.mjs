// Generates the responsive lossless WebP screenshots and the social card.
// Requires ffmpeg (already required by tools/screenshots.ps1). The social card
// also needs Chrome; pass CHROME_PATH or --chrome.
//
// Usage:
//   node tools/gen-site-images.mjs
//   node tools/gen-site-images.mjs --only images
//   node tools/gen-site-images.mjs --only og --chrome "C:\path\to\chrome.exe"

import { spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const root = path.resolve(here, "..");
const shots = path.join(root, "docs", "screenshots");
const assets = path.join(root, "docs", "assets");

const onlyIndex = process.argv.indexOf("--only");
const only = onlyIndex >= 0 ? process.argv[onlyIndex + 1] : "all";
const chromeIndex = process.argv.indexOf("--chrome");
const chromeArg = chromeIndex >= 0 ? process.argv[chromeIndex + 1] : "";

if (!["all", "images", "og"].includes(only)) {
  throw new Error("--only must be images, og, or all.");
}

function run(command, args, options = {}) {
  const result = spawnSync(command, args, {
    stdio: "inherit",
    windowsHide: true,
    ...options,
  });
  if (result.error) throw result.error;
  if (result.status !== 0) {
    throw new Error(`${command} exited with code ${result.status}.`);
  }
}

function findFfmpeg() {
  const result = spawnSync("ffmpeg", ["-version"], { stdio: "ignore", windowsHide: true });
  if (result.status === 0) return "ffmpeg";
  throw new Error("ffmpeg is required. Install it with: winget install Gyan.FFmpeg");
}

const variants = [
  { base: "01-downloads-dark", widths: [560, 840, 1120, 1680, 2240] },
  { base: "02-add-link-dark", widths: [520, 1040] },
  // These three are native-size crops or tall shots. Extra downscaled
  // candidates were larger than the native file, so only keep the useful pair.
  { base: "03-disk-space-dark", widths: [560, 1120] },
  { base: "04-browser-dark", widths: [560, 1120] },
  { base: "05-tray-dark", widths: [460, 920] },
  { base: "06-settings-dark", widths: [560, 840, 1120, 1680] },
  { base: "07-theme-pair", widths: [1120, 1692, 2256] },
];

function generateImages() {
  const ffmpeg = findFfmpeg();

  for (const item of variants) {
    const source = path.join(shots, `${item.base}.png`);
    if (!fs.existsSync(source)) throw new Error(`Missing source screenshot: ${source}`);

    const wanted = new Set(item.widths.map((width) => `${item.base}-${width}.webp`));
    for (const file of fs.readdirSync(shots)) {
      if (file.startsWith(`${item.base}-`) && file.endsWith(".webp") && !wanted.has(file)) {
        fs.rmSync(path.join(shots, file));
      }
    }

    for (const width of item.widths) {
      const output = path.join(shots, `${item.base}-${width}.webp`);
      run(ffmpeg, [
        "-hide_banner",
        "-loglevel",
        "error",
        "-y",
        "-i",
        source,
        "-vf",
        `scale=${width}:-2:flags=lanczos`,
        "-frames:v",
        "1",
        "-c:v",
        "libwebp",
        "-lossless",
        "1",
        "-compression_level",
        "6",
        output,
      ]);
      const bytes = fs.statSync(output).size;
      console.log(`${path.relative(root, output)}  ${(bytes / 1024).toFixed(1)} KB`);
    }
  }
}

function findChrome() {
  if (chromeArg && fs.existsSync(chromeArg)) return chromeArg;
  if (process.env.CHROME_PATH && fs.existsSync(process.env.CHROME_PATH)) {
    return process.env.CHROME_PATH;
  }

  const candidates = [
    path.join(process.env.LOCALAPPDATA || "", "Google", "Chrome", "Application", "chrome.exe"),
    "C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe",
    "C:\\Program Files (x86)\\Google\\Chrome\\Application\\chrome.exe",
    path.join(process.env.LOCALAPPDATA || "", "Microsoft", "Edge", "Application", "msedge.exe"),
    "C:\\Program Files (x86)\\Microsoft\\Edge\\Application\\msedge.exe",
    "C:\\Program Files\\Microsoft\\Edge\\Application\\msedge.exe",
  ];

  return candidates.find((candidate) => candidate && fs.existsSync(candidate)) || "";
}

function generateSocialCard() {
  const chrome = findChrome();
  if (!chrome) {
    console.warn(
      "Skipped the social card: Chrome was not found. Pass --chrome or set CHROME_PATH."
    );
    return;
  }

  const source = path.join(here, "social-card.html");
  const output = path.join(assets, "og-card.png");
  const screenshot = pathToFileURL(source).href;

  run(chrome, [
    "--headless",
    "--disable-gpu",
    "--no-sandbox",
    "--hide-scrollbars",
    "--allow-file-access-from-files",
    "--force-device-scale-factor=1",
    "--window-size=1200,630",
    `--screenshot=${output}`,
    screenshot,
  ]);

  const bytes = fs.statSync(output).size;
  console.log(`${path.relative(root, output)}  ${(bytes / 1024).toFixed(1)} KB`);
}

if (only === "all" || only === "images") generateImages();
if (only === "all" || only === "og") generateSocialCard();
