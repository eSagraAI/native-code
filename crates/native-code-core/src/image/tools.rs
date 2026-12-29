//! Tool execution for `generate_image` and `edit_image`: argument validation,
//! per-turn budgets, edit-source resolution, provider calls and compact
//! references for the agent.
use super::{
    providers::{self, ProviderRequest, SourceImage},
    service::{ImageService, ImageToolOutput, MAX_IMAGE_BYTES},
    tool_spec::TOOL_NAMES,
};
use crate::store::Store;
use base64::Engine;
use serde_json::{json, Value};
use std::{
    io::Read,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    },
};
use zeroize::Zeroizing;

const MAX_PROMPT_BYTES: usize = 8000;
const MIN_SIDE: u32 = 64;
const MAX_SIDE: u32 = 4096;

/// Per-turn image counter shared by the image bridge's tool handler. The
/// budget resets when the turn's bridge drops.
#[derive(Debug, Default)]
pub struct TurnMeter {
    used: AtomicUsize,
}

impl TurnMeter {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn used(&self) -> usize {
        self.used.load(Ordering::Relaxed)
    }

    pub fn record(&self, count: usize) -> usize {
        self.used.fetch_add(count, Ordering::Relaxed) + count
    }
}

/// Ambient turn context for tool execution: workspace root for relative edit
/// paths and the store used to resolve image artifacts.
#[derive(Clone, Default)]
pub struct ToolContext {
    pub cwd: PathBuf,
    pub store: Option<Arc<Mutex<Store>>>,
    pub files: Files,
}

/// Whose file system an `image` path names.
#[derive(Clone, Default)]
pub enum Files {
    #[default]
    Here,
    /// Another computer's: a path never opens a file on this one. Holds the
    /// source image when that computer sent it.
    Elsewhere(Option<Arc<Vec<u8>>>),
}

impl ToolContext {
    pub fn new(cwd: PathBuf) -> Self {
        Self {
            cwd,
            ..Default::default()
        }
    }
}

pub fn execute_tool(
    tool: &str,
    arguments: &Value,
    service: &ImageService,
    context: &ToolContext,
    meter: &TurnMeter,
) -> Result<String, String> {
    if !TOOL_NAMES.contains(&tool) {
        return Err(format!("Unknown image tool {tool:?}. Call image_docs."));
    }
    let arguments = if arguments.is_null() {
        json!({})
    } else if arguments.is_object() {
        arguments.clone()
    } else {
        return Err("Image tool arguments must be a JSON object.".into());
    };
    match tool {
        "image_docs" => Ok(super::tool_spec::documentation_text()),
        "generate_image" => generate(&arguments, service, meter),
        "edit_image" => edit(&arguments, service, context, meter),
        _ => Err(format!("Unknown image tool {tool:?}. Call image_docs.")),
    }
}

fn reject_unknown(arguments: &Value, allowed: &[&str]) -> Result<(), String> {
    let unknown: Vec<&str> = arguments
        .as_object()
        .into_iter()
        .flat_map(|map| map.keys())
        .map(String::as_str)
        .filter(|key| !allowed.contains(key))
        .collect();
    if unknown.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "Unknown argument(s): {}. Allowed: {}.",
            unknown.join(", "),
            allowed.join(", ")
        ))
    }
}

fn prompt_arg(arguments: &Value) -> Result<String, String> {
    let prompt = arguments
        .get("prompt")
        .and_then(Value::as_str)
        .map(str::trim)
        .ok_or_else(|| "Provide prompt: the text description of the image.".to_string())?;
    if prompt.is_empty() {
        return Err("prompt cannot be empty.".into());
    }
    if prompt.len() > MAX_PROMPT_BYTES {
        return Err(format!("prompt is longer than {MAX_PROMPT_BYTES} bytes."));
    }
    Ok(prompt.to_owned())
}

fn size_arg(arguments: &Value) -> Result<String, String> {
    let raw = match arguments.get("size") {
        None | Some(Value::Null) => return Ok("1024x1024".into()),
        Some(Value::String(text)) => text.trim(),
        Some(_) => return Err("size must be a string such as 1024x1024.".into()),
    };
    if raw.eq_ignore_ascii_case("auto") {
        return Ok("auto".into());
    }
    let Some((width, height)) = raw.split_once(['x', 'X']) else {
        return Err("size must look like 1024x1024, 1536x1024 or 1024x1536 (or auto).".into());
    };
    let parse = |value: &str| -> Option<u32> {
        let value = value.trim();
        if value.is_empty() || value.len() > 4 || !value.chars().all(|c| c.is_ascii_digit()) {
            return None;
        }
        value.parse::<u32>().ok()
    };
    let (Some(width), Some(height)) = (parse(width), parse(height)) else {
        return Err("size must look like 1024x1024, 1536x1024 or 1024x1536 (or auto).".into());
    };
    if !(MIN_SIDE..=MAX_SIDE).contains(&width) || !(MIN_SIDE..=MAX_SIDE).contains(&height) {
        return Err(format!(
            "size sides must be between {MIN_SIDE} and {MAX_SIDE} pixels."
        ));
    }
    Ok(format!("{width}x{height}"))
}

fn count_arg(arguments: &Value) -> Result<usize, String> {
    match arguments.get("n") {
        None | Some(Value::Null) => Ok(1),
        Some(Value::Number(number)) => {
            let value = number
                .as_u64()
                .or_else(|| {
                    number
                        .as_f64()
                        .filter(|value| value.fract() == 0.0)
                        .map(|value| value as u64)
                })
                .ok_or_else(|| "n must be an integer between 1 and 4.".to_string())?;
            if !(1..=4).contains(&value) {
                return Err("n must be between 1 and 4.".into());
            }
            Ok(value as usize)
        }
        Some(_) => Err("n must be an integer between 1 and 4.".into()),
    }
}

struct CallPlan {
    prompt: String,
    size: String,
    n: usize,
    config: super::config::Config,
}

fn plan(arguments: &Value, service: &ImageService, meter: &TurnMeter) -> Result<CallPlan, String> {
    let config = service.config()?;
    config.validate()?;
    if !config.enabled {
        return Err(
            "Image generation is disabled. Enable it in Settings -> Images to use generate_image and edit_image."
                .into(),
        );
    }
    if !config.configured() {
        return Err(
            "Image generation is not configured. Store the provider API key in Settings -> Vault and reference it as vault:<entry> in Settings -> Images."
                .into(),
        );
    }
    let prompt = prompt_arg(arguments)?;
    let size = size_arg(arguments)?;
    let n = count_arg(arguments)?;
    if n > config.max_per_call as usize {
        return Err(format!(
            "n={n} exceeds the configured per-call limit ({}); lower n or raise it in Settings -> Images.",
            config.max_per_call
        ));
    }
    let used = meter.used();
    let limit = config.max_per_turn as usize;
    let remaining = limit.saturating_sub(used);
    if remaining == 0 {
        return Err(format!(
            "The per-turn image limit ({limit}) has been reached. Ask the user to raise it in Settings -> Images or continue in a new turn."
        ));
    }
    if n > remaining {
        return Err(format!(
            "Requested {n} image(s) but only {remaining} of the {limit} images allowed this turn remain."
        ));
    }
    Ok(CallPlan {
        prompt,
        size,
        n,
        config,
    })
}

fn generate(
    arguments: &Value,
    service: &ImageService,
    meter: &TurnMeter,
) -> Result<String, String> {
    reject_unknown(arguments, &["prompt", "size", "n"])?;
    let plan = plan(arguments, service, meter)?;
    run_provider(service, meter, &plan, None)
}

fn edit(
    arguments: &Value,
    service: &ImageService,
    context: &ToolContext,
    meter: &TurnMeter,
) -> Result<String, String> {
    reject_unknown(arguments, &["prompt", "size", "n", "image", "artifact"])?;
    let plan = plan(arguments, service, meter)?;
    let source = resolve_source(arguments, service, context)?;
    run_provider(service, meter, &plan, Some(source))
}

fn run_provider(
    service: &ImageService,
    meter: &TurnMeter,
    plan: &CallPlan,
    source: Option<SourceImage>,
) -> Result<String, String> {
    let key: Zeroizing<String> = service.resolve_api_key(&plan.config.api_key_ref)?;
    let model = plan.config.effective_model();
    let request = ProviderRequest {
        prompt: &plan.prompt,
        size: &plan.size,
        n: plan.n,
        source: source.as_ref(),
    };
    let produced = providers::generate_images(&plan.config, &key, &request)
        .map_err(|error| super::service::redact_error(&error, &key))?;
    let mut produced = produced;
    if produced.len() > plan.n {
        produced.truncate(plan.n);
    }
    let partial = produced.len() < plan.n;
    let mut images = Vec::with_capacity(produced.len());
    for image in produced {
        images.push(service.store_generated(
            image.bytes,
            image.mime.as_deref(),
            plan.config.provider,
            &model,
            &plan.size,
        )?);
    }
    if images.is_empty() {
        return Err("The provider returned no images. Try a different prompt or model.".into());
    }
    meter.record(images.len());
    let output = ImageToolOutput {
        count: images.len(),
        images,
        partial,
    };
    serde_json::to_string(&output).map_err(|error| error.to_string())
}

fn resolve_source(
    arguments: &Value,
    service: &ImageService,
    context: &ToolContext,
) -> Result<SourceImage, String> {
    let image = option_string(arguments, "image")?;
    let artifact = option_string(arguments, "artifact")?;
    match (image, artifact) {
        (Some(_), Some(_)) => Err("Provide either image or artifact, not both.".into()),
        (None, None) => Err(
            "edit_image needs image (a local image path or a generated image id) or artifact (an image artifact id)."
                .into(),
        ),
        (Some(reference), None) => {
            if let Files::Elsewhere(Some(sent)) = &context.files {
                return super::service::prepare_source(sent.to_vec(), None);
            }
            let path = resolve_image_path(&reference, service, context)?;
            let bytes = read_bounded_image(&path)?;
            let mime = crate::composer::image_mime(&path);
            super::service::prepare_source(bytes, mime)
        }
        (None, Some(id)) => {
            let store = context.store.as_ref().ok_or_else(|| {
                "Artifact lookup is unavailable in this context; provide image as a file path."
                    .to_string()
            })?;
            let artifact = {
                let guard = store
                    .lock()
                    .map_err(|_| "The store lock is poisoned.".to_string())?;
                guard
                    .artifact(&id)?
                    .ok_or_else(|| format!("Artifact not found: {id}"))?
            };
            if artifact.kind != crate::artifacts::ArtifactKind::Image {
                return Err(format!(
                    "Artifact {id} is {}, not an image artifact.",
                    artifact.kind.label()
                ));
            }
            let (bytes, mime) = decode_data_uri(&artifact.body)?;
            super::service::prepare_source(bytes, Some(&mime))
        }
    }
}

fn option_string(arguments: &Value, key: &str) -> Result<Option<String>, String> {
    match arguments.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => {
            let trimmed = text.trim();
            if trimmed.is_empty() {
                Ok(None)
            } else if trimmed.len() > 4096 || trimmed.contains('\0') {
                Err(format!("{key} is too long or contains invalid characters."))
            } else {
                Ok(Some(trimmed.to_owned()))
            }
        }
        Some(_) => Err(format!("{key} must be a string.")),
    }
}

fn resolve_image_path(
    reference: &str,
    service: &ImageService,
    context: &ToolContext,
) -> Result<PathBuf, String> {
    if let Files::Elsewhere(_) = context.files {
        return service.find_generated(reference).ok_or_else(|| {
            format!("Image file not found: {reference}. Provide an existing image path or a generated image id (img-…).")
        });
    }
    if !reference.starts_with("file://") {
        if let Some(path) = service.find_generated(reference) {
            return Ok(path);
        }
    }
    local_path(reference, &context.cwd)
}

fn local_path(reference: &str, cwd: &Path) -> Result<PathBuf, String> {
    if reference.starts_with("file://") {
        let url =
            url::Url::parse(reference).map_err(|_| format!("Invalid file URL: {reference}"))?;
        let path = url
            .to_file_path()
            .map_err(|_| format!("Invalid file URL: {reference}"))?;
        if !path.is_file() {
            return Err(format!("Image file not found: {}", path.display()));
        }
        return Ok(path);
    }
    let expanded = expand_home(reference);
    let path = if expanded.is_absolute() {
        expanded
    } else {
        cwd.join(expanded)
    };
    if !path.is_file() {
        return Err(format!(
            "Image file not found: {}. Provide an existing image path or a generated image id (img-…).",
            path.display()
        ));
    }
    Ok(path)
}

/// Reads an edit source that is on this computer for a service that runs on
/// another one. Only a real image leaves.
pub fn read_source(reference: &str, cwd: &Path) -> Result<Vec<u8>, String> {
    let path = local_path(reference, cwd)?;
    super::service::prepare_source(
        read_bounded_image(&path)?,
        crate::composer::image_mime(&path),
    )
    .map(|source| source.bytes)
}

fn expand_home(reference: &str) -> PathBuf {
    if let Some(rest) = reference
        .strip_prefix("~/")
        .or_else(|| reference.strip_prefix("~\\"))
    {
        if let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) {
            return PathBuf::from(home).join(rest);
        }
    }
    PathBuf::from(reference)
}

fn read_bounded_image(path: &Path) -> Result<Vec<u8>, String> {
    let file = std::fs::File::open(path)
        .map_err(|error| format!("Cannot open {}: {error}", path.display()))?;
    let mut bytes = Vec::new();
    file.take(MAX_IMAGE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("Cannot read {}: {error}", path.display()))?;
    if bytes.len() as u64 > MAX_IMAGE_BYTES {
        return Err(format!(
            "Image {} is larger than {} MiB.",
            path.display(),
            MAX_IMAGE_BYTES / (1024 * 1024)
        ));
    }
    Ok(bytes)
}

fn decode_data_uri(body: &str) -> Result<(Vec<u8>, String), String> {
    let trimmed = body.trim();
    let rest = trimmed.strip_prefix("data:").ok_or_else(|| {
        "Image artifact body is not a data URI (data:image/...;base64,...).".to_string()
    })?;
    let (meta, data) = rest
        .split_once(',')
        .ok_or_else(|| "Image artifact data URI is malformed.".to_string())?;
    let mime = meta
        .strip_suffix(";base64")
        .ok_or_else(|| "Image artifact data URI must use base64.".to_string())?;
    if !mime.starts_with("image/") {
        return Err(format!(
            "Image artifact body is not an image ({mime}); expected image/png, image/jpeg or image/webp."
        ));
    }
    let limit = MAX_IMAGE_BYTES
        .div_ceil(3)
        .saturating_mul(4)
        .saturating_add(8);
    if data.len() as u64 > limit {
        return Err(format!(
            "Image artifact is larger than {} MiB.",
            MAX_IMAGE_BYTES / (1024 * 1024)
        ));
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data.trim())
        .or_else(|_| base64::engine::general_purpose::STANDARD_NO_PAD.decode(data.trim()))
        .map_err(|_| "Image artifact has invalid base64 data.".to_string())?;
    if bytes.len() as u64 > MAX_IMAGE_BYTES {
        return Err(format!(
            "Image artifact is larger than {} MiB.",
            MAX_IMAGE_BYTES / (1024 * 1024)
        ));
    }
    Ok((bytes, mime.to_owned()))
}
