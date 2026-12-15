#!/usr/bin/env node
// Comprobación rápida de deriva sin dependencias npm: verifica que las fuentes
// del proyecto de herramientas y los artefactos versionados coinciden con el
// manifiesto generado por build.mjs.
import { createHash } from "node:crypto";
import { existsSync, readFileSync, readdirSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const root = path.resolve(here, "../..");
const manifestPath = path.join(here, "sources.lock.json");
const skipped = new Set(["node_modules", "sources.lock.json"]);
const errors = [];

function sha256(data) {
  const bytes = Buffer.isBuffer(data) ? data : Buffer.from(data);
  const normalized = bytes.includes(0)
    ? bytes
    : Buffer.from(bytes.toString("latin1").replace(/\r\n/g, "\n"), "latin1");
  return createHash("sha256").update(normalized).digest("hex");
}
const relative = (file) => path.relative(root, file).split(path.sep).join("/");

function listFiles(dir, output = []) {
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    if (skipped.has(entry.name)) continue;
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) listFiles(full, output);
    else if (entry.isFile()) output.push(full);
  }
  return output;
}

if (!existsSync(manifestPath)) {
  console.error("[editor:check] Falta scripts/editor-tools/sources.lock.json; ejecuta `npm run editor:build`.");
  process.exit(1);
}
const manifest = JSON.parse(readFileSync(manifestPath, "utf8"));
const actualSources = new Map(listFiles(here).map((file) => [relative(file), file]));
for (const [rel, expected] of Object.entries(manifest.sources ?? {})) {
  const file = actualSources.get(rel);
  if (!file) {
    errors.push(`fuente eliminada: ${rel}`);
    continue;
  }
  actualSources.delete(rel);
  if (sha256(readFileSync(file)) !== expected) {
    errors.push(`fuente modificada sin regenerar: ${rel}`);
  }
}
for (const rel of actualSources.keys()) {
  errors.push(`fuente nueva sin generar: ${rel}`);
}
for (const [rel, expected] of Object.entries(manifest.outputs ?? {})) {
  const file = path.join(root, rel);
  if (!existsSync(file)) {
    errors.push(`artefacto ausente: ${rel}`);
    continue;
  }
  if (sha256(readFileSync(file)) !== expected) {
    errors.push(`artefacto modificado o desincronizado: ${rel}`);
  }
}
const license = manifest.outputs?.["crates/native-code-gpui/assets/native-editor.LICENSE.txt"];
if (!license) errors.push("el manifiesto no incluye native-editor.LICENSE.txt");

if (errors.length) {
  for (const error of errors) console.error(`[editor:check] ${error}`);
  console.error("[editor:check] Ejecuta `npm run editor:build` tras revisar el cambio.");
  process.exit(1);
}
console.log(
  `[editor:check] OK — ${Object.keys(manifest.sources ?? {}).length} fuentes y ${Object.keys(manifest.outputs ?? {}).length} artefactos coinciden con el manifiesto.`,
);
