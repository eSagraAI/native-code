//! Mapping between the live [`Preferences`] and the versioned theme file
//! (`native_code_core::theme_file`). Export builds a file from the current
//! Appearance settings; import validates and applies one. Anything the core
//! validator already rejected never reaches here.

use native_code_core::{
    backdrop::BackdropKind,
    theme_file::{FORMAT, ThemeBackground, ThemeError, ThemeFile, VERSION},
};

use super::{Preferences, palettes::PALETTES};

/// The current Appearance settings as an exportable theme file.
pub(crate) fn theme_file_from_preferences(p: &Preferences) -> ThemeFile {
    ThemeFile {
        format: FORMAT.into(),
        version: VERSION,
        name: String::new(),
        theme: p.theme.clone(),
        workspace_theme: p.workspace_theme.clone(),
        accent_color: p.accent_color.clone(),
        hue: p.theme_hue,
        saturation: p.theme_saturation,
        dark_lightness: p.theme_dark_lightness,
        diff_palette: p.diff_palette.clone(),
        chat_backdrop: p.chat_backdrop_kind().id().into(),
        chat_backdrop_intensity: p.chat_backdrop_intensity.min(100),
        chat_text_scale: Preferences::normalize_chat_text_scale(p.chat_text_scale),
        chat_background: p.chat_background.as_ref().map(|path| ThemeBackground {
            path: path.clone(),
            effect: p.chat_background_effect.clone(),
            scope: p.chat_background_scope.clone(),
            empty_opacity: p.chat_background_empty,
            session_opacity: p.chat_background_session,
            dim: p.chat_background_dim.min(100),
        }),
    }
}

/// Apply a validated theme file onto the preferences. Unknown palette ids are
/// rejected with a legible error; nothing is mutated on failure.
pub(crate) fn apply_theme_file(file: &ThemeFile, p: &mut Preferences) -> Result<(), ThemeError> {
    if !PALETTES.iter().any(|(id, ..)| *id == file.workspace_theme) {
        return Err(ThemeError::InvalidField(
            "workspace_theme",
            format!("unknown palette \"{}\"", file.workspace_theme),
        ));
    }
    let mut next = p.clone();
    next.theme = file.theme.clone();
    next.workspace_theme = file.workspace_theme.clone();
    next.accent_color = file.accent_color.clone();
    next.theme_hue = file.hue;
    next.theme_saturation = file.saturation;
    next.theme_dark_lightness = file.dark_lightness;
    next.diff_palette = file.diff_palette.clone();
    next.chat_backdrop = BackdropKind::from_id(&file.chat_backdrop)
        .unwrap_or_default()
        .id()
        .into();
    next.chat_backdrop_intensity = file.chat_backdrop_intensity.min(100);
    next.chat_text_scale = Preferences::normalize_chat_text_scale(file.chat_text_scale);
    let defaults = Preferences::default();
    match &file.chat_background {
        Some(background) => {
            next.chat_background = Some(background.path.clone());
            next.chat_background_effect = background.effect.clone();
            next.chat_background_scope = background.scope.clone();
            next.chat_background_empty = background.empty_opacity;
            next.chat_background_session = background.session_opacity;
            next.chat_background_dim = background.dim.min(100);
        }
        None => {
            next.chat_background = None;
            next.chat_background_effect = defaults.chat_background_effect;
            next.chat_background_scope = defaults.chat_background_scope;
            next.chat_background_empty = defaults.chat_background_empty;
            next.chat_background_session = defaults.chat_background_session;
            next.chat_background_dim = defaults.chat_background_dim;
        }
    }
    *p = next;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn export_import_round_trips_the_appearance_fields() {
        let prefs = Preferences {
            theme: "light".into(),
            workspace_theme: "moss".into(),
            accent_color: Some("#6fbf73".into()),
            theme_hue: 120,
            theme_saturation: 30,
            theme_dark_lightness: 12,
            diff_palette: "colorblind".into(),
            chat_backdrop: "topography".into(),
            chat_backdrop_intensity: 55,
            chat_text_scale: 115,
            chat_background: Some("/data/backgrounds/a.png".into()),
            chat_background_effect: "halftone".into(),
            chat_background_scope: "empty".into(),
            chat_background_empty: 30,
            chat_background_session: 45,
            chat_background_dim: 60,
            ..Default::default()
        };

        let file = theme_file_from_preferences(&prefs);
        // The exported file is valid on its own.
        file.validate().unwrap();
        let json = serde_json::to_string_pretty(&file).unwrap();
        let parsed = native_code_core::theme_file::parse(&json).unwrap();
        assert_eq!(parsed, file);

        let mut restored = Preferences::default();
        apply_theme_file(&parsed, &mut restored).unwrap();
        assert_eq!(restored.theme, prefs.theme);
        assert_eq!(restored.workspace_theme, prefs.workspace_theme);
        assert_eq!(restored.accent_color, prefs.accent_color);
        assert_eq!(restored.theme_hue, prefs.theme_hue);
        assert_eq!(restored.theme_saturation, prefs.theme_saturation);
        assert_eq!(restored.theme_dark_lightness, prefs.theme_dark_lightness);
        assert_eq!(restored.diff_palette, prefs.diff_palette);
        assert_eq!(restored.chat_backdrop, prefs.chat_backdrop);
        assert_eq!(
            restored.chat_backdrop_intensity,
            prefs.chat_backdrop_intensity
        );
        assert_eq!(restored.chat_text_scale, prefs.chat_text_scale);
        assert_eq!(restored.chat_background, prefs.chat_background);
        assert_eq!(
            restored.chat_background_effect,
            prefs.chat_background_effect
        );
        assert_eq!(restored.chat_background_scope, prefs.chat_background_scope);
        assert_eq!(restored.chat_background_empty, prefs.chat_background_empty);
        assert_eq!(
            restored.chat_background_session,
            prefs.chat_background_session
        );
        assert_eq!(restored.chat_background_dim, prefs.chat_background_dim);
    }

    #[test]
    fn a_file_without_background_clears_it() {
        let mut prefs = Preferences {
            chat_background: Some("/data/backgrounds/a.png".into()),
            chat_background_dim: 70,
            ..Default::default()
        };
        let mut file = theme_file_from_preferences(&prefs);
        file.chat_background = None;
        apply_theme_file(&file, &mut prefs).unwrap();
        assert_eq!(prefs.chat_background, None);
        assert_eq!(
            prefs.chat_background_dim,
            Preferences::default().chat_background_dim
        );
    }

    #[test]
    fn an_unknown_palette_is_rejected_without_mutating() {
        let mut prefs = Preferences::default();
        let before = prefs.clone();
        let mut file = theme_file_from_preferences(&prefs);
        file.workspace_theme = "neon".into();
        let error = apply_theme_file(&file, &mut prefs).unwrap_err();
        assert!(error.to_string().contains("workspace_theme"));
        assert_eq!(prefs, before, "a rejected file changes nothing");
    }

    #[test]
    fn corrupt_saved_values_export_normalized() {
        let prefs = Preferences {
            chat_backdrop: "aurora".into(),
            chat_text_scale: 777,
            chat_backdrop_intensity: 400,
            ..Default::default()
        };
        let file = theme_file_from_preferences(&prefs);
        assert_eq!(file.chat_backdrop, "none");
        assert_eq!(file.chat_text_scale, 130);
        assert_eq!(file.chat_backdrop_intensity, 100);
        file.validate().unwrap();
    }
}
