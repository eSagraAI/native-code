import { existsSync } from "node:fs";
import { spawnSync } from "node:child_process";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const hook = resolve(root, ".githooks", "pre-push");

if (!existsSync(hook)) {
  console.error("[hooks] No existe .githooks/pre-push.");
  process.exit(1);
}

function git(args) {
  const result = spawnSync("git", args, { cwd: root, encoding: "utf8" });
  if (result.error) {
    console.error(`[hooks] No se pudo ejecutar git: ${result.error.message}`);
    process.exit(1);
  }
  if (result.status !== 0) {
    console.error((result.stderr || result.stdout || "git falló").trim());
    process.exit(result.status ?? 1);
  }
  return result.stdout.trim();
}

const inside = git(["rev-parse", "--is-inside-work-tree"]);
if (inside !== "true") {
  console.error("[hooks] La raíz del proyecto no es un repositorio Git.");
  process.exit(1);
}

const previousLocal = spawnSync("git", ["config", "--local", "--get", "core.hooksPath"], {
  cwd: root,
  encoding: "utf8",
});
const previous = previousLocal.status === 0 ? previousLocal.stdout.trim() : "(ninguno)";

git(["config", "--local", "core.hooksPath", ".githooks"]);
console.log("[hooks] core.hooksPath (local) = .githooks");
if (previous !== ".githooks") {
  console.log(`[hooks] Valor local anterior: ${previous}`);
}
console.log("[hooks] Hook pre-push activo: ejecuta la comprobación local antes de cada push.");
console.log("[hooks] Bypass de emergencia: NATIVE_CODE_SKIP_HOOKS=1 git push …");
console.log(
  "[hooks] Nota: al fijar core.hooksPath a nivel local, los hooks globales de Git (core.hooksPath global) dejan de ejecutarse en este repositorio.",
);
console.log("[hooks] Para desactivarlo: git config --local --unset core.hooksPath");
