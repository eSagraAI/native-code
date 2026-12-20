//! Offline verification of a Native Code release directory with the real
//! client verifier and the public key embedded in release builds.
use native_code_core::app_update::{verify_feed, Config};
use std::{env, fs, path::PathBuf};

fn verify() -> Result<(), String> {
    let mut args = env::args_os().skip(1);
    let directory = PathBuf::from(
        args.next()
            .ok_or("Usage: verify_native_update <release-dir> [expected-version] [target]")?,
    );
    let expected = match args.next() {
        Some(value) => value
            .into_string()
            .map_err(|_| "Expected version argument is not valid UTF-8")?,
        None => {
            env::var("NATIVE_CODE_VERSION").unwrap_or_else(|_| env!("CARGO_PKG_VERSION").into())
        }
    };
    let target = match args.next() {
        Some(value) => value
            .into_string()
            .map_err(|_| "Target argument is not valid UTF-8")?,
        None => "windows-x86_64-nsis".into(),
    };
    let key =
        env::var("NATIVE_CODE_UPDATER_PUBKEY").map_err(|_| "Missing NATIVE_CODE_UPDATER_PUBKEY")?;
    let config = Config::new("https://offline.example.test/latest.json", &key, "0.0.0-0")?;
    let feed = fs::read(directory.join("latest.json")).map_err(|e| e.to_string())?;
    let update = verify_feed(&feed, &config, &target)?
        .ok_or("No native update in the signed feed for this target")?;
    if update.version.to_string() != expected {
        return Err(format!(
            "Signed feed version {} does not match expected {expected}",
            update.version
        ));
    }
    update.verify_file(&directory.join(&update.filename))?;
    println!(
        "Verified signed feed and package {} (Native Code {}) for {target}",
        update.filename, update.version
    );
    Ok(())
}

fn main() {
    if let Err(error) = verify() {
        eprintln!("{error}");
        std::process::exit(1);
    }
}
