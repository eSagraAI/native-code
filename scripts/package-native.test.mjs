import assert from "node:assert/strict";
import {
  access,
  chmod,
  mkdir,
  mkdtemp,
  readFile,
  rm,
  writeFile,
} from "node:fs/promises";
import { spawnSync } from "node:child_process";
import { tmpdir } from "node:os";
import { delimiter, join } from "node:path";
import { test } from "node:test";
import {
  assertLinuxBinary,
  desktopEntry,
  icoImages,
  packageNative,
  runStapler,
} from "./package-native.mjs";

test(
  "Mac preview packaging checks notarization, preserves preview identity and emits both download and updater packages",
  { skip: process.platform === "win32" },
  async (t) => {
    const directory = await mkdtemp(
      join(tmpdir(), "native packaging with spaces-"),
    );
    t.after(() => rm(directory, { recursive: true, force: true }));
    const bin = join(directory, "tools");
    const release = join(directory, "target/release");
    await mkdir(bin);
    await mkdir(release, { recursive: true });
    const binary = join(release, "native-code");
    await writeFile(
      binary,
      "#!/bin/sh\nprintf 'Native Code 0.1.0-preview.2\\n'\n",
    );
    await chmod(binary, 0o755);
    const fakeTool = `#!/usr/bin/env node
const fs = require('node:fs');
const path = require('node:path');
const name = path.basename(process.argv[1]);
const args = process.argv.slice(2);
if (name === 'uname') console.log('Darwin');
if (name === 'lipo') console.log('arm64');
if (name === 'ditto') {
  if (args[0] === '-c') fs.writeFileSync(args.at(-1), 'zip');
  else {
    fs.cpSync(args[0], args[1], { recursive: true });
    if (process.env.NATIVE_TEST_SPARSE_DMG_BYTES) {
      fs.truncateSync(path.join(args[1], 'Contents/MacOS/native-code'), Number(process.env.NATIVE_TEST_SPARSE_DMG_BYTES));
    }
  }
}
if (name === 'tar') fs.writeFileSync(args[1], 'archive');
if (name === 'hdiutil') {
  fs.writeFileSync(process.env.NATIVE_TEST_HDIUTIL_ARGS, JSON.stringify(args));
  fs.writeFileSync(args.at(-1), 'dmg');
}
if (name === 'xcrun' && args[0] === 'notarytool') console.log(JSON.stringify({ status: process.env.NATIVE_TEST_NOTARY_STATUS || 'Accepted' }));
if (name === 'xcrun' && args[0] === 'stapler' && process.env.NATIVE_TEST_STAPLER_MODE) {
  const state = process.env.NATIVE_TEST_STAPLER_STATE;
  const calls = Number(fs.readFileSync(state, 'utf8')) + 1;
  fs.writeFileSync(state, String(calls));
  const mode = process.env.NATIVE_TEST_STAPLER_MODE;
  if (mode === 'invalid') process.exit(65);
  if (mode === 'offline' || calls < 3) process.exit(68);
}
`;
    for (const name of [
      "uname",
      "lipo",
      "codesign",
      "spctl",
      "ditto",
      "tar",
      "hdiutil",
      "xcrun",
    ]) {
      await writeFile(join(bin, name), fakeTool);
      await chmod(join(bin, name), 0o755);
    }
    const overrides = {
      PATH: `${bin}${delimiter}${process.env.PATH}`,
      APPLE_SIGNING_IDENTITY: "Developer ID Application: Fixture (TESTTEAM)",
      APPLE_API_KEY_PATH: join(directory, "fixture.p8"),
      APPLE_API_KEY: "FIXTURE",
      APPLE_API_ISSUER: "fixture-issuer",
      NATIVE_TEST_STAPLER_MODE: "",
      NATIVE_TEST_STAPLER_STATE: join(directory, "stapler-state"),
      // A sparse executable exposes image estimates based on allocated blocks.
      NATIVE_TEST_SPARSE_DMG_BYTES: String(128 * 1024 * 1024),
      NATIVE_TEST_HDIUTIL_ARGS: join(directory, "hdiutil-args.json"),
    };
    const original = Object.fromEntries(
      Object.keys(overrides).map((key) => [key, process.env[key]]),
    );
    t.after(() => {
      for (const [key, value] of Object.entries(original)) {
        if (value === undefined) delete process.env[key];
        else process.env[key] = value;
      }
      delete process.env.NATIVE_TEST_NOTARY_STATUS;
    });
    Object.assign(process.env, overrides);
    const out = join(directory, "output");
    const artifacts = await packageNative({
      kind: "macos",
      binary,
      out,
      version: "0.1.0-preview.2",
      arch: "aarch64",
    });
    assert.equal(artifacts.length, 2);
    assert.ok(
      artifacts.some(
        (a) =>
          a.target === "darwin-aarch64-app" &&
          a.filename.endsWith(".app.tar.gz"),
      ),
    );
    assert.ok(artifacts.some((a) => !a.target && a.filename.endsWith(".dmg")));
    for (const artifact of artifacts)
      await access(join(out, artifact.filename));
    const imageArgs = JSON.parse(
      await readFile(process.env.NATIVE_TEST_HDIUTIL_ARGS, "utf8"),
    );
    assert.equal(imageArgs[imageArgs.indexOf("-fs") + 1], "HFS+");
    const imageSize = imageArgs[imageArgs.indexOf("-size") + 1];
    assert.match(imageSize, /^\d+m$/);
    assert.ok(
      parseInt(imageSize, 10) >= 192,
      "capacity covers logical bytes and filesystem headroom",
    );
    assert.ok(
      parseInt(imageSize, 10) < 256,
      "Applications symlink is not traversed",
    );
    const plist = await readFile(
      join(release, "Native Code.app/Contents/Info.plist"),
      "utf8",
    );
    assert.ok(
      plist.includes(
        "<key>CFBundleShortVersionString</key><string>0.1.0</string>",
      ),
    );
    assert.ok(plist.includes("<key>CFBundleVersion</key><string>2</string>"));
    assert.ok(
      plist.includes(
        "<key>NativeCodeVersion</key><string>0.1.0-preview.2</string>",
      ),
    );
    assert.ok(plist.includes("<string>ai.esagra.nativecode</string>"));
    for (const action of ["staple", "validate"]) {
      await t.test(
        `${action} recovers from ticket-service failures`,
        async () => {
          process.env.NATIVE_TEST_STAPLER_MODE = "recover";
          await writeFile(process.env.NATIVE_TEST_STAPLER_STATE, "0");
          const delays = [];
          await runStapler(action, release, {
            wait: async (ms) => delays.push(ms),
          });
          assert.deepEqual(delays, [10_000, 20_000]);
          assert.equal(
            await readFile(process.env.NATIVE_TEST_STAPLER_STATE, "utf8"),
            "3",
          );
        },
      );
    }
    await t.test(
      "permanent ticket validation failures stop immediately",
      async () => {
        process.env.NATIVE_TEST_STAPLER_MODE = "invalid";
        await writeFile(process.env.NATIVE_TEST_STAPLER_STATE, "0");
        const delays = [];
        await assert.rejects(
          () =>
            runStapler("validate", release, {
              wait: async (ms) => delays.push(ms),
            }),
          /xcrun failed \(65\)/,
        );
        assert.deepEqual(delays, []);
        assert.equal(
          await readFile(process.env.NATIVE_TEST_STAPLER_STATE, "utf8"),
          "1",
        );
      },
    );
    await t.test(
      "persistent ticket-service failures stop after five attempts",
      async () => {
        process.env.NATIVE_TEST_STAPLER_MODE = "offline";
        await writeFile(process.env.NATIVE_TEST_STAPLER_STATE, "0");
        const delays = [];
        await assert.rejects(
          () =>
            runStapler("staple", release, {
              wait: async (ms) => delays.push(ms),
            }),
          /xcrun failed \(68\)/,
        );
        assert.deepEqual(delays, [10_000, 20_000, 30_000, 40_000]);
        assert.equal(
          await readFile(process.env.NATIVE_TEST_STAPLER_STATE, "utf8"),
          "5",
        );
      },
    );
    process.env.NATIVE_TEST_STAPLER_MODE = "";
    process.env.NATIVE_TEST_NOTARY_STATUS = "Invalid";
    await assert.rejects(
      () =>
        packageNative({
          kind: "macos",
          binary,
          out: join(directory, "mismatched"),
          version: "0.1.0-preview.3",
          arch: "aarch64",
        }),
      /executable version does not match/,
    );
    await writeFile(
      binary,
      "#!/bin/sh\nprintf 'Native Code 0.1.0-preview.3\\n'\n",
    );
    await assert.rejects(
      () =>
        packageNative({
          kind: "macos",
          binary,
          out: join(directory, "rejected"),
          version: "0.1.0-preview.3",
          arch: "aarch64",
        }),
      /Apple did not accept/,
    );
    process.env.APPLE_SIGNING_IDENTITY = "";
    const adhoc = await packageNative({
      kind: "macos",
      binary,
      out: join(directory, "adhoc"),
      version: "0.1.0-preview.3",
      arch: "aarch64",
    });
    assert.deepEqual(adhoc, [
      { filename: "NativeCode_0.1.0-preview.3_arm64.zip", target: null },
      { filename: "NativeCode_0.1.0-preview.3_arm64.dmg", target: null },
    ]);
  },
);

test("Linux packages take their icons from the app's own icon set", async () => {
  const ico = await readFile(
    new URL("../assets/branding/icon.ico", import.meta.url),
  );
  const images = icoImages(ico);
  for (const size of [16, 24, 32, 48, 64, 128, 256]) {
    const png = images.get(size);
    assert.equal(png.subarray(1, 4).toString("latin1"), "PNG");
    assert.equal(png.readUInt32BE(16), size);
  }
});

test("Linux packages refuse another system's or processor's executable", () => {
  const elf = (machine) => {
    const header = Buffer.alloc(64);
    header.write("\x7fELF", "latin1");
    header.writeUInt16LE(machine, 18);
    return header;
  };
  assert.equal(assertLinuxBinary(elf(62), "x86_64").deb, "amd64");
  assert.equal(assertLinuxBinary(elf(183), "aarch64").deb, "arm64");
  assert.throws(() => assertLinuxBinary(elf(183), "x86_64"), /x86_64/);
  assert.throws(() => assertLinuxBinary(Buffer.alloc(64), "x86_64"), /x86_64/);
  assert.throws(() => assertLinuxBinary(elf(62), "riscv64"), /architecture/);
});

test("the Linux menu entry matches the window's app id", () => {
  const entry = desktopEntry("native-code").split("\n");
  assert.ok(entry.includes("StartupWMClass=ai.esagra.nativecode"));
  assert.ok(entry.includes("Exec=native-code"));
  assert.ok(entry.includes("Terminal=false"));
});

test(
  "the tarball's menu script points at its folder and undoes itself",
  { skip: process.platform === "win32" },
  async (t) => {
    const base = await mkdtemp(join(tmpdir(), "native menu-"));
    t.after(() => rm(base, { recursive: true, force: true }));
    const folder = join(base, "it's 100% $HOME");
    const data = join(base, "data");
    const icons = "share/icons/hicolor/48x48/apps";
    await mkdir(join(folder, icons), { recursive: true });
    await writeFile(join(folder, icons, "native-code.png"), "png");
    await writeFile(
      join(folder, "add-to-menu.sh"),
      await readFile(new URL("./linux/add-to-menu.sh", import.meta.url)),
    );
    const run = (...args) => {
      const result = spawnSync("sh", [join(folder, "add-to-menu.sh"), ...args], {
        env: { ...process.env, XDG_DATA_HOME: data },
        encoding: "utf8",
      });
      assert.equal(result.status, 0, result.stderr);
    };
    const entry = join(data, "applications/ai.esagra.nativecode.desktop");
    const icon = join(data, "icons/hicolor/48x48/apps/native-code.png");
    run();
    const text = await readFile(entry, "utf8");
    const escaped = `${base}/it's 100%% \\\\$HOME/native-code`;
    assert.ok(text.includes(`Exec="${escaped}"\n`), text);
    assert.equal(text.replace(/^Exec=.*$/m, "Exec=native-code"), desktopEntry("native-code"));
    await access(icon);
    run("--remove");
    await assert.rejects(access(entry));
    await assert.rejects(access(icon));
  },
);
