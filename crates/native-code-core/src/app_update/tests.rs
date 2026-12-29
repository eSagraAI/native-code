use super::*;

const FEED: &[u8] = include_bytes!("fixtures/feed.json");
const KEY: &str = include_str!("fixtures/public-key.txt");
const PACKAGE: &[u8] = include_bytes!("fixtures/package.txt");
const TARGET: &str = "windows-x86_64-nsis";
const FILENAME: &str = "NativeCode_0.2.0_x64-setup.exe";
const FEED_URL: &str =
    "https://github.com/eSagraAI/native-code/releases/latest/download/latest.json";
type FeedMutation = (&'static str, fn(&mut Value));
type ManifestCase = (&'static str, fn(&mut Manifest));

fn config(version: &str) -> Config {
    Config::new(FEED_URL, KEY, version).unwrap()
}

fn package_sha256() -> String {
    hex(&Sha256::digest(PACKAGE))
}

fn artifact() -> Artifact {
    Artifact {
        filename: FILENAME.into(),
        url: format!("https://github.com/eSagraAI/native-code/releases/download/v0.2.0/{FILENAME}"),
        sha256: package_sha256(),
        size: PACKAGE.len() as u64,
        signature: valid_artifact_signature(),
    }
}

fn valid_manifest(version: &str) -> Manifest {
    Manifest {
        schema: FEED_SCHEMA,
        app_id: APP_ID.into(),
        channel: CHANNEL.into(),
        version: Version::parse(version).unwrap(),
        published_at: Some("2026-12-20T00:00:00Z".into()),
        notes: "Notes".into(),
        targets: BTreeMap::from([(TARGET.to_string(), artifact())]),
    }
}

fn valid_artifact_signature() -> String {
    let value: Value = serde_json::from_slice(FEED).unwrap();
    value["targets"][TARGET]["signature"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn write_package(bytes: &[u8]) -> tempfile::NamedTempFile {
    let mut file = tempfile::NamedTempFile::new().unwrap();
    file.write_all(bytes).unwrap();
    file
}

#[test]
fn signed_feed_and_package_verify_for_windows_target() {
    let update = verify_feed(FEED, &config("0.1.0"), TARGET)
        .unwrap()
        .expect("a newer signed update is offered");
    assert_eq!(update.version.to_string(), "0.2.0");
    assert_eq!(update.notes, "Native Code 0.2.0 signed test feed.");
    assert_eq!(update.published_at.as_deref(), Some("2026-12-20T00:00:00Z"));
    assert_eq!(update.filename, FILENAME);
    assert_eq!(update.sha256, package_sha256());
    assert_eq!(update.size, PACKAGE.len() as u64);
    assert!(update.url.starts_with("https://github.com/"));

    let file = write_package(PACKAGE);
    update.verify_file(file.path()).unwrap();

    // Canonical verification ignores feed whitespace and object key order.
    let value: Value = serde_json::from_slice(FEED).unwrap();
    let compact = serde_json::to_vec(&value).unwrap();
    assert!(verify_feed(&compact, &config("0.1.0"), TARGET)
        .unwrap()
        .is_some());
}

#[test]
fn tampered_package_bytes_size_or_signature_are_rejected() {
    let update = verify_feed(FEED, &config("0.1.0"), TARGET)
        .unwrap()
        .unwrap();

    let mut tampered = PACKAGE.to_vec();
    let last = tampered.len() - 2;
    tampered[last] ^= 0x01;
    let file = write_package(&tampered);
    let error = update.verify_file(file.path()).unwrap_err();
    assert!(error.contains("SHA-256 mismatch"), "{error}");

    let truncated = &PACKAGE[..PACKAGE.len() - 1];
    let file = write_package(truncated);
    let error = update.verify_file(file.path()).unwrap_err();
    assert!(error.contains("size mismatch"), "{error}");

    let mut wrong_size = update.clone();
    wrong_size.size += 1;
    let file = write_package(PACKAGE);
    let error = wrong_size.verify_file(file.path()).unwrap_err();
    assert!(error.contains("size mismatch"), "{error}");

    let mut wrong_hash = update.clone();
    wrong_hash.sha256 = "0".repeat(64);
    let error = wrong_hash.verify_file(file.path()).unwrap_err();
    assert!(error.contains("SHA-256 mismatch"), "{error}");

    // Alter the trusted comment so the Minisign global signature fails while
    // the file hash still matches the signed feed.
    let mut wrong_signature = update;
    let text = decoded(&wrong_signature.signature).unwrap();
    wrong_signature.signature = STANDARD.encode(text.replace("timestamp:", "timestamp:9"));
    let error = wrong_signature.verify_file(file.path()).unwrap_err();
    assert!(
        error.contains("Update signature verification failed"),
        "{error}"
    );

    wrong_signature.signature = "not base64!!".into();
    let error = wrong_signature.verify_file(file.path()).unwrap_err();
    assert!(error.contains("Invalid update signature"), "{error}");
}

#[test]
fn modified_feed_fields_or_signatures_are_rejected() {
    let mut envelope: Value = serde_json::from_slice(FEED).unwrap();
    let original = envelope.clone();
    let mutations: [FeedMutation; 6] = [
        ("version", |v| v["version"] = serde_json::json!("9.9.9")),
        ("notes", |v| {
            v["notes"] = serde_json::json!("Injected release notes")
        }),
        ("url", |v| {
            v["targets"][TARGET]["url"] =
                serde_json::json!("https://attacker.example.test/NativeCode_0.2.0_x64-setup.exe");
        }),
        ("sha256", |v| {
            v["targets"][TARGET]["sha256"] = serde_json::json!("0".repeat(64))
        }),
        ("size", |v| {
            v["targets"][TARGET]["size"] = serde_json::json!(1)
        }),
        ("signature", |v| {
            let other = v["targets"][TARGET]["signature"].clone();
            v["signature"] = other;
        }),
    ];
    for (field, mutate) in mutations {
        envelope = original.clone();
        mutate(&mut envelope);
        let bytes = serde_json::to_vec(&envelope).unwrap();
        let error = verify_feed(&bytes, &config("0.1.0"), TARGET)
            .expect_err("tampered feed must be rejected");
        assert!(
            error.contains("signature verification failed"),
            "{field}: {error}"
        );
    }
    let mut missing = original.clone();
    missing.as_object_mut().unwrap().remove("signature");
    let error = verify_feed(
        &serde_json::to_vec(&missing).unwrap(),
        &config("0.1.0"),
        TARGET,
    )
    .unwrap_err();
    assert!(error.contains("missing signature"), "{error}");

    let legacy = br#"{"version":"99.0.0","platforms":{}}"#;
    assert!(verify_feed(legacy, &config("0.1.0"), TARGET).is_err());
}

#[test]
fn older_equal_and_newer_current_versions_are_not_offered() {
    for current in ["0.2.0", "0.3.0", "1.0.0"] {
        assert!(
            verify_feed(FEED, &config(current), TARGET)
                .unwrap()
                .is_none(),
            "{current} must not downgrade or reinstall"
        );
    }
    for current in ["0.1.0", "0.1.9", "0.2.0-preview.1", "0.2.0-preview.9"] {
        assert!(
            verify_feed(FEED, &config(current), TARGET)
                .unwrap()
                .is_some(),
            "{current} should receive 0.2.0"
        );
    }
    assert!(
        Version::parse("0.2.0-preview.2").unwrap() < Version::parse("0.2.0-preview.10").unwrap()
    );
    assert!(Version::parse("0.2.0-preview.10").unwrap() < Version::parse("0.2.0").unwrap());
}

#[test]
fn wrong_target_identity_schema_and_artifact_fields_are_rejected() {
    assert!(verify_feed(FEED, &config("0.1.0"), "windows-aarch64-nsis")
        .unwrap_err()
        .contains("cannot update itself"));

    let cases: [ManifestCase; 12] = [
        ("schema", |m| m.schema = 2),
        ("different application", |m| m.app_id = "other.app".into()),
        ("different application", |m| m.channel = "beta".into()),
        ("filename", |m| {
            m.targets.get_mut(TARGET).unwrap().filename = "../escape.exe".into();
        }),
        ("filename", |m| {
            m.targets.get_mut(TARGET).unwrap().filename = "sub/dir.exe".into();
        }),
        ("filename", |m| {
            m.targets.get_mut(TARGET).unwrap().filename = "..".into();
        }),
        ("HTTPS", |m| {
            m.targets.get_mut(TARGET).unwrap().url =
                format!("http://github.com/eSagraAI/native-code/{FILENAME}");
        }),
        ("does not match its filename", |m| {
            m.targets.get_mut(TARGET).unwrap().url =
                "https://github.com/eSagraAI/native-code/other.exe".into();
        }),
        ("SHA-256", |m| {
            m.targets.get_mut(TARGET).unwrap().sha256 = "abc".into();
        }),
        ("SHA-256", |m| {
            m.targets.get_mut(TARGET).unwrap().sha256 = "z".repeat(64);
        }),
        ("size", |m| m.targets.get_mut(TARGET).unwrap().size = 0),
        ("size", |m| {
            m.targets.get_mut(TARGET).unwrap().size = MAX_PACKAGE + 1;
        }),
    ];
    for (needle, mutate) in cases {
        let mut manifest = valid_manifest("0.2.0");
        mutate(&mut manifest);
        let error = select(manifest, &config("0.1.0"), TARGET).unwrap_err();
        assert!(error.contains(needle), "expected {needle:?} in {error:?}");
    }

    let mut missing_target = valid_manifest("0.2.0");
    missing_target.targets.clear();
    assert!(select(missing_target, &config("0.1.0"), TARGET)
        .unwrap_err()
        .contains("cannot update itself"));

    let mut bad_signature = valid_manifest("0.2.0");
    bad_signature.targets.get_mut(TARGET).unwrap().signature = "invalid".into();
    assert!(select(bad_signature, &config("0.1.0"), TARGET)
        .unwrap_err()
        .contains("Invalid update signature"));
}

#[test]
fn update_endpoints_require_https_and_a_valid_embedded_key() {
    for endpoint in [
        "http://updates.example.test/latest.json",
        "file:///tmp/update",
        "https://user:password@example.test/latest.json",
    ] {
        assert!(Config::new(endpoint, KEY, "0.1.0").is_err());
    }
    assert!(Config::new(FEED_URL, "invalid key", "0.1.0").is_err());
    // A legacy Tauri-style base64-wrapped public key file is not our format.
    let wrapped = STANDARD.encode(KEY.trim().as_bytes());
    assert!(Config::new(FEED_URL, &wrapped, "0.1.0").is_err());
    assert!(Config::new(FEED_URL, KEY, "not-a-version").is_err());
}

#[test]
fn only_a_mac_app_signed_by_a_team_replaces_itself() {
    assert!(install::names_team(
        "Identifier=ai.esagra.nativecode\nTeamIdentifier=ABCDE12345\n"
    ));
    assert!(!install::names_team(
        "Signature=adhoc\nTeamIdentifier=not set\n"
    ));
    assert!(!install::names_team("code object is not signed at all"));
}

#[test]
fn a_mac_app_opened_from_the_downloads_folder_is_recognized() {
    assert!(translocated(Path::new(
        "/private/var/folders/x/T/AppTranslocation/0A1B/d/Native Code.app"
    )));
    assert!(!translocated(Path::new("/Applications/Native Code.app")));
}
