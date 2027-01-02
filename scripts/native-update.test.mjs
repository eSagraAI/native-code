import assert from "node:assert/strict";
import { mkdir, mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import {
  APP_ID,
  CHANNEL,
  FEED_SCHEMA,
  WINDOWS_TARGET,
  authenticodePlan,
  buildFeedFields,
  canonicalJson,
  extractChangelogNotes,
  formatSha256Sums,
  generateSigningKey,
  loadSigningKey,
  parsePublicKeyEnv,
  parseSha256Sums,
  publicKeyEnv,
  sha256Hex,
  signArtifact,
  signAuthenticode,
  signFeed,
  verifyFeed,
  verifyMinisign,
} from "./native-update-lib.mjs";
import {
  previewVersion,
  renderWindowsInstaller,
} from "./package-native.mjs";
import {
  HOST_PACKAGES,
  collectHostPackages,
  ghReleaseArgs,
  linuxPackages,
  releaseNotesDocument,
  verifyHostPackages,
  verifyLinuxPackages,
  verifyMacosPackages,
} from "./release-native.mjs";
import {
  checkVersionSync,
  compareVersions,
  parseVersion,
} from "./version.mjs";

const root = fileURLToPath(new URL("../", import.meta.url));

test("versions parse, compare and stay synchronized from package.json", async () => {
  assert.deepEqual(parseVersion("0.2.0-preview.10"), {
    raw: "0.2.0-preview.10",
    major: 0,
    minor: 2,
    patch: 0,
    preview: 10,
    isPrerelease: true,
    base: "0.2.0",
    windows: "0.2.0.10",
    tag: "v0.2.0-preview.10",
  });
  assert.equal(parseVersion("0.2.0").windows, "0.2.0.0");
  assert.equal(parseVersion("0.2.0").tag, "v0.2.0");
  assert.equal(previewVersion("0.2.0").windows, "0.2.0.0");
  for (const invalid of ["", "1.2", "v0.2.0", "0.2.0-beta.1", "01.2.3", "0.2.0-preview."]) {
    assert.throws(() => parseVersion(invalid), /Expected a Native Code version/);
  }
  assert.throws(() => parseVersion("0.2.70000"), /16 bits/);
  assert.equal(compareVersions("0.2.0-preview.2", "0.2.0-preview.10"), -1);
  assert.equal(compareVersions("0.2.0-preview.10", "0.2.0"), -1);
  assert.equal(compareVersions("0.2.0", "0.2.0"), 0);
  assert.equal(compareVersions("0.10.0", "0.9.9"), 1);
  assert.equal(compareVersions("1.0.0", "0.9.9"), 1);

  const sync = checkVersionSync(root);
  assert.deepEqual(sync.errors, []);
  const pkg = JSON.parse(await readFile(join(root, "package.json"), "utf8"));
  assert.equal(sync.version, pkg.version);
});

test("changelog parser matches the app's Keep a Changelog rules", async () => {
  const fixture = `# Changelog

## [Unreleased]

### Añadido

- Next work.

## [1.2.3] - 2026-01-02

### Corregido

- Fixed thing.

## [1.2.30] - 2026-01-03

- Not this one.
`;
  assert.equal(
    extractChangelogNotes(fixture, "1.2.3"),
    "### Corregido\n\n- Fixed thing.",
  );
  assert.equal(extractChangelogNotes(fixture, "1.2.30"), "- Not this one.");
  assert.equal(extractChangelogNotes(fixture, "1.2.2"), null);
  assert.equal(extractChangelogNotes(fixture, "Unreleased"), "### Añadido\n\n- Next work.");
  assert.equal(
    extractChangelogNotes("## [1.2.3] - soon\n- nope\n", "1.2.3"),
    null,
  );
  const changelog = await readFile(join(root, "CHANGELOG.md"), "utf8");
  const pkg = JSON.parse(await readFile(join(root, "package.json"), "utf8"));
  const shipped = extractChangelogNotes(changelog, "0.1.0");
  assert.ok(shipped && shipped.includes("Servidor MCP externo"));
  const current = extractChangelogNotes(changelog, pkg.version);
  assert.ok(current && current.length > 100);
});

test("canonical JSON is deterministic and escapes strings like serde_json", () => {
  const left = { b: 1, a: "line\n\"quoted\"\tá", list: [{ z: true, a: null }] };
  const right = { list: [{ a: null, z: true }], a: "line\n\"quoted\"\tá", b: 1 };
  assert.equal(canonicalJson(left), canonicalJson(right));
  assert.equal(
    canonicalJson(left),
    '{"a":"line\\n\\"quoted\\"\\tá","b":1,"list":[{"a":null,"z":true}]}',
  );
  assert.throws(() => canonicalJson({ value: Number.NaN }), /finite numbers/);
  assert.throws(() => canonicalJson({ value: () => {} }), /Unsupported/);
  assert.equal(canonicalJson({ skipped: undefined, ok: 1 }), '{"ok":1}');
});

test("own Ed25519/Minisign signing verifies feeds and rejects any tampering", () => {
  const key = generateSigningKey();
  const normalized = loadSigningKey(key);
  assert.equal(normalized.key_id, key.key_id);
  const pubkey = publicKeyEnv(key);
  assert.equal(parsePublicKeyEnv(pubkey).raw.toString("base64"), key.public_key);
  assert.throws(
    () => loadSigningKey({ ...key, public_key: generateSigningKey().public_key }),
    /does not match private_key/,
  );
  assert.throws(
    () => loadSigningKey({ ...key, format: "other" }),
    /Unsupported update signing key/,
  );

  const packageBytes = Buffer.from("Native Code installer bytes\n", "utf8");
  const filename = "NativeCode_0.2.0_x64-setup.exe";
  const signed = signArtifact(packageBytes, {
    filename,
    key,
    timestamp: 1797724800,
  });
  assert.equal(signed.sha256, sha256Hex(packageBytes));
  assert.equal(signed.size, packageBytes.length);
  assert.equal(verifyMinisign(packageBytes, signed.signature, pubkey), true);
  assert.equal(verifyMinisign(Buffer.from("tampered installer"), signed.signature, pubkey), false);
  assert.equal(verifyMinisign(packageBytes, signed.signature, publicKeyEnv(generateSigningKey())), false);

  const fields = buildFeedFields({
    version: "0.2.0",
    notes: "Notas de la versión 0.2.0",
    publishedAt: "2026-12-20T00:00:00Z",
    targets: {
      [WINDOWS_TARGET]: {
        filename,
        url: `https://github.com/eSagraAI/native-code/releases/download/v0.2.0/${filename}`,
        ...signed,
      },
    },
  });
  const feed = signFeed(fields, key, { timestamp: 1797724800 });
  assert.equal(feed.schema, FEED_SCHEMA);
  assert.equal(feed.app_id, APP_ID);
  assert.equal(feed.channel, CHANNEL);
  assert.equal(feed.targets[WINDOWS_TARGET].signature, signed.signature);

  const verified = verifyFeed(feed, packageBytes, {
    publicKey: pubkey,
    expectedVersion: "0.2.0",
  });
  assert.equal(verified.upToDate, false);
  assert.equal(verified.version, "0.2.0");
  assert.equal(verified.artifact.sha256, signed.sha256);

  // Same version or newer current version does not offer an update.
  assert.equal(
    verifyFeed(feed, packageBytes, { publicKey: pubkey, currentVersion: "0.2.0" }).upToDate,
    true,
  );
  assert.equal(
    verifyFeed(feed, packageBytes, { publicKey: pubkey, currentVersion: "1.0.0" }).upToDate,
    true,
  );
  assert.equal(
    verifyFeed(feed, packageBytes, { publicKey: pubkey, currentVersion: "0.2.0-preview.1" }).upToDate,
    false,
  );

  // Any signed field mutation without re-signing is rejected.
  const mutations = {
    version: (f) => { f.version = "9.9.9"; },
    notes: (f) => { f.notes = "Injected"; },
    url: (f) => {
      f.targets[WINDOWS_TARGET].url =
        "https://attacker.example.test/NativeCode_0.2.0_x64-setup.exe";
    },
    sha256: (f) => { f.targets[WINDOWS_TARGET].sha256 = "0".repeat(64); },
    size: (f) => { f.targets[WINDOWS_TARGET].size = 1; },
    signature: (f) => { f.signature = f.targets[WINDOWS_TARGET].signature; },
  };
  for (const [field, mutate] of Object.entries(mutations)) {
    const copy = structuredClone(feed);
    mutate(copy);
    assert.throws(
      () => verifyFeed(copy, packageBytes, { publicKey: pubkey }),
      /signature verification failed/,
      field,
    );
  }
  const { signature: _dropped, ...unsigned } = feed;
  assert.throws(
    () => verifyFeed(unsigned, packageBytes, { publicKey: pubkey }),
    /missing signature/,
  );
  assert.throws(
    () => verifyFeed(feed, packageBytes, { publicKey: publicKeyEnv(generateSigningKey()) }),
    /signature verification failed/,
  );

  // Tampered package bytes fail the hash check even with a valid feed.
  const tampered = Buffer.from(packageBytes);
  tampered[0] ^= 1;
  assert.throws(
    () => verifyFeed(feed, tampered, { publicKey: pubkey }),
    /SHA-256 mismatch/,
  );
  assert.throws(
    () => verifyFeed(feed, packageBytes.subarray(0, packageBytes.length - 1), {
      publicKey: pubkey,
    }),
    /SHA-256 mismatch/,
  );

  // A correctly signed feed whose package signature is wrong is rejected by
  // the independent package signature check.
  const wrongPackageSig = structuredClone(fields);
  wrongPackageSig.targets[WINDOWS_TARGET].signature = signArtifact(
    Buffer.from("another package"),
    { filename, key, timestamp: 1797724800 },
  ).signature;
  const signedWrongSignature = signFeed(wrongPackageSig, key, { timestamp: 1797724800 });
  assert.throws(
    () => verifyFeed(signedWrongSignature, packageBytes, { publicKey: pubkey }),
    /package signature is invalid/,
  );

  // Re-signing with the right key still rejects semantic spoofing.
  const wrongIdentity = signFeed(
    { ...fields, app_id: "com.example.other" },
    key,
    { timestamp: 1797724800 },
  );
  assert.throws(
    () => verifyFeed(wrongIdentity, packageBytes, { publicKey: pubkey }),
    /different application or release channel/,
  );
  const wrongSchema = signFeed({ ...fields, schema: 2 }, key, { timestamp: 1797724800 });
  assert.throws(
    () => verifyFeed(wrongSchema, packageBytes, { publicKey: pubkey }),
    /schema/,
  );
  const wrongChannel = signFeed({ ...fields, channel: "beta" }, key, { timestamp: 1797724800 });
  assert.throws(
    () => verifyFeed(wrongChannel, packageBytes, { publicKey: pubkey }),
    /different application or release channel/,
  );
  assert.throws(
    () => verifyFeed(feed, packageBytes, { publicKey: pubkey, expectedVersion: "0.3.0" }),
    /does not match expected/,
  );
  assert.throws(
    () => verifyFeed(feed, packageBytes, { publicKey: pubkey, target: "windows-aarch64-nsis" }),
    /No native update package/,
  );
  assert.throws(
    () => verifyFeed(feed, packageBytes, { publicKey: "bad" }),
    /42 bytes/,
  );
});

test("feed builder rejects unsafe artifact metadata", () => {
  const key = generateSigningKey();
  const base = {
    filename: "NativeCode_0.2.0_x64-setup.exe",
    url: "https://github.com/eSagraAI/native-code/releases/download/v0.2.0/NativeCode_0.2.0_x64-setup.exe",
    sha256: "a".repeat(64),
    size: 12,
    signature: "sig",
  };
  const build = (artifact) =>
    buildFeedFields({
      version: "0.2.0",
      notes: "n",
      publishedAt: "2026-12-20T00:00:00Z",
      targets: { [WINDOWS_TARGET]: artifact },
    });
  assert.throws(() => build({ ...base, filename: "../x.exe" }), /invalid filename/);
  assert.throws(() => build({ ...base, url: "http://example.test/x.exe" }), /HTTPS/);
  assert.throws(
    () => build({ ...base, url: "https://user:pass@example.test/x.exe" }),
    /HTTPS without credentials/,
  );
  assert.throws(
    () => build({ ...base, url: "https://example.test/other.exe" }),
    /does not match its filename/,
  );
  assert.throws(() => build({ ...base, sha256: "xyz" }), /invalid SHA-256/);
  assert.throws(() => build({ ...base, size: 0 }), /invalid size/);
  assert.throws(() => build({ ...base, size: 1024 ** 3 + 1 }), /invalid size/);
  assert.throws(() => buildFeedFields({ version: "bad", targets: {} }), /version/);
});

test("checksum manifest formats and parses sha256sum lines", () => {
  const text = formatSha256Sums([
    { filename: "z.exe", sha256: "B".repeat(64) },
    { filename: "a.exe", sha256: "a".repeat(64) },
  ]);
  assert.equal(text, `${"a".repeat(64)}  a.exe\n${"b".repeat(64)}  z.exe\n`);
  const parsed = parseSha256Sums(text);
  assert.equal(parsed.get("a.exe"), "a".repeat(64));
  assert.equal(parsed.get("z.exe"), "b".repeat(64));
  assert.throws(() => parseSha256Sums("not a checksum\n"), /Invalid SHA256SUMS/);
});

test("NSIS installer template renders Native Code branding and per-user uninstall rules", async () => {
  const template = await readFile(join(root, "scripts/native-installer.nsi"), "utf8");
  const script = renderWindowsInstaller({
    template,
    stage: "C:\\Temp\\Native Code\\stage $dir",
    outfile: "C:\\Temp\\Native Code\\NativeCode_0.2.0_x64-setup.exe",
    icon: "C:\\repo\\assets\\branding\\icon.ico",
    version: "0.2.0",
    windowsVersion: "0.2.0.0",
  });
  assert.ok(!script.includes("@STAGE@"));
  assert.ok(!script.includes("@OUTFILE@"));
  assert.ok(!script.includes("@VERSION@"));
  assert.ok(!script.includes("@WINDOWS_VERSION@"));
  for (const expected of [
    'Name "${APP_NAME}"',
    'InstallDir "$LOCALAPPDATA\\Programs\\Native Code"',
    "RequestExecutionLevel user",
    'VIProductVersion "0.2.0.0"',
    'VIAddVersionKey /LANG=1033 "ProductName" "${APP_NAME}"',
    'VIAddVersionKey /LANG=1033 "ProductVersion" "0.2.0"',
    'WriteRegStr HKCU "${APP_REG}" "InstallDir" "$INSTDIR"',
    'WriteRegStr HKCU "${UNINSTALL_REG}" "DisplayVersion" "0.2.0"',
    "CreateShortcut \"$SMPROGRAMS\\Native Code.lnk\"",
    "CreateShortcut \"$DESKTOP\\Native Code.lnk\"",
    'WriteUninstaller "$INSTDIR\\Uninstall.exe"',
    "/UPDATEPID=",
    "/DELETEUSERDATA=",
    'DeleteRegKey HKCU "${APP_REG}"',
    'RMDir /r "$APPDATA\\ai.esagra.nativecode"',
    "MessageBox MB_YESNO",
    "IfSilent done",
    '"$INSTDIR\\Uninstall.exe" /S',
  ]) {
    assert.ok(script.includes(expected), expected);
  }
  assert.ok(script.includes("C:\\repo\\assets\\branding\\icon.ico"));
  // User data is only removed when explicitly requested; silent uninstall keeps it.
  assert.ok(script.includes('StrCmp $DeleteUserData "1" 0 keep_data'));
  assert.ok(script.includes("C:\\Temp\\Native Code\\stage $$dir"));
  assert.ok(!/(^|[^$])\$dir/.test(script), "literal $ in NSIS paths must be escaped");
});

test("Authenticode signing is optional, supports cert or thumbprint and validates config", () => {
  assert.equal(authenticodePlan({}), null);
  assert.equal(
    signAuthenticode("C:\\app.exe", { env: {}, run: () => assert.fail("must not run") }),
    false,
  );
  const shaPlan = authenticodePlan({
    NATIVE_CODE_AUTHENTICODE_SHA1: "ABC123",
    NATIVE_CODE_SIGNTOOL: "C:\\kits\\signtool.exe",
    NATIVE_CODE_AUTHENTICODE_TIMESTAMP: "http://timestamp.example.test",
  });
  assert.equal(shaPlan.tool, "C:\\kits\\signtool.exe");
  assert.deepEqual(shaPlan.signArgs, [
    "sign",
    "/fd",
    "SHA256",
    "/td",
    "SHA256",
    "/tr",
    "http://timestamp.example.test",
    "/d",
    "Native Code",
    "/sha1",
    "ABC123",
  ]);
  const certPlan = authenticodePlan({
    NATIVE_CODE_AUTHENTICODE_CERT: "C:\\certs\\native.pfx",
    NATIVE_CODE_AUTHENTICODE_PASSWORD: "secret",
  });
  assert.deepEqual(certPlan.signArgs.slice(-4), ["/f", "C:\\certs\\native.pfx", "/p", "secret"]);
  assert.throws(
    () => authenticodePlan({ NATIVE_CODE_AUTHENTICODE_CERT: "C:\\native.pfx" }),
    /PASSWORD is required/,
  );
  assert.throws(
    () => authenticodePlan({
      NATIVE_CODE_AUTHENTICODE_CERT: "C:\\native.pfx",
      NATIVE_CODE_AUTHENTICODE_PASSWORD: "x",
      NATIVE_CODE_AUTHENTICODE_SHA1: "ABC",
    }),
    /either NATIVE_CODE_AUTHENTICODE_CERT or NATIVE_CODE_AUTHENTICODE_SHA1/,
  );
  const calls = [];
  const signed = signAuthenticode("C:\\out\\NativeCode_0.2.0_x64-setup.exe", {
    env: { NATIVE_CODE_AUTHENTICODE_SHA1: "ABC123", NATIVE_CODE_SIGNTOOL: "fake-signtool" },
    run: (command, args) => calls.push({ command, args }),
    log: () => {},
  });
  assert.equal(signed, true);
  assert.equal(calls.length, 2);
  assert.equal(calls[0].command, "fake-signtool");
  assert.equal(calls[0].args.at(-1), "C:\\out\\NativeCode_0.2.0_x64-setup.exe");
  assert.deepEqual(calls[1].args, [
    "verify",
    "/pa",
    "/v",
    "C:\\out\\NativeCode_0.2.0_x64-setup.exe",
  ]);
});

test("release args target the tagged commit and publish feed, checksums and both binaries", async () => {
  const dir = await mkdtemp(join(tmpdir(), "native-release-test-"));
  try {
    const args = ghReleaseArgs({
      version: "0.2.0",
      repo: "eSagraAI/native-code",
      outDir: dir,
      installerName: "NativeCode_0.2.0_x64-setup.exe",
      portableName: "native-code-0.2.0-windows-x64.exe",
      target: "deadbeef",
    });
    assert.equal(args[0], "release");
    assert.equal(args[1], "create");
    assert.equal(args[2], "v0.2.0");
    assert.ok(args[3].endsWith("native-code-0.2.0-windows-x64.exe"));
    assert.ok(args[4].endsWith("NativeCode_0.2.0_x64-setup.exe"));
    assert.ok(args[5].endsWith("SHA256SUMS.txt"));
    assert.ok(args[6].endsWith("latest.json"));
    assert.equal(args[args.indexOf("--repo") + 1], "eSagraAI/native-code");
    assert.equal(args[args.indexOf("--title") + 1], "Native Code 0.2.0");
    assert.ok(args[args.indexOf("--notes-file") + 1].endsWith("RELEASE_NOTES.md"));
    assert.equal(args[args.indexOf("--target") + 1], "deadbeef");
    assert.equal(args.at(-1), "--latest");
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
});

test("the release carries every host package and refuses a damaged or missing one", async () => {
  const dir = await mkdtemp(join(tmpdir(), "native-host-packages-"));
  const from = join(dir, "from");
  const out = join(dir, "out");
  try {
    assert.throws(() => verifyHostPackages(from), /no existe/);
    await writeFile(join(dir, "not-a-dir"), "file");
    assert.throws(() => verifyHostPackages(join(dir, "not-a-dir")), /no es un directorio/);
    await mkdir(from);
    await mkdir(out);
    assert.ok(HOST_PACKAGES.includes("native-code-host-windows-x64.zip"));
    assert.throws(
      () => verifyHostPackages(from),
      /Faltan paquetes del host.*native-code-host-darwin-x64\.tar\.gz.*native-code-host-linux-arm64\.tar\.gz.*native-code-host-windows-x64\.zip/,
    );
    for (const name of HOST_PACKAGES) {
      await writeFile(join(from, name), name);
      await writeFile(join(from, `${name}.sha256`), `${sha256Hex(Buffer.from(name))}  ${name}\n`);
    }
    const verified = verifyHostPackages(from);
    assert.deepEqual(verified.map(({ filename }) => filename), HOST_PACKAGES);
    const packages = collectHostPackages(from, out);
    assert.deepEqual(packages.map(({ filename }) => filename), HOST_PACKAGES);
    const args = ghReleaseArgs({
      version: "0.2.0",
      repo: "eSagraAI/native-code",
      outDir: out,
      installerName: "NativeCode_0.2.0_x64-setup.exe",
      portableName: "native-code-0.2.0-windows-x64.exe",
      target: "deadbeef",
    });
    for (const { filename, sha256 } of packages) {
      assert.ok(args.includes(join(out, filename)));
      assert.ok(args.includes(join(out, `${filename}.sha256`)));
      assert.equal(await readFile(join(out, filename), "utf8"), filename);
      assert.equal(await readFile(join(out, `${filename}.sha256`), "utf8"), `${sha256}  ${filename}\n`);
    }

    await writeFile(join(from, `${HOST_PACKAGES[3]}.sha256`), "not-a-digest\n");
    assert.throws(() => verifyHostPackages(from), /SHA-256 válido/);
    await writeFile(
      join(from, `${HOST_PACKAGES[3]}.sha256`),
      `${sha256Hex(Buffer.from(HOST_PACKAGES[3]))}  ${HOST_PACKAGES[3]}\n`,
    );

    await writeFile(join(from, HOST_PACKAGES[0]), "changed on the way");
    assert.throws(() => collectHostPackages(from, out), /no coincide/);
    await rm(join(from, HOST_PACKAGES[0]));
    assert.throws(
      () => collectHostPackages(from, out),
      /Faltan paquetes del host.*native-code-host-darwin-x64/,
    );
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
});

test("the macOS app joins the release, and the feed only when notarized", async () => {
  const dir = await mkdtemp(join(tmpdir(), "native-macos-packages-"));
  const save = async (name) => {
    await writeFile(join(dir, name), name);
    await writeFile(join(dir, `${name}.sha256`), `${sha256Hex(Buffer.from(name))}  ${name}\n`);
  };
  const release = { version: "1.2.3", installerName: "setup.exe", portableName: "portable.exe" };
  const notes = (macos) => releaseNotesDocument({ ...release, notes: "n", macos });
  try {
    assert.throws(() => verifyMacosPackages(dir, "1.2.3"), /Faltan paquetes de macOS 1\.2\.3/);
    await save("NativeCode_1.2.3_x64.dmg");
    assert.throws(() => verifyMacosPackages(dir, "1.2.3"), /_x64\.zip/);
    await save("NativeCode_1.2.3_x64.zip");
    const adhoc = verifyMacosPackages(dir, "1.2.3");
    assert.deepEqual(adhoc.map(({ target }) => target), [undefined, undefined]);
    assert.match(notes(adhoc), /- macOS: .*_x64\.dmg.*_x64\.zip/);
    assert.match(notes(adhoc), /Abrir igualmente/);
    assert.doesNotMatch(notes([]), /macOS 12/);
    const args = ghReleaseArgs({ ...release, repo: "a/b", outDir: dir, target: "x", macos: adhoc });
    assert.ok(args.includes(join(dir, "NativeCode_1.2.3_x64.dmg")));

    await save("NativeCode_1.2.3_arm64.dmg");
    await save("NativeCode_1.2.3_arm64.app.tar.gz");
    const mixed = verifyMacosPackages(dir, "1.2.3");
    assert.deepEqual(mixed.map(({ target }) => target).filter(Boolean), ["darwin-aarch64-app"]);
    assert.doesNotMatch(notes(mixed), /app\.tar\.gz|Abrir igualmente/);
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
});

test("the Linux app joins the release only with every package intact", async () => {
  const dir = await mkdtemp(join(tmpdir(), "native-linux-packages-"));
  const save = async (name) => {
    await writeFile(join(dir, name), name);
    await writeFile(join(dir, `${name}.sha256`), `${sha256Hex(Buffer.from(name))}  ${name}\n`);
  };
  try {
    assert.throws(() => verifyLinuxPackages(dir, "1.2.3"), /Faltan paquetes de Linux 1\.2\.3/);
    const names = linuxPackages("1.2.3").map(({ filename }) => filename);
    for (const name of names) await save(name);
    const linux = verifyLinuxPackages(dir, "1.2.3");
    assert.deepEqual(linux.map(({ filename }) => filename), names);
    assert.deepEqual(linux.map(({ target }) => target), [
      undefined,
      "linux-x86_64-deb",
      "linux-x86_64-appimage",
    ]);
    // Packages of an older version do not count.
    assert.throws(() => verifyLinuxPackages(dir, "1.2.4"), /Faltan paquetes/);
    // One arm64 package asks for the other two.
    await save("native-code_1.2.3_arm64.deb");
    assert.throws(() => verifyLinuxPackages(dir, "1.2.3"), /arm64\.AppImage/);
    await save("native-code-1.2.3-linux-arm64.tar.gz");
    await save("NativeCode_1.2.3_arm64.AppImage");
    assert.equal(verifyLinuxPackages(dir, "1.2.3").length, 6);

    const release = {
      version: "1.2.3",
      installerName: "setup.exe",
      portableName: "portable.exe",
    };
    const args = (extra) =>
      ghReleaseArgs({ ...release, repo: "a/b", outDir: dir, target: "deadbeef", ...extra });
    assert.ok(args({ linux }).includes(join(dir, names[1])));
    assert.ok(!args({}).includes(join(dir, names[1])));
    assert.match(releaseNotesDocument({ ...release, notes: "n", linux }), /- Linux: .*amd64\.deb/);
    assert.doesNotMatch(releaseNotesDocument({ ...release, notes: "n" }), /glibc/);

    await writeFile(join(dir, names[2]), "changed on the way");
    assert.throws(() => verifyLinuxPackages(dir, "1.2.3"), /no coincide/);
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
});
