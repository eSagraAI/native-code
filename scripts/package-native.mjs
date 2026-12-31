// Package a prebuilt Native Code executable. Never builds the app or writes
// production release/update paths.
import { spawnSync } from "node:child_process";
import {
  cp,
  mkdir,
  readFile,
  readdir,
  writeFile,
  chmod,
  lstat,
} from "node:fs/promises";
import { join, resolve, dirname, basename } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { parseVersion, readPackageVersion } from "./version.mjs";
import { APP_ID, signAuthenticode } from "./native-update-lib.mjs";

const root = fileURLToPath(new URL("../", import.meta.url));
export function parseNativeVersion(version) {
  return parseVersion(version);
}
// Kept as an alias for existing callers; both stable and x.y.z-preview.N are accepted.
export const previewVersion = parseNativeVersion;

/** Substitute the packaging placeholders in the NSIS template. */
export function renderWindowsInstaller({
  template,
  stage,
  outfile,
  icon,
  version,
  windowsVersion,
}) {
  const quote = (value) =>
    String(value)
      .replaceAll("$", () => "$$")
      .replaceAll('"', () => '$\\"');
  return template
    .replaceAll("@STAGE@", () => quote(stage))
    .replaceAll("@OUTFILE@", () => quote(outfile))
    .replaceAll("@ICON@", () => quote(icon))
    .replaceAll("@VERSION@", () => String(version))
    .replaceAll("@WINDOWS_VERSION@", () => String(windowsVersion));
}
function run(command, args, options = {}) {
  const result = spawnSync(command, args, {
    cwd: root,
    stdio: "inherit",
    ...options,
  });
  if (result.error) throw result.error;
  if (result.status !== 0) {
    const error = new Error(`${command} failed (${result.status})`);
    error.status = result.status;
    throw error;
  }
  return result;
}

// stapler's EX_NOHOST (68) can indicate a ticket-service/network failure.
// Retry it boundedly; every other status still stops packaging immediately.
export async function runStapler(
  action,
  file,
  { wait = (ms) => new Promise((resolve) => setTimeout(resolve, ms)) } = {},
) {
  for (let attempt = 1; attempt <= 5; attempt++) {
    try {
      run("xcrun", ["stapler", action, file]);
      return;
    } catch (error) {
      if (error.status !== 68 || attempt === 5) throw error;
      const delay = attempt * 10_000;
      console.warn(
        `Apple ticket service unavailable during ${action}; retrying in ${delay / 1000}s (${attempt}/5)`,
      );
      await wait(delay);
    }
  }
}

// Count apparent bytes, including sparse files, without following the
// Applications shortcut or any other symlinks outside the staging tree.
async function logicalBytes(path) {
  const info = await lstat(path);
  if (!info.isDirectory()) return info.size;
  const children = await Promise.all(
    (await readdir(path)).map((name) => logicalBytes(join(path, name))),
  );
  return info.size + children.reduce((sum, size) => sum + size, 0);
}
async function notices(directory) {
  await mkdir(directory, { recursive: true });
  for (const file of [
    "LICENSE",
    "NOTICE",
    "docs/licenses/LICENSE-BOTIJO-MIT",
    "docs/licenses/LICENSE-CUA-DRIVER-MIT",
    "docs/licenses/LICENSE-GPUI-APACHE",
    "docs/licenses/LICENSE-MERMAID-MIT",
    "docs/licenses/LICENSE-TINYASR-APACHE",
    "docs/licenses/LICENSE-SILERO-VAD-MIT",
    "crates/native-code-gpui/assets/hugeicons.LICENSE",
    "crates/native-code-gpui/assets/dark-plus.LICENSE",
    "crates/native-code-gpui/assets/native-editor.LICENSE.txt",
  ]) {
    await cp(join(root, file), join(directory, file.split("/").at(-1)));
  }
  await cp(
    join(root, "crates/native-code-gpui/assets/material/LICENSE"),
    join(directory, "material-icons.LICENSE"),
  );
}
/** The PNG images inside an `.ico`, by their size in pixels. */
export function icoImages(ico) {
  const images = new Map();
  for (let i = 0; i < ico.readUInt16LE(4); i++) {
    const entry = 6 + i * 16;
    const offset = ico.readUInt32LE(entry + 12);
    const length = ico.readUInt32LE(entry + 8);
    images.set(ico[entry] || 256, ico.subarray(offset, offset + length));
  }
  return images;
}

// Named like the window's app id: Wayland desktops find the icon by file name.
const DESKTOP_FILE = `${APP_ID}.desktop`;
const LINUX_ARCHES = {
  x86_64: { deb: "amd64", short: "x64", machine: 62 },
  aarch64: { deb: "arm64", short: "arm64", machine: 183 },
};
// Loaded on demand, so dpkg-shlibdeps would not see the graphics libraries.
const DEB_DEPENDS = [
  "libc6 (>= 2.31)",
  "libgcc-s1",
  "libxcb1",
  "libxkbcommon0",
  "libxkbcommon-x11-0",
  "libx11-6",
  "libx11-xcb1",
  "libwayland-client0",
  "libwayland-egl1",
  "libegl1",
  "libgl1",
  "libgl1-mesa-dri",
  "libvulkan1",
  "xdg-utils",
].join(", ");
const DEB_RECOMMENDS = [
  "mesa-vulkan-drivers",
  "git",
  "gnome-keyring | kwalletmanager",
  "fonts-noto-color-emoji",
  "pulseaudio-utils | pipewire-bin | alsa-utils",
  "pkexec | policykit-1",
].join(", ");
const SUMMARY = "Native workspace for coding agents";

export function desktopEntry(exec) {
  return `[Desktop Entry]
Type=Application
Name=Native Code
Comment=${SUMMARY}
Exec=${exec}
Icon=native-code
Categories=Development;IDE;
Keywords=agent;code;chat;editor;terminal;
Terminal=false
StartupNotify=true
StartupWMClass=${APP_ID}
`;
}

async function writeIcons(share) {
  const themes = join(share, "icons/hicolor");
  const place = async (directory, name, data) => {
    const target = join(themes, directory, "apps");
    await mkdir(target, { recursive: true });
    await writeFile(join(target, name), data);
  };
  const branding = join(root, "assets/branding");
  const images = icoImages(await readFile(join(branding, "icon.ico")));
  for (const size of [16, 24, 32, 48, 64, 128, 256])
    await place(`${size}x${size}`, "native-code.png", images.get(size));
  await place(
    "scalable",
    "native-code.svg",
    await readFile(join(branding, "native-code-icon.svg")),
  );
}

/** The executable, what tells the updater how it was installed, and licenses. */
async function linuxApp(directory, binary, kind) {
  await mkdir(directory, { recursive: true });
  await cp(binary, join(directory, "native-code"));
  await chmod(join(directory, "native-code"), 0o755);
  await writeFile(
    join(directory, "native-install.json"),
    JSON.stringify({ app_id: APP_ID, kind }),
  );
  await notices(join(directory, "licenses"));
  // A checkout on a Windows drive hands them out writable by everyone.
  for (const name of await readdir(join(directory, "licenses"))) {
    await chmod(join(directory, "licenses", name), 0o644);
  }
}

async function linuxTree(directory, binary, kind) {
  await linuxApp(join(directory, "usr/lib/native-code"), binary, kind);
  await mkdir(join(directory, "usr/bin"), { recursive: true });
  await writeFile(
    join(directory, "usr/bin/native-code"),
    '#!/bin/sh\nexec /usr/lib/native-code/native-code "$@"\n',
    { mode: 0o755 },
  );
  const share = join(directory, "usr/share");
  await mkdir(join(share, "applications"), { recursive: true });
  await writeFile(
    join(share, "applications", DESKTOP_FILE),
    desktopEntry("native-code"),
  );
  await writeIcons(share);
}

/** The folder of the tarball: runs from anywhere, with an optional menu entry. */
async function portableTree(directory, binary) {
  await linuxApp(directory, binary, "tarball");
  await writeIcons(join(directory, "share"));
  await cp(
    join(root, "scripts/linux/add-to-menu.sh"),
    join(directory, "add-to-menu.sh"),
  );
  await chmod(join(directory, "add-to-menu.sh"), 0o755);
}

/** Refuses a binary built for another processor. */
export function assertLinuxBinary(header, arch) {
  const expected = LINUX_ARCHES[arch];
  if (!expected) throw new Error(`Unknown Linux architecture: ${arch}`);
  if (
    header.subarray(0, 4).toString("latin1") !== "\x7fELF" ||
    header.readUInt16LE(18) !== expected.machine
  )
    throw new Error(`Expected a Linux ${arch} executable`);
  return expected;
}

export async function packageNative({
  kind,
  binary,
  out,
  version = readPackageVersion(),
  arch = "x86_64",
}) {
  const parsed = parseNativeVersion(version);
  binary = resolve(binary);
  out = resolve(out);
  // An Intel Mac cannot run what it builds for Apple Silicon.
  const foreign =
    kind === "macos" && arch === "aarch64" && process.arch !== "arm64";
  const matches = foreign
    ? (await readFile(binary)).includes(parsed.raw)
    : run(binary, ["--version"], {
        encoding: "utf8",
        stdio: ["ignore", "pipe", "inherit"],
      }).stdout.trim() === `Native Code ${parsed.raw}`;
  if (!matches)
    throw new Error(`Native executable version does not match ${version}`);
  await mkdir(out, { recursive: true });
  const work = join(out, "work");
  await mkdir(work, { recursive: true });
  const artifacts = [];
  const add = (filename, target = null) => {
    artifacts.push({ filename, target });
    return join(out, filename);
  };
  if (kind === "macos") {
    const identity = process.env.APPLE_SIGNING_IDENTITY || "-";
    // Without a Developer ID the app is signed ad hoc: it runs once the user
    // allows it, but no update can prove it comes from the same developer.
    const notarized = identity !== "-";
    const expectedArch = arch === "aarch64" ? "arm64" : "x86_64";
    const actualArch = run("lipo", ["-archs", binary], {
      encoding: "utf8",
      stdio: ["ignore", "pipe", "inherit"],
    }).stdout.trim();
    if (actualArch !== expectedArch)
      throw new Error(`Expected ${expectedArch}, found ${actualArch}`);
    run(
      "bash",
      [
        "scripts/bundle-native-macos.sh",
        "release",
        dirname(dirname(binary)),
        version,
        "native-code-data",
      ],
      {
        env: {
          ...process.env,
          NATIVE_CODE_SIGNING_IDENTITY: identity,
        },
      },
    );
    const app = join(dirname(binary), "Native Code.app");
    const submit = async (file, staple) => {
      const result = run(
        "xcrun",
        [
          "notarytool",
          "submit",
          file,
          "--key",
          process.env.APPLE_API_KEY_PATH,
          "--key-id",
          process.env.APPLE_API_KEY,
          "--issuer",
          process.env.APPLE_API_ISSUER,
          "--wait",
          "--output-format",
          "json",
        ],
        { encoding: "utf8", stdio: ["ignore", "pipe", "inherit"] },
      );
      if (JSON.parse(result.stdout).status !== "Accepted")
        throw new Error(
          `Apple did not accept ${basename(file)} for notarization`,
        );
      if (staple) {
        await runStapler("staple", staple);
        await runStapler("validate", staple);
      }
    };
    const name = arch === "aarch64" ? "arm64" : "x64";
    const zip = notarized
      ? join(work, "notarize.zip")
      : add(`NativeCode_${version}_${name}.zip`);
    run("ditto", ["-c", "-k", "--keepParent", app, zip]);
    if (notarized) await submit(zip, app);
    run("codesign", ["--verify", "--deep", "--strict", app]);
    if (notarized) {
      run("spctl", ["--assess", "--type", "execute", app]);
      const archive = add(
        `NativeCode_${version}_${name}.app.tar.gz`,
        `darwin-${arch}-app`,
      );
      run("tar", ["-czf", archive, "-C", dirname(app), "Native Code.app"], {
        env: { ...process.env, COPYFILE_DISABLE: "1" },
      });
    }
    const imageRoot = join(work, "dmg");
    await mkdir(imageRoot);
    run("ditto", [app, join(imageRoot, "Native Code.app")]);
    run("ln", ["-s", "/Applications", join(imageRoot, "Applications")]);
    const dmg = add(`NativeCode_${version}_${name}.dmg`);
    const imageSizeMiB =
      Math.ceil((await logicalBytes(imageRoot)) / 1048576) + 64;
    run("hdiutil", [
      "create",
      "-volname",
      "Native Code",
      "-srcfolder",
      imageRoot,
      "-ov",
      "-format",
      "UDZO",
      "-fs",
      "HFS+",
      "-size",
      `${imageSizeMiB}m`,
      dmg,
    ]);
    if (notarized) {
      run("codesign", ["--sign", identity, "--timestamp", dmg]);
      await submit(dmg, dmg);
    }
  } else if (kind === "linux") {
    const names = assertLinuxBinary(await readFile(binary), arch);
    const folder = `native-code-${version}-linux-${names.short}`;
    await portableTree(join(work, folder), binary);
    run("tar", [
      "--owner=0",
      "--group=0",
      "-czf",
      add(`${folder}.tar.gz`),
      "-C",
      work,
      folder,
    ]);
    const debRoot = join(work, "deb");
    await linuxTree(debRoot, binary, "deb");
    await mkdir(join(debRoot, "DEBIAN"));
    const installedKiB = Math.ceil((await logicalBytes(debRoot)) / 1024);
    await writeFile(
      join(debRoot, "DEBIAN/control"),
      `Package: native-code
Version: ${version.replace("-preview.", "~preview.")}
Architecture: ${names.deb}
Maintainer: Native Code maintainers <https://github.com/eSagraAI/native-code>
Installed-Size: ${installedKiB}
Section: devel
Priority: optional
Homepage: https://github.com/eSagraAI/native-code
Depends: ${DEB_DEPENDS}
Recommends: ${DEB_RECOMMENDS}
Description: ${SUMMARY}
 Threads, Bots, files, Git and terminals for coding agents in one native app.
`,
    );
    run("dpkg-deb", [
      "--build",
      "--root-owner-group",
      "-Zxz",
      debRoot,
      add(`native-code_${version}_${names.deb}.deb`, `linux-${arch}-deb`),
    ]);
    const appDir = join(work, "NativeCode.AppDir");
    await linuxTree(appDir, binary, "appimage");
    await writeFile(join(appDir, DESKTOP_FILE), desktopEntry("native-code"));
    await cp(
      join(appDir, "usr/share/icons/hicolor/256x256/apps/native-code.png"),
      join(appDir, "native-code.png"),
    );
    await writeFile(
      join(appDir, "AppRun"),
      '#!/bin/sh\nexec "${APPDIR:-$(dirname "$(readlink -f "$0")")}/usr/lib/native-code/native-code" "$@"\n',
      { mode: 0o755 },
    );
    run(
      process.env.APPIMAGETOOL || "appimagetool",
      [
        "--no-appstream",
        ...(process.env.APPIMAGE_RUNTIME
          ? ["--runtime-file", process.env.APPIMAGE_RUNTIME]
          : []),
        appDir,
        add(
          `NativeCode_${version}_${names.deb}.AppImage`,
          `linux-${arch}-appimage`,
        ),
      ],
      {
        env: { ...process.env, ARCH: arch, APPIMAGE_EXTRACT_AND_RUN: "1" },
      },
    );
  } else if (kind === "rpm") {
    const top = join(work, "rpmbuild");
    for (const name of ["BUILD", "RPMS", "SOURCES", "SPECS", "SRPMS"])
      await mkdir(join(top, name), { recursive: true });
    const tree = join(top, "SOURCES/tree");
    await linuxTree(tree, binary, "rpm");
    const spec = join(top, "SPECS/native-code.spec");
    const rpmRelease = parsed.isPrerelease
      ? `0.preview.${parsed.preview}%{?dist}`
      : `1%{?dist}`;
    await writeFile(
      spec,
      `Name: native-code\nVersion: ${parsed.base}\nRelease: ${rpmRelease}\nSummary: ${SUMMARY}\nLicense: MIT AND Apache-2.0\nBuildArch: x86_64\nRequires: polkit\n%description\nThreads, Bots, files, Git and terminals for coding agents in one native app.\n%install\nmkdir -p %{buildroot}\ncp -a %{_sourcedir}/tree/. %{buildroot}/\n%files\n/usr/bin/native-code\n/usr/lib/native-code\n/usr/share/applications/${DESKTOP_FILE}\n/usr/share/icons/hicolor/*/apps/native-code.*\n`,
    );
    run("rpmbuild", [
      "--define",
      `_topdir ${top}`,
      "--define",
      "_build_id_links none",
      "-bb",
      spec,
    ]);
    const rpms = (await readdir(join(top, "RPMS/x86_64"))).filter(
      (n) =>
        n.endsWith(".rpm") &&
        !n.includes("debuginfo") &&
        !n.includes("debugsource"),
    );
    if (rpms.length !== 1) throw new Error("Expected exactly one native rpm");
    await cp(
      join(top, "RPMS/x86_64", rpms[0]),
      add(rpms[0], "linux-x86_64-rpm"),
    );
  } else if (kind === "windows") {
    const stage = join(work, "windows");
    await mkdir(stage);
    await cp(binary, join(stage, "native-code.exe"));
    await writeFile(
      join(stage, "native-install.json"),
      JSON.stringify({
        app_id: "ai.esagra.nativecode",
        kind: "nsis",
        version: parsed.raw,
      }),
    );
    await notices(join(stage, "licenses"));
    const installer = add(
      `NativeCode_${parsed.raw}_x64-setup.exe`,
      "windows-x86_64-nsis",
    );
    // Optional Authenticode signing: sign the bundled executable before the
    // installer packs it, then sign the installer itself.
    await signAuthenticode(join(stage, "native-code.exe"));
    const template = await readFile(
      join(root, "scripts/native-installer.nsi"),
      "utf8",
    );
    const script = renderWindowsInstaller({
      template,
      stage,
      outfile: installer,
      icon: join(root, "assets/branding/icon.ico"),
      version: parsed.raw,
      windowsVersion: parsed.windows,
    });
    const nsi = join(work, "installer.nsi");
    await writeFile(nsi, script);
    run("makensis", [nsi]);
    await signAuthenticode(installer);
  } else throw new Error(`Unknown native package kind: ${kind}`);
  await writeFile(
    join(out, `artifacts-${kind}-${arch}.json`),
    JSON.stringify(artifacts, null, 2),
  );
  return artifacts;
}

if (
  process.argv[1] &&
  import.meta.url === pathToFileURL(resolve(process.argv[1])).href
) {
  const [kind, binary, out, arch] = process.argv.slice(2);
  await packageNative({
    kind,
    binary,
    out,
    arch,
    version: process.env.NATIVE_CODE_VERSION || readPackageVersion(),
  });
}
