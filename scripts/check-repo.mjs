import { existsSync, readFileSync, readdirSync, statSync } from "node:fs";
import { dirname, join, resolve, sep } from "node:path";
import { fileURLToPath } from "node:url";
import { checkVersionSync } from "./version.mjs";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const errors = [];
let checks = 0;

function ok(message) {
  checks += 1;
  console.log(`[ok] ${message}`);
}

function fail(message) {
  errors.push(message);
  console.error(`[error] ${message}`);
}

function walk(dir, accept, output = []) {
  const full = join(root, dir);
  if (!existsSync(full)) return output;
  for (const entry of readdirSync(full, { withFileTypes: true })) {
    const rel = join(dir, entry.name);
    if (entry.isDirectory()) walk(rel, accept, output);
    else if (entry.isFile() && accept(rel)) output.push(rel);
  }
  return output;
}

function display(path) {
  return path.split(sep).join("/");
}

// 1. Archivos obligatorios -------------------------------------------------
const requiredFiles = [
  "LICENSE",
  "NOTICE",
  "README.md",
  "CONTRIBUTING.md",
  "SECURITY.md",
  "CHANGELOG.md",
  "package.json",
  ".gitattributes",
  ".gitignore",
  ".githooks/pre-push",
  ".github/PULL_REQUEST_TEMPLATE.md",
  ".github/PULL_REQUEST_TEMPLATE/integration.md",
  ".github/ISSUE_TEMPLATE/bug_report.yml",
  ".github/ISSUE_TEMPLATE/feature_request.yml",
  ".github/ISSUE_TEMPLATE/integration_task.yml",
  ".github/ISSUE_TEMPLATE/config.yml",
  "docs/ARCHITECTURE.md",
  "docs/ATTRIBUTION.md",
  "docs/BRANDING.md",
  "docs/COMPUTER_USE.md",
  "docs/DEVELOPMENT.md",
  "docs/INSTALL.md",
  "docs/LIMITATIONS.md",
  "docs/MERMAID.md",
  "docs/PROVIDERS.md",
  "docs/REMOTE_ACCESS.md",
  "docs/ROADMAP.md",
  "docs/RELEASES.md",
  "docs/VERIFICATION.md",
  "docs/VISUALS.md",
  "docs/WEBHOOKS.md",
  "docs/licenses/LICENSE-CUA-DRIVER-MIT",
  "docs/licenses/LICENSE-GPUI-APACHE",
  "docs/licenses/LICENSE-BOTIJO-MIT",
  "docs/licenses/LICENSE-MERMAID-MIT",
  "docs/licenses/LICENSE-TINYASR-APACHE",
  "docs/licenses/LICENSE-SILERO-VAD-MIT",
  "docs/adr/0001-ade-nativo-rust-gpui.md",
  "docs/adr/0002-fork-independiente-y-atribucion.md",
  "docs/adr/0003-flujo-main-dev-y-prs.md",
  "docs/adr/0004-ci-local-sin-actions.md",
  "docs/adr/0005-rebranding-por-fases.md",
  "docs/adr/0006-gestion-fork-gpui.md",
  "docs/adr/0008-host-propio-para-maquinas-remotas.md",
  "scripts/package-host.sh",
  "scripts/package-host-windows.ps1",
  "scripts/package-linux.sh",
  "scripts/package-macos.sh",
  "scripts/linux/Dockerfile",
  "scripts/linux/add-to-menu.sh",
  "crates/native-code-host/Cargo.toml",
  "crates/native-code-gpui/Cargo.toml",
  "crates/native-code-gpui/Cargo.lock",
  "crates/native-code-core/Cargo.toml",
  "crates/mobile-link/Cargo.toml",
  "assets/branding/native-code-icon.svg",
  "assets/branding/native-code-mark.svg",
  "assets/branding/native-code-mark-mono.svg",
  "assets/branding/native-code-wordmark.svg",
  "assets/branding/native-code-wordmark-inverse.svg",
  "assets/branding/icon.icns",
  "assets/branding/icon.ico",
  "assets/branding/icon.png",
  "assets/branding/native-code-menubar.png",
  "assets/branding/Entitlements.plist",
  "crates/native-code-gpui/assets/native-code.png",
  "crates/native-code-gpui/assets/native-editor.js",
  "crates/native-code-gpui/assets/native-format.js",
  "crates/native-code-gpui/assets/editor-palettes.json",
  "crates/native-code-gpui/assets/settings-arcade.js",
  "crates/native-code-gpui/assets/native-editor.LICENSE.txt",
  "scripts/editor-tools/package.json",
  "scripts/editor-tools/package-lock.json",
  "scripts/editor-tools/sources.lock.json",
  "scripts/editor-tools/build.mjs",
  "scripts/editor-tools/check.mjs",
  "scripts/editor-tools/README.md",
  "crates/native-code-core/src/botijo/mod.rs",
  "crates/native-code-core/src/botijo/golden.json.gz",
  "docs/GPUI_FORK.md",
  "scripts/native-installer.nsi",
  "scripts/native-update-lib.mjs",
  "scripts/package-native.mjs",
  "scripts/release-native.mjs",
  "scripts/update-key.mjs",
  "scripts/version.mjs",
  "scripts/gpui-fork/upstream.lock.json",
  "scripts/gpui-fork/local.lock.json",
  "scripts/gpui-fork/sync.mjs",
  "scripts/gpui-fork/check.mjs",
  "scripts/gpui-fork/patches/gpui-pre.patch",
  "scripts/gpui-fork/patches/gpui-pre-apple.patch",
  "scripts/gpui-fork/patches/gpui-pre-linux.patch",
  "scripts/gpui-fork/patches/gpui-pre-macos.patch",
  "scripts/gpui-fork/patches/gpui-pre-windows.patch",
];
const missing = requiredFiles.filter((file) => !existsSync(join(root, file)));
if (missing.length) {
  fail(`Faltan archivos obligatorios: ${missing.join(", ")}`);
} else {
  ok(`Archivos obligatorios presentes (${requiredFiles.length})`);
}

const versionSync = checkVersionSync(root);
if (versionSync.errors.length) {
  fail(`Versiones desincronizadas: ${versionSync.errors.join("; ")}`);
} else {
  ok(`Versión única sincronizada (${versionSync.version})`);
}

// 2. Sin workflows de GitHub Actions --------------------------------------
// El CI es 100 % local (docs/adr/0004-ci-local-sin-actions.md); los paquetes
// del host remoto se compilan en equipos propios y se pasan a la release.
const workflows = ["workflows"].filter((name) =>
  existsSync(join(root, ".github", name)),
);
const workflowYaml = walk(".github", (file) => {
  if (!/\.(ya?ml)$/i.test(file)) return false;
  // Las plantillas de issues son YAML, pero no son workflows.
  return !display(file).startsWith(".github/ISSUE_TEMPLATE/");
});
if (workflows.length || workflowYaml.length) {
  fail(
    "No debe haber workflows de GitHub Actions (.github/workflows o YAML de workflow): " +
      [...workflows.map((name) => `.github/${name}`), ...workflowYaml.map(display)].join(", "),
  );
} else {
  ok("Sin workflows de GitHub Actions");
}

// 3. Includes literales de Rust -------------------------------------------
const literalInclude = /\binclude_(?:str|bytes)!\s*\(\s*"([^"\r\n]+)"\s*\)/g;
const rustFiles = walk("crates", (file) => file.endsWith(".rs"));
let includeCount = 0;
const includeErrors = [];
for (const file of rustFiles) {
  const text = readFileSync(join(root, file), "utf8");
  for (const match of text.matchAll(literalInclude)) {
    includeCount += 1;
    const target = resolve(root, dirname(file), match[1]);
    if (!existsSync(target) || !statSync(target).isFile()) {
      const line = text.slice(0, match.index).split("\n").length;
      includeErrors.push(`${display(file)}:${line} → ${match[1]}`);
    }
  }
}
if (includeErrors.length) {
  fail(`Includes literales rotos:\n  ${includeErrors.join("\n  ")}`);
} else {
  ok(`Includes literales de crates/ presentes (${includeCount} en ${rustFiles.length} archivos .rs)`);
}

// 4. Enlaces locales en Markdown -----------------------------------------
const markdownFiles = walk(
  ".",
  (file) => file.endsWith(".md"),
).filter((file) => {
  const parts = display(file).split("/");
  return !parts.some((part) =>
    [".git", "node_modules", "target", "vendor", "dist", "build", ".expo", "mobile", "host"].includes(part),
  );
});

function stripCode(text) {
  const lines = text.split(/\r?\n/);
  const out = [];
  let fence = null;
  for (const line of lines) {
    const match = line.match(/^\s*(```+|~~~+)/);
    if (match) {
      const marker = match[1][0];
      if (!fence) fence = marker;
      else if (fence === marker) fence = null;
      out.push("");
      continue;
    }
    if (fence) {
      out.push("");
      continue;
    }
    out.push(line.replace(/`[^`\n]*`/g, ""));
  }
  return out.join("\n");
}

function checkTarget(source, original, destination) {
  let target = destination.trim();
  if (!target) return;
  if (target.startsWith("<") && target.endsWith(">")) target = target.slice(1, -1).trim();
  if (
    !target ||
    target.startsWith("#") ||
    target.startsWith("//") ||
    /^[a-zA-Z][a-zA-Z0-9+.-]*:/.test(target)
  ) {
    return;
  }
  const hash = target.indexOf("#");
  if (hash !== -1) target = target.slice(0, hash);
  const query = target.indexOf("?");
  if (query !== -1) target = target.slice(0, query);
  if (!target) return;
  try {
    target = decodeURIComponent(target);
  } catch {
    // Si no es un porcentaje válido, se comprueba tal cual.
  }
  const resolved = target.startsWith("/")
    ? resolve(root, target.slice(1))
    : resolve(root, dirname(source), target);
  if (!existsSync(resolved)) {
    fail(`Enlace local roto en ${display(source)}: "${original}"`);
  }
}

let linkCount = 0;
for (const file of markdownFiles) {
  const text = stripCode(readFileSync(join(root, file), "utf8"));
  const inline = /!?\[[^\]]*\]\(([^)]+)\)/g;
  for (const match of text.matchAll(inline)) {
    const inside = match[1].trim();
    if (!inside) continue;
    const target = inside.startsWith("<")
      ? inside.slice(0, inside.indexOf(">") + 1)
      : inside.split(/\s+/)[0];
    linkCount += 1;
    checkTarget(file, match[0], target);
  }
  const reference = /^\s*\[[^\]]+\]:\s*(\S+)/gm;
  for (const match of text.matchAll(reference)) {
    linkCount += 1;
    checkTarget(file, match[0], match[1]);
  }
}
if (errors.length === 0) {
  ok(`Enlaces locales en Markdown válidos (${linkCount} enlaces en ${markdownFiles.length} archivos)`);
}

// 5. Patrones de secretos en archivos de texto versionados ------------------
// Evita que se publiquen credenciales reales. Solo patrones de alta confianza:
// los fixtures de tests del repo (p. ej. "ibk_example_…", "sk-1234…") no
// coinciden con ellos. Se excluyen vendor/ y las licencias de terceros.
const secretPatterns = [
  [/-----BEGIN [A-Z ]*PRIVATE KEY-----/, "bloque de clave privada"],
  [/\bMC4CAQAwBQYDK2VwBCIE[A-Za-z0-9+/]{20,}/, "clave privada Ed25519 (PKCS#8)"],
  [/\bghp_[A-Za-z0-9]{30,}/, "token de GitHub (ghp_)"],
  [/\bgithub_pat_[A-Za-z0-9_]{20,}/, "token de GitHub (github_pat_)"],
  [/\bglpat-[A-Za-z0-9_-]{20,}/, "token de GitLab"],
  [/\bAKIA[0-9A-Z]{16}/, "clave de acceso AWS"],
  [/\bAIza[0-9A-Za-z_-]{35}/, "clave de API de Google"],
  [/\bxox[baprs]-[A-Za-z0-9-]{10,}/, "token de Slack"],
  [/\bsk-ant-[A-Za-z0-9-]{20,}/, "clave de Anthropic"],
  [/\bsk-proj-[A-Za-z0-9_-]{20,}/, "clave de OpenAI (proyecto)"],
  [/\beyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\b/, "JWT"],
];
const secretScanFiles = walk(".", (file) => {
  const parts = display(file).split("/");
  if (parts.some((part) => [".git", "node_modules", "target", "vendor", "dist", "build", "mobile", "host"].includes(part))) return false;
  if (parts.includes("licenses") || file.endsWith("LICENSE.txt") || file.endsWith("LICENSE")) return false;
  return /\.(rs|ts|tsx|js|mjs|cjs|json|toml|ya?ml|md|txt|sh|ps1|html|css)$/i.test(file)
    || ["LICENSE", "NOTICE", "package.json"].includes(parts[parts.length - 1]);
});
const secretFindings = [];
for (const file of secretScanFiles) {
  let text;
  try {
    text = readFileSync(join(root, file), "utf8");
  } catch {
    continue; // Binario u otro archivo no legible como UTF-8.
  }
  for (const [pattern, label] of secretPatterns) {
    const match = text.match(pattern);
    if (match) {
      const line = text.slice(0, match.index).split("\n").length;
      secretFindings.push(`${display(file)}:${line} → ${label}`);
    }
  }
}
if (secretFindings.length) {
  fail(`Posibles secretos en archivos versionados:\n  ${secretFindings.join("\n  ")}`);
} else {
  ok(`Sin patrones de secretos en archivos versionados (${secretScanFiles.length} archivos escaneados)`);
}

// Resultado ----------------------------------------------------------------
if (errors.length) {
  console.error(`\n[check-repo] ${errors.length} problema(s) encontrado(s).`);
  process.exit(1);
}
console.log(`[check-repo] Higiene correcta (${checks} comprobaciones).`);
