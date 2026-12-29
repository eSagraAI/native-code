//! Native image generation and editing for agents and Bots.
//!
//! Configuration lives in `<data>/images.json` (provider, model, optional
//! endpoint override, limits and a `vault:<entry>` key reference). Generated
//! images are normalized to PNG/JPEG/WebP and saved under `<data>/generated/`
//! with stable content-hash names. Model turns receive an ephemeral capability
//! bridge ([`crate::image_bridge`]) exposing `generate_image` and `edit_image`
//! over MCP and a matching CLI. See `docs/IMAGES.md`.
mod config;
mod providers;
mod service;
mod tool_spec;
mod tools;

#[cfg(test)]
mod tests;

pub use config::{
    load_at, save_at, Config, Provider, DEFAULT_MAX_PER_CALL, DEFAULT_MAX_PER_TURN,
    MAX_PER_CALL_MAX, MAX_PER_CALL_MIN, MAX_PER_TURN_MAX, MAX_PER_TURN_MIN,
};
pub use providers::{ProviderImage, ProviderRequest, SourceImage};
pub use service::{
    available, global, init_global, is_generated_id, local_file, GeneratedImage, ImageService,
    ImageToolOutput, GENERATED_DIR, MAX_IMAGE_BYTES,
};
pub use tool_spec::{definitions as tool_definitions, documentation_text, IMAGE_GUIDE, TOOL_NAMES};
pub use tools::{execute_tool, read_source, Files, ToolContext, TurnMeter};
