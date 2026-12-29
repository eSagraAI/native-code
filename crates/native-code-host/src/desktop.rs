//! Tools whose accounts and keys stay on the user's computer. A call goes there
//! and comes back with its result; what touches files or runs commands does it
//! here, next to the agent.
use crate::{engine::Engine, proxy, turn::Job};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use native_code_core::{
    computer::{ImageBlock, ToolOutput},
    image::{self, ImageToolOutput, MAX_IMAGE_BYTES},
    mcp_bridge,
    vault::{self, ReleasedSecret},
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Weak},
    time::Duration,
};

/// The longest command in a sandbox may take ten minutes.
const SANDBOX_WAIT: Duration = Duration::from_secs(650);
const IMAGE_WAIT: Duration = Duration::from_secs(590);
/// Starting a desktop, or waiting in line for it, takes minutes.
const SCREEN_WAIT: Duration = Duration::from_secs(325);
const SHORT_WAIT: Duration = Duration::from_secs(60);
/// What an image to edit may weigh on its way to the desktop.
const MAX_SOURCE: usize = 8 * 1024 * 1024;

/// A turn's line to the desktop that started it.
#[derive(Clone)]
pub(crate) struct Link {
    engine: Weak<Engine>,
    device: String,
    session: String,
    bot: Option<String>,
    cwd: PathBuf,
}

impl Link {
    pub(crate) fn new(engine: &Arc<Engine>, job: &Job) -> Self {
        let session = &job.session.session;
        Self {
            engine: Arc::downgrade(engine),
            device: job.device.clone(),
            session: session.id.clone(),
            bot: job.session.bot.clone(),
            cwd: PathBuf::from(&session.cwd),
        }
    }

    fn engine(&self) -> Result<Arc<Engine>, String> {
        self.engine
            .upgrade()
            .ok_or_else(|| "Host is stopping".into())
    }

    fn call(
        &self,
        kind: &'static str,
        payload: Value,
        repeatable: bool,
        wait: Duration,
    ) -> Result<Value, String> {
        self.engine()?.proxy.request(proxy::Request {
            device: &self.device,
            session: &self.session,
            kind,
            payload,
            repeatable,
            wait,
        })
    }

    pub(crate) fn tool(
        &self,
        kind: &'static str,
        tool: &str,
        arguments: &Value,
        repeatable: bool,
        wait: Duration,
    ) -> Result<String, String> {
        self.call(
            kind,
            json!({"tool":tool,"arguments":arguments}),
            repeatable,
            wait,
        )
        .map(|value| match value {
            Value::String(text) => text,
            value => value.to_string(),
        })
    }
}

pub(crate) fn sandbox(link: &Link) -> native_code_core::sandbox_bridge::Handler {
    let link = link.clone();
    Arc::new(move |tool, arguments| link.tool("sandbox", tool, arguments, false, SANDBOX_WAIT))
}

pub(crate) fn mcp(link: &Link) -> mcp_bridge::Handler {
    let link = link.clone();
    Arc::new(move |tool, arguments| link.tool("mcp", tool, arguments, false, mcp_bridge::CALL_WAIT))
}

/// The Vault answers from the desktop, but the command that uses a secret runs
/// here. Its value comes for that one command and no tool can ask for it.
pub(crate) fn vault(link: &Link) -> native_code_core::vault_bridge::Handler {
    let link = link.clone();
    Arc::new(move |tool, arguments| {
        if !vault::TOOL_NAMES.contains(&tool) {
            return Err(format!("Unknown vault tool {tool}. Call vault_docs."));
        }
        if tool != "vault_exec" {
            let wait = match tool {
                "vault_request" => {
                    let asked = arguments["wait_seconds"]
                        .as_u64()
                        .unwrap_or(vault::DEFAULT_WAIT_SECONDS);
                    Duration::from_secs(asked.min(vault::MAX_WAIT_SECONDS) + 30)
                }
                _ => SHORT_WAIT,
            };
            return link.tool("vault", tool, arguments, false, wait);
        }
        vault::exec_released(arguments, &link.cwd, |input| {
            let mut secret = link.call(
                "vault-secret",
                json!({"handle":input.handle,"envName":input.env_name}),
                true,
                SHORT_WAIT,
            )?;
            let (Value::String(value), Value::String(env_name)) =
                (secret["value"].take(), secret["envName"].take())
            else {
                return Err("The desktop did not release the secret".into());
            };
            let secret = ReleasedSecret::new(value, env_name);
            link.engine()?.store().audit(
                "vault",
                &json!({"session":link.session,"bot":link.bot,"envName":secret.env_name}),
            )?;
            Ok(secret)
        })
    })
}

/// Pictures are made on the desktop. One to edit is read here, and the results
/// are copied here so the agent can use them.
pub(crate) fn image(link: &Link) -> native_code_core::image_bridge::Handler {
    let link = link.clone();
    Arc::new(move |tool, arguments| {
        let mut payload = json!({"tool":tool,"arguments":arguments});
        if tool == "edit_image"
            && let Some(reference) = arguments["image"].as_str().map(str::trim)
            && !reference.is_empty()
            && !image::is_generated_id(reference)
        {
            let source = image::read_source(reference, &link.cwd)?;
            if source.len() > MAX_SOURCE {
                return Err(format!(
                    "{reference} is larger than {} MiB. Make it smaller first.",
                    MAX_SOURCE / (1024 * 1024)
                ));
            }
            payload["source"] = STANDARD.encode(source).into();
        }
        let answer = link.call("image", payload, false, IMAGE_WAIT)?;
        let answer = answer.as_str().unwrap_or_default();
        let Ok(mut made) = serde_json::from_str::<ImageToolOutput>(answer) else {
            return Ok(answer.into());
        };
        if made.images.is_empty() {
            return Ok(answer.into());
        }
        let folder = link.engine()?.home.root.join("generated");
        let mut problems = Vec::new();
        for image in &mut made.images {
            match copy(&link, &folder, &image.id, &image.mime) {
                Ok(path) => {
                    image.set_file(&path);
                }
                Err(error) => {
                    image.url.clear();
                    image.path.clear();
                    problems.push(format!(
                        "{} was not copied to this machine: {error}",
                        image.id
                    ));
                }
            }
        }
        let mut answer = json!(made);
        if !problems.is_empty() {
            answer["note"] = problems.join(" ").into();
        }
        Ok(answer.to_string())
    })
}

fn copy(link: &Link, folder: &Path, id: &str, mime: &str) -> Result<PathBuf, String> {
    if !image::is_generated_id(id) {
        return Err("Invalid image".into());
    }
    let extension = match mime {
        "image/png" => "png",
        "image/jpeg" => "jpg",
        "image/webp" => "webp",
        _ => return Err("Unknown image type".into()),
    };
    let path = folder.join(format!("{id}.{extension}"));
    if path.is_file() {
        return Ok(path);
    }
    let mut bytes = Vec::new();
    loop {
        let part = link.call(
            "image-file",
            json!({"id":id,"offset":bytes.len()}),
            true,
            SHORT_WAIT,
        )?;
        let size = part["size"].as_u64().unwrap_or_default();
        let data = STANDARD
            .decode(part["data"].as_str().unwrap_or_default())
            .map_err(|_| "Invalid image data")?;
        bytes.extend(&data);
        if size > MAX_IMAGE_BYTES || bytes.len() as u64 > size {
            return Err("Invalid image size".into());
        }
        if bytes.len() as u64 == size {
            break;
        }
        if data.is_empty() {
            return Err("The image is incomplete".into());
        }
    }
    let digest = Sha256::digest(&bytes);
    let hash: String = digest[..8]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    if id != format!("img-{hash}") {
        return Err("The image arrived damaged".into());
    }
    let save = || {
        std::fs::create_dir_all(folder)?;
        let part = folder.join(format!(".{}.part", uuid::Uuid::new_v4()));
        std::fs::write(&part, &bytes)?;
        std::fs::rename(&part, &path)
    };
    save().map_err(|error| format!("Cannot save it: {error}"))?;
    Ok(path)
}

/// A screen that is not this machine's.
pub(crate) fn screen(
    link: &Link,
    kind: &'static str,
) -> native_code_core::computer_bridge::Handler {
    let link = link.clone();
    Arc::new(move |tool, arguments| {
        let answer = link.call(
            kind,
            json!({"tool":tool,"arguments":arguments}),
            false,
            SCREEN_WAIT,
        )?;
        Ok(ToolOutput {
            text: answer["text"].as_str().unwrap_or_default().into(),
            images: answer["images"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|image| {
                    Some(ImageBlock {
                        mime: image["mime"].as_str()?.into(),
                        base64: image["base64"].as_str()?.into(),
                    })
                })
                .collect(),
        })
    })
}
