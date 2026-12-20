#!/usr/bin/env node
// Generate or inspect Native Code's own update signing key. The private key
// lives outside the repository (default: ~/.native-code/update-key.json).
import { existsSync, mkdirSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { dirname, isAbsolute, join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import {
  generateSigningKey,
  loadSigningKey,
  publicKeyEnv,
} from "./native-update-lib.mjs";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const defaultKeyPath = join(homedir(), ".native-code", "update-key.json");

function parseOptions(argv) {
  const options = { command: argv[0] || "generate" };
  for (let i = 1; i < argv.length; i++) {
    const arg = argv[i];
    if (arg === "--out" || arg === "--key") {
      const value = argv[++i];
      if (!value) throw new Error(`${arg} requires a path`);
      options[arg.slice(2)] = value;
    } else if (arg === "--force") {
      options.force = true;
    } else if (arg === "--help" || arg === "-h") {
      options.help = true;
    } else {
      throw new Error(`Unknown option: ${arg}`);
    }
  }
  return options;
}

function assertOutsideRepo(path) {
  const rel = relative(root, path);
  if (rel === "" || (!rel.startsWith("..") && !isAbsolute(rel))) {
    throw new Error(
      `Refusing to store the private update key inside the repository (${
        path
      }). Choose a path outside the repo, for example ${defaultKeyPath}`,
    );
  }
}

function printHelp() {
  console.log(`Uso:
  node scripts/update-key.mjs generate [--out RUTA] [--force]
  node scripts/update-key.mjs public [--key RUTA]

generate crea un par Ed25519 propio de Native Code fuera del repositorio e
imprime NATIVE_CODE_UPDATER_PUBKEY (clave pública para el build). La clave
privada nunca se imprime ni debe versionarse.`);
}

function main(argv) {
  const options = parseOptions(argv);
  if (options.help) {
    printHelp();
    return 0;
  }
  if (options.command === "generate") {
    const out = resolve(options.out || defaultKeyPath);
    assertOutsideRepo(out);
    if (existsSync(out) && !options.force) {
      throw new Error(`Key file already exists: ${out} (use --force to replace it)`);
    }
    const key = generateSigningKey();
    mkdirSync(dirname(out), { recursive: true });
    writeFileSync(out, JSON.stringify(key, null, 2) + "\n", { mode: 0o600 });
    console.log(`Clave de firma creada: ${out}`);
    console.log(`Key id: ${key.key_id}`);
    console.log(`NATIVE_CODE_UPDATER_PUBKEY=${publicKeyEnv(key)}`);
    console.log(
      "Guárdala fuera del repositorio y define NATIVE_CODE_UPDATE_SIGNING_KEY con su ruta al publicar.",
    );
    return 0;
  }
  if (options.command === "public") {
    const keyPath = resolve(
      options.key || process.env.NATIVE_CODE_UPDATE_SIGNING_KEY || defaultKeyPath,
    );
    if (!existsSync(keyPath)) throw new Error(`Key file not found: ${keyPath}`);
    const key = loadSigningKey(keyPath);
    console.log(`Key id: ${key.key_id}`);
    console.log(`NATIVE_CODE_UPDATER_PUBKEY=${publicKeyEnv(key)}`);
    return 0;
  }
  throw new Error(`Unknown command: ${options.command}`);
}

try {
  process.exit(main(process.argv.slice(2)));
} catch (error) {
  console.error(`[update-key] ${error.message}`);
  process.exit(1);
}
