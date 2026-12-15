#!/usr/bin/env node
// Regenera los bundles del editor y de ajustes desde sus fuentes locales.
// Las dependencias viven en scripts/editor-tools/node_modules (npm ci), nunca
// en la raíz de runtime ni en tiempo de compilación de la app.
import { createHash } from "node:crypto";
import { existsSync } from "node:fs";
import { mkdir, readFile, readdir, writeFile } from "node:fs/promises";
import path from "node:path";
import { fileURLToPath } from "node:url";
import vm from "node:vm";

const here = path.dirname(fileURLToPath(import.meta.url));
const root = path.resolve(here, "../..");
const assets = path.join(root, "crates/native-code-gpui/assets");
const checkOnly = process.argv.includes("--check");

let build;
try {
  ({ build } = await import("esbuild"));
} catch {
  console.error(
    "Faltan las dependencias de herramientas. Ejecuta una vez:\n  npm ci --prefix scripts/editor-tools",
  );
  process.exit(1);
}

function sha256(data) {
  const bytes = Buffer.isBuffer(data) ? data : Buffer.from(data);
  const normalized = bytes.includes(0)
    ? bytes
    : Buffer.from(bytes.toString("latin1").replace(/\r\n/g, "\n"), "latin1");
  return createHash("sha256").update(normalized).digest("hex");
}
const relative = (file) => path.relative(root, file).split(path.sep).join("/");

async function listFiles(dir, skip = new Set(["node_modules", "sources.lock.json"])) {
  const files = [];
  for (const entry of await readdir(dir, { withFileTypes: true })) {
    if (skip.has(entry.name)) continue;
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) files.push(...(await listFiles(full, skip)));
    else if (entry.isFile()) files.push(full);
  }
  return files.sort((a, b) => relative(a).localeCompare(relative(b)));
}

// El generador original emitía un IIFE estricto; QuickJS bloquea la ruta
// asíncrona de análisis grande si falta esta directiva.
const withStrict = (buffer) => Buffer.concat([Buffer.from('"use strict";'), buffer]);

async function bundle(options) {
  const result = await build({ write: false, logLevel: "silent", ...options });
  if (result.outputFiles.length !== 1) {
    throw new Error(`Expected one output for ${options.entryPoints ?? "stdin"}`);
  }
  return Buffer.from(result.outputFiles[0].contents);
}

async function editorOptions(entry) {
  return {
    absWorkingDir: path.join(here, "tools/native-editor"),
    entryPoints: [entry],
    bundle: true,
    format: "iife",
    platform: "neutral",
    target: "es2020",
    minify: true,
    nodePaths: [path.join(here, "node_modules")],
    // Keep every editor package on this tool project's pinned instances,
    // matching the original generator's resolution.
    plugins: [
      {
        name: "native-package-paths",
        setup(build) {
          build.onResolve({ filter: /^@(codemirror|lezer|replit)\// }, (args) => ({
            path: fileURLToPath(import.meta.resolve(args.path)),
          }));
        },
      },
    ],
  };
}

async function buildPalettes() {
  const result = await build({
    absWorkingDir: here,
    stdin: {
      contents:
        'import { WORKSPACE_THEMES } from "./src/features/settings/model/workspaceThemes.ts"; globalThis.palettes = Object.fromEntries(WORKSPACE_THEMES.map(t => [t.id, { dark: { ...t.dark.syntax, heading: t.dark.heading }, light: { ...t.light.syntax, heading: t.light.heading } }]));',
      resolveDir: here,
      loader: "ts",
    },
    bundle: true,
    format: "iife",
    platform: "neutral",
    target: "es2020",
    write: false,
    logLevel: "silent",
    nodePaths: [path.join(here, "node_modules")],
  });
  const sandbox = vm.createContext({});
  vm.runInContext(result.outputFiles[0].text, sandbox);
  const palettes = sandbox.palettes;
  const ids = Object.keys(palettes);
  if (ids.length === 0) throw new Error("No workspace themes found for editor palettes");
  const keys = ["keyword", "callable", "string", "type", "tag", "number", "comment", "property", "meta", "invalid", "heading"];
  for (const id of ids) {
    for (const mode of ["dark", "light"]) {
      for (const key of keys) {
        if (!/^#[0-9a-f]{6}$/i.test(palettes[id][mode][key] ?? "")) {
          throw new Error(`Invalid ${id}/${mode}/${key} palette color`);
        }
      }
    }
  }
  return Buffer.from(`${JSON.stringify(palettes, null, 2)}\n`);
}

async function buildLicense() {
  const modules = path.join(here, "node_modules");
  const notices = [await readFile(path.join(modules, "prettier/THIRD-PARTY-NOTICES.md"), "utf8")];
  for (const scope of ["@codemirror", "@lezer", "@replit"]) {
    const dir = path.join(modules, scope);
    for (const name of (await readdir(dir)).sort()) {
      const folder = path.join(dir, name);
      const pkg = JSON.parse(await readFile(path.join(folder, "package.json"), "utf8"));
      notices.push(`${pkg.name} ${pkg.version}\n${await readFile(path.join(folder, "LICENSE"), "utf8")}`);
    }
  }
  for (const name of ["crelt", "style-mod", "w3c-keyname", "prettier"]) {
    const folder = path.join(modules, name);
    const pkg = JSON.parse(await readFile(path.join(folder, "package.json"), "utf8"));
    notices.push(`${pkg.name} ${pkg.version}\n${await readFile(path.join(folder, "LICENSE"), "utf8")}`);
  }
  return Buffer.from(notices.join("\n\n").replace(/\r\n/g, "\n"));
}

async function smokeCheck(editor, formatter, arcade, palettes) {
  const editorBox = vm.createContext({});
  vm.runInContext(editor.toString("utf8"), editorBox);
  const sample = JSON.parse(await editorBox.nativeCodeAnalyze("test.json", '{"bad": }', "{}"));
  if (!sample.diagnostics.length || !sample.changes?.length) {
    throw new Error("Native analysis smoke check failed");
  }
  const lines = [];
  for (let i = 0; i < 400; i++) {
    lines.push(`export function sample${i}(value: number) { return <div data-i={${i}}>{value + ${i}}</div>; }`);
  }
  const largeSource = lines.join("\n");
  const largeAnalysis = JSON.parse(
    await editorBox.nativeCodeAnalyze(
      "App.tsx",
      largeSource,
      `${largeSource}\nexport const previousHighlightTail = "tail";\n`,
    ),
  );
  if (!largeAnalysis.tokens.some((token) => token.to > largeSource.length - 1024)) {
    throw new Error("Large-file highlighting stops before the end of the source");
  }
  if (
    !largeAnalysis.changes.some(
      (change) =>
        change.original.includes("previousHighlightTail") &&
        change.tokens.some((token) => token.kind === "var(--syntax-string)"),
    )
  ) {
    throw new Error("Large-file baseline highlighting stops before its final change");
  }
  const completion = JSON.parse(await editorBox.nativeCodeComplete("test.js", "cons", 4, true));
  if (!completion.some((option) => option.label === "const")) {
    throw new Error("Completion smoke check failed");
  }
  const search = JSON.parse(editorBox.nativeCodeSearch("hello HELLO", "(hello)", "$1!", false, false, true));
  if (search.matches.length !== 2 || search.matches[0].insert !== "hello!") {
    throw new Error("Search smoke check failed");
  }

  const formatterBox = vm.createContext({});
  vm.runInContext(formatter.toString("utf8"), formatterBox);
  const formatted = JSON.parse(await formatterBox.nativeCodeFormat("a.json", '{"a":1}', 0));
  if (formatted.formatted !== '{ "a": 1 }\n') throw new Error("Format smoke check failed");

  const arcadeBox = vm.createContext({});
  vm.runInContext(arcade.toString("utf8"), arcadeBox);
  const runner = JSON.parse(arcadeBox.NativeArcade.runnerFrame(0, 500, false, "[]", true, "cat"));
  if (runner.active !== false || !Array.isArray(runner.rows)) {
    throw new Error("Arcade runner smoke check failed");
  }
  const game = JSON.parse(arcadeBox.NativeArcade.frame(20, 12, 16, false, 0, "mid", [0, 0]));
  if (!Array.isArray(game.cells) || typeof game.dim !== "number") {
    throw new Error("Arcade grid smoke check failed");
  }

  const palette = JSON.parse(palettes.toString("utf8"));
  if (!palette.default?.dark?.keyword || !palette.default?.light?.heading) {
    throw new Error("Editor palette output is incomplete");
  }
}

console.log("[editor] Bundling native-editor.js y native-format.js…");
const editor = withStrict(await bundle(await editorOptions("index.ts")));
const formatter = withStrict(await bundle(await editorOptions("format.ts")));
console.log("[editor] Generando editor-palettes.json…");
const palettes = await buildPalettes();
console.log("[editor] Bundling settings-arcade.js…");
const arcade = await bundle({
  absWorkingDir: path.join(here, "tools/native-settings"),
  entryPoints: ["arcade.ts"],
  bundle: true,
  format: "iife",
  globalName: "NativeArcade",
  platform: "neutral",
  target: "es2020",
  minify: true,
  nodePaths: [path.join(here, "node_modules")],
});
console.log("[editor] Generando native-editor.LICENSE.txt…");
const license = await buildLicense();
console.log("[editor] Ejecutando comprobaciones de humo…");
await smokeCheck(editor, formatter, arcade, palettes);

const outputs = new Map([
  [path.join(assets, "native-editor.js"), editor],
  [path.join(assets, "native-format.js"), formatter],
  [path.join(assets, "editor-palettes.json"), palettes],
  [path.join(assets, "settings-arcade.js"), arcade],
  [path.join(assets, "native-editor.LICENSE.txt"), license],
]);

if (checkOnly) {
  let drifted = 0;
  for (const [file, data] of outputs) {
    const current = existsSync(file) ? await readFile(file) : null;
    if (!current || !current.equals(data)) {
      console.error(`[editor] Deriva: ${relative(file)} no coincide con sus fuentes`);
      drifted += 1;
    }
  }
  if (drifted) {
    console.error("[editor] Ejecuta `npm run editor:build` para regenerar los bundles.");
    process.exit(1);
  }
  console.log(`[editor] ${outputs.size} artefactos reproducen byte a byte el contenido versionado.`);
  process.exit(0);
}

await mkdir(assets, { recursive: true });
for (const [file, data] of outputs) await writeFile(file, data);

const sources = {};
for (const file of await listFiles(here)) {
  sources[relative(file)] = sha256(await readFile(file));
}
const manifest = {
  format: 1,
  tool: "native-code-editor-tools",
  sources,
  outputs: Object.fromEntries([...outputs].map(([file, data]) => [relative(file), sha256(data)])),
};
await writeFile(
  path.join(here, "sources.lock.json"),
  `${JSON.stringify(manifest, null, 2)}\n`,
);
console.log(
  `[editor] Generados ${outputs.size} artefactos desde ${Object.keys(sources).length} fuentes (${editor.length + formatter.length + arcade.length} bytes JS).`,
);
