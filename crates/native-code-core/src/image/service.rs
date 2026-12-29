//! Shared image-generation service: settings, Vault key resolution, output
//! normalization and durable storage under `<data>/generated/`.
use super::config::{self, Config, Provider};
use crate::vault::redact_secret;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    io::Cursor,
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
};
use zeroize::Zeroizing;

pub const GENERATED_DIR: &str = "generated";
/// Largest accepted image (provider reply or edit source).
pub const MAX_IMAGE_BYTES: u64 = 20 * 1024 * 1024;
const MAX_DIMENSION: u32 = 8192;
const MAX_PIXELS: u64 = 40_000_000;

type KeyResolver = Arc<dyn Fn(&str) -> Result<Zeroizing<String>, String> + Send + Sync>;

static GLOBAL: OnceLock<Arc<ImageService>> = OnceLock::new();

/// Installs the process-wide service rooted at the app's data directory. The
/// first root wins, like the other desktop services.
pub fn init_global(root: PathBuf) -> Result<Arc<ImageService>, String> {
    if let Some(existing) = GLOBAL.get() {
        return Ok(existing.clone());
    }
    let service = Arc::new(ImageService::start(root)?);
    let _ = GLOBAL.set(service.clone());
    Ok(service)
}

pub fn global() -> Option<Arc<ImageService>> {
    GLOBAL.get().cloned()
}

/// Whether the configured image service is ready for turns. Unconfigured or
/// disabled installations expose no image tools.
pub fn available() -> bool {
    global().is_some_and(|service| service.available())
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GeneratedImage {
    pub id: String,
    pub path: String,
    pub url: String,
    pub mime: String,
    pub width: u32,
    pub height: u32,
    pub provider: String,
    pub model: String,
    pub size: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImageToolOutput {
    #[serde(default)]
    pub images: Vec<GeneratedImage>,
    #[serde(default)]
    pub count: usize,
    #[serde(default, skip_serializing_if = "is_false")]
    pub partial: bool,
}

fn is_false(value: &bool) -> bool {
    !*value
}

struct Normalized {
    bytes: Vec<u8>,
    mime: &'static str,
    extension: &'static str,
    width: u32,
    height: u32,
}

pub struct ImageService {
    root: PathBuf,
    resolve_key: KeyResolver,
}

impl ImageService {
    /// Starts the service under the app's data directory with Vault-backed
    /// key resolution.
    pub fn start(root: PathBuf) -> Result<Self, String> {
        Self::with_key_resolver(root, Arc::new(resolve_vault_key))
    }

    pub(crate) fn with_key_resolver(
        root: PathBuf,
        resolve_key: KeyResolver,
    ) -> Result<Self, String> {
        std::fs::create_dir_all(root.join(GENERATED_DIR))
            .map_err(|error| format!("Cannot create {}: {error}", root.display()))?;
        Ok(Self { root, resolve_key })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn generated_dir(&self) -> PathBuf {
        self.root.join(GENERATED_DIR)
    }

    pub fn config(&self) -> Result<Config, String> {
        config::load_at(&self.root)
    }

    pub fn save_config(&self, config: &Config) -> Result<(), String> {
        config::save_at(&self.root, config)
    }

    pub fn available(&self) -> bool {
        self.config().is_ok_and(|config| config.available())
    }

    pub(crate) fn resolve_api_key(&self, reference: &str) -> Result<Zeroizing<String>, String> {
        (self.resolve_key)(reference.trim())
    }

    /// Finds a previously generated image by its id (`img-…`) or filename.
    pub fn find_generated(&self, reference: &str) -> Option<PathBuf> {
        let name = reference
            .trim()
            .strip_prefix("generated:")
            .unwrap_or(reference.trim());
        if name.is_empty()
            || name.len() > 160
            || name.contains(['/', '\\', ':'])
            || name.contains("..")
        {
            return None;
        }
        let dir = self.generated_dir();
        [
            dir.join(name),
            dir.join(format!("{name}.png")),
            dir.join(format!("{name}.jpg")),
            dir.join(format!("{name}.jpeg")),
            dir.join(format!("{name}.webp")),
        ]
        .into_iter()
        .find(|candidate| candidate.is_file())
    }

    /// Validates, normalizes and stores one provider image under
    /// `<data>/generated/`. The filename is derived from the content hash so
    /// retries and identical outputs reuse the same stable path.
    pub fn store_generated(
        &self,
        bytes: Vec<u8>,
        declared_mime: Option<&str>,
        provider: Provider,
        model: &str,
        size: &str,
    ) -> Result<GeneratedImage, String> {
        let normalized = normalize_image(bytes, declared_mime)?;
        let digest = Sha256::digest(&normalized.bytes);
        let id = format!(
            "img-{}",
            digest[..8]
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>()
        );
        let dir = self.generated_dir();
        std::fs::create_dir_all(&dir)
            .map_err(|error| format!("Cannot create {}: {error}", dir.display()))?;
        let path = dir.join(format!("{id}.{}", normalized.extension));
        if !path.is_file() {
            let temporary = dir.join(format!(".{id}.{}.tmp", crate::bot::new_id()));
            std::fs::write(&temporary, &normalized.bytes)
                .map_err(|error| format!("Cannot write {}: {error}", temporary.display()))?;
            if std::fs::rename(&temporary, &path).is_err() && !path.is_file() {
                let _ = std::fs::remove_file(&temporary);
                return Err(format!(
                    "Cannot save generated image to {}.",
                    path.display()
                ));
            }
            let _ = std::fs::remove_file(&temporary);
        }
        let mut image = GeneratedImage {
            id,
            path: String::new(),
            url: String::new(),
            mime: normalized.mime.to_owned(),
            width: normalized.width,
            height: normalized.height,
            provider: provider.id().to_owned(),
            model: model.to_owned(),
            size: size.to_owned(),
        };
        image.set_file(&path);
        Ok(image)
    }
}

impl GeneratedImage {
    pub fn set_file(&mut self, path: &Path) {
        self.path = path.to_string_lossy().into_owned();
        self.url = url::Url::from_file_path(path)
            .map(|url| url.to_string())
            .unwrap_or_else(|_| self.path.clone());
    }
}

/// Whether `id` is one [`ImageService::store_generated`] gives out.
pub fn is_generated_id(id: &str) -> bool {
    id.strip_prefix("img-").is_some_and(|hash| {
        hash.len() == 16
            && hash
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    })
}

/// Where a generated image is on this computer. A turn on another machine
/// names its own copy, so the id decides; network paths are never followed.
pub fn local_file(image: &GeneratedImage) -> PathBuf {
    if let Some(path) = is_generated_id(&image.id)
        .then(global)
        .flatten()
        .and_then(|service| service.find_generated(&image.id))
    {
        return path;
    }
    if image.path.starts_with("\\\\") || image.path.starts_with("//") {
        return PathBuf::new();
    }
    PathBuf::from(&image.path)
}

/// Resolves a `vault:<entry>` reference by entry id first, then by unique
/// entry name, mirroring the engines' Vault references. The secret is only
/// ever held in memory as a zeroizing string.
fn resolve_vault_key(reference: &str) -> Result<Zeroizing<String>, String> {
    let entry = crate::engines::vault_reference(reference)?;
    let service = crate::vault::global().ok_or_else(|| {
        "The Vault is not initialized. Unlock it in Settings -> Vault before generating images."
            .to_string()
    })?;
    let secret = match service.peek(entry) {
        Ok(secret) => secret,
        Err(_) => {
            let found = service.list(Some(entry), None, None)?;
            let matches: Vec<_> = found.into_iter().filter(|row| row.name == entry).collect();
            match matches.as_slice() {
                [one] => service.peek(&one.id)?,
                [] => {
                    return Err(format!(
                        "Vault entry not found: {entry}. Add the API key in Settings -> Vault and reference it as vault:{entry} in Settings -> Images."
                    ));
                }
                _ => {
                    return Err(format!(
                        "More than one Vault entry is named {entry}; reference its id instead (vault:<id>)."
                    ));
                }
            }
        }
    };
    let trimmed = secret.trim();
    if trimmed.is_empty() {
        return Err(format!(
            "Vault entry {entry} is empty. Store the provider API key in Settings -> Vault."
        ));
    }
    Ok(Zeroizing::new(trimmed.to_owned()))
}

fn format_from_mime(mime: &str) -> Option<image::ImageFormat> {
    let mime = mime.trim().to_ascii_lowercase();
    match mime.as_str() {
        "image/png" => Some(image::ImageFormat::Png),
        "image/jpeg" | "image/jpg" => Some(image::ImageFormat::Jpeg),
        "image/webp" => Some(image::ImageFormat::WebP),
        "image/gif" => Some(image::ImageFormat::Gif),
        "image/bmp" => Some(image::ImageFormat::Bmp),
        "image/tiff" => Some(image::ImageFormat::Tiff),
        "image/x-icon" | "image/vnd.microsoft.icon" => Some(image::ImageFormat::Ico),
        _ => None,
    }
}

fn normalize_image(bytes: Vec<u8>, declared_mime: Option<&str>) -> Result<Normalized, String> {
    if bytes.is_empty() {
        return Err("The image is empty.".into());
    }
    if bytes.len() as u64 > MAX_IMAGE_BYTES {
        return Err(format!(
            "The image is larger than {} MiB.",
            MAX_IMAGE_BYTES / (1024 * 1024)
        ));
    }
    let guessed = image::guess_format(&bytes).ok();
    let format = guessed
        .or_else(|| declared_mime.and_then(format_from_mime))
        .ok_or_else(|| "The image data is not a supported PNG, JPEG or WebP image.".to_string())?;
    let (width, height) = image::ImageReader::with_format(Cursor::new(bytes.as_slice()), format)
        .into_dimensions()
        .map_err(|error| format!("The image header is invalid: {error}"))?;
    if width == 0
        || height == 0
        || width > MAX_DIMENSION
        || height > MAX_DIMENSION
        || u64::from(width) * u64::from(height) > MAX_PIXELS
    {
        return Err(format!(
            "The image dimensions ({width}x{height}) exceed the {MAX_DIMENSION}x{MAX_DIMENSION} limit."
        ));
    }
    match format {
        image::ImageFormat::Png => Ok(Normalized {
            bytes,
            mime: "image/png",
            extension: "png",
            width,
            height,
        }),
        image::ImageFormat::Jpeg => Ok(Normalized {
            bytes,
            mime: "image/jpeg",
            extension: "jpg",
            width,
            height,
        }),
        image::ImageFormat::WebP => Ok(Normalized {
            bytes,
            mime: "image/webp",
            extension: "webp",
            width,
            height,
        }),
        other => {
            // Other raster formats (for example a GIF frame or a BMP) are
            // converted to PNG so every stored image is PNG/JPEG/WebP.
            let image = image::load_from_memory_with_format(&bytes, other)
                .map_err(|error| format!("Cannot convert the image to PNG: {error}"))?;
            let (width, height) = (image.width(), image.height());
            let mut png = Vec::new();
            image
                .write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
                .map_err(|error| format!("Cannot encode the image as PNG: {error}"))?;
            if png.len() as u64 > MAX_IMAGE_BYTES {
                return Err("The converted image is larger than the size limit.".into());
            }
            Ok(Normalized {
                bytes: png,
                mime: "image/png",
                extension: "png",
                width,
                height,
            })
        }
    }
}

/// Normalizes an edit source to one of the provider-safe formats and returns
/// its bytes and MIME type.
pub fn prepare_source(
    bytes: Vec<u8>,
    declared_mime: Option<&str>,
) -> Result<super::providers::SourceImage, String> {
    let normalized = normalize_image(bytes, declared_mime)?;
    Ok(super::providers::SourceImage {
        bytes: normalized.bytes,
        mime: normalized.mime,
    })
}

/// Redacts any known API key from an error before it reaches the UI or log.
pub fn redact_error(error: &str, api_key: &str) -> String {
    redact_secret(error, api_key)
}
