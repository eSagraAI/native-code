//! WebP body textures of the Bloub plush characters, embedded at compile time.
//!
//! Ported from `src/plush/assets/` of [Bloub](https://github.com/meowsora/bloub)
//! (MIT, Copyright (c) 2026 Jérémy Perret / MeowSora; adapts Bloub v0.7.0).
//! The full 45-file asset set (bodies, eye strips and generic shape bodies)
//! ships in `crates/native-code-gpui/assets/bloub/` for attribution; only the
//! six character body textures are embedded here because the native renderer
//! paints eyes as vector capsules (GPUI's `paint_image` has no transform
//! matrix, so textured eye strips cannot rotate with the gaze projection).
//!
//! Each body texture is a 768×768 grayscale WebP: the red channel carries the
//! luminance that [`native_code_core::bloub::tint_ramp`] recolors per bot.

/// Look up the embedded WebP bytes of a plush character's body texture by its
/// catalog filename (e.g. `"nexo-body.webp"`).
pub(super) fn body_bytes(file: &str) -> Option<&'static [u8]> {
    Some(match file {
        "nexo-body.webp" => include_bytes!("../../assets/bloub/nexo-body.webp"),
        "vita-body.webp" => include_bytes!("../../assets/bloub/vita-body.webp"),
        "cloe-body.webp" => include_bytes!("../../assets/bloub/cloe-body.webp"),
        "malu-body.webp" => include_bytes!("../../assets/bloub/malu-body.webp"),
        "yoshi-body.webp" => include_bytes!("../../assets/bloub/yoshi-body.webp"),
        "fred-body.webp" => include_bytes!("../../assets/bloub/fred-body.webp"),
        _ => return None,
    })
}

/// Every embeddable body filename, for tests and cache warming.
#[cfg(test)]
pub(super) const BODY_FILES: [&str; 6] = [
    "nexo-body.webp",
    "vita-body.webp",
    "cloe-body.webp",
    "malu-body.webp",
    "yoshi-body.webp",
    "fred-body.webp",
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_character_body_texture_is_embedded() {
        for file in BODY_FILES {
            let bytes = body_bytes(file).unwrap_or_else(|| panic!("{file} is embedded"));
            assert!(bytes.len() > 1000, "{file} is a real texture");
            // WebP RIFF header.
            assert_eq!(&bytes[..4], b"RIFF", "{file} is a RIFF file");
            assert_eq!(&bytes[8..12], b"WEBP", "{file} is a WebP file");
        }
        assert!(body_bytes("missing.webp").is_none());
    }

    #[test]
    fn body_files_match_the_plush_catalog() {
        for character in native_code_core::bloub::PlushCharacterId::ALL {
            let c = character.character();
            assert!(
                BODY_FILES.contains(&c.body_file),
                "{} body {} is embedded",
                c.id,
                c.body_file
            );
            assert!(body_bytes(c.body_file).is_some());
        }
    }
}
