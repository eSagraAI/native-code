#!/usr/bin/env node
// Materializa la instantánea vendorizada de GPUI desde los crates fijados en
// upstream.lock.json y aplica los parches locales versionados. No se usa en
// tiempo de compilación: la app compila directamente vendor/gpui-pre*.
import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, renameSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const root = resolve(here, "../..");
const vendor = join(root, "vendor");
const lockPath = join(here, "upstream.lock.json");
const patches = join(here, "patches");
const localLockPath = join(here, "local.lock.json");
const upstream = JSON.parse(readFileSync(lockPath, "utf8"));
const names = Object.keys(upstream.crates).sort();

const normalizeText = (bytes) => bytes.includes(0)
  ? bytes
  : Buffer.from(bytes.toString("latin1").replace(/\r\n/g, "\n"), "latin1");
const sha256 = (bytes) => createHash("sha256").update(normalizeText(bytes)).digest("hex");
const hashFile = (file) => sha256(readFileSync(file));
const rel = (file) => relative(root, file).split("\\").join("/");

function fail(message) {
  console.error(`[gpui-fork] ${message}`);
  process.exit(1);
}

function ensureCommand(result, what) {
  if (result.error) fail(`${what}: ${result.error.message}`);
  if (result.status !== 0) {
    if (result.stdout) process.stderr.write(result.stdout);
    if (result.stderr) process.stderr.write(result.stderr);
    fail(`${what} terminó con código ${result.status}`);
  }
}

async function download(url, out) {
  const response = await fetch(url);
  if (!response.ok) fail(`No se pudo descargar ${url} (${response.status})`);
  writeFileSync(out, Buffer.from(await response.arrayBuffer()));
}

function extractCrate(name, workDir) {
  const spec = upstream.crates[name];
  const crateFile = join(workDir, `${name}-${spec.version}.crate`);
  writeFileSync(crateFile, readFileSync(join(workDir, "downloads", `${name}.crate`)));
  mkdirSync(join(workDir, "extract"), { recursive: true });
  const result = spawnSync("tar", ["-xzf", crateFile, "-C", join(workDir, "extract")], {
    encoding: "utf8",
  });
  ensureCommand(result, `tar ${name}`);
  const extracted = join(workDir, "extract", `${name}-${spec.version}`);
  if (!existsSync(extracted)) fail(`No se encontró ${extracted} tras extraer ${name}`);
  return extracted;
}

async function fetchUpstream(workDir) {
  mkdirSync(join(workDir, "downloads"), { recursive: true });
  const trees = new Map();
  for (const name of names) {
    const spec = upstream.crates[name];
    const downloadFile = join(workDir, "downloads", `${name}.crate`);
    await download(spec.url, downloadFile);
    const actual = createHash("sha256").update(readFileSync(downloadFile)).digest("hex");
    if (actual !== spec.sha256) {
      fail(`${name}: SHA-256 ${actual} no coincide con upstream.lock.json (${spec.sha256})`);
    }
    trees.set(name, extractCrate(name, workDir));
  }
  return trees;
}

function listFiles(dir) {
  const files = [];
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const full = join(dir, entry.name);
    if (entry.isDirectory()) files.push(...listFiles(full));
    else if (entry.isFile()) files.push(full);
  }
  return files.sort();
}

function applyPatches(name, tree) {
  const patch = join(patches, `${name}.patch`);
  if (!existsSync(patch)) fail(`Falta el parche ${rel(patch)}`);
  if (name === "gpui-pre") {
    const fixture = join(tree, "examples/image/exif-orientation-rotate-180.jpg");
    if (existsSync(fixture)) {
      mkdirSync(join(tree, "tests/assets"), { recursive: true });
      cpSync(fixture, join(tree, "tests/assets/exif-orientation-rotate-180.jpg"));
    }
  }
  rmSync(join(tree, "Cargo.lock"), { force: true });
  rmSync(join(tree, "examples"), { recursive: true, force: true });
  if (statSync(patch).size > 0) {
    const result = spawnSync("git", ["apply", "--whitespace=nowarn", patch], {
      cwd: tree,
      encoding: "utf8",
    });
    ensureCommand(result, `git apply ${name}.patch`);
  }
}

function compareTrees(expected, actual) {
  const expectedFiles = new Map(listFiles(expected).map((f) => [relative(expected, f).split("\\").join("/"), f]));
  const actualFiles = new Map(listFiles(actual).map((f) => [relative(actual, f).split("\\").join("/"), f]));
  const errors = [];
  for (const [key, file] of expectedFiles) {
    const local = actualFiles.get(key);
    if (!local) {
      errors.push(`falta ${rel(local ?? file)}`);
      continue;
    }
    if (hashFile(file) !== hashFile(local)) errors.push(`difiere ${rel(local)}`);
    actualFiles.delete(key);
  }
  for (const file of actualFiles.values()) errors.push(`sobrante ${rel(file)}`);
  return errors;
}

function writeLocalLock() {
  const files = {};
  const sources = {
    "scripts/gpui-fork/upstream.lock.json": hashFile(lockPath),
    "scripts/gpui-fork/sync.mjs": hashFile(fileURLToPath(import.meta.url)),
    "scripts/gpui-fork/check.mjs": hashFile(join(here, "check.mjs")),
  };
  for (const name of names) {
    const patch = join(patches, `${name}.patch`);
    if (!existsSync(patch)) fail(`Falta el parche ${rel(patch)}`);
    sources[rel(patch)] = hashFile(patch);
  }
  for (const name of names) {
    const dir = join(vendor, name);
    if (!existsSync(dir)) fail(`Falta vendor/${name}`);
    for (const file of listFiles(dir)) {
      files[rel(file)] = hashFile(file);
    }
  }
  const lock = { format: 1, tool: "native-code-gpui-fork", sources, vendor: files };
  writeFileSync(localLockPath, `${JSON.stringify(lock, null, 2)}\n`);
  console.log(
    `[gpui-fork] local.lock.json actualizado (${Object.keys(sources).length} fuentes, ${Object.keys(files).length} archivos de vendor).`,
  );
}

function exportPatches(cleanDir) {
  const changed = {};
  for (const name of names) {
    const upstreamDir = join(cleanDir, name);
    if (!existsSync(upstreamDir)) fail(`Falta ${rel(upstreamDir)} en la instantánea limpia`);
    const localDir = join(vendor, name);
    const cleanFiles = new Map(listFiles(upstreamDir).map((f) => [relative(upstreamDir, f).split("\\").join("/"), f]));
    const localFiles = new Map(listFiles(localDir).map((f) => [relative(localDir, f).split("\\").join("/"), f]));
    const chunks = [];
    for (const key of [...localFiles.keys()].sort()) {
      const local = localFiles.get(key);
      const upstreamFile = cleanFiles.get(key);
      if (!upstreamFile) {
        // El fixture EXIF binario lo copia applyPatches desde examples/;
        // cualquier otro archivo nuevo debe viajar en el parche como texto.
        const localBytes = readFileSync(local);
        if (localBytes.includes(0)) {
          if (name === "gpui-pre" && key === "tests/assets/exif-orientation-rotate-180.jpg") continue;
          fail(`Archivo binario local sin origen upstream: ${name}/${key}`);
        }
        const localText = normalizeText(localBytes).toString("utf8");
        if (!localText.endsWith("\n")) fail(`El archivo nuevo ${key} debe terminar en salto de línea`);
        const added = localText.slice(0, -1).split("\n");
        const diff = unified([], added, "/dev/null", `b/${key}`);
        if (diff) {
          chunks.push(`diff --git a/${key} b/${key}\nnew file mode 100644\n${diff}`);
          changed[name] = (changed[name] ?? 0) + 1;
        }
        continue;
      }
      const localText = normalizeText(readFileSync(local)).toString("utf8");
      const upstreamText = normalizeText(readFileSync(upstreamFile)).toString("utf8");
      if (localText === upstreamText) continue;
      if (!localText.endsWith("\n") || !upstreamText.endsWith("\n")) {
        fail(`Sin salto de línea final en ${name}/${key}; el generador requiere archivos terminados en LF`);
      }
      // Implementación mínima de diff unificado sin dependencias externas.
      const a = upstreamText.slice(0, -1).split("\n");
      const b = localText.slice(0, -1).split("\n");
      const diff = unified(a, b, `a/${key}`, `b/${key}`);
      if (!diff) continue;
      chunks.push(`diff --git a/${key} b/${key}\n${diff}`);
      changed[name] = (changed[name] ?? 0) + 1;
    }
    writeFileSync(join(patches, `${name}.patch`), chunks.join(""), "utf8");
    for (const key of cleanFiles.keys()) {
      if (localFiles.has(key) || key === "Cargo.lock" || key.startsWith("examples/")) continue;
      fail(`Archivo upstream ausente en vendor: ${name}/${key}`);
    }
  }
  console.log(
    `[gpui-fork] Parches regenerados: ${Object.entries(changed).map(([k, v]) => `${k}=${v}`).join(", ") || "sin cambios"}.`,
  );
  writeLocalLock();
}

// Diff unificado LCS por líneas (suficiente para los archivos del fork; ~1.5k líneas max).
function unified(a, b, fromfile, tofile) {
  const n = a.length;
  const m = b.length;
  const dp = Array.from({ length: n + 1 }, () => new Uint32Array(m + 1));
  for (let i = n - 1; i >= 0; i--) {
    for (let j = m - 1; j >= 0; j--) {
      dp[i][j] = a[i] === b[j] ? dp[i + 1][j + 1] + 1 : Math.max(dp[i + 1][j], dp[i][j + 1]);
    }
  }
  const ops = [];
  let i = 0;
  let j = 0;
  while (i < n || j < m) {
    if (i < n && j < m && a[i] === b[j]) {
      ops.push(["equal", a[i]]);
      i++;
      j++;
    } else if (j < m && (i === n || dp[i][j + 1] >= dp[i + 1][j])) {
      ops.push(["insert", b[j++]]);
    } else {
      ops.push(["delete", a[i++]]);
    }
  }
  const context = 3;
  const changes = [];
  for (let k = 0; k < ops.length; k++) {
    if (ops[k][0] !== "equal") changes.push(k);
  }
  if (changes.length === 0) return null;
  const hunks = [];
  let start = Math.max(0, changes[0] - context);
  let end = Math.min(ops.length, changes[0] + context + 1);
  for (const change of changes.slice(1)) {
    const nextStart = Math.max(0, change - context);
    const nextEnd = Math.min(ops.length, change + context + 1);
    if (nextStart <= end) end = Math.max(end, nextEnd);
    else {
      hunks.push([start, end]);
      start = nextStart;
      end = nextEnd;
    }
  }
  hunks.push([start, end]);
  let out = `--- ${fromfile}\n+++ ${tofile}\n`;
  for (const [hstart, hend] of hunks) {
    let aPos = 1;
    let bPos = 1;
    for (let k = 0; k < hstart; k++) {
      if (ops[k][0] !== "insert") aPos++;
      if (ops[k][0] !== "delete") bPos++;
    }
    let aCount = 0;
    let bCount = 0;
    for (let k = hstart; k < hend; k++) {
      if (ops[k][0] !== "insert") aCount++;
      if (ops[k][0] !== "delete") bCount++;
    }
    out += `@@ -${aPos},${aCount} +${bPos},${bCount} @@\n`;
    for (let k = hstart; k < hend; k++) {
      const [kind, line] = ops[k];
      out += `${kind === "equal" ? " " : kind === "insert" ? "+" : "-"}${line}\n`;
    }
  }
  return out;
}

const args = process.argv.slice(2);
const command = args[0] ?? "help";

if (command === "help" || command === "--help" || command === "-h") {
  console.log(`Uso: node scripts/gpui-fork/sync.mjs <comando>

  extract <DIR>       Descarga los crates fijados y extrae la instantánea limpia.
  materialize <DIR>   Extrae y aplica parches locales en DIR (sin tocar vendor/).
  verify              Materializa en temporal y verifica que coincide con vendor/.
  export <DIR>        Regenera patches/*.patch y local.lock.json desde una instantánea limpia.
  write-lock          Solo recalcula local.lock.json desde vendor/ y los parches.`);
  process.exit(0);
}

if (command === "write-lock") {
  writeLocalLock();
  process.exit(0);
}

if (command === "export") {
  const clean = resolve(args[1] ?? fail("Falta el directorio de instantánea limpia"));
  exportPatches(clean);
  process.exit(0);
}

const work = mkdtempSync(join(tmpdir(), "native-code-gpui-fork-"));
try {
  const trees = await fetchUpstream(work);
  if (command === "extract") {
    const out = resolve(args[1] ?? fail("Falta DIR"));
    for (const name of names) {
      rmSync(join(out, name), { recursive: true, force: true });
      mkdirSync(join(out, name), { recursive: true });
      cpSync(trees.get(name), join(out, name), { recursive: true });
    }
    console.log(`[gpui-fork] Instantánea limpia extraída en ${out}`);
  } else if (command === "materialize") {
    const out = resolve(args[1] ?? fail("Falta DIR"));
    for (const name of names) {
      rmSync(join(out, name), { recursive: true, force: true });
      mkdirSync(join(out, name), { recursive: true });
      cpSync(trees.get(name), join(out, name), { recursive: true });
      applyPatches(name, join(out, name));
    }
    console.log(`[gpui-fork] Instantánea con parches materializada en ${out}`);
  } else if (command === "verify") {
    const errors = [];
    for (const name of names) {
      applyPatches(name, trees.get(name));
      errors.push(...compareTrees(trees.get(name), join(vendor, name)));
    }
    if (errors.length) {
      for (const error of errors) console.error(`[gpui-fork] ${error}`);
      fail("vendor/ no coincide con upstream.lock.json + patches/");
    }
    console.log(
      `[gpui-fork] OK — upstream ${upstream.crates["gpui-pre"].version} + ${names.length} parches reproduce vendor/ (${names.length} crates).`,
    );
  } else {
    fail(`Comando desconocido: ${command}`);
  }
} finally {
  rmSync(work, { recursive: true, force: true });
}
