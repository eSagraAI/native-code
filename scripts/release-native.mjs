#!/usr/bin/env node
// Local, reproducible Windows release for Native Code: builds release, packs
// the NSIS installer, signs with the repository's own update key (and optional
// Authenticode certificate), writes checksums/feed, verifies with the Rust
// client and publishes with `gh release create` unless --dry-run is passed.
import { spawnSync } from "node:child_process";
import {
  copyFileSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  statSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { withCargoInPath } from "./cargo-env.mjs";
import {
  WINDOWS_TARGET,
  buildFeedFields,
  defaultTimestamp,
  extractChangelogNotes,
  formatSha256Sums,
  generateSigningKey,
  loadSigningKey,
  publicKeyEnv,
  sha256File,
  signArtifact,
  signAuthenticode,
  signFeed,
  verifyFeed,
} from "./native-update-lib.mjs";
import { packageNative } from "./package-native.mjs";
import { checkVersionSync, parseVersion } from "./version.mjs";

const root = fileURLToPath(new URL("../", import.meta.url));

function parseArguments(argv) {
  const options = { dryRun: false, skipBuild: false, skipVerify: false };
  for (let i = 0; i < argv.length; i++) {
    const arg = argv[i];
    const value = () => {
      const next = argv[++i];
      if (!next) throw new Error(`${arg} requires a value`);
      return next;
    };
    switch (arg) {
      case "--dry-run":
        options.dryRun = true;
        break;
      case "--skip-build":
        options.skipBuild = true;
        break;
      case "--skip-verify":
        options.skipVerify = true;
        break;
      case "--binary":
        options.binary = value();
        break;
      case "--out-dir":
        options.outDir = value();
        break;
      case "--notes-file":
        options.notesFile = value();
        break;
      case "--host-packages":
        options.hostPackages = value();
        break;
      case "--repo":
        options.repo = value();
        break;
      case "--published-at":
        options.publishedAt = value();
        break;
      case "--help":
      case "-h":
        options.help = true;
        break;
      default:
        throw new Error(`Unknown option: ${arg}`);
    }
  }
  return options;
}

function printHelp() {
  console.log(`Uso: npm run release -- [opciones]

  --dry-run             Genera y verifica todos los artefactos sin publicar
                        (sin clave usa una clave efímera solo para la prueba)
  --skip-build          Reutiliza el ejecutable release ya compilado
  --binary <ruta>       Usa un ejecutable concreto (implica no compilar)
  --out-dir <ruta>      Directorio de salida (por defecto dist/v<versión>)
  --notes-file <ruta>   Notas de release en Markdown (por defecto CHANGELOG)
  --host-packages <dir> Paquetes de Native Code Host ya compilados (por defecto,
                        los del workflow host.yml para el commit actual)
  --repo <owner/name>   Repositorio de GitHub (por defecto eSagraAI/native-code)
  --published-at <iso>  Fecha ISO de publicación del feed
  --skip-verify         Omite el verificador Rust offline (no recomendado)

Variables: NATIVE_CODE_UPDATE_SIGNING_KEY (ruta a la clave privada Ed25519),
NATIVE_CODE_UPDATER_ENDPOINT, NATIVE_CODE_RELEASE_REPO y las variables
opcionales de Authenticode (NATIVE_CODE_AUTHENTICODE_CERT/PASSWORD/SHA1,
NATIVE_CODE_SIGNTOOL).`);
}

function run(command, args, options = {}) {
  const result = spawnSync(command, args, {
    stdio: "inherit",
    ...options,
  });
  if (result.error) throw new Error(`${command}: ${result.error.message}`);
  if (result.status !== 0) {
    throw new Error(`${command} failed (${result.status ?? "unknown"})`);
  }
  return result;
}

function capture(command, args, options = {}) {
  const result = spawnSync(command, args, {
    encoding: "utf8",
    stdio: ["ignore", "pipe", "inherit"],
    ...options,
  });
  if (result.error) throw new Error(`${command}: ${result.error.message}`);
  if (result.status !== 0) {
    throw new Error(`${command} failed (${result.status ?? "unknown"})`);
  }
  return (result.stdout ?? "").trim();
}

function releaseNotesDocument({ version, notes, installerName, portableName, authenticodeSigned }) {
  const signatureNotice = authenticodeSigned
    ? "Esta build está firmada con Authenticode."
    : "Esta build no está firmada con Authenticode; Windows SmartScreen puede mostrar un aviso.";
  return `# Native Code ${version}

${notes.trim()}

## Descargas

- Instalador recomendado: \`${installerName}\`
- Ejecutable portable: \`${portableName}\`
- Checksums: \`SHA256SUMS.txt\`
- Feed de actualizaciones firmado: \`latest.json\`
- \`native-code-host-*.tar.gz\`: lo que Native Code instala en un Mac o Linux al
  añadirlo en Ajustes → Connections; no hace falta descargarlo a mano

## Requisitos

Windows 10/11 x64. El instalador instala por usuario (sin permisos de
administrador) y conserva tus datos al desinstalar salvo que pidas borrarlos.

${signatureNotice}
`;
}

export const HOST_PACKAGES = ["darwin-x64", "darwin-arm64", "linux-x64", "linux-arm64"].map(
  (name) => `native-code-host-${name}.tar.gz`,
);

/** Copy every host package into the release, checking it against its own SHA-256. */
export function collectHostPackages(from, outDir) {
  return HOST_PACKAGES.map((filename) => {
    const source = join(from, filename);
    if (!existsSync(source) || !existsSync(`${source}.sha256`)) {
      throw new Error(`Falta ${filename} o su .sha256 en ${from}`);
    }
    const expected = readFileSync(`${source}.sha256`, "utf8").trim().split(/\s+/)[0];
    const sha256 = sha256File(source);
    if (sha256 !== expected) throw new Error(`El SHA-256 de ${filename} no coincide.`);
    copyFileSync(source, join(outDir, filename));
    writeFileSync(join(outDir, `${filename}.sha256`), `${sha256}  ${filename}\n`, "utf8");
    return { filename, sha256 };
  });
}

function downloadHostPackages({ repo, commit, into, env }) {
  const runs = JSON.parse(
    capture(
      "gh",
      [
        "run", "list", "--repo", repo, "--workflow", "host.yml", "--commit", commit,
        "--status", "success", "--limit", "1", "--json", "databaseId",
      ],
      { cwd: root, env },
    ),
  );
  if (!runs.length) {
    throw new Error(
      `El workflow host.yml no tiene una ejecución correcta para ${commit}. Espera a que termine, lánzalo con \`gh workflow run host.yml --ref main\` o usa --host-packages <dir>.`,
    );
  }
  for (const filename of HOST_PACKAGES) {
    run(
      "gh",
      [
        "run", "download", String(runs[0].databaseId), "--repo", repo,
        "--name", filename.replace(".tar.gz", ""), "--dir", into,
      ],
      { cwd: root, env },
    );
  }
}

export function ghReleaseArgs({
  version,
  repo,
  outDir,
  installerName,
  portableName,
  target,
}) {
  const tag = `v${version}`;
  return [
    "release",
    "create",
    tag,
    join(outDir, portableName),
    join(outDir, installerName),
    join(outDir, "SHA256SUMS.txt"),
    join(outDir, "latest.json"),
    ...HOST_PACKAGES.flatMap((name) => [join(outDir, name), join(outDir, `${name}.sha256`)]),
    "--repo",
    repo,
    "--title",
    `Native Code ${version}`,
    "--notes-file",
    join(outDir, "RELEASE_NOTES.md"),
    "--target",
    target,
    "--latest",
  ];
}

export async function releaseNative(argv = process.argv.slice(2), env = process.env) {
  const options = parseArguments(argv);
  if (options.help) {
    printHelp();
    return 0;
  }
  const check = checkVersionSync(root);
  if (check.errors.length) {
    throw new Error(
      `Versiones desincronizadas (${check.errors.join("; ")}). Ejecuta \`npm run version:set -- <versión>\`.`,
    );
  }
  const version = parseVersion(check.version);
  if (process.platform !== "win32" && !options.binary) {
    throw new Error("El proceso de release reproducible es para Windows 10/11 x64.");
  }
  const repo = options.repo || env.NATIVE_CODE_RELEASE_REPO || "eSagraAI/native-code";
  if (!/^[A-Za-z0-9_.-]+\/[A-Za-z0-9_.-]+$/.test(repo)) {
    throw new Error(`Repositorio de release inválido: ${repo}`);
  }

  let notes;
  if (options.notesFile) {
    notes = readFileSync(resolve(options.notesFile), "utf8").trim();
  } else {
    const changelog = readFileSync(join(root, "CHANGELOG.md"), "utf8");
    notes = extractChangelogNotes(changelog, version.raw);
    if (!notes && options.dryRun) {
      notes = extractChangelogNotes(changelog, "Unreleased");
      if (notes) {
        console.warn(
          `[release] --dry-run: no hay sección ## [${version.raw}] en CHANGELOG.md; se usan las notas de [Unreleased].`,
        );
      }
    }
    if (!notes) {
      throw new Error(
        `CHANGELOG.md no tiene una sección ## [${version.raw}] con notas (o usa --notes-file).`,
      );
    }
  }
  if (!notes) throw new Error("Las notas de release están vacías.");

  let signingKey;
  let ephemeralKey = false;
  if (env.NATIVE_CODE_UPDATE_SIGNING_KEY && env.NATIVE_CODE_UPDATE_SIGNING_KEY.trim()) {
    signingKey = loadSigningKey(env.NATIVE_CODE_UPDATE_SIGNING_KEY.trim());
  } else if (options.dryRun) {
    signingKey = generateSigningKey();
    ephemeralKey = true;
    console.warn(
      "[release] --dry-run sin NATIVE_CODE_UPDATE_SIGNING_KEY: se usa una clave efímera solo para verificar el flujo; no publicar este feed.",
    );
  } else {
    throw new Error(
      "Falta NATIVE_CODE_UPDATE_SIGNING_KEY (ruta a la clave privada Ed25519 fuera del repo). Usa --dry-run para una prueba local sin clave.",
    );
  }
  const pubkey = publicKeyEnv(signingKey);
  if (
    env.NATIVE_CODE_UPDATER_PUBKEY &&
    env.NATIVE_CODE_UPDATER_PUBKEY.trim() &&
    env.NATIVE_CODE_UPDATER_PUBKEY.trim() !== pubkey
  ) {
    throw new Error(
      "NATIVE_CODE_UPDATER_PUBKEY no coincide con la clave pública derivada de NATIVE_CODE_UPDATE_SIGNING_KEY.",
    );
  }
  const endpoint = (
    env.NATIVE_CODE_UPDATER_ENDPOINT?.trim() ||
    `https://github.com/${repo}/releases/latest/download/latest.json`
  );
  const timestamp = defaultTimestamp(env);
  const publishedAt = options.publishedAt || new Date(timestamp * 1000).toISOString();
  const buildEnv = withCargoInPath({
    ...env,
    NATIVE_CODE_UPDATER_PUBKEY: pubkey,
    NATIVE_CODE_UPDATER_ENDPOINT: endpoint,
  });

  const skipBuild = options.skipBuild || Boolean(options.binary);
  let binary;
  if (options.binary) {
    binary = resolve(options.binary);
  } else {
    if (!skipBuild) {
      console.log(`[release] Compilando Native Code ${version.raw} (release)…`);
      run(process.execPath, [join(root, "scripts", "build-native.mjs")], {
        cwd: root,
        env: buildEnv,
      });
    }
    const metadata = JSON.parse(
      capture(
        "cargo",
        [
          "metadata",
          "--manifest-path",
          join(root, "crates", "native-code-gpui", "Cargo.toml"),
          "--locked",
          "--no-deps",
          "--format-version",
          "1",
        ],
        { cwd: root, env: buildEnv },
      ),
    );
    const targetDir = buildEnv.CARGO_TARGET_DIR
      ? resolve(root, buildEnv.CARGO_TARGET_DIR)
      : metadata.target_directory;
    binary = join(
      buildEnv.CARGO_BUILD_TARGET ? join(targetDir, buildEnv.CARGO_BUILD_TARGET) : targetDir,
      "release",
      "native-code.exe",
    );
  }
  if (!existsSync(binary)) {
    throw new Error(`No se encontró el ejecutable release: ${binary}`);
  }
  const reported = capture(binary, ["--version"], { cwd: root }).trim();
  if (reported !== `Native Code ${version.raw}`) {
    throw new Error(
      `El ejecutable informa "${reported}", pero package.json declara "Native Code ${version.raw}".`,
    );
  }

  const outDir = options.outDir
    ? resolve(options.outDir)
    : join(root, "dist", `v${version.raw}`);
  rmSync(outDir, { recursive: true, force: true });
  mkdirSync(outDir, { recursive: true });

  let hostPackages = [];
  if (options.hostPackages) {
    hostPackages = collectHostPackages(resolve(options.hostPackages), outDir);
  } else if (options.dryRun) {
    console.warn("[release] --dry-run sin --host-packages: no se incluyen los paquetes del host remoto.");
  } else {
    const downloads = mkdtempSync(join(tmpdir(), "native-code-host-"));
    try {
      downloadHostPackages({
        repo,
        commit: capture("git", ["rev-parse", "HEAD"], { cwd: root }),
        into: downloads,
        env,
      });
      hostPackages = collectHostPackages(downloads, outDir);
    } finally {
      rmSync(downloads, { recursive: true, force: true });
    }
  }

  const portableName = `native-code-${version.raw}-windows-x64.exe`;
  const portablePath = join(outDir, portableName);
  copyFileSync(binary, portablePath);
  const portableSigned = signAuthenticode(portablePath, { env });
  if (!portableSigned) {
    console.log("[release] Authenticode no configurado: el portable queda sin firmar (build local).");
  }

  console.log("[release] Generando instalador NSIS…");
  const artifacts = await packageNative({
    kind: "windows",
    binary,
    out: outDir,
    version: version.raw,
  });
  const installer = artifacts.find((artifact) => artifact.target === WINDOWS_TARGET);
  if (!installer) throw new Error("packageNative no generó el instalador NSIS de Windows");
  const installerPath = join(outDir, installer.filename);
  if (!existsSync(installerPath)) {
    throw new Error(`El instalador no existe: ${installerPath}`);
  }
  if (!portableSigned) {
    console.log("[release] Authenticode no configurado: el instalador queda sin firmar (build local).");
  }
  // Do not keep staging trees or packaging scratch files in the release folder.
  rmSync(join(outDir, "work"), { recursive: true, force: true });
  rmSync(join(outDir, `artifacts-windows-x86_64.json`), { force: true });

  const installerBytes = readFileSync(installerPath);
  const signedPackage = signArtifact(installerBytes, {
    filename: installer.filename,
    key: signingKey,
    timestamp,
  });
  const checksumEntries = [
    { filename: portableName, sha256: sha256File(portablePath) },
    { filename: installer.filename, sha256: signedPackage.sha256 },
    ...hostPackages,
  ];
  writeFileSync(
    join(outDir, "SHA256SUMS.txt"),
    formatSha256Sums(checksumEntries),
    "utf8",
  );

  const feedFields = buildFeedFields({
    version: version.raw,
    notes,
    publishedAt,
    targets: {
      [WINDOWS_TARGET]: {
        filename: installer.filename,
        url: `https://github.com/${repo}/releases/download/v${version.raw}/${installer.filename}`,
        sha256: signedPackage.sha256,
        size: signedPackage.size,
        signature: signedPackage.signature,
      },
    },
  });
  const feed = signFeed(feedFields, signingKey, {
    timestamp,
    filename: "latest.json",
  });
  writeFileSync(
    join(outDir, "latest.json"),
    JSON.stringify(feed, null, 2) + "\n",
    "utf8",
  );
  const verified = verifyFeed(feed, installerBytes, {
    publicKey: pubkey,
    target: WINDOWS_TARGET,
    currentVersion: "0.0.0-preview.0",
    expectedVersion: version.raw,
  });
  if (verified.upToDate) throw new Error("El feed recién firmado no ofrece la versión nueva");

  writeFileSync(
    join(outDir, "RELEASE_NOTES.md"),
    releaseNotesDocument({
      version: version.raw,
      notes,
      installerName: installer.filename,
      portableName,
      authenticodeSigned: portableSigned,
    }),
    "utf8",
  );

  if (!options.skipVerify) {
    console.log("[release] Verificando feed y paquete con el verificador Rust del cliente…");
    run(
      "cargo",
      [
        "run",
        "--locked",
        "--quiet",
        "--profile",
        "native-dev",
        "--manifest-path",
        join(root, "crates", "native-code-gpui", "Cargo.toml"),
        "-p",
        "native-code-core",
        "--example",
        "verify_native_update",
        "--",
        outDir,
        version.raw,
        WINDOWS_TARGET,
      ],
      {
        cwd: root,
        env: withCargoInPath({ ...env, NATIVE_CODE_UPDATER_PUBKEY: pubkey }),
      },
    );
  }

  const bytes = statSync(installerPath).size;
  console.log(`[release] Versión ${version.raw} preparada en ${outDir}`);
  console.log(`  - ${portableName} (${sha256File(portablePath)})`);
  console.log(`  - ${installer.filename} (${bytes} bytes, ${signedPackage.sha256})`);
  console.log(`  - SHA256SUMS.txt, latest.json, RELEASE_NOTES.md`);
  if (ephemeralKey) console.log("  - Firma efímera de --dry-run (no publicable)");

  const tag = `v${version.raw}`;
  if (options.dryRun) {
    console.log(
      `[release] --dry-run: no se ejecuta gh release create ${tag} ni se publica nada.`,
    );
    return 0;
  }

  if (
    spawnSync("git", ["rev-parse", "-q", "--verify", `refs/tags/${tag}`], {
      cwd: root,
      stdio: "ignore",
    }).status === 0
  ) {
    throw new Error(`El tag ${tag} ya existe localmente.`);
  }
  const dirty = capture("git", ["status", "--porcelain", "--untracked-files=no"], {
    cwd: root,
  });
  if (dirty) {
    throw new Error(
      "El árbol de trabajo tiene cambios sin commitear; commitea y empuja antes de publicar.",
    );
  }
  const target = capture("git", ["rev-parse", "HEAD"], { cwd: root });
  const args = ghReleaseArgs({
    version: version.raw,
    repo,
    outDir,
    installerName: installer.filename,
    portableName,
    target,
  });
  console.log(`[release] Publicando ${tag} en ${repo} con gh release create…`);
  run("gh", args, { cwd: root, env });
  console.log(`[release] Release ${tag} publicada.`);
  return 0;
}

if (
  process.argv[1] &&
  import.meta.url === pathToFileURL(resolve(process.argv[1])).href
) {
  try {
    const code = await releaseNative();
    process.exit(code);
  } catch (error) {
    console.error(`[release] ${error.message}`);
    process.exit(1);
  }
}
