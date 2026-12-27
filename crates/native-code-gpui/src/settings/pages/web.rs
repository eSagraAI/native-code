//! Settings -> Web: choose the search and page-reading providers, point each
//! at a Vault-stored API key (`vault:<entry>` references only) and test the
//! connection. DuckDuckGo + the built-in HTTP reader are the defaults and
//! need no key, so a fresh install works without visiting this page.
use super::super::widgets::{
    Tone, field, notice, primary_button, secondary_button, status_badge, titled,
};
use super::super::{Section, SettingsView};
use crate::input::Input;
use crate::theme::*;
use gpui::{AnyElement, Context, Entity, Hsla, SharedString, div, prelude::*, px};
use native_code_core::web::{
    self, Config, FetchProvider, KeySlot, ProviderAccess, SearchProvider, TestReport, WebService,
};
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WebTestKind {
    Search,
    Fetch,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct WebState {
    pub config: Config,
    pub loaded: bool,
    pub load_error: Option<String>,
    pub error: Option<String>,
    pub notice: Option<String>,
    pub testing: Option<WebTestKind>,
    pub test_result: Option<TestReport>,
    pub test_generation: u64,
}

fn slot_field_key(slot: KeySlot) -> &'static str {
    match slot {
        KeySlot::Brave => "web-key-brave",
        KeySlot::Serper => "web-key-serper",
        KeySlot::Tavily => "web-key-tavily",
        KeySlot::Exa => "web-key-exa",
        KeySlot::TinyFish => "web-key-tinyfish",
        KeySlot::Firecrawl => "web-key-firecrawl",
        KeySlot::Jina => "web-key-jina",
    }
}

fn search_summary(provider: SearchProvider) -> &'static str {
    match provider {
        SearchProvider::DuckDuckGo => {
            "Keyless HTML/Lite endpoint; free with no account. May ask for a bot challenge under heavy use."
        }
        SearchProvider::ExaMcp => {
            "Hosted Exa MCP endpoint. Works without a key at a free rate limit; an Exa API key raises it."
        }
        SearchProvider::Brave => "Brave Search API. Needs an API key stored in the Vault.",
        SearchProvider::Serper => {
            "Google SERP API via Serper. Needs an API key stored in the Vault."
        }
        SearchProvider::Tavily => "Tavily Search API. Needs an API key stored in the Vault.",
        SearchProvider::Exa => "Exa REST Search API. Needs an API key stored in the Vault.",
        SearchProvider::TinyFish => "TinyFish Search API. Needs an API key stored in the Vault.",
        SearchProvider::Firecrawl => {
            "Firecrawl search. Works without a key at a lower rate limit; an API key raises it."
        }
    }
}

fn fetch_summary(provider: FetchProvider) -> &'static str {
    match provider {
        FetchProvider::Http => {
            "Built-in reader: static HTML and text to clean Markdown. No JavaScript, no key; blocks local/private addresses."
        }
        FetchProvider::Firecrawl => {
            "Firecrawl scrape: renders pages to Markdown. Works without a key at a lower rate limit."
        }
        FetchProvider::Tavily => "Tavily Extract. Needs an API key stored in the Vault.",
        FetchProvider::Exa => "Exa Contents API. Needs an API key stored in the Vault.",
        FetchProvider::ExaMcp => {
            "Hosted Exa MCP web fetch. Works without a key at a free rate limit; an API key raises it."
        }
        FetchProvider::Jina => {
            "Jina Reader (r.jina.ai). Works without a key at a lower rate limit; an API key raises it."
        }
    }
}

fn provider_badge(
    access: ProviderAccess,
    has_reference: bool,
    ready: bool,
    invalid: bool,
) -> (SharedString, Hsla) {
    if invalid {
        return ("Check settings".into(), status_fail());
    }
    match access {
        ProviderAccess::Free => ("Ready · no key".into(), status_ok()),
        ProviderAccess::Optional => {
            if has_reference {
                ("Ready · key set".into(), status_ok())
            } else {
                ("Free tier · no key".into(), status_ok())
            }
        }
        ProviderAccess::Required => {
            if has_reference && ready {
                ("Ready · key set".into(), status_ok())
            } else {
                ("Needs API key".into(), status_warn())
            }
        }
    }
}

impl SettingsView {
    fn web_root(&self) -> Result<PathBuf, String> {
        if let Some(dir) = &self.ctx.data_dir {
            return Ok(dir.clone());
        }
        if let Some(service) = web::global() {
            return Ok(service.root().to_path_buf());
        }
        Err("The settings data folder is unavailable on this machine.".into())
    }

    fn web_input(
        &mut self,
        key: &'static str,
        placeholder: String,
        cx: &mut Context<Self>,
    ) -> Entity<Input> {
        if let Some(input) = self.fields.get(key) {
            return input.clone();
        }
        let input = cx.new(|cx| {
            let mut input = Input::field("Vault key", placeholder, content(0.35), cx);
            input.set_font_size(12.);
            input
        });
        self.fields.insert(key.to_owned(), input.clone());
        input
    }

    fn web_slot_field(&mut self, slot: KeySlot, cx: &mut Context<Self>) -> AnyElement {
        let key = slot_field_key(slot);
        let placeholder = format!("vault:{}-key", slot.id());
        let input = self.web_input(key, placeholder, cx);
        let selector = format!("settings-{key}");
        field(input)
            .debug_selector(move || selector.clone())
            .w(px(280.))
            .into_any_element()
    }

    fn web_slot_value(&self, slot: KeySlot, cx: &Context<Self>) -> String {
        self.fields
            .get(slot_field_key(slot))
            .map(|input| input.read(cx).content.to_string())
            .unwrap_or_else(|| self.web.config.keys.get(slot).to_owned())
    }

    fn web_set_slot(&mut self, slot: KeySlot, text: &str, cx: &mut Context<Self>) {
        if self.web_slot_value(slot, cx) == text {
            return;
        }
        let key = slot_field_key(slot);
        let input = self.web_input(key, format!("vault:{}-key", slot.id()), cx);
        input.update(cx, |input, cx| input.set_text(text.to_owned(), cx));
    }

    fn web_seed_fields(&mut self, cx: &mut Context<Self>) {
        let config = self.web.config.clone();
        for slot in KeySlot::ALL {
            let value = config.keys.get(slot).to_owned();
            self.web_set_slot(slot, &value, cx);
        }
    }

    fn web_form_config(&mut self, cx: &mut Context<Self>) -> Config {
        let mut config = self.web.config.clone();
        for slot in KeySlot::ALL {
            let value = self.web_slot_value(slot, cx).trim().to_owned();
            config.keys.set(slot, value);
        }
        config
    }

    fn web_persist(&mut self, config: Config, notice: &str, cx: &mut Context<Self>) -> bool {
        let result = self
            .web_root()
            .and_then(|root| web::save_at(&root, &config));
        match result {
            Ok(()) => {
                self.web.config = config.normalized();
                self.web.load_error = None;
                self.web.error = None;
                self.web.notice = Some(notice.to_owned());
                self.web.test_result = None;
                self.web_seed_fields(cx);
                cx.notify();
                true
            }
            Err(error) => {
                self.web.error = Some(error);
                self.web.notice = None;
                self.web.test_result = None;
                cx.notify();
                false
            }
        }
    }

    pub(in crate::settings) fn watch_web(&mut self, cx: &mut Context<Self>) {
        if self.section != Section::Web {
            return;
        }
        if !self.web.loaded {
            self.web.loaded = true;
            self.web.error = None;
            self.web.notice = None;
            self.web.test_result = None;
            match self.web_root().and_then(|root| web::load_at(&root)) {
                Ok(config) => {
                    self.web.config = config;
                    self.web.load_error = None;
                }
                Err(error) => {
                    self.web.load_error = Some(error);
                }
            }
            self.web_seed_fields(cx);
        }
        cx.notify();
    }

    pub(in crate::settings) fn leave_web(&mut self, cx: &mut Context<Self>) {
        let next_generation = self.web.test_generation.wrapping_add(1);
        self.web = WebState {
            test_generation: next_generation,
            ..WebState::default()
        };
        for slot in KeySlot::ALL {
            let key = slot_field_key(slot);
            if let Some(input) = self.fields.get(key) {
                input.update(cx, |input, cx| input.set_text(String::new(), cx));
            }
        }
    }

    fn web_save(&mut self, cx: &mut Context<Self>) {
        let config = self.web_form_config(cx);
        self.web_persist(config, "Web settings saved.", cx);
    }

    fn web_set_search_provider(&mut self, value: String, cx: &mut Context<Self>) {
        let Some(provider) = SearchProvider::from_id(&value) else {
            return;
        };
        if self.web.config.search_provider == provider {
            return;
        }
        let mut config = self.web_form_config(cx);
        config.search_provider = provider;
        self.web_persist(
            config,
            &format!("{} selected for search.", provider.label()),
            cx,
        );
    }

    fn web_set_fetch_provider(&mut self, value: String, cx: &mut Context<Self>) {
        let Some(provider) = FetchProvider::from_id(&value) else {
            return;
        };
        if self.web.config.fetch_provider == provider {
            return;
        }
        let mut config = self.web_form_config(cx);
        config.fetch_provider = provider;
        self.web_persist(
            config,
            &format!("{} selected for page reading.", provider.label()),
            cx,
        );
    }

    fn web_reset_free(&mut self, cx: &mut Context<Self>) {
        let mut config = self.web_form_config(cx);
        config.search_provider = SearchProvider::DuckDuckGo;
        config.fetch_provider = FetchProvider::Http;
        self.web_persist(
            config,
            "Free defaults selected: DuckDuckGo + Built-in HTTP reader.",
            cx,
        );
    }

    fn web_test(&mut self, kind: WebTestKind, cx: &mut Context<Self>) {
        let root = match self.web_root() {
            Ok(root) => root,
            Err(error) => {
                self.web.error = Some(error);
                self.web.notice = None;
                self.web.test_result = None;
                cx.notify();
                return;
            }
        };
        let config = self.web_form_config(cx);
        if let Err(error) = config.validate() {
            self.web.error = Some(error);
            self.web.notice = None;
            self.web.test_result = None;
            cx.notify();
            return;
        }
        // Persist the form first so the probe uses exactly these refs.
        if !self.web_persist(config.clone(), "Web settings saved.", cx) {
            return;
        }
        self.web.notice = None;
        self.web.error = None;
        self.web.test_result = None;
        self.web.testing = Some(kind);
        self.web.test_generation = self.web.test_generation.wrapping_add(1);
        let generation = self.web.test_generation;
        let search_provider = config.search_provider;
        let fetch_provider = config.fetch_provider;
        let work = cx.background_executor().spawn(async move {
            match WebService::start(root) {
                Ok(service) => match kind {
                    WebTestKind::Search => service.test_search(search_provider),
                    WebTestKind::Fetch => service.test_fetch(fetch_provider),
                },
                Err(error) => TestReport {
                    ok: false,
                    message: error,
                },
            }
        });
        cx.spawn(async move |this, cx| {
            let report = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.web.test_generation != generation {
                    return;
                }
                this.web.testing = None;
                this.web.test_result = Some(report);
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn web_action(&mut self, cx: &mut Context<Self>) -> AnyElement {
        secondary_button("web-reset-free", "Use free defaults", false, false)
            .debug_selector(|| "web-reset-free".into())
            .on_click(cx.listener(|this, _, _, cx| this.web_reset_free(cx)))
            .into_any_element()
    }

    fn web_footer(
        &mut self,
        kind: WebTestKind,
        id_test: &'static str,
        id_save: &'static str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let busy = self.web.testing.is_some();
        let testing = self.web.testing == Some(kind);
        let test_label = if testing { "Testing…" } else { "Test" };
        let test = secondary_button(id_test, test_label, false, busy)
            .debug_selector(move || id_test.into())
            .when(!busy, |d| {
                d.on_click(cx.listener(move |this, _, _, cx| this.web_test(kind, cx)))
            })
            .into_any_element();
        let save = primary_button(id_save, "Save", false)
            .debug_selector(move || id_save.into())
            .on_click(cx.listener(|this, _, _, cx| this.web_save(cx)))
            .into_any_element();
        div()
            .px_4()
            .py(px(12.))
            .border_t_1()
            .border_color(content(0.05))
            .flex()
            .justify_end()
            .gap_2()
            .child(test)
            .child(save)
            .into_any_element()
    }

    pub(super) fn web_page(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut page = Vec::new();
        for (selector, error) in [
            ("web-load-error", self.web.load_error.clone()),
            ("web-error", self.web.error.clone()),
        ] {
            if let Some(error) = error {
                page.push(notice(selector, Tone::Bad, error, None));
            }
        }
        if let Some(text) = self.web.notice.clone() {
            page.push(notice("web-notice", Tone::Good, text, None));
        }
        if let Some(report) = self.web.test_result.clone() {
            page.push(notice(
                "web-test-result",
                if report.ok { Tone::Good } else { Tone::Bad },
                report.message,
                None,
            ));
        }

        let config = self.web.config.clone();
        let invalid = self.web.load_error.is_some() || config.validate().is_err();

        // Clearly flag an unavailable provider and offer the free fallback.
        if !config.search_ready(config.search_provider) {
            let action = secondary_button("web-use-duckduckgo", "Use DuckDuckGo", false, false)
                .debug_selector(|| "web-use-duckduckgo".into())
                .on_click(cx.listener(|this, _, _, cx| {
                    this.web_set_search_provider(SearchProvider::DuckDuckGo.id().to_owned(), cx)
                }))
                .into_any_element();
            page.push(notice(
                "web-search-unavailable",
                Tone::Warn,
                format!(
                    "{} needs an API key, so web_search stays unavailable until you add its Vault reference or switch to a free provider.",
                    config.search_provider.label()
                ),
                Some(action),
            ));
        }
        if !config.fetch_ready(config.fetch_provider) {
            let action = secondary_button("web-use-http", "Use built-in HTTP", false, false)
                .debug_selector(|| "web-use-http".into())
                .on_click(cx.listener(|this, _, _, cx| {
                    this.web_set_fetch_provider(FetchProvider::Http.id().to_owned(), cx)
                }))
                .into_any_element();
            page.push(notice(
                "web-fetch-unavailable",
                Tone::Warn,
                format!(
                    "{} needs an API key, so web_fetch stays unavailable until you add its Vault reference or switch to the built-in HTTP reader (free).",
                    config.fetch_provider.label()
                ),
                Some(action),
            ));
        }

        // Search group.
        let search_provider = config.search_provider;
        let search_select = self.select(
            "web-search-provider",
            "Search provider",
            search_provider.id(),
            SearchProvider::ALL
                .into_iter()
                .map(|provider| {
                    (
                        provider.id().to_owned(),
                        SharedString::from(format!(
                            "{} · {}",
                            provider.label(),
                            provider.access().short_label()
                        )),
                        None,
                    )
                })
                .collect(),
            Some(240.),
            cx,
            |this, value, cx| this.web_set_search_provider(value, cx),
        );
        let (search_badge, search_tint) = provider_badge(
            search_provider.access(),
            !config.search_reference(search_provider).is_empty(),
            config.search_ready(search_provider),
            invalid,
        );
        let mut search_rows = vec![self.row(
            Some("web-search-provider"),
            true,
            titled("Provider", search_summary(search_provider)),
            None,
            vec![
                search_select,
                status_badge(search_badge, search_tint, false),
            ],
        )];
        if search_provider.accepts_key()
            && let Some(slot) = search_provider.key_slot()
        {
            let key_field = self.web_slot_field(slot, cx);
            let hint = search_provider
                .key_hint()
                .unwrap_or("API key stored in the Vault.");
            search_rows.push(self.row(
                Some("web-search-key"),
                false,
                titled(
                    "Vault key",
                    format!(
                        "{hint} Save the key in Settings -> Vault and write vault:<entry> here."
                    ),
                ),
                None,
                vec![key_field],
            ));
        }
        search_rows.push(self.web_footer(
            WebTestKind::Search,
            "web-search-test",
            "web-search-save",
            cx,
        ));
        page.push(self.group(
            Some("web-search"),
            false,
            "Search",
            Some("Used by web_search. A call contacts only the selected provider.".into()),
            None,
            search_rows,
        ));

        // Page reading group.
        let fetch_provider = config.fetch_provider;
        let fetch_select = self.select(
            "web-fetch-provider",
            "Page reader",
            fetch_provider.id(),
            FetchProvider::ALL
                .into_iter()
                .map(|provider| {
                    (
                        provider.id().to_owned(),
                        SharedString::from(format!(
                            "{} · {}",
                            provider.label(),
                            provider.access().short_label()
                        )),
                        None,
                    )
                })
                .collect(),
            Some(240.),
            cx,
            |this, value, cx| this.web_set_fetch_provider(value, cx),
        );
        let (fetch_badge, fetch_tint) = provider_badge(
            fetch_provider.access(),
            !config.fetch_reference(fetch_provider).is_empty(),
            config.fetch_ready(fetch_provider),
            invalid,
        );
        let mut fetch_rows = vec![self.row(
            Some("web-fetch-provider"),
            true,
            titled("Provider", fetch_summary(fetch_provider)),
            None,
            vec![fetch_select, status_badge(fetch_badge, fetch_tint, false)],
        )];
        if fetch_provider.accepts_key()
            && let Some(slot) = fetch_provider.key_slot()
        {
            let key_field = self.web_slot_field(slot, cx);
            let hint = fetch_provider
                .key_hint()
                .unwrap_or("API key stored in the Vault.");
            fetch_rows.push(self.row(
                Some("web-fetch-key"),
                false,
                titled(
                    "Vault key",
                    format!(
                        "{hint} Save the key in Settings -> Vault and write vault:<entry> here."
                    ),
                ),
                None,
                vec![key_field],
            ));
        }
        fetch_rows.push(self.web_footer(
            WebTestKind::Fetch,
            "web-fetch-test",
            "web-fetch-save",
            cx,
        ));
        page.push(self.group(
            Some("web-fetch"),
            false,
            "Page reading",
            Some(
                "Used by web_fetch. Built-in HTTP reads static pages and never runs JavaScript."
                    .into(),
            ),
            None,
            fetch_rows,
        ));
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
                            Section::Web,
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
    fn web_form_renders_saves_switches_and_resets_to_free(cx: &mut TestAppContext) {
        let dir = std::env::temp_dir().join(format!(
            "nc-web-settings-{}-{}",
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
            "settings-group-web-search",
            "settings-group-web-fetch",
            "settings-select-web-search-provider",
            "settings-select-web-fetch-provider",
            "web-search-test",
            "web-search-save",
            "web-fetch-test",
            "web-fetch-save",
            "web-reset-free",
        ] {
            assert!(
                visual.debug_bounds(selector).is_some(),
                "{selector} should be rendered in Settings -> Web"
            );
        }
        // Defaults need no key fields and no unavailable notices.
        assert!(visual.debug_bounds("settings-web-key-brave").is_none());
        assert!(visual.debug_bounds("settings-web-key-exa").is_none());
        assert!(visual.debug_bounds("web-search-unavailable").is_none());
        assert!(visual.debug_bounds("web-fetch-unavailable").is_none());
        let defaults = web::load_at(&dir).unwrap();
        assert_eq!(defaults.search_provider, SearchProvider::DuckDuckGo);
        assert_eq!(defaults.fetch_provider, FetchProvider::Http);

        // Selecting Brave (needs an API key) persists immediately, reveals its
        // Vault reference field and flags web_search as unavailable.
        click(visual, "settings-select-web-search-provider");
        click(visual, "settings-option-web-search-provider-2");
        let saved = web::load_at(&dir).unwrap();
        assert_eq!(saved.search_provider, SearchProvider::Brave);
        assert!(visual.debug_bounds("settings-web-key-brave").is_some());
        assert!(visual.debug_bounds("web-search-unavailable").is_some());
        // The field selector moved with the provider.
        assert!(visual.debug_bounds("settings-group-web-search").is_some());

        // Literal secrets are rejected through the form and never written.
        window
            .update(visual, |view, _, cx| {
                view.web_set_slot(KeySlot::Brave, "sk-literal-secret", cx);
                view.web_save(cx);
            })
            .unwrap();
        visual.run_until_parked();
        assert!(visual.debug_bounds("web-error").is_some());
        assert!(
            web::load_at(&dir)
                .unwrap()
                .keys
                .get(KeySlot::Brave)
                .is_empty()
        );

        // A Vault reference saves, clears the warning and survives reload.
        window
            .update(visual, |view, _, cx| {
                view.web_set_slot(KeySlot::Brave, "vault:brave-test", cx);
                view.web_save(cx);
            })
            .unwrap();
        visual.run_until_parked();
        let saved = web::load_at(&dir).unwrap();
        assert_eq!(saved.keys.get(KeySlot::Brave), "vault:brave-test");
        assert!(saved.search_ready(SearchProvider::Brave));
        assert!(visual.debug_bounds("web-search-unavailable").is_none());
        assert!(visual.debug_bounds("web-notice").is_some());

        // Fetch provider switch to Tavily (needs key) shows the warning and
        // the fallback action resets just the reader to built-in HTTP.
        click(visual, "settings-select-web-fetch-provider");
        click(visual, "settings-option-web-fetch-provider-2");
        assert_eq!(
            web::load_at(&dir).unwrap().fetch_provider,
            FetchProvider::Tavily
        );
        assert!(visual.debug_bounds("web-fetch-unavailable").is_some());
        assert!(visual.debug_bounds("settings-web-key-tavily").is_some());
        click(visual, "web-use-http");
        assert_eq!(
            web::load_at(&dir).unwrap().fetch_provider,
            FetchProvider::Http
        );
        assert!(visual.debug_bounds("web-fetch-unavailable").is_none());

        // "Use free defaults" restores both providers while keeping keys.
        window
            .update(visual, |view, _, cx| {
                view.web_set_slot(KeySlot::Exa, "vault:exa-test", cx);
                view.web_set_slot(KeySlot::Brave, "vault:brave-test", cx);
                view.web_save(cx);
            })
            .unwrap();
        visual.run_until_parked();
        click(visual, "settings-select-web-search-provider");
        click(visual, "settings-option-web-search-provider-4"); // Tavily
        assert_eq!(
            web::load_at(&dir).unwrap().search_provider,
            SearchProvider::Tavily
        );
        click(visual, "web-reset-free");
        let saved = web::load_at(&dir).unwrap();
        assert_eq!(saved.search_provider, SearchProvider::DuckDuckGo);
        assert_eq!(saved.fetch_provider, FetchProvider::Http);
        assert_eq!(saved.keys.get(KeySlot::Brave), "vault:brave-test");
        assert_eq!(saved.keys.get(KeySlot::Exa), "vault:exa-test");
        assert!(visual.debug_bounds("settings-web-key-brave").is_none());

        // Switching a fetch provider to the same Vault slot as search (Exa)
        // uses one shared field, so both providers read the same reference.
        window
            .update(visual, |view, _, cx| {
                view.web_set_search_provider("exa".into(), cx);
                view.web_set_fetch_provider("exa".into(), cx);
            })
            .unwrap();
        visual.run_until_parked();
        let saved = web::load_at(&dir).unwrap();
        assert_eq!(saved.search_provider, SearchProvider::Exa);
        assert_eq!(saved.fetch_provider, FetchProvider::Exa);
        assert_eq!(saved.keys.get(KeySlot::Exa), "vault:exa-test");
        assert!(saved.search_ready(SearchProvider::Exa));
        assert!(saved.fetch_ready(FetchProvider::Exa));
        assert!(visual.debug_bounds("settings-web-key-exa").is_some());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
