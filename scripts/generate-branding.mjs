#!/usr/bin/env node
// Regenera los PNG/ICO/ICNS de marca a partir de los SVG de assets/branding.
// Requiere un navegador Chromium/Edge instalado; permite indicar su ruta con
// NATIVE_CODE_BROWSER. Los SVG son la fuente de verdad del diseño.
import { spawnSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const branding = join(root, "assets/branding");
const appAssets = join(root, "crates/native-code-gpui/assets");
const work = mkdtempSync(join(tmpdir(), "native-code-branding-"));

const browserCandidates = [
  process.env.NATIVE_CODE_BROWSER,
  "C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe",
  "C:/Program Files/Microsoft/Edge/Application/msedge.exe",
  "C:/Program Files/Google/Chrome/Application/chrome.exe",
  "C:/Program Files (x86)/Google/Chrome/Application/chrome.exe",
  "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
  "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
  "/usr/bin/microsoft-edge",
  "/usr/bin/google-chrome",
  "/usr/bin/chromium",
  "/usr/bin/chromium-browser",
].filter(Boolean);
const browser = browserCandidates.find((path) => existsSync(path));
if (!browser) {
  console.error("No se encontró Edge/Chrome. Define NATIVE_CODE_BROWSER con la ruta del ejecutable.");
  process.exit(1);
}

function pngDimensions(buffer) {
  if (buffer.subarray(0, 8).toString("hex") !== "89504e470d0a1a0a") {
    throw new Error("La salida no es un PNG válido");
  }
  return { width: buffer.readUInt32BE(16), height: buffer.readUInt32BE(20) };
}

function renderSvg(svgPath, size, outPath, index) {
  const svg = readFileSync(svgPath, "utf8");
  const sized = svg.replace(/<svg\b([^>]*)>/, (_, attrs) => {
    const next = attrs
      .replace(/\swidth="[^"]*"/, ` width="${size}"`)
      .replace(/\sheight="[^"]*"/, ` height="${size}"`);
    return `<svg${next}>`;
  });
  const input = join(work, `source-${index}.svg`);
  writeFileSync(input, sized);
  const profile = join(work, `profile-${index}`);
  mkdirSync(profile, { recursive: true });
  const result = spawnSync(
    browser,
    [
      "--headless=new",
      "--disable-gpu",
      "--hide-scrollbars",
      "--force-device-scale-factor=1",
      "--default-background-color=00000000",
      `--window-size=${size},${size}`,
      `--user-data-dir=${profile}`,
      `--screenshot=${outPath}`,
      pathToFileURL(input).href,
    ],
    { stdio: "ignore" },
  );
  if (!existsSync(outPath)) {
    throw new Error(`No se pudo renderizar ${svgPath} a ${size}px (código ${result.status})`);
  }
  const buffer = readFileSync(outPath);
  const dimensions = pngDimensions(buffer);
  if (dimensions.width !== size || dimensions.height !== size) {
    throw new Error(
      `Salida inesperada para ${svgPath}: ${dimensions.width}x${dimensions.height} en lugar de ${size}x${size}`,
    );
  }
  return buffer;
}

function buildIco(entries) {
  const header = Buffer.alloc(6);
  header.writeUInt16LE(0, 0);
  header.writeUInt16LE(1, 2);
  header.writeUInt16LE(entries.length, 4);
  const directory = Buffer.alloc(entries.length * 16);
  let offset = 6 + directory.length;
  entries.forEach(({ size, png }, index) => {
    const entry = index * 16;
    directory.writeUInt8(size >= 256 ? 0 : size, entry);
    directory.writeUInt8(size >= 256 ? 0 : size, entry + 1);
    directory.writeUInt8(0, entry + 2);
    directory.writeUInt8(0, entry + 3);
    directory.writeUInt16LE(1, entry + 4);
    directory.writeUInt16LE(32, entry + 6);
    directory.writeUInt32LE(png.length, entry + 8);
    directory.writeUInt32LE(offset, entry + 12);
    offset += png.length;
  });
  return Buffer.concat([header, directory, ...entries.map(({ png }) => png)]);
}

function buildIcns(entries) {
  const chunks = entries.map(({ type, png }) => {
    const header = Buffer.alloc(8);
    header.write(type, 0, 4, "ascii");
    header.writeUInt32BE(8 + png.length, 4);
    return Buffer.concat([header, png]);
  });
  const body = Buffer.concat(chunks);
  const header = Buffer.alloc(8);
  header.write("icns", 0, 4, "ascii");
  header.writeUInt32BE(8 + body.length, 4);
  return Buffer.concat([header, body]);
}

try {
  const iconSvg = join(branding, "native-code-icon.svg");
  const monoMark = join(branding, "native-code-mark-mono.svg");
  const rendered = new Map();
  let renderIndex = 0;
  const render = (svg, size) => {
    const key = `${svg}:${size}`;
    if (!rendered.has(key)) {
      const out = join(work, `render-${renderIndex++}.png`);
      rendered.set(key, renderSvg(svg, size, out, renderIndex));
    }
    return rendered.get(key);
  };

  const icon1024 = render(iconSvg, 1024);
  writeFileSync(join(branding, "icon.png"), icon1024);
  // El binario embebe el icono desde crates/native-code-gpui/assets; la copia
  // en branding/ es la fuente para instaladores y escritorios Linux.
  writeFileSync(join(appAssets, "native-code.png"), icon1024);

  const icoSizes = [16, 20, 24, 32, 40, 48, 64, 128, 256];
  const ico = buildIco(icoSizes.map((size) => ({ size, png: render(iconSvg, size) })));
  writeFileSync(join(branding, "icon.ico"), ico);

  const icnsTypes = [
    ["icp4", 16],
    ["icp5", 32],
    ["icp6", 64],
    ["ic07", 128],
    ["ic08", 256],
    ["ic09", 512],
    ["ic10", 1024],
  ];
  const icns = buildIcns(icnsTypes.map(([type, size]) => ({ type, png: render(iconSvg, size) })));
  writeFileSync(join(branding, "icon.icns"), icns);

  writeFileSync(join(branding, "native-code-menubar.png"), render(monoMark, 64));

  console.log(
    `[branding] Generados icon.png, icon.ico (${icoSizes.length} tamaños), icon.icns (${icnsTypes.length}), native-code-menubar.png y native-code.png`,
  );
} finally {
  rmSync(work, { recursive: true, force: true });
}
