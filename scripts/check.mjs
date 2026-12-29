import { spawnSync } from "node:child_process";
import { readdirSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { withCargoInPath } from "./cargo-env.mjs";

const root = fileURLToPath(new URL("../", import.meta.url));
const flags = new Set(process.argv.slice(2));
const known = new Set(["--fast", "--scripts-only", "--help", "-h"]);

for (const arg of flags) {
  if (!known.has(arg)) {
    console.error(`[check] Opción desconocida: ${arg}`);
    console.error("Uso: node scripts/check.mjs [--fast | --scripts-only]");
    process.exit(2);
  }
}

if (flags.has("--help") || flags.has("-h")) {
  console.log(`Uso: npm run check [-- --fast | -- --scripts-only]

  (sin opciones)   Higiene del repo + bundles del editor + fork GPUI + pruebas Node + Rust (fmt, clippy y tests)
  --fast           Higiene del repo + bundles del editor + fork GPUI + pruebas Node, sin Rust
  --scripts-only   Solo pruebas Node (scripts/*.test.mjs)`);
  process.exit(0);
}

const fast = flags.has("--fast");
const scriptsOnly = flags.has("--scripts-only");
const env = withCargoInPath(process.env);
const manifest = join(root, "crates", "native-code-gpui", "Cargo.toml");

function section(title) {
  console.log(`\n==> ${title}`);
  console.log(`    ${title === "Pruebas de scripts" ? "node --test scripts/*.test.mjs" : title}`);
}

function run(title, command, args) {
  section(title);
  const result = spawnSync(command, args, {
    cwd: root,
    env,
    stdio: "inherit",
  });
  if (result.error) {
    console.error(`[check] No se pudo ejecutar ${command}: ${result.error.message}`);
    process.exit(1);
  }
  if (result.status !== 0) {
    console.error(`\n[check] Falló: ${title} (código ${result.status ?? "desconocido"})`);
    process.exit(result.status ?? 1);
  }
}

function scriptTests() {
  const files = readdirSync(join(root, "scripts"))
    .filter((name) => name.endsWith(".test.mjs"))
    .sort()
    .map((name) => join("scripts", name));
  if (files.length === 0) {
    console.error("[check] No se encontraron pruebas en scripts/*.test.mjs");
    process.exit(1);
  }
  run("Pruebas de scripts", process.execPath, ["--test", ...files]);
}

function hasCargo() {
  const result = spawnSync("cargo", ["--version"], { env, stdio: "ignore" });
  return !result.error && result.status === 0;
}

console.log("[check] Native Code · comprobación local (sin GitHub Actions)");

 if (!scriptsOnly) {
   run("Higiene del repositorio", process.execPath, [join(root, "scripts", "check-repo.mjs")]);
   run("Bundles del editor (deriva)", process.execPath, [
     join(root, "scripts", "editor-tools", "check.mjs"),
   ]);
   run("Fork GPUI (deriva)", process.execPath, [
     join(root, "scripts", "gpui-fork", "check.mjs"),
   ]);
 }

scriptTests();

if (scriptsOnly) {
  console.log("\n[check] Solo scripts: OK");
  process.exit(0);
}

if (fast) {
  console.log("\n[check] Rápida (sin Rust): OK");
  process.exit(0);
}

if (!hasCargo()) {
  console.error(
    "\n[check] No se encontró cargo. Instala Rust (rustup) o ejecuta `npm run check:fast`.\n" +
      "        Si cargo está en %USERPROFILE%\\.cargo\\bin pero no en PATH, este script lo detecta automáticamente.",
  );
  process.exit(1);
}

const common = ["--manifest-path", manifest];

run("Rust · formato (cargo fmt --check)", "cargo", [
  "fmt",
  ...common,
  "--all",
  "--check",
]);

run("Rust · Clippy estricto", "cargo", [
  "clippy",
  "--locked",
  ...common,
  "-p",
  "native-code-core",
  "-p",
  "native-code-gpui",
  "-p",
  "native-code-host",
  "--all-targets",
  "--profile",
  "native-dev",
  "--",
  "-D",
  "warnings",
]);

run("Rust · tests de native-code-core", "cargo", [
  "test",
  "--locked",
  ...common,
  "-p",
  "native-code-core",
  "--profile",
  "native-dev",
]);

run("Rust · tests de native-code-host", "cargo", [
  "test",
  "--locked",
  ...common,
  "-p",
  "native-code-host",
  "--profile",
  "native-dev",
]);

run("Rust · tests de native-code-gpui", "cargo", [
  "test",
  "--locked",
  ...common,
  "-p",
  "native-code-gpui",
  "--profile",
  "native-dev",
  "--",
  "--test-threads=1",
]);

console.log("\n[check] Comprobación completa: OK");
