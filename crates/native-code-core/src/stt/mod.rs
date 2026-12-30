//! On-device speech-to-text (TinyASR, Apache-2.0).
//!
//! - `catalog`: pinned Zipformer INT4 model packs and shared model files
//!   (Silero VAD, tinylid, tinypar) with sizes and SHA-256 digests.
//! - Model management: downloads into `<data>/stt/models`, verifies the
//!   compressed SHA-256, decompresses and verifies the uncompressed digest
//!   when pinned, works offline afterwards, deletes models.
//! - `audio`: 16 kHz mono resampling, WAV decoding and microphone capture via
//!   cpal (WASAPI / CoreAudio / ALSA).
//! - Recognition: streaming `Session` for live dictation with tinylid
//!   language detection and Silero VAD end-of-turn, plus whole-file
//!   `Transcription` for WAV fixtures and tests.
//!
//! No GPUI or UI dependencies; `start_dictation` spawns its own worker thread
//! and reports through an `async_channel`.
pub mod audio;
pub mod catalog;

use catalog::{PackDef, SharedDef};
use flate2::read::GzDecoder;
use sha2::{Digest, Sha256};
use std::fmt;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub use audio::{decode_wav, load_wav_16k, resample_to_16k, Resampler};
pub use catalog::{language_name, PackDef as SpeechPack, DEFAULT_PACK, PACKS};

const MAX_MODEL_BYTES: u64 = 128 * 1024 * 1024;
const DOWNLOAD_ATTEMPTS: u32 = 3;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SttError {
    PermissionDenied,
    NoDevice,
    Capture(String),
    MissingModels(Vec<String>),
    UnsupportedLanguage(String),
    Download(String),
    Checksum {
        file: String,
        expected: String,
        actual: String,
    },
    ModelLoad(String),
    Audio(String),
    Io(String),
    Cancelled,
}

impl SttError {
    /// User-facing text for the composer status line.
    pub fn user_message(&self) -> String {
        self.to_string()
    }
}

impl fmt::Display for SttError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SttError::PermissionDenied => {
                if cfg!(target_os = "macos") {
                    write!(f, "Microphone access is blocked. Open System Settings → Privacy & Security → Microphone, allow Native Code, and try again.")
                } else if cfg!(target_os = "windows") {
                    write!(f, "Microphone access is blocked. Open Settings → Privacy & security → Microphone, allow desktop apps, and try again.")
                } else {
                    write!(f, "Microphone access is blocked. Check your desktop's privacy settings and audio permissions.")
                }
            }
            SttError::NoDevice => write!(
                f,
                "No microphone was found. Connect an input device and check your sound settings."
            ),
            SttError::Capture(msg) => write!(f, "{msg}"),
            SttError::MissingModels(names) => write!(
                f,
                "Speech models are not downloaded ({}). Download them in Settings → Voice.",
                names.join(", ")
            ),
            SttError::UnsupportedLanguage(lang) => {
                write!(f, "This speech model does not include the language “{lang}”.")
            }
            SttError::Download(msg) => write!(f, "Could not download the speech model: {msg}"),
            SttError::Checksum {
                file,
                expected,
                actual,
            } => write!(
                f,
                "Downloaded {file} failed verification (SHA-256 expected {expected}, got {actual}). Try again."
            ),
            SttError::ModelLoad(msg) => write!(f, "Could not load the speech model: {msg}"),
            SttError::Audio(msg) => write!(f, "Could not read the audio file: {msg}"),
            SttError::Io(msg) => write!(f, "Speech model file error: {msg}"),
            SttError::Cancelled => write!(f, "Cancelled"),
        }
    }
}

impl std::error::Error for SttError {}

/// Files live in `<data>/stt/models`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SttPaths {
    pub root: PathBuf,
}

impl SttPaths {
    pub fn new(data_dir: impl AsRef<Path>) -> Self {
        Self {
            root: data_dir.as_ref().join("stt"),
        }
    }
    pub fn models_dir(&self) -> PathBuf {
        self.root.join("models")
    }
    pub fn pack_path(&self, pack: &PackDef) -> PathBuf {
        self.models_dir().join(pack.file())
    }
    pub fn shared_path(&self, shared: &SharedDef) -> PathBuf {
        self.models_dir().join(shared.file)
    }
    pub fn shared_file_path(&self, file: &str) -> PathBuf {
        self.models_dir().join(file)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DownloadProgress {
    /// Component id (`en-es-it-pt`, `silero`, ...).
    pub component: &'static str,
    pub label: String,
    pub file: String,
    pub downloaded: u64,
    pub total: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SharedStatus {
    pub id: &'static str,
    pub file: &'static str,
    pub label: &'static str,
    pub description: &'static str,
    pub required: bool,
    pub installed: bool,
    pub bytes: u64,
    pub download_size: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackStatus {
    pub id: &'static str,
    pub label: &'static str,
    pub languages: &'static [&'static str],
    pub default: bool,
    pub installed: bool,
    pub bytes: u64,
    pub download_size: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SttStatus {
    pub total_bytes: u64,
    pub shared: Vec<SharedStatus>,
    pub packs: Vec<PackStatus>,
}

impl SttStatus {
    pub fn pack(&self, id: &str) -> Option<&PackStatus> {
        self.packs.iter().find(|p| p.id == id)
    }
    pub fn pack_installed(&self, id: &str) -> bool {
        self.pack(id).is_some_and(|p| p.installed)
    }
    pub fn all_shared_installed(&self) -> bool {
        self.shared
            .iter()
            .filter(|s| s.required)
            .all(|s| s.installed)
    }
    pub fn ready(&self, pack_id: &str) -> bool {
        self.pack_installed(pack_id) && self.all_shared_installed()
    }
    pub fn installed_pack_ids(&self) -> Vec<&'static str> {
        self.packs
            .iter()
            .filter(|p| p.installed)
            .map(|p| p.id)
            .collect()
    }
}

fn file_len(path: &Path) -> u64 {
    fs::metadata(path).map(|m| m.len()).unwrap_or(0)
}

pub fn status(paths: &SttPaths) -> SttStatus {
    let mut total = 0u64;
    let shared = catalog::SHARED
        .iter()
        .map(|s| {
            let path = paths.shared_path(s);
            let bytes = if path.is_file() { file_len(&path) } else { 0 };
            total += bytes;
            SharedStatus {
                id: s.id,
                file: s.file,
                label: s.label,
                description: s.description,
                required: s.required,
                installed: bytes > 0,
                bytes,
                download_size: s.gz_size,
            }
        })
        .collect();
    let packs = catalog::PACKS
        .iter()
        .map(|p| {
            let path = paths.pack_path(p);
            let bytes = if path.is_file() { file_len(&path) } else { 0 };
            total += bytes;
            PackStatus {
                id: p.id,
                label: p.label,
                languages: p.languages,
                default: p.id == catalog::DEFAULT_PACK,
                installed: bytes > 0,
                bytes,
                download_size: p.gz_size,
            }
        })
        .collect();
    SttStatus {
        total_bytes: total,
        shared,
        packs,
    }
}

fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(DIGITS[(b >> 4) as usize] as char);
        out.push(DIGITS[(b & 0x0f) as usize] as char);
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn try_install_from_url(
    paths: &SttPaths,
    component: &'static str,
    label: &str,
    file_name: &str,
    url: &str,
    gz_sha256: &str,
    plain_sha256: Option<&str>,
    expected_gz_size: Option<u64>,
    progress: &mut dyn FnMut(DownloadProgress),
    cancel: &AtomicBool,
) -> Result<(), SttError> {
    if cancel.load(Ordering::Relaxed) {
        return Err(SttError::Cancelled);
    }
    let dir = paths.models_dir();
    fs::create_dir_all(&dir).map_err(|e| SttError::Io(e.to_string()))?;
    let final_path = dir.join(file_name);
    let tag = format!(
        "{}.{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    );
    let gz_tmp = dir.join(format!(".{file_name}.{tag}.gz.part"));
    let plain_tmp = dir.join(format!(".{file_name}.{tag}.plain.part"));
    let cleanup = || {
        let _ = fs::remove_file(&gz_tmp);
        let _ = fs::remove_file(&plain_tmp);
    };

    let response = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(15))
        .timeout_read(Duration::from_secs(60))
        .build()
        .get(url)
        .set("User-Agent", "NativeCode-STT")
        .set("Accept-Encoding", "identity")
        .call()
        .map_err(|e| {
            cleanup();
            SttError::Download(format!("{file_name}: {e}"))
        })?;
    let content_length = response
        .header("Content-Length")
        .and_then(|v| v.parse::<u64>().ok());
    if let (Some(actual), Some(expected)) = (content_length, expected_gz_size) {
        if actual != expected {
            cleanup();
            return Err(SttError::Download(format!(
                "{file_name}: unexpected size ({actual} bytes, expected {expected})"
            )));
        }
    }
    let total = content_length.or(expected_gz_size).unwrap_or(0);
    let mut reader = response.into_reader();
    let mut file = File::create(&gz_tmp).map_err(|e| {
        cleanup();
        SttError::Io(e.to_string())
    })?;
    let mut hasher = Sha256::new();
    let mut downloaded = 0u64;
    let mut buf = [0u8; 64 * 1024];
    progress(DownloadProgress {
        component,
        label: label.into(),
        file: file_name.into(),
        downloaded: 0,
        total,
    });
    loop {
        if cancel.load(Ordering::Relaxed) {
            cleanup();
            return Err(SttError::Cancelled);
        }
        let n = match reader.read(&mut buf) {
            Ok(n) => n,
            Err(e) => {
                cleanup();
                return Err(SttError::Download(format!("{file_name}: {e}")));
            }
        };
        if n == 0 {
            break;
        }
        downloaded += n as u64;
        if downloaded > MAX_MODEL_BYTES {
            cleanup();
            return Err(SttError::Download(format!(
                "{file_name}: download exceeds the size limit"
            )));
        }
        hasher.update(&buf[..n]);
        file.write_all(&buf[..n]).map_err(|e| {
            cleanup();
            SttError::Io(e.to_string())
        })?;
        progress(DownloadProgress {
            component,
            label: label.into(),
            file: file_name.into(),
            downloaded,
            total: total.max(downloaded),
        });
    }
    file.sync_all().map_err(|e| {
        cleanup();
        SttError::Io(e.to_string())
    })?;
    drop(file);
    if let Some(expected) = expected_gz_size {
        if downloaded != expected {
            cleanup();
            return Err(SttError::Download(format!(
                "{file_name}: downloaded {downloaded} bytes, expected {expected}"
            )));
        }
    }
    let actual = hex(&hasher.finalize());
    if !actual.eq_ignore_ascii_case(gz_sha256) {
        cleanup();
        return Err(SttError::Checksum {
            file: file_name.into(),
            expected: gz_sha256.into(),
            actual,
        });
    }
    if cancel.load(Ordering::Relaxed) {
        cleanup();
        return Err(SttError::Cancelled);
    }

    // Decompress with a streaming gzip reader and hash the plain bytes.
    let gz = File::open(&gz_tmp).map_err(|e| SttError::Io(e.to_string()))?;
    let mut decoder = GzDecoder::new(gz);
    let mut out = File::create(&plain_tmp).map_err(|e| {
        cleanup();
        SttError::Io(e.to_string())
    })?;
    let mut plain_hasher = Sha256::new();
    let mut plain_total = 0u64;
    loop {
        let n = match decoder.read(&mut buf) {
            Ok(n) => n,
            Err(e) => {
                cleanup();
                return Err(SttError::Download(format!(
                    "{file_name}: invalid gzip data: {e}"
                )));
            }
        };
        if n == 0 {
            break;
        }
        plain_total += n as u64;
        if plain_total > MAX_MODEL_BYTES {
            cleanup();
            return Err(SttError::Download(format!(
                "{file_name}: unpacked file exceeds the size limit"
            )));
        }
        plain_hasher.update(&buf[..n]);
        out.write_all(&buf[..n]).map_err(|e| {
            cleanup();
            SttError::Io(e.to_string())
        })?;
    }
    out.sync_all().map_err(|e| {
        cleanup();
        SttError::Io(e.to_string())
    })?;
    drop(out);
    if let Some(expected) = plain_sha256 {
        let actual = hex(&plain_hasher.finalize());
        if !actual.eq_ignore_ascii_case(expected) {
            cleanup();
            return Err(SttError::Checksum {
                file: file_name.into(),
                expected: expected.into(),
                actual,
            });
        }
    }
    let _ = fs::remove_file(&gz_tmp);
    if final_path.exists() {
        fs::remove_file(&final_path).map_err(|e| {
            cleanup();
            SttError::Io(e.to_string())
        })?;
    }
    fs::rename(&plain_tmp, &final_path).map_err(|e| {
        cleanup();
        SttError::Io(e.to_string())
    })?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn install_from_url(
    paths: &SttPaths,
    component: &'static str,
    label: &str,
    file_name: &str,
    url: &str,
    gz_sha256: &str,
    plain_sha256: Option<&str>,
    expected_gz_size: Option<u64>,
    progress: &mut dyn FnMut(DownloadProgress),
    cancel: &AtomicBool,
) -> Result<(), SttError> {
    let mut last_error: Option<SttError> = None;
    for attempt in 0..DOWNLOAD_ATTEMPTS {
        if cancel.load(Ordering::Relaxed) {
            return Err(SttError::Cancelled);
        }
        match try_install_from_url(
            paths,
            component,
            label,
            file_name,
            url,
            gz_sha256,
            plain_sha256,
            expected_gz_size,
            progress,
            cancel,
        ) {
            Ok(()) => return Ok(()),
            // A digest mismatch is not a transient network error; refuse the
            // bytes rather than hammering the mirror.
            Err(e @ SttError::Checksum { .. }) => return Err(e),
            Err(SttError::Cancelled) => return Err(SttError::Cancelled),
            Err(e) => {
                last_error = Some(e);
                if attempt + 1 < DOWNLOAD_ATTEMPTS {
                    std::thread::sleep(Duration::from_millis(200 * (attempt as u64 + 1)));
                }
            }
        }
    }
    Err(last_error.unwrap_or_else(|| SttError::Download("download failed".into())))
}

#[allow(clippy::too_many_arguments)]
fn download_def(
    paths: &SttPaths,
    def_id: &'static str,
    label: &str,
    file_name: &str,
    url: &str,
    gz_sha256: &str,
    plain_sha256: Option<&str>,
    expected_gz_size: u64,
    progress: &mut dyn FnMut(DownloadProgress),
    cancel: &AtomicBool,
) -> Result<(), SttError> {
    install_from_url(
        paths,
        def_id,
        label,
        file_name,
        url,
        gz_sha256,
        plain_sha256,
        Some(expected_gz_size),
        progress,
        cancel,
    )
}

/// Download one shared model (`silero`, `tinylid`, `tinypar`) into the store.
pub fn download_shared(
    paths: &SttPaths,
    id: &str,
    progress: &mut dyn FnMut(DownloadProgress),
    cancel: &AtomicBool,
) -> Result<(), SttError> {
    let shared = catalog::shared(id)
        .ok_or_else(|| SttError::Download(format!("unknown speech component: {id}")))?;
    download_def(
        paths,
        shared.id,
        shared.label,
        shared.file,
        &shared.url(),
        shared.gz_sha256,
        shared.plain_sha256,
        shared.gz_size,
        progress,
        cancel,
    )
}

/// Download one language pack into the store.
pub fn download_pack(
    paths: &SttPaths,
    id: &str,
    progress: &mut dyn FnMut(DownloadProgress),
    cancel: &AtomicBool,
) -> Result<(), SttError> {
    let pack = catalog::pack(id)
        .ok_or_else(|| SttError::Download(format!("unknown speech pack: {id}")))?;
    let url = pack.url();
    let file = pack.file();
    download_def(
        paths,
        pack.id,
        pack.label,
        &file,
        &url,
        pack.gz_sha256,
        pack.plain_sha256,
        pack.gz_size,
        progress,
        cancel,
    )
}

/// Download everything needed to dictate with `pack_id`: missing shared
/// models (VAD, language detection, paragraphing) and the pack itself.
pub fn ensure_pack_ready(
    paths: &SttPaths,
    pack_id: &str,
    progress: &mut dyn FnMut(DownloadProgress),
    cancel: &AtomicBool,
) -> Result<(), SttError> {
    let pack = catalog::pack(pack_id)
        .ok_or_else(|| SttError::Download(format!("unknown speech pack: {pack_id}")))?;
    for shared in catalog::SHARED {
        if !paths.shared_path(shared).is_file() {
            download_shared(paths, shared.id, progress, cancel)?;
        }
    }
    if !paths.pack_path(pack).is_file() {
        download_pack(paths, pack.id, progress, cancel)?;
    }
    Ok(())
}

/// Files missing for dictation with this pack (required ones only).
pub fn missing_models(paths: &SttPaths, pack_id: &str) -> Vec<String> {
    let mut missing = Vec::new();
    if let Some(pack) = catalog::pack(pack_id) {
        if !paths.pack_path(pack).is_file() {
            missing.push(format!("{} speech pack", pack.label));
        }
    } else {
        missing.push(format!("unknown speech pack {pack_id}"));
    }
    for shared in catalog::SHARED.iter().filter(|s| s.required) {
        if !paths.shared_path(shared).is_file() {
            missing.push(shared.label.to_lowercase());
        }
    }
    missing
}

pub fn delete_pack(paths: &SttPaths, id: &str) -> Result<(), SttError> {
    let Some(pack) = catalog::pack(id) else {
        return Ok(());
    };
    let path = paths.pack_path(pack);
    if path.is_file() {
        fs::remove_file(&path).map_err(|e| SttError::Io(e.to_string()))?;
    }
    Ok(())
}

pub fn delete_shared(paths: &SttPaths, id: &str) -> Result<(), SttError> {
    let Some(shared) = catalog::shared(id) else {
        return Ok(());
    };
    let path = paths.shared_path(shared);
    if path.is_file() {
        fs::remove_file(&path).map_err(|e| SttError::Io(e.to_string()))?;
    }
    Ok(())
}

/// Remove every downloaded speech model (packs and shared files).
pub fn delete_all(paths: &SttPaths) -> Result<(), SttError> {
    let dir = paths.models_dir();
    if dir.exists() {
        fs::remove_dir_all(&dir).map_err(|e| SttError::Io(e.to_string()))?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Language matching
// ---------------------------------------------------------------------------

fn base_code(code: &str) -> &str {
    code.split(['-', '_']).next().unwrap_or(code)
}

/// Resolve a user/lid language code to the model file's exact code.
pub fn resolve_language(langs: &[String], requested: &str) -> Option<String> {
    let requested = requested.trim();
    if requested.is_empty() || requested.eq_ignore_ascii_case("auto") {
        return None;
    }
    if let Some(exact) = langs.iter().find(|l| l.eq_ignore_ascii_case(requested)) {
        return Some(exact.clone());
    }
    langs
        .iter()
        .find(|l| base_code(l).eq_ignore_ascii_case(base_code(requested)))
        .cloned()
}

fn fallback_language(langs: &[String], preferred: Option<&str>) -> String {
    if let Some(pref) = preferred {
        if let Some(found) = resolve_language(langs, pref) {
            return found;
        }
    }
    if let Some(en) = resolve_language(langs, "en") {
        return en;
    }
    langs.first().cloned().unwrap_or_else(|| "en".to_string())
}

fn detect_language(
    lid: &tinyasr::lid::Model,
    samples: &[f32],
    langs: &[String],
) -> Option<(String, f32)> {
    let speech = lid.speech(samples)?;
    if speech.len() < 4_000 {
        return None;
    }
    let probs = lid.predict_parallel(&speech, tinyasr::lid::Mode::Fast);
    let allowed: Vec<&str> = langs.iter().map(String::as_str).collect();
    let restricted = lid.restrict(&probs, &allowed);
    let mut best: Option<(String, f32)> = None;
    for (i, name) in lid.languages().iter().enumerate() {
        let Some(&p) = restricted.get(i) else {
            continue;
        };
        if let Some(code) = resolve_language(langs, name) {
            if best.as_ref().is_none_or(|(_, top)| p > *top) {
                best = Some((code, p));
            }
        }
    }
    best
}

struct LoadedModels {
    models: tinyasr::Models,
    langs: Vec<String>,
    vad: Vec<u8>,
}

fn load_models(paths: &SttPaths, pack_id: &str, threads: usize) -> Result<LoadedModels, SttError> {
    let pack = catalog::pack(pack_id)
        .ok_or_else(|| SttError::MissingModels(vec![format!("unknown pack {pack_id}")]))?;
    let pack_path = paths.pack_path(pack);
    let vad_def = catalog::shared("silero").expect("silero definition");
    let vad_path = paths.shared_path(vad_def);
    let mut missing = Vec::new();
    if !pack_path.is_file() {
        missing.push(format!("{} speech pack", pack.label));
    }
    if !vad_path.is_file() {
        missing.push(vad_def.label.to_lowercase());
    }
    if !missing.is_empty() {
        return Err(SttError::MissingModels(missing));
    }
    let asr = fs::read(&pack_path).map_err(|e| SttError::Io(e.to_string()))?;
    let vad = fs::read(&vad_path).map_err(|e| SttError::Io(e.to_string()))?;
    let mut models = tinyasr::Models::load(tinyasr::Files {
        asr: &asr,
        vad: &vad,
    })
    .map_err(|e| SttError::ModelLoad(format!("{}: {e}", pack.file())))?;
    drop(asr);
    if let Some(para_def) = catalog::shared("tinypar") {
        let para_path = paths.shared_path(para_def);
        if para_path.is_file() {
            let bytes = fs::read(&para_path).map_err(|e| SttError::Io(e.to_string()))?;
            models
                .set_para(Some(&bytes))
                .map_err(|e| SttError::ModelLoad(format!("tinypar: {e}")))?;
        }
    }
    models.set_threads(threads.max(1));
    let langs = models.langs().into_iter().map(str::to_string).collect();
    Ok(LoadedModels { models, langs, vad })
}

fn load_lid(
    paths: &SttPaths,
    threads: usize,
    vad: &[u8],
) -> Result<Option<tinyasr::lid::Model>, SttError> {
    let path = paths.shared_file_path(catalog::TINYLID);
    if !path.is_file() {
        return Ok(None);
    }
    let bytes = fs::read(&path).map_err(|e| SttError::Io(e.to_string()))?;
    let mut model = tinyasr::lid::Model::from_bytes(&bytes)
        .map_err(|e| SttError::ModelLoad(format!("tinylid: {e}")))?;
    model
        .set_vad(vad)
        .map_err(|e| SttError::ModelLoad(format!("tinylid VAD: {e}")))?;
    model.set_threads(threads.max(1));
    Ok(Some(model))
}

pub fn default_threads() -> usize {
    std::thread::available_parallelism()
        .map(|n| n.get().min(4))
        .unwrap_or(1)
        .max(1)
}

/// Join recognized words respecting TinyASR's `join` flag (no space before
/// punctuation/Chinese characters/Khmer syllables) and paragraph newlines.
pub fn words_text(words: &[tinyasr::Word]) -> String {
    let mut out = String::new();
    let mut first = true;
    for word in words {
        let text = word.text.as_str();
        if text.is_empty() {
            continue;
        }
        if text.starts_with('\n') {
            out.push_str(text);
            first = false;
            continue;
        }
        if !first && !word.join && !out.ends_with('\n') {
            out.push(' ');
        }
        out.push_str(text);
        first = false;
    }
    out.trim().to_string()
}

fn transcribe_with_models(
    models: &tinyasr::Models,
    samples: &[f32],
    lang: &str,
) -> (String, String) {
    let mut transcription =
        tinyasr::Transcription::new(models, samples, &[lang], tinyasr::DEFAULT_BEAM);
    let mut words = Vec::new();
    for piece in &mut transcription {
        words.extend(piece);
    }
    let actual = transcription.lang().to_string();
    (words_text(&words), actual)
}

#[derive(Clone, Debug, PartialEq)]
pub struct TranscriptionResult {
    pub text: String,
    pub language: String,
    pub duration_s: f32,
    pub elapsed_ms: u64,
}

/// Transcribe 16 kHz mono samples (whole-file full-context pass).
pub fn transcribe_audio(
    paths: &SttPaths,
    pack_id: &str,
    language: Option<&str>,
    preferred_language: Option<&str>,
    threads: usize,
    samples: &[f32],
) -> Result<TranscriptionResult, SttError> {
    let started = Instant::now();
    let loaded = load_models(paths, pack_id, threads.max(1))?;
    let langs = &loaded.langs;
    let requested = language.filter(|l| {
        let l = l.trim();
        !l.is_empty() && !l.eq_ignore_ascii_case("auto")
    });
    let lang = if let Some(req) = requested {
        resolve_language(langs, req).ok_or_else(|| SttError::UnsupportedLanguage(req.into()))?
    } else {
        let lid = load_lid(paths, threads.max(1), &loaded.vad)?;
        let detected = lid
            .as_ref()
            .and_then(|lid| detect_language(lid, samples, langs))
            .map(|(l, _)| l);
        detected.unwrap_or_else(|| fallback_language(langs, preferred_language))
    };
    let (text, actual) = transcribe_with_models(&loaded.models, samples, &lang);
    Ok(TranscriptionResult {
        text,
        language: actual,
        duration_s: samples.len() as f32 / audio::SAMPLE_RATE as f32,
        elapsed_ms: started.elapsed().as_millis() as u64,
    })
}

/// Decode a WAV file, resample to 16 kHz mono and transcribe it.
pub fn transcribe_wav(
    paths: &SttPaths,
    pack_id: &str,
    language: Option<&str>,
    preferred_language: Option<&str>,
    threads: usize,
    wav: &Path,
) -> Result<TranscriptionResult, SttError> {
    let bytes = fs::read(wav).map_err(|e| SttError::Io(e.to_string()))?;
    let clip = decode_wav(&bytes).map_err(SttError::Audio)?;
    let samples = resample_to_16k(&clip.samples, clip.sample_rate);
    transcribe_audio(
        paths,
        pack_id,
        language,
        preferred_language,
        threads,
        &samples,
    )
}

// ---------------------------------------------------------------------------
// Live dictation
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub struct DictationConfig {
    pub paths: SttPaths,
    /// Speech pack id (`en-es-it-pt`).
    pub pack: String,
    /// `None` or `Some("auto")` detects the language with tinylid; otherwise
    /// the exact/base language code to recognize.
    pub language: Option<String>,
    /// Fallback language when detection is unavailable or finds no speech.
    pub preferred_language: Option<String>,
    pub threads: usize,
    /// Stop automatically when TinyASR's end-of-turn head reports the speaker
    /// finished (Silero VAD pauses).
    pub auto_stop: bool,
    pub max_seconds: f32,
}

impl DictationConfig {
    pub fn new(paths: SttPaths) -> Self {
        Self {
            paths,
            pack: DEFAULT_PACK.into(),
            language: None,
            preferred_language: Some("en".into()),
            threads: default_threads(),
            auto_stop: true,
            max_seconds: 120.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DictationPhase {
    Starting,
    Listening,
    Transcribing,
}

#[derive(Clone, Debug)]
pub enum DictationEvent {
    Phase(DictationPhase),
    Partial(String),
    Final { text: String, language: String },
    Error(SttError),
}

#[derive(Default)]
pub struct DictationControl {
    stop: AtomicBool,
    cancel: AtomicBool,
}

impl DictationControl {
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
    pub fn is_stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }
    pub fn is_cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }
}

pub struct DictationHandle {
    pub events: async_channel::Receiver<DictationEvent>,
    pub control: Arc<DictationControl>,
}

impl DictationHandle {
    pub fn stop(&self) {
        self.control.stop();
    }
    pub fn cancel(&self) {
        self.control.cancel();
    }
}

/// Start live dictation on a worker thread. Fails synchronously when the
/// required model files are missing so the UI can download them first.
pub fn start_dictation(config: DictationConfig) -> Result<DictationHandle, SttError> {
    let missing = missing_models(&config.paths, &config.pack);
    if !missing.is_empty() {
        return Err(SttError::MissingModels(missing));
    }
    let (tx, rx) = async_channel::unbounded();
    let control = Arc::new(DictationControl::default());
    let worker_control = control.clone();
    std::thread::Builder::new()
        .name("native-code-dictation".into())
        .spawn(move || dictation_worker(config, tx, worker_control))
        .map_err(|e| SttError::Capture(format!("Could not start dictation: {e}")))?;
    Ok(DictationHandle {
        events: rx,
        control,
    })
}

fn apply_events(
    events: Vec<tinyasr::Event>,
    committed: &mut Vec<tinyasr::Word>,
    partial: &mut Vec<tinyasr::Word>,
) -> (bool, Option<String>) {
    let mut end_of_turn = false;
    let mut switched = None;
    for event in events {
        match event {
            tinyasr::Event::Commit(words) => {
                committed.extend(words);
                partial.clear();
            }
            tinyasr::Event::Replace(words) => {
                *committed = words;
                partial.clear();
            }
            tinyasr::Event::Partial { open, tail } => {
                partial.clear();
                partial.extend(open);
                partial.extend(tail);
            }
            tinyasr::Event::Language(lang) => switched = Some(lang),
            tinyasr::Event::Eou { p, .. } => {
                if p >= 0.55 {
                    end_of_turn = true;
                }
            }
        }
    }
    (end_of_turn, switched)
}

fn live_display_text(committed: &[tinyasr::Word], partial: &[tinyasr::Word]) -> String {
    if partial.is_empty() {
        words_text(committed)
    } else {
        let mut all = committed.to_vec();
        all.extend_from_slice(partial);
        words_text(&all)
    }
}

fn push_chunk(
    session: &mut tinyasr::Session,
    chunk: &[f32],
    committed: &mut Vec<tinyasr::Word>,
    partial: &mut Vec<tinyasr::Word>,
    last_partial: &mut String,
    tx: &async_channel::Sender<DictationEvent>,
) -> bool {
    let events = session.push(chunk);
    let (eou, _switched) = apply_events(events, committed, partial);
    let text = live_display_text(committed, partial);
    if text != *last_partial {
        *last_partial = text.clone();
        let _ = tx.try_send(DictationEvent::Partial(text));
    }
    eou && (!committed.is_empty() || !partial.is_empty())
}

fn dictation_worker(
    config: DictationConfig,
    tx: async_channel::Sender<DictationEvent>,
    control: Arc<DictationControl>,
) {
    let _ = tx.try_send(DictationEvent::Phase(DictationPhase::Starting));
    let capture = match audio::open_capture() {
        Ok(capture) => capture,
        Err(error) => {
            let _ = tx.try_send(DictationEvent::Error(error));
            return;
        }
    };
    let _ = tx.try_send(DictationEvent::Phase(DictationPhase::Listening));

    let threads = config.threads.max(1);
    let loaded = match load_models(&config.paths, &config.pack, threads) {
        Ok(loaded) => loaded,
        Err(error) => {
            let _ = tx.try_send(DictationEvent::Error(error));
            return;
        }
    };
    let auto = config
        .language
        .as_deref()
        .is_none_or(|l| l.trim().is_empty() || l.eq_ignore_ascii_case("auto"));
    let lid = if auto {
        match load_lid(&config.paths, threads, &loaded.vad) {
            Ok(lid) => lid,
            Err(error) => {
                let _ = tx.try_send(DictationEvent::Error(error));
                return;
            }
        }
    } else {
        None
    };
    let explicit = if auto {
        None
    } else {
        let requested = config.language.as_deref().unwrap_or_default();
        match resolve_language(&loaded.langs, requested) {
            Some(lang) => Some(lang),
            None => {
                let _ = tx.try_send(DictationEvent::Error(SttError::UnsupportedLanguage(
                    requested.into(),
                )));
                return;
            }
        }
    };

    let mut resampler = audio::Resampler::new(capture.sample_rate, audio::SAMPLE_RATE);
    let mut buffer: Vec<f32> = Vec::new();
    let mut committed: Vec<tinyasr::Word> = Vec::new();
    let mut partial: Vec<tinyasr::Word> = Vec::new();
    let mut last_partial = String::new();
    let mut next_detect = 1.0f32 * audio::SAMPLE_RATE as f32;
    let mut last_sound = Instant::now();
    let started = Instant::now();

    let mut session = explicit.as_deref().map(|lang| {
        let options = tinyasr::Options {
            start_lang: lang.to_string(),
            ..Default::default()
        };
        tinyasr::Session::new(&loaded.models, &[lang], options)
    });

    loop {
        if control.is_cancelled() || tx.is_closed() {
            return;
        }
        if control.is_stopped() || started.elapsed().as_secs_f32() >= config.max_seconds {
            break;
        }
        let event = match capture.events.recv_blocking() {
            Ok(event) => event,
            Err(_) => {
                break;
            }
        };
        let raw = match event {
            audio::CaptureEvent::Samples(samples) => samples,
            audio::CaptureEvent::Error(error) => {
                if !control.is_cancelled() {
                    let _ = tx.try_send(DictationEvent::Error(error));
                }
                return;
            }
        };
        let mut resampled = Vec::new();
        resampler.push(&raw, &mut resampled);
        if resampled.is_empty() {
            continue;
        }
        if resampled.iter().any(|s| s.abs() > 0.02) {
            last_sound = Instant::now();
        }

        if let Some(active) = session.as_mut() {
            let auto_end = push_chunk(
                active,
                &resampled,
                &mut committed,
                &mut partial,
                &mut last_partial,
                &tx,
            );
            if auto_end && config.auto_stop {
                break;
            }
            continue;
        }

        // Auto language: collect audio until tinylid can pick a language.
        buffer.extend_from_slice(&resampled);
        let elapsed_audio = buffer.len() as f32;
        if elapsed_audio >= next_detect {
            next_detect += 0.75 * audio::SAMPLE_RATE as f32;
            if let Some(model) = lid.as_ref() {
                if let Some((lang, confidence)) = detect_language(model, &buffer, &loaded.langs) {
                    if confidence >= 0.4 {
                        let options = tinyasr::Options {
                            start_lang: lang.clone(),
                            ..Default::default()
                        };
                        let mut started_session =
                            tinyasr::Session::new(&loaded.models, &[lang.as_str()], options);
                        let auto_end = push_chunk(
                            &mut started_session,
                            &buffer,
                            &mut committed,
                            &mut partial,
                            &mut last_partial,
                            &tx,
                        );
                        session = Some(started_session);
                        buffer.clear();
                        if auto_end && config.auto_stop {
                            break;
                        }
                        continue;
                    }
                }
            }
        }
        // No speech at all for a while: finish empty instead of recording forever.
        if started.elapsed().as_secs_f32() >= 2.5 && last_sound.elapsed().as_secs_f32() >= 2.5
            || buffer.len() as f32 >= 25.0 * audio::SAMPLE_RATE as f32
        {
            break;
        }
    }

    if control.is_cancelled() {
        return;
    }
    let _ = tx.try_send(DictationEvent::Phase(DictationPhase::Transcribing));

    if let Some(mut active) = session.take() {
        let events = active.finish();
        let _ = apply_events(events, &mut committed, &mut partial);
        let text = words_text(&committed);
        let language = active.lang().to_string();
        let _ = tx.try_send(DictationEvent::Final { text, language });
        return;
    }

    // Auto mode stopped before a language was locked in: detect on the whole
    // clip, then run the full-context pass.
    let detected = lid
        .as_ref()
        .and_then(|model| detect_language(model, &buffer, &loaded.langs))
        .map(|(lang, _)| lang);
    let lang = detected
        .unwrap_or_else(|| fallback_language(&loaded.langs, config.preferred_language.as_deref()));
    if control.is_cancelled() {
        return;
    }
    let (text, actual) = transcribe_with_models(&loaded.models, &buffer, &lang);
    let _ = tx.try_send(DictationEvent::Final {
        text,
        language: actual,
    });
}

#[cfg(test)]
mod tests;
