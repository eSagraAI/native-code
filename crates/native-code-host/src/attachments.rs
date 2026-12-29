//! Files a desktop uploads ahead of the message that uses them.
use crate::home::private_dir;
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs::OpenOptions,
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

const MAX_BYTES: u64 = 20 * 1024 * 1024;
const MAX_CHUNK: usize = 512 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Reference {
    pub id: String,
    pub name: String,
    pub mime_type: String,
    pub kind: String,
    pub size: u64,
}

pub fn references(value: &Value) -> Result<Vec<Reference>, String> {
    if value.is_null() {
        return Ok(Vec::new());
    }
    let files: Vec<Reference> =
        serde_json::from_value(value.clone()).map_err(|_| "Invalid attachments")?;
    let valid = |file: &Reference| {
        uuid::Uuid::parse_str(&file.id).is_ok()
            && !file.name.trim().is_empty()
            && file.name.chars().count() <= 255
            && !file.mime_type.trim().is_empty()
            && file.mime_type.len() <= 128
            && matches!(file.kind.as_str(), "image" | "audio" | "file")
            && file.size <= MAX_BYTES
    };
    if files.len() > 20 || !files.iter().all(valid) {
        return Err("Invalid attachments".into());
    }
    Ok(files)
}

fn path(root: &Path, id: &str) -> Result<PathBuf, String> {
    let id = uuid::Uuid::parse_str(id).map_err(|_| "Invalid attachment ID")?;
    Ok(root.join(id.to_string()))
}

/// Repeating a chunk whose reply was lost changes nothing.
pub fn upload(root: &Path, input: &Value) -> Result<Value, String> {
    let path = path(root, input["id"].as_str().unwrap_or_default())?;
    let (Some(offset), Some(size), Some(data)) = (
        input["offset"].as_u64().filter(|at| *at <= MAX_BYTES),
        input["size"].as_u64().filter(|size| *size <= MAX_BYTES),
        input["data"].as_str(),
    ) else {
        return Err("Invalid attachment chunk".into());
    };
    let bytes = STANDARD
        .decode(data)
        .map_err(|_| "Invalid attachment chunk")?;
    let end = offset + bytes.len() as u64;
    if bytes.len() > MAX_CHUNK || end > size {
        return Err("Invalid attachment chunk size".into());
    }
    private_dir(root)?;
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(offset == 0);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options
        .open(&path)
        .map_err(|_| "Attachment chunks are out of order")?;
    let length = file.metadata().map_err(|error| error.to_string())?.len();
    file.seek(SeekFrom::Start(offset))
        .map_err(|error| error.to_string())?;
    if length == offset {
        file.write_all(&bytes).map_err(|error| error.to_string())?;
    } else if length >= end {
        let mut existing = vec![0; bytes.len()];
        file.read_exact(&mut existing)
            .map_err(|error| error.to_string())?;
        if existing != bytes {
            return Err("Attachment retry does not match uploaded bytes".into());
        }
    } else {
        return Err("Attachment chunks are out of order".into());
    }
    Ok(json!({"offset": end}))
}

/// The transcript's record of each file, including where agents can open it.
pub fn resolve(root: &Path, files: &[Reference]) -> Result<Vec<Value>, String> {
    files
        .iter()
        .map(|file| {
            let stored = path(root, &file.id)?;
            let length = std::fs::metadata(&stored).map(|meta| meta.len());
            if length.ok() != Some(file.size) {
                return Err(format!("Attachment {} is incomplete", file.name));
            }
            let mut value = json!(file);
            value["path"] = json!(named(&stored, &file.name)?);
            Ok(value)
        })
        .collect()
}

/// Agents recognise files by their extension, so give the upload its name.
fn named(stored: &Path, name: &str) -> Result<PathBuf, String> {
    let name: String = name
        .chars()
        .map(|c| {
            if c.is_control() || r#"/\:*?"<>|"#.contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    let name = match name.trim_matches(['.', ' ']) {
        "" => "file",
        name => name,
    };
    let folder = stored.with_extension("d");
    private_dir(&folder)?;
    let target = folder.join(name);
    if !target.exists() {
        std::fs::hard_link(stored, &target)
            .or_else(|_| std::fs::copy(stored, &target).map(|_| ()))
            .map_err(|error| error.to_string())?;
    }
    Ok(target)
}

/// One piece of an image that is already part of a conversation.
pub fn read(root: &Path, blocks: &[Value], input: &Value) -> Result<Value, String> {
    let id = input["id"].as_str().unwrap_or_default();
    let file = blocks
        .iter()
        .filter_map(|block| block["attachments"].as_array())
        .flatten()
        .find(|file| file["id"] == id && file["kind"] == "image")
        .ok_or("Image attachment not found")?;
    let size = file["size"].as_u64().unwrap_or_default();
    let offset = input["offset"]
        .as_u64()
        .filter(|offset| *offset <= size)
        .ok_or("Invalid attachment offset")?;
    let mut source = std::fs::File::open(path(root, id)?).map_err(|error| error.to_string())?;
    source
        .seek(SeekFrom::Start(offset))
        .map_err(|error| error.to_string())?;
    let mut bytes = Vec::new();
    // Whole base64 groups, so the pieces join into one valid string.
    source
        .take((MAX_CHUNK / 3 * 3) as u64)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    Ok(json!({
        "data": STANDARD.encode(&bytes),
        "offset": offset + bytes.len() as u64,
        "size": size,
    }))
}
