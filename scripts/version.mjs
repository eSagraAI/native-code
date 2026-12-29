#!/usr/bin/env node
// Single source of version truth for Native Code: package.json. Cargo manifests
// and Cargo.lock are synchronized from it; `npm run version:check` (also part
// of `node scripts/check-repo.mjs`) rejects drift.
import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");

const VERSION_PATTERN =
  /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(?:-preview\.(0|[1-9]\d*))?$/;

/** Parse `x.y.z` or `x.y.z-preview.N` (SemVer subset used by Native Code). */
export function parseVersion(version) {
  if (typeof version !== "string") throw new Error("Version must be a string");
  const raw = version.trim();
  const match = VERSION_PATTERN.exec(raw);
  if (!match) {
    throw new Error(
      `Expected a Native Code version such as 0.2.0 or 0.2.0-preview.1 (got ${JSON.stringify(version)})`,
    );
  }
  const [major, minor, patch] = match.slice(1, 4).map(Number);
  if ([major, minor, patch].some((n) => n > 65535)) {
    throw new Error(`Version components must fit in 16 bits: ${raw}`);
  }
  const preview = match[4] === undefined ? null : Number(match[4]);
  if (preview !== null && preview > 65535) {
    throw new Error(`Preview sequence must fit in 16 bits: ${raw}`);
  }
  return {
    raw,
    major,
    minor,
    patch,
    preview,
    isPrerelease: preview !== null,
    base: `${major}.${minor}.${patch}`,
    windows: `${major}.${minor}.${patch}.${preview ?? 0}`,
    tag: `v${raw}`,
  };
}

/** SemVer ordering for the two supported version shapes. */
export function compareVersions(left, right) {
  const a = parseVersion(left);
  const b = parseVersion(right);
  for (const key of ["major", "minor", "patch"]) {
    if (a[key] !== b[key]) return a[key] < b[key] ? -1 : 1;
  }
  const ap = a.preview ?? Number.POSITIVE_INFINITY;
  const bp = b.preview ?? Number.POSITIVE_INFINITY;
  if (ap === bp) return 0;
  return ap < bp ? -1 : 1;
}

export function readPackageVersion(repoRoot = root) {
  const pkg = JSON.parse(readFileSync(resolve(repoRoot, "package.json"), "utf8"));
  if (typeof pkg.version !== "string") {
    throw new Error("package.json has no string version");
  }
  return pkg.version;
}

function replaceFirst(text, pattern, replacement, file) {
  if (!pattern.test(text)) throw new Error(`Could not find version in ${file}`);
  return text.replace(pattern, replacement);
}

function replaceBlockVersion(text, header, version, file) {
  const lines = text.split(/(\r?\n)/);
  let inBlock = false;
  let changed = false;
  for (let i = 0; i < lines.length; i += 2) {
    const line = lines[i];
    if (/^\[.*\]\s*$/.test(line)) inBlock = line.trim() === header;
    if (inBlock && /^version\s*=\s*"[^"]*"/.test(line)) {
      lines[i] = line.replace(/^version\s*=\s*"[^"]*"/, `version = "${version}"`);
      changed = true;
      break;
    }
  }
  if (!changed) throw new Error(`Could not find ${header} version in ${file}`);
  return lines.join("");
}

function readBlockVersion(text, header, file) {
  const lines = text.split(/\r?\n/);
  let inBlock = false;
  for (const line of lines) {
    if (/^\[.*\]\s*$/.test(line)) inBlock = line.trim() === header;
    if (inBlock) {
      const match = /^version\s*=\s*"([^"]*)"/.exec(line);
      if (match) return match[1];
    }
  }
  throw new Error(`Could not find ${header} version in ${file}`);
}

const LOCK_PACKAGES = [
  "native-code-core",
  "native-code-gpui",
  "native-code-host",
  "native-code-mobile-link",
];

function replaceLockVersions(text, version) {
  let next = text;
  for (const name of LOCK_PACKAGES) {
    const pattern = new RegExp(
      `(\\[\\[package\\]\\]\\r?\\nname = "${name}"\\r?\\nversion = ")([^"]+)(")`,
    );
    if (!pattern.test(next)) throw new Error(`Could not find ${name} in Cargo.lock`);
    next = next.replace(pattern, (_m, before, _old, after) => `${before}${version}${after}`);
  }
  return next;
}

function readLockVersion(text, name) {
  const pattern = new RegExp(
    `\\[\\[package\\]\\]\\r?\\nname = "${name}"\\r?\\nversion = "([^"]+)"`,
  );
  const match = pattern.exec(text);
  if (!match) throw new Error(`Could not find ${name} in Cargo.lock`);
  return match[1];
}

/**
 * Check that package.json, the Cargo workspace, mobile-link and Cargo.lock all
 * declare the same version. Returns `{ version, errors }`.
 */
export function checkVersionSync(repoRoot = root) {
  const errors = [];
  let version;
  try {
    version = readPackageVersion(repoRoot);
    parseVersion(version);
  } catch (error) {
    return { version: null, errors: [error.message] };
  }
  const checkFile = (rel, read) => {
    const path = resolve(repoRoot, rel);
    if (!existsSync(path)) {
      errors.push(`${rel}: file is missing`);
      return;
    }
    try {
      const actual = read(readFileSync(path, "utf8"), rel);
      if (actual !== version) {
        errors.push(`${rel}: expected version ${version}, found ${actual}`);
      }
    } catch (error) {
      errors.push(`${rel}: ${error.message}`);
    }
  };
  checkFile("crates/native-code-gpui/Cargo.toml", (text, rel) =>
    readBlockVersion(text, "[workspace.package]", rel),
  );
  checkFile("crates/mobile-link/Cargo.toml", (text, rel) =>
    readBlockVersion(text, "[package]", rel),
  );
  checkFile("crates/native-code-gpui/Cargo.lock", (text, rel) => {
    const versions = new Set(LOCK_PACKAGES.map((name) => readLockVersion(text, name)));
    if (versions.size !== 1) return [...versions].join(", ");
    return [...versions][0];
  });
  return { version, errors };
}

/** Synchronize all version declarations from package.json's value. */
export function setVersion(version, repoRoot = root) {
  const parsed = parseVersion(version);
  const value = parsed.raw;
  const write = (rel, transform) => {
    const path = resolve(repoRoot, rel);
    if (!existsSync(path)) throw new Error(`${rel}: file is missing`);
    const before = readFileSync(path, "utf8");
    const after = transform(before, rel);
    if (after !== before) writeFileSync(path, after, "utf8");
    return rel;
  };
  write("package.json", (text, rel) =>
    replaceFirst(text, /("version"\s*:\s*")([^"]+)(")/, `$1${value}$3`, rel),
  );
  write("crates/native-code-gpui/Cargo.toml", (text, rel) =>
    replaceBlockVersion(text, "[workspace.package]", value, rel),
  );
  write("crates/mobile-link/Cargo.toml", (text, rel) =>
    replaceBlockVersion(text, "[package]", value, rel),
  );
  write("crates/native-code-gpui/Cargo.lock", (text) => replaceLockVersions(text, value));
  return parsed;
}

function main(argv) {
  const [command = "print", value] = argv;
  if (command === "print") {
    console.log(readPackageVersion());
    return 0;
  }
  if (command === "check") {
    const { version, errors } = checkVersionSync();
    if (errors.length) {
      console.error("[version] Versiones desincronizadas:");
      for (const error of errors) console.error(`  - ${error}`);
      console.error("Ejecuta `npm run version:set -- <versión>` y vuelve a comprobar.");
      return 1;
    }
    console.log(`[version] Versión sincronizada: ${version}`);
    return 0;
  }
  if (command === "set") {
    if (!value) {
      console.error("Uso: node scripts/version.mjs set <x.y.z[-preview.N]>");
      return 2;
    }
    const parsed = setVersion(value);
    const { errors } = checkVersionSync();
    if (errors.length) {
      for (const error of errors) console.error(`  - ${error}`);
      return 1;
    }
    console.log(`[version] Versión actualizada a ${parsed.raw} (package.json, Cargo.toml, Cargo.lock, mobile-link).`);
    return 0;
  }
  console.error("Uso: node scripts/version.mjs [print | check | set <versión>]");
  return 2;
}

if (
  process.argv[1] &&
  import.meta.url === pathToFileURL(resolve(process.argv[1])).href
) {
  try {
    process.exit(main(process.argv.slice(2)));
  } catch (error) {
    console.error(`[version] ${error.message}`);
    process.exit(1);
  }
}
