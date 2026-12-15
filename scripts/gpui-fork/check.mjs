#!/usr/bin/env node
// Comprobación offline de deriva del fork GPUI: verifica que vendor/gpui-pre*
// y los parches versionados coinciden con scripts/gpui-fork/local.lock.json.
import { createHash } from "node:crypto";
import { existsSync, readFileSync, readdirSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const root = path.resolve(here, "../..");
const lockPath = path.join(here, "local.lock.json");
const errors = [];

function sha256(bytes) {
  const file = Buffer.isBuffer(bytes) ? bytes : Buffer.from(bytes);
  const normalized = file.includes(0)
    ? file
    : Buffer.from(file.toString("latin1").replace(/\r\n/g, "\n"), "latin1");
  return createHash("sha256").update(normalized).digest("hex");
}
const relative = (file) => path.relative(root, file).split(path.sep).join("/");

function listFiles(dir, output = []) {
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) listFiles(full, output);
    else if (entry.isFile()) output.push(full);
  }
  return output;
}

if (!existsSync(lockPath)) {
  console.error("[gpui-fork:check] Falta scripts/gpui-fork/local.lock.json; ejecuta `node scripts/gpui-fork/sync.mjs write-lock`.");
  process.exit(1);
}
const lock = JSON.parse(readFileSync(lockPath, "utf8"));
for (const [rel, expected] of Object.entries(lock.sources ?? {})) {
  const file = path.join(root, rel);
  if (!existsSync(file)) {
    errors.push(`fuente ausente: ${rel}`);
    continue;
  }
  if (sha256(readFileSync(file)) !== expected) errors.push(`fuente modificada: ${rel}`);
}
const actualVendor = new Map();
for (const name of Object.keys(JSON.parse(readFileSync(path.join(here, "upstream.lock.json"), "utf8")).crates)) {
  const dir = path.join(root, "vendor", name);
  if (!existsSync(dir)) {
    errors.push(`crate vendor ausente: vendor/${name}`);
    continue;
  }
  for (const file of listFiles(dir)) actualVendor.set(relative(file), file);
}
for (const [rel, expected] of Object.entries(lock.vendor ?? {})) {
  const file = actualVendor.get(rel);
  if (!file) {
    errors.push(`archivo de vendor ausente: ${rel}`);
    continue;
  }
  actualVendor.delete(rel);
  if (sha256(readFileSync(file)) !== expected) errors.push(`vendor editado sin parche: ${rel}`);
}
for (const rel of actualVendor.keys()) errors.push(`archivo nuevo en vendor sin manifiesto: ${rel}`);

if (errors.length) {
  for (const error of errors) console.error(`[gpui-fork:check] ${error}`);
  console.error(
    "[gpui-fork:check] Si el cambio es intencional, actualiza scripts/gpui-fork/patches y ejecuta `node scripts/gpui-fork/sync.mjs write-lock`; valida con `node scripts/gpui-fork/sync.mjs verify`.",
  );
  process.exit(1);
}
console.log(
  `[gpui-fork:check] OK — ${Object.keys(lock.sources ?? {}).length} fuentes y ${Object.keys(lock.vendor ?? {}).length} archivos de vendor coinciden con local.lock.json.`,
);
