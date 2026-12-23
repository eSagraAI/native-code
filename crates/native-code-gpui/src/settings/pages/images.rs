//! Settings -> Images: enable native image generation, choose the provider and
//! default model, point at a Vault-stored API key and bound the per-turn and
//! per-call image budgets. Persists `<data>/images.json`; the key value itself
//! never enters this page or the settings file.
use super::super::widgets::{note, primary_button, status_badge};
use super::super::{Section, SettingsView};
use crate::input::Input;
use crate::theme::*;
use gpui::{AnyElement, Context, Entity, Hsla, SharedString, div, prelude::*, px};
use native_code_core::image::{self, Config, Provider};
use std::path::PathBuf;

#[derive(Clone, Debug, Default)]
pub(crate) struct ImagesState {
    pub config: Config,
    pub loaded: bool,
    pub load_error: Option<String>,
    pub error: Option<String>,
    pub notice: Option<String>,
}

const FIELD_MODEL: &str = "images-model";
const FIELD_KEY: &str = "images-api-key";
const FIELD_BASE: &str = "images-base-url";

fn field_spec(key: &str) -> (&'static str, String) {
    match key {
        FIELD_MODEL => ("Default model", Provider::OpenAi.default_model().to_owned()),
        FIELD_KEY => (
            "API key (Vault reference)",
            "vault:openai-images".to_owned(),
        ),
        FIELD_BASE => (
            "Base URL (optional)",
            "https://api.openai.com/v1".to_owned(),
        ),
        _ => ("Value", String::new()),
    }
}

fn status_badge_for(config: &Config) -> (SharedString, Hsla) {
    if !config.enabled {
        ("Disabled".into(), content(0.5))
    } else if config.validate().is_err() {
        ("Invalid settings".into(), status_fail())
    } else if !config.configured() {
        ("Needs Vault key".into(), status_warn())
    } else {
        ("Ready".into(), status_ok())
    }
}

fn limit_options(min: u32, max: u32) -> Vec<(String, SharedString, Option<AnyElement>)> {
    (min..=max)
        .map(|value| {
            (
                value.to_string(),
                SharedString::from(value.to_string()),
                None,
            )
        })
        .collect()
}

impl SettingsView {
    fn images_root(&self) -> Result<PathBuf, String> {
        if let Some(dir) = &self.ctx.data_dir {
            return Ok(dir.clone());
        }
        if let Some(service) = image::global() {
            return Ok(service.root().to_path_buf());
        }
        Err("The settings data folder is unavailable on this machine.".into())
    }

    fn images_input(&mut self, key: &'static str, cx: &mut Context<Self>) -> Entity<Input> {
        if let Some(input) = self.fields.get(key) {
            return input.clone();
        }
        let (label, placeholder) = field_spec(key);
        let input = cx.new(|cx| {
            let mut input = Input::field(label, placeholder, content(0.35), cx);
            input.set_font_size(12.);
            input
        });
        self.fields.insert(key.to_owned(), input.clone());
        input
    }

    fn images_field(&mut self, key: &'static str, cx: &mut Context<Self>) -> AnyElement {
        let input = self.images_input(key, cx);
        let selector = format!("settings-{key}");
        div()
            .debug_selector(move || selector.clone())
            .w(px(280.))
            .h(px(30.))
            .flex()
            .items_center()
            .rounded_md()
            .border_1()
            .border_color(content(0.12))
            .bg(content(0.03))
            .px(px(8.))
            .child(input)
            .into_any_element()
    }

    fn images_value(&self, key: &str, cx: &Context<Self>) -> String {
        self.fields
            .get(key)
            .map(|input| input.read(cx).content.to_string())
            .unwrap_or_default()
    }

    fn images_set_field(&mut self, key: &'static str, text: &str, cx: &mut Context<Self>) {
        if self.images_value(key, cx) == text {
            return;
        }
        let input = self.images_input(key, cx);
        input.update(cx, |input, cx| input.set_text(text.to_owned(), cx));
    }

    fn images_seed_fields(&mut self, cx: &mut Context<Self>) {
        let config = self.images.config.clone();
        self.images_set_field(FIELD_MODEL, &config.model, cx);
        self.images_set_field(FIELD_KEY, &config.api_key_ref, cx);
        self.images_set_field(FIELD_BASE, &config.base_url, cx);
    }

    fn images_form_config(&mut self, cx: &mut Context<Self>) -> Config {
        let mut config = self.images.config.clone();
        config.model = self.images_value(FIELD_MODEL, cx).trim().to_owned();
        config.api_key_ref = self.images_value(FIELD_KEY, cx).trim().to_owned();
        config.base_url = self.images_value(FIELD_BASE, cx).trim().to_owned();
        config
    }

    fn images_persist(&mut self, config: Config, notice: &str, cx: &mut Context<Self>) -> bool {
        let result = self
            .images_root()
            .and_then(|root| image::save_at(&root, &config));
        match result {
            Ok(()) => {
                self.images.config = config.normalized();
                self.images.load_error = None;
                self.images.error = None;
                self.images.notice = Some(notice.to_owned());
                self.images_seed_fields(cx);
                cx.notify();
                true
            }
            Err(error) => {
                self.images.error = Some(error);
                self.images.notice = None;
                cx.notify();
                false
            }
        }
    }

    pub(in crate::settings) fn watch_images(&mut self, cx: &mut Context<Self>) {
        if self.section != Section::Images {
            return;
        }
        if !self.images.loaded {
            self.images.loaded = true;
            self.images.error = None;
            self.images.notice = None;
            match self.images_root().and_then(|root| image::load_at(&root)) {
                Ok(config) => {
                    self.images.config = config;
                    self.images.load_error = None;
                }
                Err(error) => {
                    self.images.load_error = Some(error);
                }
            }
            self.images_seed_fields(cx);
        }
        cx.notify();
    }

    pub(in crate::settings) fn leave_images(&mut self, cx: &mut Context<Self>) {
        self.images = ImagesState::default();
        for key in [FIELD_MODEL, FIELD_KEY, FIELD_BASE] {
            if let Some(input) = self.fields.get(key) {
                input.update(cx, |input, cx| input.set_text(String::new(), cx));
            }
        }
    }

    fn images_save(&mut self, cx: &mut Context<Self>) {
        let config = self.images_form_config(cx);
        self.images_persist(config, "Image settings saved.", cx);
    }

    fn images_set_enabled(&mut self, on: bool, cx: &mut Context<Self>) {
        let mut config = self.images_form_config(cx);
        config.enabled = on;
        let notice = if on {
            "Image generation enabled."
        } else {
            "Image generation disabled."
        };
        self.images_persist(config, notice, cx);
    }

    fn images_set_provider(&mut self, value: String, cx: &mut Context<Self>) {
        let Some(provider) = Provider::from_id(&value) else {
            return;
        };
        let old_default = self.images.config.provider.default_model();
        let mut config = self.images_form_config(cx);
        if config.provider == provider {
            return;
        }
        if config.model.trim().is_empty() || config.model.trim() == old_default {
            config.model = provider.default_model().to_owned();
        }
        config.provider = provider;
        self.images_persist(config, &format!("{} selected.", provider.label()), cx);
    }

    fn images_set_limit(&mut self, key: bool, value: String, cx: &mut Context<Self>) {
        let Ok(limit) = value.parse::<u32>() else {
            return;
        };
        let mut config = self.images_form_config(cx);
        if key {
            config.max_per_turn = limit;
        } else {
            config.max_per_call = limit;
        }
        self.images_persist(config, "Image limits saved.", cx);
    }

    pub(super) fn images_page(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut page = Vec::new();
        if let Some(error) = self.images.load_error.clone() {
            page.push(note(error));
        }
        if let Some(error) = self.images.error.clone() {
            page.push(note(error));
        }
        if let Some(notice) = self.images.notice.clone() {
            page.push(note(notice));
        }

        let config = self.images.config.clone();
        let (badge_label, badge_tint) = status_badge_for(&config);
        let generated = self
            .images_root()
            .map(|root| {
                root.join(image::GENERATED_DIR)
                    .to_string_lossy()
                    .into_owned()
            })
            .unwrap_or_else(|_| "<data>/generated".into());
        let key_summary = if config.configured() {
            format!(
                "API key reference: {} (stored in the Vault; never shown here).",
                config.api_key_ref
            )
        } else {
            "No API key reference yet. Add the key in Settings -> Vault, then reference it here."
                .to_owned()
        };
        let enabled = config.enabled;
        let toggle = self.toggle(
            "images-enabled-toggle",
            "Enable image generation",
            enabled,
            false,
            cx,
            |this, on, cx| this.images_set_enabled(on, cx),
        );
        let status_badge = status_badge(badge_label, badge_tint, true);
        let status_row = self.row(
            Some("images-status"),
            false,
            "Image tools",
            Some(format!("{key_summary} Images are saved under {generated}/.").into()),
            vec![status_badge],
        );
        page.push(self.group(
            Some("images-enabled"),
            true,
            "Image generation",
            Some(
                "Expose generate_image and edit_image to threads and Bots. Off by default until a provider and Vault key are configured."
                    .into(),
            ),
            None,
            vec![
                self.row(
                    Some("images-enabled-toggle"),
                    true,
                    "Enable image generation",
                    Some(
                        "When off, agents receive no image tools and image cards are not produced."
                            .into(),
                    ),
                    vec![toggle],
                ),
                status_row,
            ],
        ));

        let provider_label = config.provider.label().to_owned();
        let provider_select = self.select(
            "images-provider",
            "Image provider",
            config.provider.id(),
            Provider::ALL
                .into_iter()
                .map(|provider| {
                    (
                        provider.id().to_owned(),
                        SharedString::from(provider.label()),
                        None,
                    )
                })
                .collect(),
            Some(180.),
            cx,
            |this, value, cx| this.images_set_provider(value, cx),
        );
        let model_default = config.provider.default_model();
        let model_field = self.images_field(FIELD_MODEL, cx);
        let key_field = self.images_field(FIELD_KEY, cx);
        let base_field = self.images_field(FIELD_BASE, cx);
        let key_placeholder = config.provider.key_hint();
        let base_default = config.provider.default_base_url();
        let save = primary_button("images-save", "Save image settings", false)
            .on_click(cx.listener(|this, _, _, cx| this.images_save(cx)))
            .into_any_element();

        page.push(self.group(
            Some("images-provider"),
            false,
            "Provider",
            Some(format!(
                "Configured provider: {provider_label}. Keys live in the encrypted Vault; only the vault:<entry> reference is saved in images.json."
            ).into()),
            None,
            vec![
                self.row(
                    Some("images-provider-select"),
                    true,
                    "Provider",
                    Some(
                        "OpenAI Images calls the documented /images endpoints; OpenRouter and Google Gemini use their image modalities."
                            .into(),
                    ),
                    vec![provider_select],
                ),
                self.row(
                    Some("images-model"),
                    false,
                    "Default model",
                    Some(format!("Empty uses the provider default ({model_default}).").into()),
                    vec![model_field],
                ),
                self.row(
                    Some("images-api-key"),
                    false,
                    "API key (Vault reference)",
                    Some(format!(
                        "{} Literal keys are rejected; create a vault:<entry> reference in Settings -> Vault."
                        , key_placeholder
                    ).into()),
                    vec![key_field],
                ),
                self.row(
                    Some("images-base-url"),
                    false,
                    "Base URL (optional)",
                    Some(format!("Leave empty to use {base_default}.").into()),
                    vec![base_field],
                ),
                div()
                    .px_4()
                    .py(px(12.))
                    .flex()
                    .justify_end()
                    .gap_2()
                    .child(save)
                    .into_any_element(),
            ],
        ));

        let max_turn = self.select(
            "images-max-turn",
            "Max images per turn",
            &config.max_per_turn.to_string(),
            limit_options(image::MAX_PER_TURN_MIN, image::MAX_PER_TURN_MAX),
            Some(92.),
            cx,
            |this, value, cx| this.images_set_limit(true, value, cx),
        );
        let max_call = self.select(
            "images-max-call",
            "Max images per call",
            &config.max_per_call.to_string(),
            limit_options(image::MAX_PER_CALL_MIN, image::MAX_PER_CALL_MAX),
            Some(92.),
            cx,
            |this, value, cx| this.images_set_limit(false, value, cx),
        );
        page.push(self.group(
            Some("images-limits"),
            false,
            "Limits",
            Some(
                "Budgets apply to every thread and Bot. The turn counter resets each turn; exceeding the budget returns an actionable error to the agent."
                    .into(),
            ),
            None,
            vec![
                self.row(
                    Some("images-max-turn"),
                    true,
                    "Max images per turn",
                    Some("1-10 images across one agent turn.".into()),
                    vec![max_turn],
                ),
                self.row(
                    Some("images-max-call"),
                    false,
                    "Max images per call",
                    Some("1-4 images in one generate_image or edit_image call (caps n).".into()),
                    vec![max_call],
                ),
            ],
        ));

        page.push(
            div()
                .pt_5()
                .text_size(px(11.))
                .line_height(px(16.))
                .text_color(content(0.38))
                .child(
                    "API keys are resolved from the Vault only while a tool runs and are never logged or included in errors. Prompts are sent only to the selected provider.",
                )
                .into_any_element(),
        );
        page
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{Preferences, SettingsContext};
    use gpui::{
        Bounds, TestAppContext, VisualTestContext, WindowBounds, WindowOptions, point, px, size,
    };

    fn window(dir: PathBuf, cx: &mut TestAppContext) -> gpui::WindowHandle<SettingsView> {
        let context = SettingsContext {
            data_dir: Some(dir),
            ..Default::default()
        };
        let window = cx.update(|cx| {
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        point(px(0.), px(0.)),
                        size(px(1200.), px(3200.)),
                    ))),
                    ..Default::default()
                },
                |_, cx| {
                    cx.new(|cx| {
                        let mut view = SettingsView::new(
                            Section::Images,
                            Preferences::default(),
                            context.clone(),
                            cx,
                        );
                        view.discovery_task = None;
                        view.discovery_loading = false;
                        view
                    })
                },
            )
            .unwrap()
        });
        cx.refresh().unwrap();
        cx.run_until_parked();
        window
    }

    fn click(visual: &mut VisualTestContext, selector: &'static str) {
        let bounds = visual
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} should be rendered"));
        visual.simulate_click(bounds.center(), Default::default());
        visual.run_until_parked();
    }

    #[gpui::test]
    fn images_form_renders_saves_and_round_trips(cx: &mut TestAppContext) {
        let dir = std::env::temp_dir().join(format!(
            "nc-images-settings-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let window = window(dir.clone(), cx);
        let visual = &mut VisualTestContext::from_window(window.into(), cx);
        visual.run_until_parked();

        for selector in [
            "settings-page-header",
            "settings-group-images-enabled",
            "settings-toggle-images-enabled-toggle",
            "settings-select-images-provider",
            "settings-select-images-max-turn",
            "settings-select-images-max-call",
            "settings-images-model",
            "settings-images-api-key",
            "settings-images-base-url",
            "settings-button-label-Save image settings",
        ] {
            assert!(
                visual.debug_bounds(selector).is_some(),
                "{selector} should be rendered in Settings -> Images"
            );
        }

        // Changing the provider through the rendered select updates the model
        // default and persists immediately.
        click(visual, "settings-select-images-provider");
        click(visual, "settings-option-images-provider-1");
        let saved = image::load_at(&dir).unwrap();
        assert_eq!(saved.provider, Provider::OpenRouter);
        assert_eq!(saved.model, Provider::OpenRouter.default_model());

        // Saving text fields through the form persists the Vault reference and
        // limits; literal secrets are rejected with an error notice.
        window
            .update(visual, |view, _, cx| {
                view.images_set_field(FIELD_MODEL, "google/gemini-2.5-flash-image", cx);
                view.images_set_field(FIELD_KEY, "sk-literal-secret", cx);
                view.images_save(cx);
            })
            .unwrap();
        visual.run_until_parked();
        assert!(image::load_at(&dir).unwrap().api_key_ref.is_empty());
        assert!(
            visual
                .debug_bounds("settings-group-images-provider")
                .is_some()
        );

        window
            .update(visual, |view, _, cx| {
                view.images_set_field(FIELD_KEY, "vault:images-test", cx);
                view.images_set_field(FIELD_BASE, "", cx);
                view.images_save(cx);
            })
            .unwrap();
        visual.run_until_parked();
        let saved = image::load_at(&dir).unwrap();
        assert_eq!(saved.api_key_ref, "vault:images-test");
        assert_eq!(saved.model, "google/gemini-2.5-flash-image");
        assert!(!saved.enabled);
        assert!(!saved.available());

        // Toggle enable and amend a limit through the rendered select.
        click(visual, "settings-toggle-images-enabled-toggle");
        click(visual, "settings-select-images-max-turn");
        click(visual, "settings-option-images-max-turn-9");
        let saved = image::load_at(&dir).unwrap();
        assert!(saved.enabled);
        assert!(saved.configured());
        assert!(saved.available());
        assert_eq!(saved.max_per_turn, 10);
        assert_eq!(saved.max_per_call, image::DEFAULT_MAX_PER_CALL);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
