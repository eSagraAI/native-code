//! Sender avatars: gravatar (MD5 of the lowercased email), domain favicon
//! fallback, and a deterministic monochrome generated avatar (initials on a
//! hash-derived grey) when no photo is available. Downloaded photos are
//! cached on disk under `<data>/email/avatar-cache/` keyed by content hash.
//!
//! The generated avatar stays inside the monochrome theme: the hash only
//! picks a lightness step and a barely-there hue tint (saturation <= 8%),
//! never a saturated color.
use md5::{Digest, Md5};
use sha2::Sha256;
use std::path::{Path, PathBuf};

/// What the UI needs to draw one sender's avatar.
#[derive(Clone, Debug)]
pub enum AvatarKind {
    /// A downloaded photo (gravatar or favicon) cached on disk.
    Photo(PathBuf),
    /// No photo: draw initials over this monochrome fill.
    Generated {
        initials: String,
        /// Lightness 0..1 for the circle fill (dark theme: dark grey steps).
        lightness: f32,
        /// Tiny hue tint 0..360; saturation is clamped to <= 0.08 by the
        /// caller so the result stays effectively greyscale.
        hue: f32,
    },
}

/// The avatar resolution result for one sender address.
#[derive(Clone, Debug)]
pub struct Avatar {
    pub kind: AvatarKind,
    /// Where a photo would be cached, for the UI to trigger a download.
    pub photo_url: Option<String>,
}

/// MD5 hex of the lowercased, trimmed email address (gravatar spec).
pub fn gravatar_hash(address: &str) -> String {
    let normalized = address.trim().to_ascii_lowercase();
    let digest = Md5::digest(normalized.as_bytes());
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

/// The gravatar URL for an address, or `None` when gravatar is disabled.
pub fn gravatar_url(address: &str, size: u32) -> Option<String> {
    if address.trim().is_empty() || !address.contains('@') {
        return None;
    }
    Some(format!(
        "https://www.gravatar.com/avatar/{}?s={}&d=404",
        gravatar_hash(address),
        size
    ))
}

/// The favicon URL for the domain part of an address.
pub fn favicon_url(address: &str) -> Option<String> {
    let domain = address.trim().rsplit('@').next()?;
    if domain.is_empty() || !domain.contains('.') {
        return None;
    }
    // Only plain hostname characters may reach the query string: this keeps
    // a malformed address from injecting extra query parameters (and the URL
    // always stays https://www.google.com, never an arbitrary host).
    if !domain
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
    {
        return None;
    }
    Some(format!(
        "https://www.google.com/s2/favicons?domain={domain}&sz=64"
    ))
}

/// Extracts up to two initials from a display name, falling back to the
/// address local-part.
pub fn initials(name: &str, address: &str) -> String {
    let from_name: Vec<char> = name
        .split_whitespace()
        .filter(|word| word.chars().any(|c| c.is_alphanumeric()))
        .filter_map(|word| word.chars().find(|c| c.is_alphanumeric()))
        .take(2)
        .collect();
    if !from_name.is_empty() {
        return from_name.iter().collect::<String>().to_uppercase();
    }
    address
        .trim()
        .chars()
        .find(|c| c.is_alphanumeric())
        .map(|c| c.to_uppercase().to_string())
        .unwrap_or_else(|| "?".into())
}

/// A deterministic monochrome fill derived from the address hash: picks a
/// lightness step and a near-zero-saturation hue. Same address always gets
/// the same avatar.
pub fn generated_style(address: &str) -> (f32, f32) {
    let digest = Sha256::digest(address.trim().to_ascii_lowercase().as_bytes());
    // Byte 0 → lightness step (8 steps between 0.10 and 0.38 for dark theme).
    let lightness = 0.10 + (digest[0] as f32 / 255.0) * 0.28;
    // Byte 1 → hue; the caller clamps saturation so this is a bare tint.
    let hue = (digest[1] as f32 / 255.0) * 360.0;
    (lightness, hue)
}

/// Resolves the avatar for a sender: cached photo if present, otherwise the
/// generated initials style plus the URL to fetch.
pub fn resolve(cache_dir: &Path, name: &str, address: &str, allow_remote: bool) -> Avatar {
    // Already-cached photos win, in preference order: Gravatar (keyed by the
    // address hash) then the domain favicon (keyed by address + favicon URL,
    // so a favicon never poses as a Gravatar cache hit).
    let key = gravatar_hash(address);
    if let Some(path) = find_cached(cache_dir, &key) {
        return Avatar {
            kind: AvatarKind::Photo(path),
            photo_url: None,
        };
    }
    if let Some(favicon) = favicon_url(address) {
        let favicon_key = cache_key(address, &favicon);
        if let Some(path) = find_cached(cache_dir, &favicon_key) {
            return Avatar {
                kind: AvatarKind::Photo(path),
                photo_url: None,
            };
        }
    }
    let (lightness, hue) = generated_style(address);
    let photo_url = if allow_remote {
        gravatar_url(address, 128).or_else(|| favicon_url(address))
    } else {
        None
    };
    Avatar {
        kind: AvatarKind::Generated {
            initials: initials(name, address),
            lightness,
            hue,
        },
        photo_url,
    }
}

/// Cache key for one avatar URL: the bare address hash for Gravatar (so
/// existing cache files keep working) and `<address-hash>-<url-hash>` for
/// any other source such as the domain favicon.
fn cache_key(address: &str, url: &str) -> String {
    let base = gravatar_hash(address);
    if url.starts_with("https://www.gravatar.com/avatar/") {
        return base;
    }
    let digest = Md5::digest(url.as_bytes());
    let url_hash: String = digest.iter().map(|b| format!("{b:02x}")).collect();
    format!("{base}-{url_hash}")
}

/// Finds a cached avatar file for a cache key, any known extension.
fn find_cached(cache_dir: &Path, key: &str) -> Option<PathBuf> {
    for ext in ["png", "jpg", "jpeg", "gif", "webp", "ico", "img"] {
        let path = cache_dir.join(format!("{key}.{ext}"));
        if path.exists() {
            return Some(path);
        }
    }
    None
}

/// Downloads a remote avatar into the cache. Returns the cached path.
/// Tries `url` first (gravatar by default) and falls back to the sender's
/// domain favicon when gravatar has no photo (its `d=404` answer) or the
/// request fails: without this fallback the favicon URL was never reached
/// because gravatar always produced a URL. Only http(s) image responses are
/// accepted; failures are non-fatal.
pub fn download_avatar(cache_dir: &Path, address: &str, url: &str) -> Result<PathBuf, String> {
    let mut last_error = String::new();
    for candidate in avatar_urls(address, url) {
        match fetch_avatar_url(cache_dir, address, &candidate) {
            Ok(path) => return Ok(path),
            Err(error) => last_error = error,
        }
    }
    Err(last_error)
}

/// Ordered URLs to try for one sender: the requested photo first (gravatar
/// by default), then the domain favicon as fallback.
fn avatar_urls(address: &str, url: &str) -> Vec<String> {
    let mut urls = vec![url.to_owned()];
    if let Some(favicon) = favicon_url(address) {
        if favicon != url {
            urls.push(favicon);
        }
    }
    urls
}

fn fetch_avatar_url(cache_dir: &Path, address: &str, url: &str) -> Result<PathBuf, String> {
    if !url.starts_with("https://") {
        return Err("Unsupported avatar URL".into());
    }
    std::fs::create_dir_all(cache_dir).map_err(|e| e.to_string())?;
    let response = ureq::get(url)
        .timeout(std::time::Duration::from_secs(10))
        .call()
        .map_err(|e| format!("Avatar fetch: {e}"))?;
    let content_type = response
        .content_type()
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if !content_type.starts_with("image/") {
        return Err(format!("Not an image: {content_type}"));
    }
    let ext = match content_type.as_str() {
        "image/png" => "png",
        "image/jpeg" | "image/jpg" => "jpg",
        "image/gif" => "gif",
        "image/webp" => "webp",
        "image/x-icon" | "image/vnd.microsoft.icon" => "ico",
        _ => "img",
    };
    let mut bytes = Vec::new();
    use std::io::Read;
    response
        .into_reader()
        .take(4 * 1024 * 1024)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("Avatar read: {e}"))?;
    if bytes.is_empty() {
        return Err("Empty avatar".into());
    }
    // Some proxies never send image/* for favicons; only accept bytes that
    // actually start like an image to avoid caching HTML error pages.
    if !looks_like_image(&bytes) {
        return Err("Response is not an image".into());
    }
    let key = cache_key(address, url);
    let path = cache_dir.join(format!("{key}.{ext}"));
    std::fs::write(&path, &bytes).map_err(|e| e.to_string())?;
    Ok(path)
}

/// Recognises PNG, JPEG, GIF, ICO and WebP by their magic bytes. WebP is a
/// RIFF container, so both the RIFF and WEBP markers are required (a RIFF
/// WAV/AVI would otherwise pass). Text/HTML error pages never pass, so they
/// cannot poison the avatar cache.
fn looks_like_image(bytes: &[u8]) -> bool {
    bytes.starts_with(&[0x89, b'P', b'N', b'G'])
        || bytes.starts_with(&[0xFF, 0xD8, 0xFF])
        || bytes.starts_with(b"GIF8")
        || (bytes.starts_with(b"RIFF") && bytes.len() >= 12 && &bytes[8..12] == b"WEBP")
        || bytes.starts_with(&[0x00, 0x00, 0x01, 0x00])
        || bytes.starts_with(&[0x00, 0x00, 0x02, 0x00])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gravatar_hash_matches_spec() {
        // MD5 of the lowercased, trimmed address (gravatar spec).
        assert_eq!(
            gravatar_hash("MyEmailAddress@example.com "),
            "0bc83cb571cd1c50ba6f3e8a78ef1346"
        );
    }

    #[test]
    fn initials_from_name_and_address() {
        assert_eq!(initials("Alice Bob", "alice@example.com"), "AB");
        assert_eq!(initials("", "alice@example.com"), "A");
        assert_eq!(initials("  ", ""), "?");
        assert_eq!(initials("madonna", "m@example.com"), "M");
    }

    #[test]
    fn generated_style_is_deterministic() {
        let (l1, h1) = generated_style("alice@example.com");
        let (l2, h2) = generated_style("alice@example.com");
        assert_eq!(l1, l2);
        assert_eq!(h1, h2);
        assert!((0.10..=0.38).contains(&l1));
        let (l3, _) = generated_style("bob@example.com");
        // Different addresses usually land on different steps (not guaranteed
        // but overwhelmingly likely with 256 steps).
        assert!((0.10..=0.38).contains(&l3));
    }

    #[test]
    fn favicon_url_extracts_domain() {
        assert_eq!(
            favicon_url("alice@example.com").as_deref(),
            Some("https://www.google.com/s2/favicons?domain=example.com&sz=64")
        );
        assert_eq!(favicon_url("not-an-address"), None);
    }

    #[test]
    fn resolve_prefers_cached_photo() {
        let dir = tempfile::tempdir().expect("tempdir");
        let key = gravatar_hash("alice@example.com");
        let cached = dir.path().join(format!("{key}.png"));
        std::fs::write(&cached, b"fake-png").expect("write");
        let avatar = resolve(dir.path(), "Alice", "alice@example.com", true);
        match avatar.kind {
            AvatarKind::Photo(path) => assert_eq!(path, cached),
            AvatarKind::Generated { .. } => panic!("expected cached photo"),
        }
    }

    #[test]
    fn favicon_url_rejects_non_hostname_domains() {
        assert!(favicon_url("alice@example.com").is_some());
        assert!(favicon_url("alice@sub.example.com").is_some());
        assert!(favicon_url("alice@evil.com&extra=1").is_none());
        assert!(favicon_url("alice@evil.com/path").is_none());
        assert!(favicon_url("alice@example").is_none());
        assert!(favicon_url("not-an-address").is_none());
    }

    #[test]
    fn fetch_rejects_plain_http_avatars() {
        let dir = tempfile::tempdir().expect("tempdir");
        let error = fetch_avatar_url(dir.path(), "alice@example.com", "http://example.com/a.png")
            .expect_err("plain http is rejected before any request");
        assert_eq!(error, "Unsupported avatar URL");
    }

    #[test]
    fn avatar_urls_fall_back_from_gravatar_to_the_domain_favicon() {
        let gravatar = gravatar_url("alice@example.com", 128).expect("gravatar url");
        let urls = avatar_urls("alice@example.com", &gravatar);
        assert_eq!(urls.len(), 2);
        assert_eq!(urls[0], gravatar);
        assert!(urls[1].contains("favicons?domain=example.com"));
        // A non-address has no favicon fallback and tries only what was given.
        assert_eq!(
            avatar_urls("not-an-address", "https://example.com/a.png"),
            vec!["https://example.com/a.png".to_owned()]
        );
    }

    #[test]
    fn cache_keys_separate_gravatar_from_the_domain_favicon() {
        let address = "alice@example.com";
        let gravatar = gravatar_url(address, 128).expect("gravatar");
        let favicon = favicon_url(address).expect("favicon");
        assert_eq!(cache_key(address, &gravatar), gravatar_hash(address));
        let favicon_key = cache_key(address, &favicon);
        assert_ne!(favicon_key, gravatar_hash(address));
        assert!(favicon_key.starts_with(&format!("{}-", gravatar_hash(address))));
        // A cached favicon resolves as a photo on its own key; a cached
        // gravatar wins over it.
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join(format!("{favicon_key}.png")), b"x").expect("write");
        let avatar = resolve(dir.path(), "Alice", address, false);
        assert!(matches!(avatar.kind, AvatarKind::Photo(_)));
        assert!(avatar.photo_url.is_none());
        std::fs::write(
            dir.path().join(format!("{}.png", gravatar_hash(address))),
            b"y",
        )
        .expect("write");
        let avatar = resolve(dir.path(), "Alice", address, false);
        let expected = format!("{}.png", gravatar_hash(address));
        match avatar.kind {
            AvatarKind::Photo(path) => assert_eq!(
                path.file_name().and_then(|n| n.to_str()),
                Some(expected.as_str())
            ),
            other => panic!("expected gravatar photo, got {other:?}"),
        }
    }

    #[test]
    fn image_bytes_are_validated_by_signature() {
        assert!(looks_like_image(&[0x89, b'P', b'N', b'G', 0x0D]));
        assert!(looks_like_image(&[0xFF, 0xD8, 0xFF, 0xE0]));
        assert!(looks_like_image(b"GIF89a"));
        assert!(looks_like_image(b"RIFF\x24\x00\x00\x00WEBPVP8 "));
        // A RIFF container that is not WebP (e.g. WAV) is not an image.
        assert!(!looks_like_image(b"RIFF\x24\x00\x00\x00WAVEfmt "));
        assert!(!looks_like_image(b"<html>not an image</html>"));
        assert!(!looks_like_image(b""));
    }

    #[test]
    fn resolve_generates_when_no_cache() {
        let dir = tempfile::tempdir().expect("tempdir");
        let avatar = resolve(dir.path(), "Alice", "alice@example.com", false);
        match avatar.kind {
            AvatarKind::Generated { initials, .. } => assert_eq!(initials, "A"),
            AvatarKind::Photo(_) => panic!("expected generated"),
        }
        assert!(avatar.photo_url.is_none(), "remote disabled");
        let avatar = resolve(dir.path(), "Alice", "alice@example.com", true);
        assert!(avatar.photo_url.is_some(), "remote enabled");
    }
}
