//! Local profile overrides: the visible name and avatar a person chooses in
//! Native Code, plus the email mask every account surface uses by default.
//!
//! These are preferences, not secrets: they live in a plain JSON file in the
//! app data folder (`profile.json`) and the chosen avatar is copied into
//! `avatars/`. The IdP profile ([`CloudProfile`]) is never mutated.
use super::CloudProfile;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// Longest accepted visible name, in Unicode scalar values.
pub const MAX_DISPLAY_NAME_CHARS: usize = 60;
/// Largest avatar file accepted, in bytes.
pub const MAX_AVATAR_BYTES: u64 = 10 * 1024 * 1024;
/// Extensions accepted for an avatar file (lowercase, without the dot).
pub const AVATAR_EXTENSIONS: [&str; 4] = ["png", "jpg", "jpeg", "webp"];
/// What an invalid or empty email renders as.
pub const MASKED_EMAIL_FALLBACK: &str = "•••";

const PROFILE_FILE: &str = "profile.json";
const AVATARS_DIR: &str = "avatars";
static AVATAR_SEQUENCE: AtomicU64 = AtomicU64::new(0);

/// Masks an email for display: keeps the first character of the local part and
/// of the domain host, the TLD and the separators:
///
/// `ada.lovelace@gmail.com` → `a•••@g•••.com`.
///
/// Invalid addresses (no single `@`, empty parts, no dotted domain, embedded
/// whitespace) become [`MASKED_EMAIL_FALLBACK`] so a broken claim never leaks.
pub fn mask_email(email: &str) -> String {
    let email = email.trim();
    let mut parts = email.split('@');
    let (Some(local), Some(domain), None) = (parts.next(), parts.next(), parts.next()) else {
        return MASKED_EMAIL_FALLBACK.to_owned();
    };
    if local.is_empty()
        || domain.is_empty()
        || local.chars().any(char::is_whitespace)
        || domain.chars().any(char::is_whitespace)
    {
        return MASKED_EMAIL_FALLBACK.to_owned();
    }
    let Some(dot) = domain.rfind('.') else {
        return MASKED_EMAIL_FALLBACK.to_owned();
    };
    let host = &domain[..dot];
    let tld = &domain[dot + 1..];
    let (Some(local_first), Some(host_first), false) =
        (local.chars().next(), host.chars().next(), tld.is_empty())
    else {
        return MASKED_EMAIL_FALLBACK.to_owned();
    };
    if !tld.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return MASKED_EMAIL_FALLBACK.to_owned();
    }
    format!("{local_first}•••@{host_first}•••.{tld}")
}

/// Normalizes a user-entered display name: trimmed, 1–60 characters. An empty
/// value means "no override" (`Ok(None)`), so the IdP name is shown again.
pub fn normalize_display_name(raw: &str) -> Result<Option<String>, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed.chars().any(char::is_control) {
        return Err("The name contains unsupported characters.".into());
    }
    let count = trimmed.chars().count();
    if count > MAX_DISPLAY_NAME_CHARS {
        return Err(format!(
            "The name must be {MAX_DISPLAY_NAME_CHARS} characters or fewer."
        ));
    }
    Ok(Some(trimmed.to_owned()))
}

/// Local overrides shown instead of (or on top of) the IdP profile.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LocalProfile {
    pub display_name: Option<String>,
    pub avatar_path: Option<PathBuf>,
    /// "Show email" preference; hidden unless explicitly turned on.
    pub show_email: bool,
}

impl LocalProfile {
    /// The name every surface shows: the local override when set, otherwise
    /// the IdP profile's display name.
    pub fn visible_name(&self, profile: &CloudProfile) -> String {
        match self.display_name.as_deref().map(str::trim) {
            Some(name) if !name.is_empty() => name.to_owned(),
            _ => profile.display_name(),
        }
    }

    /// Initials for the visible name (local override wins over IdP name).
    pub fn visible_initials(&self, profile: &CloudProfile) -> String {
        match self.display_name.as_deref().map(str::trim) {
            Some(name) if !name.is_empty() => super::types::initials_of(name, &profile.email),
            _ => profile.initials(),
        }
    }

    /// The local avatar file when it still exists on disk.
    pub fn existing_avatar(&self) -> Option<&Path> {
        self.avatar_path.as_deref().filter(|path| path.is_file())
    }

    /// Resolves the picture shown for `profile`: local avatar first, then the
    /// IdP picture URL, then `None` (callers draw initials).
    pub fn visible_picture(&self, profile: &CloudProfile) -> Option<String> {
        if let Some(path) = self.existing_avatar() {
            return Some(path.to_string_lossy().into_owned());
        }
        profile
            .picture
            .as_deref()
            .map(str::trim)
            .filter(|url| !url.is_empty())
            .map(str::to_owned)
    }

    /// Whether the visible picture is the local file (as opposed to the IdP URL).
    pub fn has_local_avatar(&self) -> bool {
        self.existing_avatar().is_some()
    }
}

/// Reads and writes [`LocalProfile`] under an app data folder.
#[derive(Clone, Debug)]
pub struct LocalProfileStore {
    root: PathBuf,
}

impl LocalProfileStore {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn profile_path(&self) -> PathBuf {
        self.root.join(PROFILE_FILE)
    }

    pub fn avatars_dir(&self) -> PathBuf {
        self.root.join(AVATARS_DIR)
    }

    /// Loads the overrides; a missing or corrupt file means "no overrides".
    pub fn load(&self) -> LocalProfile {
        std::fs::read_to_string(self.profile_path())
            .ok()
            .and_then(|raw| serde_json::from_str::<LocalProfile>(&raw).ok())
            .unwrap_or_default()
    }

    /// Persists the overrides atomically (temp file + rename in the same dir).
    pub fn save(&self, profile: &LocalProfile) -> Result<(), String> {
        std::fs::create_dir_all(&self.root)
            .map_err(|error| format!("Could not create the app data folder: {error}"))?;
        let raw = serde_json::to_string_pretty(profile)
            .map_err(|error| format!("Could not encode the local profile: {error}"))?;
        let target = self.profile_path();
        let temp = self
            .root
            .join(format!(".{PROFILE_FILE}.{}.tmp", std::process::id()));
        std::fs::write(&temp, raw)
            .map_err(|error| format!("Could not write the local profile: {error}"))?;
        std::fs::rename(&temp, &target).map_err(|error| {
            let _ = std::fs::remove_file(&temp);
            format!("Could not save the local profile: {error}")
        })
    }

    /// Validates, copies and activates an avatar file. The copy gets a unique
    /// name so render caches never show the previous photo.
    pub fn install_avatar(&self, source: &Path) -> Result<LocalProfile, String> {
        let extension = validate_avatar(source)?;
        std::fs::create_dir_all(self.avatars_dir())
            .map_err(|error| format!("Could not prepare the avatars folder: {error}"))?;
        let sequence = AVATAR_SEQUENCE.fetch_add(1, Ordering::SeqCst);
        let filename = format!("avatar-{}-{sequence}.{extension}", crate::time::now_ms());
        let target = self.avatars_dir().join(filename);
        std::fs::copy(source, &target)
            .map_err(|error| format!("Could not copy the photo: {error}"))?;
        let mut next = self.load();
        let previous = next.avatar_path.replace(target.clone());
        if let Err(error) = self.save(&next) {
            let _ = std::fs::remove_file(&target);
            return Err(error);
        }
        if let Some(previous) = previous {
            self.remove_owned_avatar(&previous);
        }
        Ok(next)
    }

    /// Persists the "Show email" preference (default hidden).
    pub fn set_show_email(&self, show: bool) -> Result<LocalProfile, String> {
        let mut next = self.load();
        next.show_email = show;
        self.save(&next)?;
        Ok(next)
    }

    /// Clears the local avatar and deletes the copied file. The IdP picture
    /// (or initials) shows again.
    pub fn remove_avatar(&self) -> Result<LocalProfile, String> {
        let mut next = self.load();
        let previous = next.avatar_path.take();
        self.save(&next)?;
        if let Some(previous) = previous {
            self.remove_owned_avatar(&previous);
        }
        Ok(next)
    }

    /// Stores the display-name override (`None`/empty clears it).
    pub fn set_display_name(&self, raw: &str) -> Result<(LocalProfile, Option<String>), String> {
        let normalized = normalize_display_name(raw)?;
        let mut next = self.load();
        next.display_name = normalized.clone();
        self.save(&next)?;
        Ok((next, normalized))
    }

    /// Removes a copied avatar only when it lives inside this store's
    /// `avatars/` folder, so a stale path outside it is never deleted.
    fn remove_owned_avatar(&self, path: &Path) {
        if path.starts_with(self.avatars_dir()) {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// Validates a candidate avatar file before it is copied: extension, size
/// (≤ 10 MB), real image format (PNG/JPEG/WebP) and dimensions.
pub fn validate_avatar(source: &Path) -> Result<String, String> {
    let extension = avatar_extension(source)?;
    let metadata =
        std::fs::metadata(source).map_err(|_| "That photo could not be read.".to_string())?;
    if !metadata.is_file() {
        return Err("That photo could not be read.".into());
    }
    if metadata.len() == 0 {
        return Err("That photo is empty.".into());
    }
    if metadata.len() > MAX_AVATAR_BYTES {
        return Err("The photo must be 10 MB or smaller.".into());
    }
    validate_image(source)?;
    Ok(extension)
}

fn avatar_extension(source: &Path) -> Result<String, String> {
    let extension = source
        .extension()
        .and_then(|ext| ext.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    if !AVATAR_EXTENSIONS.contains(&extension.as_str()) {
        return Err("Choose a PNG, JPG, JPEG or WebP image.".into());
    }
    Ok(extension)
}

fn validate_image(source: &Path) -> Result<(), String> {
    let reader = image::ImageReader::open(source)
        .map_err(|_| "That photo could not be read.".to_string())?
        .with_guessed_format()
        .map_err(|_| "That photo could not be read.".to_string())?;
    let format = reader
        .format()
        .ok_or_else(|| "That file is not a supported image.".to_string())?;
    if !matches!(
        format,
        image::ImageFormat::Png | image::ImageFormat::Jpeg | image::ImageFormat::WebP
    ) {
        return Err("Choose a PNG, JPG, JPEG or WebP image.".into());
    }
    let (width, height) = reader
        .into_dimensions()
        .map_err(|_| "That file is not a valid image.".to_string())?;
    if width == 0 || height == 0 || width > 8192 || height > 8192 {
        return Err("The photo dimensions are not supported.".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn idp() -> CloudProfile {
        CloudProfile {
            sub: "sub-1".into(),
            email: "ada.lovelace@gmail.com".into(),
            name: "Ada Lovelace".into(),
            picture: Some("https://idp.example/picture.png".into()),
        }
    }

    fn png_fixture(dir: &Path, name: &str) -> PathBuf {
        let path = dir.join(name);
        let image = image::RgbaImage::from_pixel(4, 4, image::Rgba([12, 34, 56, 255]));
        image.save(&path).unwrap();
        path
    }

    #[test]
    fn mask_email_keeps_first_letters_domain_and_tld() {
        assert_eq!(mask_email("ada.lovelace@gmail.com"), "a•••@g•••.com");
        assert_eq!(mask_email("  Ada@Example.co.uk "), "A•••@E•••.uk");
        assert_eq!(mask_email("a@b.io"), "a•••@b•••.io");
        assert_eq!(mask_email("josé@münchen.de"), "j•••@m•••.de");
        assert_eq!(mask_email("user@mail-server.org"), "u•••@m•••.org");
    }

    #[test]
    fn mask_email_never_leaks_an_invalid_address() {
        for invalid in [
            "",
            "   ",
            "plain-address",
            "@example.com",
            "ada@",
            "ada@localhost",
            "ada@example.",
            "ada@@example.com",
            "ada lovelace@example.com",
            "ada@exa mple.com",
            "ada@example.c!m",
        ] {
            assert_eq!(mask_email(invalid), MASKED_EMAIL_FALLBACK, "{invalid:?}");
        }
    }

    #[test]
    fn display_name_trims_limits_and_allows_clearing() {
        assert_eq!(normalize_display_name("  Ada  "), Ok(Some("Ada".into())));
        assert_eq!(normalize_display_name("   "), Ok(None));
        assert_eq!(normalize_display_name(""), Ok(None));
        let sixty = "ñ".repeat(MAX_DISPLAY_NAME_CHARS);
        assert_eq!(normalize_display_name(&sixty), Ok(Some(sixty)));
        let too_long = "x".repeat(MAX_DISPLAY_NAME_CHARS + 1);
        assert!(normalize_display_name(&too_long).is_err());
        assert!(normalize_display_name("Ada\nLovelace").is_err());
    }

    #[test]
    fn local_overrides_resolve_visible_identity() {
        let profile = idp();
        let empty = LocalProfile::default();
        assert_eq!(empty.visible_name(&profile), "Ada Lovelace");
        assert_eq!(empty.visible_initials(&profile), "AL");
        assert_eq!(
            empty.visible_picture(&profile).as_deref(),
            Some("https://idp.example/picture.png")
        );
        let named = LocalProfile {
            display_name: Some("Countess".into()),
            avatar_path: Some(PathBuf::from("missing.png")),
            show_email: false,
        };
        assert_eq!(named.visible_name(&profile), "Countess");
        assert_eq!(named.visible_initials(&profile), "C");
        assert!(!named.has_local_avatar());
        assert_eq!(
            named.visible_picture(&profile).as_deref(),
            Some("https://idp.example/picture.png"),
            "a missing local file falls back to the IdP picture"
        );
        let mut no_picture = profile.clone();
        no_picture.picture = None;
        assert_eq!(empty.visible_picture(&no_picture), None);
    }

    #[test]
    fn profile_store_round_trips_name_and_avatar() {
        let dir = tempfile::tempdir().unwrap();
        let store = LocalProfileStore::new(dir.path());
        assert_eq!(store.load(), LocalProfile::default());

        let (saved, normalized) = store.set_display_name("  Grace Hopper ").unwrap();
        assert_eq!(normalized.as_deref(), Some("Grace Hopper"));
        assert_eq!(saved.display_name.as_deref(), Some("Grace Hopper"));
        assert_eq!(store.load().display_name.as_deref(), Some("Grace Hopper"));

        let source = png_fixture(dir.path(), "source.png");
        let installed = store.install_avatar(&source).unwrap();
        let avatar = installed.avatar_path.clone().expect("avatar stored");
        assert!(avatar.starts_with(store.avatars_dir()));
        assert!(avatar.is_file());
        assert_eq!(
            std::fs::read(&avatar).unwrap(),
            std::fs::read(&source).unwrap()
        );
        assert_eq!(store.load(), installed);

        // A second install gets a unique file name and removes the old copy.
        let installed = store.install_avatar(&source).unwrap();
        let second = installed.avatar_path.clone().unwrap();
        assert_ne!(avatar, second);
        assert!(!avatar.exists(), "replaced avatar is cleaned up");
        assert!(second.is_file());

        let cleared = store.remove_avatar().unwrap();
        assert!(cleared.avatar_path.is_none());
        assert!(!second.exists());
        assert_eq!(cleared.display_name.as_deref(), Some("Grace Hopper"));

        let cleared_name = store.set_display_name("   ").unwrap();
        assert!(cleared_name.1.is_none());
        assert_eq!(store.load().display_name, None);

        assert!(!store.load().show_email, "email is hidden by default");
        let shown = store.set_show_email(true).unwrap();
        assert!(shown.show_email);
        assert!(store.load().show_email);
    }

    #[test]
    fn avatar_validation_rejects_bad_files_and_never_deletes_outside_files() {
        let dir = tempfile::tempdir().unwrap();
        let store = LocalProfileStore::new(dir.path());

        let text = dir.path().join("note.png");
        std::fs::write(&text, b"not an image").unwrap();
        assert!(store.install_avatar(&text).is_err());

        let gif = dir.path().join("anim.gif");
        std::fs::write(&gif, b"GIF89a").unwrap();
        assert!(store.install_avatar(&gif).is_err());

        let empty = dir.path().join("empty.png");
        std::fs::write(&empty, b"").unwrap();
        assert!(store.install_avatar(&empty).is_err());

        let missing = dir.path().join("missing.jpg");
        assert!(store.install_avatar(&missing).is_err());

        let outside = png_fixture(dir.path(), "outside.png");
        store
            .save(&LocalProfile {
                display_name: None,
                avatar_path: Some(outside.clone()),
                show_email: false,
            })
            .unwrap();
        let cleared = store.remove_avatar().unwrap();
        assert!(cleared.avatar_path.is_none());
        assert!(
            outside.is_file(),
            "files outside avatars/ are never deleted"
        );
    }

    #[test]
    fn corrupt_profile_file_falls_back_to_defaults() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(PROFILE_FILE), "{not json").unwrap();
        let store = LocalProfileStore::new(dir.path());
        assert_eq!(store.load(), LocalProfile::default());
    }
}
