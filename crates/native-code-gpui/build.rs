use std::{env, fs, path::PathBuf};

mod dependency_guard;

fn main() {
    for name in ["NATIVE_CODE_UPDATER_ENDPOINT", "NATIVE_CODE_UPDATER_PUBKEY"] {
        println!("cargo:rerun-if-env-changed={name}");
    }
    let manifest_dir = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap());
    // package.json is the single source of truth; the workspace version and
    // lockfile are kept in sync by `npm run version:set` / `version:check`.
    let package_json = manifest_dir.join("../../package.json");
    println!("cargo:rerun-if-changed={}", package_json.display());
    let package = fs::read_to_string(&package_json)
        .unwrap_or_else(|e| panic!("Could not read {}: {e}", package_json.display()));
    let version = package_version(&package).unwrap_or_else(|| {
        panic!(
            "package.json has no string \"version\": {}",
            package_json.display()
        )
    });
    let cargo_version = env::var("CARGO_PKG_VERSION").unwrap();
    assert_eq!(
        version, cargo_version,
        "package.json version ({version}) and Cargo workspace version ({cargo_version}) differ; run `npm run version:set -- {version}`"
    );
    println!("cargo:rustc-env=NATIVE_CODE_VERSION={version}");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_windows_resources(&manifest_dir, &version);
    }
    dependency_guard::check(&manifest_dir);
}

fn package_version(source: &str) -> Option<String> {
    let start = source.find("\"version\"")?;
    let rest = source[start + "\"version\"".len()..].trim_start();
    let rest = rest.strip_prefix(':')?.trim_start();
    let rest = rest.strip_prefix('"')?;
    Some(rest.split('"').next()?.to_owned())
}

fn windows_version(version: &str) -> String {
    let (base, preview) = match version.split_once("-preview.") {
        Some((base, preview)) => (base, preview),
        None => (version, "0"),
    };
    let parts: Vec<u32> = base
        .split('.')
        .map(|part| {
            part.parse::<u32>()
                .expect("package.json version must be numeric x.y.z")
        })
        .collect();
    assert_eq!(
        parts.len(),
        3,
        "package.json version must be x.y.z or x.y.z-preview.N"
    );
    let preview: u32 = preview
        .parse()
        .expect("preview version must end in a numeric sequence");
    format!("{},{},{},{}", parts[0], parts[1], parts[2], preview)
}

/// GPUI loads the window and taskbar icon from resource ID 1 of the executable;
/// the VERSIONINFO block exposes product name, description and versions to
/// Explorer and the NSIS installer metadata.
fn embed_windows_resources(manifest_dir: &std::path::Path, version: &str) {
    // Branding assets live outside the crates so packaging scripts can reuse
    // the same Native Code identity (see assets/branding/README.md).
    let icon = manifest_dir.join("../../assets/branding/icon.ico");
    println!("cargo:rerun-if-changed={}", icon.display());
    assert!(
        icon.is_file(),
        "The Windows build requires assets/branding/icon.ico"
    );
    // Not canonicalize: its \\?\ verbatim prefix is rejected by rc.exe.
    let icon = icon.to_string_lossy().replace('\\', "/");
    let windows_version = windows_version(version);
    let rc = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("nativecode.rc");
    let resource = format!(
        r#"1 ICON "{icon}"
1 VERSIONINFO
FILEVERSION {windows_version}
PRODUCTVERSION {windows_version}
FILEFLAGSMASK 0x3fL
FILEFLAGS 0x0L
FILEOS 0x40004L
FILETYPE 0x1L
FILESUBTYPE 0x0L
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904b0"
    BEGIN
      VALUE "CompanyName", "Native Code"
      VALUE "FileDescription", "Native Code"
      VALUE "FileVersion", "{version}"
      VALUE "InternalName", "native-code"
      VALUE "LegalCopyright", "Copyright (c) 2026 eSagra and Native Code contributors"
      VALUE "OriginalFilename", "native-code.exe"
      VALUE "ProductName", "Native Code"
      VALUE "ProductVersion", "{version}"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#
    );
    fs::write(&rc, resource).unwrap();
    embed_resource::compile(&rc, embed_resource::NONE)
        .manifest_optional()
        .unwrap();
}
