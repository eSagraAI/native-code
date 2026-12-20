//! Exportable/importable theme files (fase P2 — delight visual): the
//! Appearance settings as a versioned JSON document that users can save,
//! share and re-import.
//!
//! The schema is validated on import: the format tag, the version, every
//! range and every enum id. An invalid file is rejected with a legible error
//! and changes nothing; a valid file round-trips exactly.

use serde::{Deserialize, Serialize};

use crate::backdrop::BackdropKind;

/// The `format` tag every theme file carries.
pub const FORMAT: &str = "native-code-theme";
/// The schema version this build writes and reads.
pub const VERSION: u32 = 1;

/// The chat text scale range, in percent, in steps of 5.
pub const TEXT_SCALE_MIN: u32 = 90;
pub const TEXT_SCALE_MAX: u32 = 130;
pub const TEXT_SCALE_STEP: u32 = 5;

/// A custom chat background inside a theme file. The image itself is not
/// embedded: the path points at a local file (usually one already copied
/// into the app's data dir), and a missing file degrades gracefully.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThemeBackground {
    pub path: String,
    /// Effect id: "none", "dither", "ascii", "halftone", "scanlines",
    /// "gradient-blur".
    pub effect: String,
    /// Scope id: "empty" or "all".
    pub scope: String,
    /// 5..=65, percent.
    pub empty_opacity: u32,
    /// 5..=65, percent.
    pub session_opacity: u32,
    /// 0..=100: the readability veil dimmed over the image.
    pub dim: u32,
}

/// The versioned theme document. Field ranges are validated by
/// [`ThemeFile::validate`]; the GPUI crate maps it to and from the live
/// preferences.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThemeFile {
    pub format: String,
    pub version: u32,
    #[serde(default)]
    pub name: String,
    /// "system", "dark" or "light".
    pub theme: String,
    pub workspace_theme: String,
    /// `#rrggbb`, or `null` for the workspace theme's own accent.
    pub accent_color: Option<String>,
    /// 0..=360.
    pub hue: u32,
    /// 0..=100.
    pub saturation: u32,
    /// 0..=30.
    pub dark_lightness: u32,
    /// "default", "colorblind" or "high-contrast".
    pub diff_palette: String,
    /// BackdropKind id.
    pub chat_backdrop: String,
    /// 0..=100.
    pub chat_backdrop_intensity: u32,
    /// 90..=130 in steps of 5.
    pub chat_text_scale: u32,
    pub chat_background: Option<ThemeBackground>,
}

/// Why a theme file was rejected. Every variant reads as a legible sentence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ThemeError {
    /// Not JSON, or JSON that does not match the schema's types.
    Malformed(String),
    /// The `format` tag is missing or different.
    WrongFormat,
    /// A newer schema than this build understands.
    UnsupportedVersion(u32),
    /// A field outside its range or enum.
    InvalidField(&'static str, String),
}

impl std::fmt::Display for ThemeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Malformed(detail) => write!(f, "This file is not a valid theme: {detail}"),
            Self::WrongFormat => write!(
                f,
                "This file is not a Native Code theme (expected \"format\": \"{FORMAT}\")."
            ),
            Self::UnsupportedVersion(version) => write!(
                f,
                "This theme uses schema version {version}, but this build reads up to version {VERSION}."
            ),
            Self::InvalidField(field, reason) => write!(f, "Invalid {field}: {reason}"),
        }
    }
}

impl std::error::Error for ThemeError {}

fn invalid(field: &'static str, reason: impl Into<String>) -> ThemeError {
    ThemeError::InvalidField(field, reason.into())
}

impl ThemeFile {
    /// Validate every field's range and enum id.
    pub fn validate(&self) -> Result<(), ThemeError> {
        if self.format != FORMAT {
            return Err(ThemeError::WrongFormat);
        }
        if self.version > VERSION {
            return Err(ThemeError::UnsupportedVersion(self.version));
        }
        if !matches!(self.theme.as_str(), "system" | "dark" | "light") {
            return Err(invalid(
                "theme",
                "expected \"system\", \"dark\" or \"light\"",
            ));
        }
        if self.workspace_theme.trim().is_empty() || self.workspace_theme.len() > 64 {
            return Err(invalid(
                "workspace_theme",
                "expected a non-empty palette id (at most 64 characters)",
            ));
        }
        if let Some(hex) = &self.accent_color {
            let valid = hex.len() == 7
                && hex
                    .strip_prefix('#')
                    .is_some_and(|h| h.chars().all(|c| c.is_ascii_hexdigit()));
            if !valid {
                return Err(invalid("accent_color", "expected \"#rrggbb\" or null"));
            }
        }
        if self.hue > 360 {
            return Err(invalid("hue", "expected 0..=360"));
        }
        if self.saturation > 100 {
            return Err(invalid("saturation", "expected 0..=100"));
        }
        if self.dark_lightness > 30 {
            return Err(invalid("dark_lightness", "expected 0..=30"));
        }
        if !matches!(
            self.diff_palette.as_str(),
            "default" | "colorblind" | "high-contrast"
        ) {
            return Err(invalid(
                "diff_palette",
                "expected \"default\", \"colorblind\" or \"high-contrast\"",
            ));
        }
        if BackdropKind::from_id(&self.chat_backdrop).is_none() {
            return Err(invalid(
                "chat_backdrop",
                format!(
                    "unknown backdrop \"{}\" (expected one of: {})",
                    self.chat_backdrop,
                    BackdropKind::ALL
                        .iter()
                        .map(|kind| kind.id())
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            ));
        }
        if self.chat_backdrop_intensity > 100 {
            return Err(invalid("chat_backdrop_intensity", "expected 0..=100"));
        }
        if !(TEXT_SCALE_MIN..=TEXT_SCALE_MAX).contains(&self.chat_text_scale)
            || !self.chat_text_scale.is_multiple_of(TEXT_SCALE_STEP)
        {
            return Err(invalid(
                "chat_text_scale",
                format!(
                    "expected {TEXT_SCALE_MIN}..={TEXT_SCALE_MAX} in steps of {TEXT_SCALE_STEP}"
                ),
            ));
        }
        if let Some(background) = &self.chat_background {
            background.validate()?;
        }
        Ok(())
    }
}

impl ThemeBackground {
    fn validate(&self) -> Result<(), ThemeError> {
        if self.path.trim().is_empty() {
            return Err(invalid("chat_background.path", "expected a non-empty path"));
        }
        // The effect and scope ids mirror project_appearance's Effect/Scope.
        if !matches!(
            self.effect.as_str(),
            "none" | "dither" | "ascii" | "halftone" | "scanlines" | "gradient-blur"
        ) {
            return Err(invalid(
                "chat_background.effect",
                format!("unknown effect \"{}\"", self.effect),
            ));
        }
        if !matches!(self.scope.as_str(), "empty" | "all") {
            return Err(invalid(
                "chat_background.scope",
                "expected \"empty\" or \"all\"",
            ));
        }
        for (field, value) in [
            ("chat_background.empty_opacity", self.empty_opacity),
            ("chat_background.session_opacity", self.session_opacity),
        ] {
            if !(5..=65).contains(&value) {
                return Err(invalid(field, "expected 5..=65"));
            }
        }
        if self.dim > 100 {
            return Err(invalid("chat_background.dim", "expected 0..=100"));
        }
        Ok(())
    }
}

/// Parse and validate a theme file. Reads the format tag and version before
/// deserializing so a wrong or newer file gets a precise error.
pub fn parse(json: &str) -> Result<ThemeFile, ThemeError> {
    let value: serde_json::Value =
        serde_json::from_str(json).map_err(|e| ThemeError::Malformed(e.to_string()))?;
    match value.get("format").and_then(|format| format.as_str()) {
        Some(FORMAT) => {}
        _ => return Err(ThemeError::WrongFormat),
    }
    if let Some(version) = value.get("version").and_then(|version| version.as_u64()) {
        if version > u64::from(VERSION) {
            return Err(ThemeError::UnsupportedVersion(version as u32));
        }
    }
    let file: ThemeFile =
        serde_json::from_value(value).map_err(|e| ThemeError::Malformed(e.to_string()))?;
    file.validate()?;
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn example() -> ThemeFile {
        ThemeFile {
            format: FORMAT.into(),
            version: VERSION,
            name: "Midnight".into(),
            theme: "dark".into(),
            workspace_theme: "default".into(),
            accent_color: Some("#4da3f5".into()),
            hue: 220,
            saturation: 18,
            dark_lightness: 8,
            diff_palette: "default".into(),
            chat_backdrop: "starfield".into(),
            chat_backdrop_intensity: 40,
            chat_text_scale: 110,
            chat_background: Some(ThemeBackground {
                path: "/data/backgrounds/backdrop-1.png".into(),
                effect: "gradient-blur".into(),
                scope: "all".into(),
                empty_opacity: 24,
                session_opacity: 30,
                dim: 35,
            }),
        }
    }

    #[test]
    fn a_valid_file_round_trips_exactly() {
        let file = example();
        let json = serde_json::to_string_pretty(&file).unwrap();
        let parsed = parse(&json).unwrap();
        assert_eq!(parsed, file);
        // Without the optional background too.
        let mut bare = example();
        bare.chat_background = None;
        bare.accent_color = None;
        let json = serde_json::to_string(&bare).unwrap();
        assert_eq!(parse(&json).unwrap(), bare);
    }

    #[test]
    fn malformed_and_wrong_files_are_rejected_with_legible_errors() {
        // Not JSON at all.
        let error = parse("not json").unwrap_err();
        assert!(matches!(error, ThemeError::Malformed(_)));
        assert!(error.to_string().contains("not a valid theme"));
        // JSON but not a theme file.
        assert_eq!(parse("{}").unwrap_err(), ThemeError::WrongFormat);
        assert_eq!(
            parse(r#"{"format":"other-app","version":1}"#).unwrap_err(),
            ThemeError::WrongFormat
        );
        // A newer schema than this build reads.
        let mut newer = serde_json::to_value(example()).unwrap();
        newer["version"] = serde_json::json!(99);
        assert_eq!(
            parse(&newer.to_string()).unwrap_err(),
            ThemeError::UnsupportedVersion(99)
        );
        // Right tag, wrong types.
        let mut wrong_types = serde_json::to_value(example()).unwrap();
        wrong_types["hue"] = serde_json::json!("high");
        assert!(matches!(
            parse(&wrong_types.to_string()).unwrap_err(),
            ThemeError::Malformed(_)
        ));
    }

    #[test]
    fn out_of_range_fields_are_rejected_one_by_one() {
        let mut file = example();
        type Mutation = (&'static str, Box<dyn Fn(&mut ThemeFile)>);
        let cases: Vec<Mutation> = vec![
            ("theme", Box::new(|f| f.theme = "blue".into())),
            (
                "workspace_theme",
                Box::new(|f| f.workspace_theme = "  ".into()),
            ),
            (
                "accent_color",
                Box::new(|f| f.accent_color = Some("#12345".into())),
            ),
            (
                "accent_color",
                Box::new(|f| f.accent_color = Some("123456".into())),
            ),
            ("hue", Box::new(|f| f.hue = 361)),
            ("saturation", Box::new(|f| f.saturation = 101)),
            ("dark_lightness", Box::new(|f| f.dark_lightness = 31)),
            ("diff_palette", Box::new(|f| f.diff_palette = "neon".into())),
            (
                "chat_backdrop",
                Box::new(|f| f.chat_backdrop = "aurora".into()),
            ),
            (
                "chat_backdrop_intensity",
                Box::new(|f| f.chat_backdrop_intensity = 101),
            ),
            ("chat_text_scale", Box::new(|f| f.chat_text_scale = 85)),
            ("chat_text_scale", Box::new(|f| f.chat_text_scale = 135)),
            // In range but off the step.
            ("chat_text_scale", Box::new(|f| f.chat_text_scale = 97)),
        ];
        for (field, break_it) in cases {
            let mut broken = file.clone();
            break_it(&mut broken);
            let json = serde_json::to_string(&broken).unwrap();
            match parse(&json).unwrap_err() {
                ThemeError::InvalidField(actual, _) => {
                    assert_eq!(actual, field, "case {field}")
                }
                other => panic!("case {field}: expected InvalidField, got {other:?}"),
            }
        }
        // Background fields.
        let mut broken = example();
        broken.chat_background.as_mut().unwrap().effect = "spin".into();
        assert!(matches!(
            parse(&serde_json::to_string(&broken).unwrap()).unwrap_err(),
            ThemeError::InvalidField("chat_background.effect", _)
        ));
        let mut broken = example();
        broken.chat_background.as_mut().unwrap().scope = "some".into();
        assert!(matches!(
            parse(&serde_json::to_string(&broken).unwrap()).unwrap_err(),
            ThemeError::InvalidField("chat_background.scope", _)
        ));
        let mut broken = example();
        broken.chat_background.as_mut().unwrap().session_opacity = 70;
        assert!(matches!(
            parse(&serde_json::to_string(&broken).unwrap()).unwrap_err(),
            ThemeError::InvalidField("chat_background.session_opacity", _)
        ));
        let mut broken = example();
        broken.chat_background.as_mut().unwrap().dim = 140;
        assert!(matches!(
            parse(&serde_json::to_string(&broken).unwrap()).unwrap_err(),
            ThemeError::InvalidField("chat_background.dim", _)
        ));
        let mut broken = example();
        broken.chat_background.as_mut().unwrap().path = " ".into();
        assert!(matches!(
            parse(&serde_json::to_string(&broken).unwrap()).unwrap_err(),
            ThemeError::InvalidField("chat_background.path", _)
        ));
        // Every error reads as a sentence.
        file.chat_text_scale = 200;
        let error = file.validate().unwrap_err();
        assert!(error.to_string().contains("chat_text_scale"));
    }

    #[test]
    fn boundary_values_are_accepted() {
        let mut file = example();
        file.hue = 360;
        file.saturation = 100;
        file.dark_lightness = 30;
        file.chat_backdrop_intensity = 100;
        file.chat_text_scale = TEXT_SCALE_MIN;
        file.validate().unwrap();
        file.chat_text_scale = TEXT_SCALE_MAX;
        file.validate().unwrap();
        let background = file.chat_background.as_mut().unwrap();
        background.empty_opacity = 5;
        background.session_opacity = 65;
        background.dim = 100;
        file.validate().unwrap();
        // Every backdrop kind id validates.
        for kind in BackdropKind::ALL {
            file.chat_backdrop = kind.id().into();
            file.validate().unwrap();
        }
    }
}
