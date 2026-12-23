//! The image tools exposed to agents, their JSON schemas and the guide
//! `image_docs` returns.
use serde_json::{json, Value};

pub const TOOL_NAMES: &[&str] = &["image_docs", "generate_image", "edit_image"];

pub const IMAGE_GUIDE: &str = r#"# Native Code image tools

These tools generate and edit images with the provider configured in
Settings -> Images. The API key lives in the encrypted Vault; the settings keep
only a `vault:<entry>` reference. Tools are available only while image
generation is enabled and a provider is configured.

## Workflow
1. `image_docs {}` once for this guide.
2. `generate_image {prompt, size?, n?}` creates images from a text prompt.
3. `edit_image {prompt, image? | artifact?, size?, n?}` edits a local image,
   a previously generated image id, or a native image artifact.

## Parameters
- `prompt`: required text describing the image or the edit (up to 8000 bytes).
- `size`: requested output size such as `1024x1024` (default), `1536x1024` or
  `1024x1536`; `auto` lets the provider choose. OpenAI Images receives the
  exact size; OpenRouter/Gemini also receive it as an aspect-ratio hint.
- `n`: number of images, 1-4 (default 1), also capped by the configured
  per-call and per-turn limits.
- `image`: for `edit_image`, a local image path (absolute or relative to the
  workspace), a `file://` URL, a generated image id such as `img-…`, or
  `generated:<id>`.
- `artifact`: for `edit_image`, the id of a native artifact of kind `image`
  (a `data:image/...;base64,...` body). Provide either `image` or `artifact`.

## Output
A compact JSON document:
`{"images":[{"id","path","url","mime","width","height","provider","model","size"}],"count":N,"partial"?}`
where `id` is stable, `path` is the saved file under `<data>/generated/`, and
`url` is a local `file://` URL. The chat renders generated images as native
cards with loading, error and completed states; the user can open them in the
lightbox or download them. Imagery is saved as PNG, JPEG or WebP, up to
20 MiB each; larger or unsupported replies fail with an actionable error.

## Limits and errors
- Image tools are disabled by default. If they are unavailable, tell the user
  to enable image generation and configure a provider in Settings -> Images
  with a Vault entry such as `vault:openai-images`.
- A per-turn budget (1-10 images) resets on the next turn. If a call reports
  that the limit was reached, stop requesting images and report the limit; do
  not retry in a loop.
- Provider errors (auth, rate limit, model, prompt, safety blocks) are
  returned as actionable messages. Relay the error briefly and suggest the
  Settings change when needed.

## CLI fallback
When MCP tools are not available, use the executable from this turn:
  native-code image docs
  native-code image generate --json '{"prompt":"...","size":"1024x1024","n":1}'
  native-code image edit --json '{"prompt":"...","image":"/path/to/source.png"}'
`--input FILE|-` reads a JSON object; `--prompt`, `--size`, `--n`, `--image`
and `--artifact` are convenient aliases. Commands require the active turn's
capability environment.

## Rules
- Never print API keys or capability environment variables.
- Do not log or repeat sensitive prompt text in logs; prompts are sent only to
  the configured provider.
- Only edit images the user provided or that were generated in this workspace.
"#;

pub fn documentation_text() -> String {
    IMAGE_GUIDE.trim().to_owned()
}

fn empty_schema() -> Value {
    json!({"type": "object", "properties": {}, "additionalProperties": false})
}

fn common_properties() -> Value {
    json!({
        "prompt": {
            "type": "string",
            "minLength": 1,
            "maxLength": 8000,
            "description": "Text description of the image to generate or the edit to apply."
        },
        "size": {
            "type": "string",
            "pattern": "^(auto|[0-9]{2,4}[xX][0-9]{2,4})$",
            "description": "Requested output size such as 1024x1024 (default), 1536x1024 or 1024x1536; auto lets the provider choose."
        },
        "n": {
            "type": "integer",
            "minimum": 1,
            "maximum": 4,
            "default": 1,
            "description": "Number of images to produce, 1-4 (also capped by Settings -> Images limits)."
        }
    })
}

fn tool(name: &str, description: &str, schema: Value, read_only: bool, destructive: bool) -> Value {
    json!({
        "name": name,
        "description": description,
        "inputSchema": schema,
        "annotations": {
            "readOnlyHint": read_only,
            "destructiveHint": destructive,
            "openWorldHint": true
        }
    })
}

pub fn definitions() -> Vec<Value> {
    vec![
        tool(
            "image_docs",
            "Read the image generation guide: workflow, parameters, output shape, limits, edit sources and safety rules. Call once before using generate_image or edit_image.",
            empty_schema(),
            true,
            false,
        ),
        tool(
            "generate_image",
            "Generate one or more images from a text prompt with the provider configured in Settings -> Images. Saves them under the app generated folder and shows native cards in the chat. Returns compact image references.",
            json!({
                "type": "object",
                "properties": common_properties(),
                "required": ["prompt"],
                "additionalProperties": false
            }),
            false,
            false,
        ),
        tool(
            "edit_image",
            "Edit an existing image (local path, generated image id, or native image artifact) with a text prompt. Returns compact references to the edited images saved under the app generated folder.",
            json!({
                "type": "object",
                "properties": {
                    "prompt": common_properties()["prompt"],
                    "size": common_properties()["size"],
                    "n": common_properties()["n"],
                    "image": {
                        "type": "string",
                        "description": "Local image path (absolute or relative to the workspace), file:// URL, generated image id (img-…) or generated:<id>."
                    },
                    "artifact": {
                        "type": "string",
                        "description": "Id of a native image artifact to edit. Provide either image or artifact."
                    }
                },
                "required": ["prompt"],
                "additionalProperties": false
            }),
            false,
            false,
        ),
    ]
}
