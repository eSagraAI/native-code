//! Minimal blocking HTTP clients for the supported image providers.
//!
//! Keys travel only in request headers and are redacted from every error.
//! Prompts are never logged. Replies are bounded and timeouts cover slow
//! image generations.
use super::config::{Config, Provider};
use base64::Engine;
use serde_json::{json, Value};
use std::{io::Read, time::Duration};

/// Provider request timeout; image generation can take up to a couple of
/// minutes for larger models.
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(120);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_RESPONSE_BYTES: u64 = 64 * 1024 * 1024;
const MAX_ERROR_BODY: u64 = 8 * 1024;
const MAX_DOWNLOAD_BYTES: u64 = 24 * 1024 * 1024;
const MAX_KEY_CHARS: usize = 600;
const MAX_SOURCE_BYTES: u64 = 20 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceImage {
    pub bytes: Vec<u8>,
    pub mime: &'static str,
}

#[derive(Clone, Debug)]
pub struct ProviderRequest<'a> {
    pub prompt: &'a str,
    pub size: &'a str,
    pub n: usize,
    pub source: Option<&'a SourceImage>,
}

#[derive(Clone, Debug)]
pub struct ProviderImage {
    pub bytes: Vec<u8>,
    pub mime: Option<String>,
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(CONNECT_TIMEOUT)
        .timeout_read(REQUEST_TIMEOUT)
        .timeout_write(REQUEST_TIMEOUT)
        .timeout(REQUEST_TIMEOUT)
        .redirects(0)
        .build()
}

fn read_bounded(response: ureq::Response, limit: u64) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    response
        .into_reader()
        .take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("Cannot read HTTP response: {error}"))?;
    if bytes.len() as u64 > limit {
        return Err("HTTP response exceeded its size limit.".into());
    }
    Ok(bytes)
}

fn host_of(url: &str) -> String {
    let rest = url.split_once("://").map(|(_, rest)| rest).unwrap_or(url);
    rest.split('/').next().unwrap_or(rest).to_owned()
}

fn truncate(text: &str, max: usize) -> String {
    let text = text.trim();
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let mut out: String = text.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

fn json_error_message(value: &Value) -> Option<String> {
    value
        .pointer("/error/message")
        .and_then(Value::as_str)
        .or_else(|| value.get("error").and_then(Value::as_str))
        .or_else(|| value.get("message").and_then(Value::as_str))
        .or_else(|| value.get("detail").and_then(Value::as_str))
        .map(str::trim)
        .filter(|message| !message.is_empty())
        .map(str::to_owned)
}

fn status_error(
    provider: Provider,
    status: u16,
    body: &[u8],
    api_key: &str,
    action: &str,
) -> String {
    let raw = String::from_utf8_lossy(body);
    let redacted = crate::vault::redact_secret(&raw, api_key);
    let parsed = serde_json::from_str::<Value>(&redacted).ok();
    let message = parsed
        .as_ref()
        .and_then(json_error_message)
        .or_else(|| {
            redacted
                .lines()
                .map(str::trim)
                .find(|line| !line.is_empty())
                .map(str::to_owned)
        })
        .unwrap_or_else(|| "request failed".into());
    let advice = match status {
        401 | 403 => {
            "Check the Vault entry referenced in Settings -> Images and its provider permissions."
        }
        404 => "Check the model name and base URL in Settings -> Images.",
        429 => "The provider rate-limited the request; wait a moment and retry.",
        400 => "Check the model name, size and prompt.",
        500..=599 => "The provider had a server error; retry shortly.",
        _ => "",
    };
    let mut out = format!(
        "{} {action} failed with HTTP {status}: {}",
        provider.label(),
        truncate(&message, MAX_KEY_CHARS)
    );
    if !advice.is_empty() {
        out.push(' ');
        out.push_str(advice);
    }
    out
}

fn transport_error(provider: Provider, url: &str, action: &str, error: ureq::Transport) -> String {
    let detail = error.message().unwrap_or("connection failed");
    format!(
        "Cannot reach {} for {} {action}: {detail}",
        host_of(url),
        provider.label()
    )
}

struct Endpoint<'a> {
    agent: &'a ureq::Agent,
    provider: Provider,
    url: &'a str,
    headers: &'a [(&'static str, String)],
    api_key: &'a str,
    action: &'a str,
}

impl Endpoint<'_> {
    fn post(&self, content_type: &str, payload: &[u8]) -> Result<Vec<u8>, String> {
        let mut request = self
            .agent
            .post(self.url)
            .set("Content-Type", content_type)
            .set("Accept", "application/json");
        for (name, value) in self.headers {
            request = request.set(name, value);
        }
        let response = match request.send_bytes(payload) {
            Ok(response) => response,
            Err(ureq::Error::Status(status, response)) => {
                let body = read_bounded(response, MAX_ERROR_BODY).unwrap_or_default();
                return Err(status_error(
                    self.provider,
                    status,
                    &body,
                    self.api_key,
                    self.action,
                ));
            }
            Err(ureq::Error::Transport(error)) => {
                return Err(transport_error(self.provider, self.url, self.action, error));
            }
        };
        read_bounded(response, MAX_RESPONSE_BYTES)
    }

    fn post_json(&self, body: &Value) -> Result<Vec<u8>, String> {
        let payload = serde_json::to_vec(body).map_err(|error| error.to_string())?;
        self.post("application/json", &payload)
    }
}

fn decode_b64(data: &str, limit: u64) -> Result<Vec<u8>, String> {
    let data = data.trim();
    if data.is_empty() {
        return Err("The provider returned an empty image payload.".into());
    }
    let encoded_limit = limit.div_ceil(3).saturating_mul(4).saturating_add(8);
    if data.len() as u64 > encoded_limit {
        return Err("The provider image exceeded the size limit.".into());
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data)
        .or_else(|_| base64::engine::general_purpose::STANDARD_NO_PAD.decode(data))
        .map_err(|_| "The provider returned invalid base64 image data.".to_string())?;
    if bytes.is_empty() {
        return Err("The provider returned an empty image.".into());
    }
    if bytes.len() as u64 > limit {
        return Err("The provider image exceeded the size limit.".into());
    }
    Ok(bytes)
}

fn decode_data_url(url: &str) -> Result<ProviderImage, String> {
    let trimmed = url.trim();
    let Some(rest) = trimmed.strip_prefix("data:") else {
        return decode_b64(trimmed, MAX_DOWNLOAD_BYTES)
            .map(|bytes| ProviderImage { bytes, mime: None });
    };
    let Some((meta, data)) = rest.split_once(',') else {
        return Err("The provider returned a malformed data URL.".into());
    };
    let Some(encoding) = meta.strip_suffix(";base64") else {
        return Err("The provider returned an unsupported data URL encoding.".into());
    };
    if !encoding.starts_with("image/") {
        return Err(format!(
            "The provider returned a non-image payload ({encoding})."
        ));
    }
    Ok(ProviderImage {
        bytes: decode_b64(data, MAX_DOWNLOAD_BYTES)?,
        mime: Some(encoding.to_owned()),
    })
}

fn download_image(
    agent: &ureq::Agent,
    provider: Provider,
    url: &str,
    api_key: &str,
) -> Result<Vec<u8>, String> {
    let lower = url.to_ascii_lowercase();
    if !lower.starts_with("https://") && !lower.starts_with("http://") {
        return Err("The provider returned an unsupported image URL.".into());
    }
    let response = match agent.get(url).call() {
        Ok(response) => response,
        Err(ureq::Error::Status(status, response)) => {
            let body = read_bounded(response, MAX_ERROR_BODY).unwrap_or_default();
            return Err(status_error(
                provider,
                status,
                &body,
                api_key,
                "image download",
            ));
        }
        Err(ureq::Error::Transport(error)) => {
            return Err(transport_error(provider, url, "image download", error));
        }
    };
    read_bounded(response, MAX_DOWNLOAD_BYTES)
}

fn prompt_with_size_hint(prompt: &str, size: &str) -> String {
    let size = size.trim();
    if size.is_empty() || size.eq_ignore_ascii_case("auto") {
        return prompt.to_owned();
    }
    let Some((width, height)) = parse_dimensions(size) else {
        return prompt.to_owned();
    };
    let divisor = gcd(width, height);
    let ratio = format!("{}:{}", width / divisor, height / divisor);
    format!("{prompt}\n\n[Output image aspect ratio: {ratio}; target size {width}x{height}.]")
}

fn parse_dimensions(size: &str) -> Option<(u32, u32)> {
    let (w, h) = size.trim().split_once(['x', 'X'])?;
    let w = w.trim().parse::<u32>().ok()?;
    let h = h.trim().parse::<u32>().ok()?;
    (w > 0 && h > 0).then_some((w, h))
}

fn gcd(mut a: u32, mut b: u32) -> u32 {
    while b != 0 {
        let next = a % b;
        a = b;
        b = next;
    }
    a.max(1)
}

fn encode_segment(value: &str) -> String {
    url::form_urlencoded::byte_serialize(value.as_bytes()).collect()
}

fn openai_auth(api_key: &str) -> Vec<(&'static str, String)> {
    vec![("Authorization", format!("Bearer {}", api_key.trim()))]
}

fn openai_generate(
    agent: &ureq::Agent,
    config: &Config,
    api_key: &str,
    request: &ProviderRequest<'_>,
) -> Result<Vec<ProviderImage>, String> {
    if request.source.is_some() {
        return Err("edit_image needs the edits endpoint, not generations.".into());
    }
    let model = config.effective_model();
    let url = format!("{}/images/generations", config.effective_base_url());
    let mut body = json!({
        "model": model,
        "prompt": request.prompt,
        "size": request.size,
        "n": request.n,
    });
    if model.to_ascii_lowercase().starts_with("dall-e") {
        body["response_format"] = json!("b64_json");
    }
    let headers = openai_auth(api_key);
    let endpoint = Endpoint {
        agent,
        provider: Provider::OpenAi,
        url: &url,
        headers: &headers,
        api_key,
        action: "image generation",
    };
    let bytes = endpoint.post_json(&body)?;
    parse_openai_images(agent, &bytes, api_key)
}

fn parse_openai_images(
    agent: &ureq::Agent,
    bytes: &[u8],
    api_key: &str,
) -> Result<Vec<ProviderImage>, String> {
    let value: Value = serde_json::from_slice(bytes)
        .map_err(|error| format!("OpenAI Images returned invalid JSON: {error}"))?;
    if let Some(message) = json_error_message(&value) {
        return Err(format!(
            "OpenAI Images rejected the request: {}",
            truncate(
                &crate::vault::redact_secret(&message, api_key),
                MAX_KEY_CHARS
            )
        ));
    }
    let data = value["data"].as_array().ok_or_else(|| {
        "OpenAI Images returned no image data. Try a different model or prompt.".to_string()
    })?;
    let mut images = Vec::new();
    for item in data {
        if let Some(encoded) = item.get("b64_json").and_then(Value::as_str) {
            images.push(ProviderImage {
                bytes: decode_b64(encoded, MAX_SOURCE_BYTES)?,
                mime: None,
            });
        } else if let Some(url) = item.get("url").and_then(Value::as_str) {
            images.push(ProviderImage {
                bytes: download_image(agent, Provider::OpenAi, url, api_key)?,
                mime: None,
            });
        }
    }
    if images.is_empty() {
        return Err("OpenAI Images returned no images. Try a different prompt or model.".into());
    }
    Ok(images)
}

struct Multipart {
    boundary: String,
    body: Vec<u8>,
}

impl Multipart {
    fn new() -> Self {
        Self {
            boundary: format!("native-code-{:032x}", rand::random::<u128>()),
            body: Vec::new(),
        }
    }

    fn text(&mut self, name: &str, value: &str) {
        self.body
            .extend_from_slice(format!("--{}\r\n", self.boundary).as_bytes());
        self.body.extend_from_slice(
            format!("Content-Disposition: form-data; name=\"{name}\"\r\n\r\n").as_bytes(),
        );
        self.body.extend_from_slice(value.as_bytes());
        self.body.extend_from_slice(b"\r\n");
    }

    fn file(&mut self, name: &str, filename: &str, mime: &str, bytes: &[u8]) {
        self.body
            .extend_from_slice(format!("--{}\r\n", self.boundary).as_bytes());
        self.body.extend_from_slice(
            format!(
                "Content-Disposition: form-data; name=\"{name}\"; filename=\"{filename}\"\r\nContent-Type: {mime}\r\n\r\n"
            )
            .as_bytes(),
        );
        self.body.extend_from_slice(bytes);
        self.body.extend_from_slice(b"\r\n");
    }

    fn finish(mut self) -> (String, Vec<u8>) {
        self.body
            .extend_from_slice(format!("--{}--\r\n", self.boundary).as_bytes());
        (
            format!("multipart/form-data; boundary={}", self.boundary),
            self.body,
        )
    }
}

fn openai_edit(
    agent: &ureq::Agent,
    config: &Config,
    api_key: &str,
    request: &ProviderRequest<'_>,
) -> Result<Vec<ProviderImage>, String> {
    let source = request
        .source
        .ok_or_else(|| "edit_image needs a source image.".to_string())?;
    let model = config.effective_model();
    let url = format!("{}/images/edits", config.effective_base_url());
    let mut form = Multipart::new();
    form.text("model", &model);
    form.text("prompt", request.prompt);
    form.text("size", request.size);
    form.text("n", &request.n.to_string());
    if model.to_ascii_lowercase().starts_with("dall-e") {
        form.text("response_format", "b64_json");
    }
    let field = if model.to_ascii_lowercase().starts_with("gpt-image") {
        "image[]"
    } else {
        "image"
    };
    let extension = match source.mime {
        "image/jpeg" => "jpg",
        "image/webp" => "webp",
        _ => "png",
    };
    form.file(
        field,
        &format!("source.{extension}"),
        source.mime,
        &source.bytes,
    );
    let (content_type, body) = form.finish();
    let headers = openai_auth(api_key);
    let endpoint = Endpoint {
        agent,
        provider: Provider::OpenAi,
        url: &url,
        headers: &headers,
        api_key,
        action: "image edit",
    };
    let bytes = endpoint.post(&content_type, &body)?;
    parse_openai_images(agent, &bytes, api_key)
}

fn gemini_once(
    agent: &ureq::Agent,
    config: &Config,
    api_key: &str,
    request: &ProviderRequest<'_>,
) -> Result<Vec<ProviderImage>, String> {
    let model = config
        .effective_model()
        .trim_start_matches("models/")
        .to_owned();
    let url = format!(
        "{}/v1beta/models/{}:generateContent",
        config.effective_base_url(),
        encode_segment(&model)
    );
    let prompt = prompt_with_size_hint(request.prompt, request.size);
    let mut parts = vec![json!({"text": prompt})];
    if let Some(source) = request.source {
        let data = base64::engine::general_purpose::STANDARD.encode(&source.bytes);
        parts.push(json!({
            "inlineData": {"mimeType": source.mime, "data": data}
        }));
    }
    let body = json!({
        "contents": [{"role": "user", "parts": parts}],
        "generationConfig": {"responseModalities": ["TEXT", "IMAGE"]}
    });
    let headers = vec![("x-goog-api-key", api_key.trim().to_owned())];
    let endpoint = Endpoint {
        agent,
        provider: Provider::Gemini,
        url: &url,
        headers: &headers,
        api_key,
        action: if request.source.is_some() {
            "image edit"
        } else {
            "image generation"
        },
    };
    let bytes = endpoint.post_json(&body)?;
    parse_gemini_images(&bytes, api_key)
}

fn parse_gemini_images(bytes: &[u8], api_key: &str) -> Result<Vec<ProviderImage>, String> {
    let value: Value = serde_json::from_slice(bytes)
        .map_err(|error| format!("Google Gemini returned invalid JSON: {error}"))?;
    if let Some(message) = json_error_message(&value) {
        return Err(format!(
            "Google Gemini rejected the request: {}",
            truncate(
                &crate::vault::redact_secret(&message, api_key),
                MAX_KEY_CHARS
            )
        ));
    }
    if let Some(reason) = value
        .pointer("/promptFeedback/blockReason")
        .and_then(Value::as_str)
    {
        return Err(format!(
            "Google Gemini blocked the prompt ({reason}). Rephrase the prompt and retry."
        ));
    }
    let candidate = value
        .pointer("/candidates/0")
        .ok_or_else(|| "Google Gemini returned no candidates. Rephrase the prompt.".to_string())?;
    let finish = candidate
        .get("finishReason")
        .and_then(Value::as_str)
        .unwrap_or("");
    let mut images = Vec::new();
    let mut texts = Vec::new();
    if let Some(parts) = candidate
        .pointer("/content/parts")
        .and_then(Value::as_array)
    {
        for part in parts {
            if let Some(inline) = part.get("inlineData").or_else(|| part.get("inline_data")) {
                let data = inline
                    .get("data")
                    .and_then(Value::as_str)
                    .ok_or_else(|| "Google Gemini returned an image without data.".to_string())?;
                let mime = inline
                    .get("mimeType")
                    .or_else(|| inline.get("mime_type"))
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                images.push(ProviderImage {
                    bytes: decode_b64(data, MAX_DOWNLOAD_BYTES)?,
                    mime,
                });
            } else if let Some(text) = part.get("text").and_then(Value::as_str) {
                if !text.trim().is_empty() {
                    texts.push(text.trim().to_owned());
                }
            }
        }
    }
    if images.is_empty() {
        let detail = texts
            .first()
            .map(|text| format!(" It said: {}", truncate(text, 240)))
            .unwrap_or_default();
        let finish = if finish.is_empty() || finish == "STOP" {
            String::new()
        } else {
            format!(" (finish reason: {finish})")
        };
        return Err(format!(
            "Google Gemini returned no image{finish}.{detail} Try a different prompt or model."
        ));
    }
    Ok(images)
}

fn openrouter_once(
    agent: &ureq::Agent,
    config: &Config,
    api_key: &str,
    request: &ProviderRequest<'_>,
) -> Result<Vec<ProviderImage>, String> {
    let url = format!("{}/chat/completions", config.effective_base_url());
    let prompt = prompt_with_size_hint(request.prompt, request.size);
    let mut content = vec![json!({"type": "text", "text": prompt})];
    if let Some(source) = request.source {
        let encoded = base64::engine::general_purpose::STANDARD.encode(&source.bytes);
        content.push(json!({
            "type": "image_url",
            "image_url": {"url": format!("data:{};base64,{encoded}", source.mime)}
        }));
    }
    let body = json!({
        "model": config.effective_model(),
        "modalities": ["image", "text"],
        "messages": [{"role": "user", "content": content}]
    });
    let headers = vec![("Authorization", format!("Bearer {}", api_key.trim()))];
    let endpoint = Endpoint {
        agent,
        provider: Provider::OpenRouter,
        url: &url,
        headers: &headers,
        api_key,
        action: if request.source.is_some() {
            "image edit"
        } else {
            "image generation"
        },
    };
    let bytes = endpoint.post_json(&body)?;
    parse_openrouter_images(&bytes, api_key)
}

fn image_from_openrouter_item(item: &Value) -> Result<Option<ProviderImage>, String> {
    match item {
        Value::String(text) => decode_data_url(text).map(Some),
        Value::Object(_) => {
            if let Some(url) = item
                .get("image_url")
                .and_then(|entry| entry.get("url").or(Some(entry)))
                .and_then(Value::as_str)
                .or_else(|| item.get("url").and_then(Value::as_str))
            {
                return decode_data_url(url).map(Some);
            }
            if let Some(source) = item.get("source") {
                let data = source
                    .get("data")
                    .and_then(Value::as_str)
                    .ok_or_else(|| "OpenRouter returned an image without data.".to_string())?;
                let mime = source
                    .get("media_type")
                    .or_else(|| source.get("mimeType"))
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                return decode_b64(data, MAX_DOWNLOAD_BYTES)
                    .map(|bytes| Some(ProviderImage { bytes, mime }));
            }
            if let Some(inline) = item.get("inlineData").or_else(|| item.get("inline_data")) {
                if let Some(data) = inline.get("data").and_then(Value::as_str) {
                    let mime = inline
                        .get("mimeType")
                        .or_else(|| inline.get("mime_type"))
                        .and_then(Value::as_str)
                        .map(str::to_owned);
                    return decode_b64(data, MAX_DOWNLOAD_BYTES)
                        .map(|bytes| Some(ProviderImage { bytes, mime }));
                }
            }
            Ok(None)
        }
        _ => Ok(None),
    }
}

fn parse_openrouter_images(bytes: &[u8], api_key: &str) -> Result<Vec<ProviderImage>, String> {
    let value: Value = serde_json::from_slice(bytes)
        .map_err(|error| format!("OpenRouter returned invalid JSON: {error}"))?;
    if let Some(message) = json_error_message(&value) {
        return Err(format!(
            "OpenRouter rejected the request: {}",
            truncate(
                &crate::vault::redact_secret(&message, api_key),
                MAX_KEY_CHARS
            )
        ));
    }
    let message = value
        .pointer("/choices/0/message")
        .ok_or_else(|| "OpenRouter returned no message. Rephrase the prompt.".to_string())?;
    let mut images = Vec::new();
    if let Some(list) = message.get("images").and_then(Value::as_array) {
        for item in list {
            if let Some(image) = image_from_openrouter_item(item)? {
                images.push(image);
            }
        }
    }
    if let Some(content) = message.get("content").and_then(Value::as_array) {
        for item in content {
            if let Some(image) = image_from_openrouter_item(item)? {
                images.push(image);
            }
        }
    }
    if images.is_empty() {
        let text = message
            .get("content")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(|text| format!(" It said: {}", truncate(text, 240)))
            .unwrap_or_default();
        return Err(format!(
            "OpenRouter returned no image.{text} Try a different prompt or model."
        ));
    }
    Ok(images)
}

fn repeated<F>(n: usize, mut call: F) -> Result<Vec<ProviderImage>, String>
where
    F: FnMut() -> Result<Vec<ProviderImage>, String>,
{
    let mut images = Vec::new();
    let mut last_error = None;
    for _ in 0..n.max(1) {
        match call() {
            Ok(mut produced) => {
                images.append(&mut produced);
                if images.len() >= n {
                    images.truncate(n.max(1));
                    break;
                }
            }
            Err(error) => {
                last_error = Some(error);
                break;
            }
        }
    }
    if images.is_empty() {
        Err(last_error.unwrap_or_else(|| "The provider returned no images.".into()))
    } else {
        Ok(images)
    }
}

/// Calls the configured provider. OpenAI Images handles both generation and
/// edits through its documented JSON/multipart endpoints; OpenRouter and
/// Gemini use their chat/generateContent image modalities (one request per
/// requested image).
pub fn generate_images(
    config: &Config,
    api_key: &str,
    request: &ProviderRequest<'_>,
) -> Result<Vec<ProviderImage>, String> {
    let key = api_key.trim();
    if key.is_empty() {
        return Err("The Vault entry for the image provider API key is empty.".into());
    }
    let agent = agent();
    match config.provider {
        Provider::OpenAi => {
            if request.source.is_some() {
                openai_edit(&agent, config, key, request)
            } else {
                openai_generate(&agent, config, key, request)
            }
        }
        Provider::Gemini => repeated(request.n, || gemini_once(&agent, config, key, request)),
        Provider::OpenRouter => {
            repeated(request.n, || openrouter_once(&agent, config, key, request))
        }
    }
}
