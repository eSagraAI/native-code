//! Marketplace → Templates: the bundled automation templates with search,
//! category filters, detail view and a primary "Use template" action that
//! opens the Automations editor pre-filled with the chosen template.
use super::*;
use native_code_core::automations::templates::{
    AutomationTemplate, TemplateSection, category_counts, category_label, filter_templates,
    group_template_sections, normalize_category,
};

/// One rendered category group: full count plus its visible templates.
pub(crate) struct TemplateGroup {
    id: String,
    label: String,
    total: usize,
    templates: Vec<AutomationTemplate>,
}

/// Everything the Templates tab derives from its filters. Rebuilt only when
/// the query, category, sort or bundled catalog changes.
pub(crate) struct TemplatesDerived {
    query: String,
    category: String,
    sort: TemplateSort,
    len: usize,
    total: usize,
    counts: Vec<(&'static str, &'static str, usize)>,
    filtered_count: usize,
    sections: Vec<TemplateGroup>,
    has_query: bool,
    active_category: String,
}

impl Marketplace {
    pub(super) fn templates_derived(&mut self) -> Rc<TemplatesDerived> {
        let query = normalize_query(&self.template_query);
        let category = normalize_category(&self.template_category);
        let sort = self.template_sort;
        let len = self.templates.len();
        if let Some(cached) = &self.templates_derived
            && cached.query == query
            && cached.category == category
            && cached.sort == sort
            && cached.len == len
        {
            return cached.clone();
        }
        let total = len;
        let has_query = !query.is_empty();
        let counts_scope: Vec<AutomationTemplate> = if has_query {
            filter_templates(&self.templates, &self.template_query, "all", sort)
        } else {
            self.templates.clone()
        };
        let counts = category_counts(&counts_scope);
        let filtered = filter_templates(&self.templates, &self.template_query, &category, sort);
        let filtered_count = filtered.len();
        let sections: Vec<TemplateSection> = if has_query {
            if filtered.is_empty() {
                Vec::new()
            } else {
                vec![TemplateSection {
                    id: "search".into(),
                    label: "Results".into(),
                    templates: filtered.iter().take(SEARCH_RESULT_LIMIT).cloned().collect(),
                }]
            }
        } else if category != "all" {
            vec![TemplateSection {
                id: category.clone(),
                label: category_label(&category).to_owned(),
                templates: filtered.clone(),
            }]
        } else {
            group_template_sections(filtered.clone())
        };
        let capped = category == "all" && !has_query;
        let sections: Vec<TemplateGroup> = sections
            .into_iter()
            .map(|section| {
                let total = section.templates.len();
                TemplateGroup {
                    templates: if capped {
                        section
                            .templates
                            .into_iter()
                            .take(SECTION_PREVIEW_LIMIT)
                            .collect()
                    } else {
                        section.templates
                    },
                    id: section.id,
                    label: section.label,
                    total,
                }
            })
            .collect();
        self.templates_builds += 1;
        let derived = Rc::new(TemplatesDerived {
            query,
            category,
            sort,
            len,
            total,
            counts,
            filtered_count,
            sections,
            has_query,
            active_category: normalize_category(&self.template_category),
        });
        self.templates_derived = Some(derived.clone());
        derived
    }

    pub(crate) fn start_template_detail(&mut self, id: String, cx: &mut Context<Self>) {
        self.tab = MarketplaceTab::Templates;
        self.detail = Some(MarketplaceDetail::Template(id));
        self.connectors.open_menu = None;
        self.scroll.scroll_to_item(0);
        cx.notify();
    }

    fn use_template(&mut self, id: &str, cx: &mut Context<Self>) {
        cx.emit(MarketplaceEvent::UseAutomationTemplate(id.to_owned()));
        cx.notify();
    }

    fn template_search_bar(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let input = self.connectors_input("templates-filter", cx);
        let has_query = !self.template_query.trim().is_empty();
        let clear = div()
            .id("marketplace-templates-clear-search")
            .debug_selector(|| "marketplace-templates-clear-search".into())
            .role(gpui::Role::Button)
            .aria_label("Clear template search")
            .size(px(24.))
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .border_1()
            .border_color(content(0.0))
            .text_color(content(0.66))
            .hover(|s| s.bg(content(0.08)).text_color(content(1.)))
            .tooltip(tooltip("Clear search"))
            .child(icon("x", 12.));
        let clear = activate_on_key(clear, cx, |this, cx| {
            this.template_query.clear();
            if let Some(input) = this.fields.get("templates-filter") {
                input.update(cx, |input, cx| input.set_text(String::new(), cx));
            }
            cx.notify();
        });
        div()
            .debug_selector(|| "marketplace-templates-filter".into())
            .flex()
            .items_center()
            .gap_2()
            .h(px(42.))
            .min_w(px(220.))
            .flex_1()
            .rounded_full()
            .border_1()
            .border_color(content(0.1))
            .bg(content(0.03))
            .pl(px(14.))
            .pr(px(8.))
            .child(icon("search-01", 16.).text_color(content(0.64)))
            .child(div().min_w_0().flex_1().child(input))
            .when(has_query, |d| d.child(clear))
            .into_any_element()
    }

    fn template_sort_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let sort = self.template_sort;
        let button = div()
            .id("marketplace-templates-sort")
            .debug_selector(|| "marketplace-templates-sort".into())
            .role(gpui::Role::Button)
            .aria_label(format!(
                "Sort templates: {}. Press to switch to {}.",
                sort.label(),
                sort.next().label()
            ))
            .flex()
            .items_center()
            .gap_2()
            .flex_shrink_0()
            .h(px(42.))
            .px(px(14.))
            .rounded_full()
            .border_1()
            .border_color(content(0.1))
            .bg(content(0.02))
            .text_size(px(12.))
            .line_height(px(16.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(content(0.74))
            .hover(|s| s.bg(content(0.07)).text_color(content(1.)))
            .child(icon("chevrons-up-down", 14.).text_color(content(0.72)))
            .child(format!("Sort: {}", sort.label()));
        activate_on_key(button, cx, |this, cx| {
            this.template_sort = this.template_sort.next();
            cx.notify();
        })
        .into_any_element()
    }

    fn clear_template_filters(&mut self, cx: &mut Context<Self>) {
        self.template_category.clear();
        self.template_query.clear();
        if let Some(input) = self.fields.get("templates-filter") {
            input.update(cx, |input, cx| input.set_text(String::new(), cx));
        }
        cx.notify();
    }

    fn template_card(
        &mut self,
        template: &AutomationTemplate,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = template.id.clone();
        let name = template.name.clone();
        let use_button = secondary_button_with_leading(
            SharedString::from(format!("template-use-{}", id)),
            "Use",
            icon("plus", 12.),
            false,
            false,
        )
        .aria_label(format!("Use template {name}"))
        .debug_selector({
            let id = id.clone();
            move || format!("marketplace-templates-use-{id}")
        })
        .h(px(28.))
        .px(px(11.))
        .rounded_full();
        let use_button = activate_on_key(use_button, cx, {
            let id = id.clone();
            move |this, cx| this.use_template(&id, cx)
        });
        let details = div()
            .id(SharedString::from(format!("template-details-{}", id)))
            .debug_selector({
                let id = id.clone();
                move || format!("marketplace-templates-details-{id}")
            })
            .role(gpui::Role::Button)
            .aria_label(format!("View details for {name}"))
            .flex()
            .items_center()
            .gap_1()
            .h(px(28.))
            .px_2()
            .rounded_full()
            .border_1()
            .border_color(content(0.0))
            .text_size(px(11.5))
            .line_height(px(16.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(content(0.74))
            .hover(|s| s.bg(content(0.07)).text_color(content(1.)))
            .child("Details")
            .child(icon("chevron-right", 12.).text_color(content(0.65)));
        let details = activate_on_key(details, cx, {
            let id = id.clone();
            move |this, cx| this.start_template_detail(id.clone(), cx)
        });
        let trigger_kind = template
            .trigger
            .get("kind")
            .and_then(|value| value.as_str())
            .unwrap_or("time");
        div()
            .id(SharedString::from(format!(
                "marketplace-template-{}",
                template.id
            )))
            .debug_selector({
                let id = template.id.clone();
                move || format!("marketplace-templates-card-{id}")
            })
            .relative()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_3()
            .min_h(px(176.))
            .rounded_xl()
            .border_1()
            .border_color(content(0.09))
            .bg(content(0.024))
            .p(px(14.))
            .hover(|s| s.border_color(content(0.18)).bg(content(0.04)))
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap_3()
                    .min_w_0()
                    .child(
                        div()
                            .size(px(38.))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(10.))
                            .border_1()
                            .border_color(content(0.09))
                            .bg(content(0.045))
                            .child(
                                icon(crate::automations::template_icon(&template.icon), 18.)
                                    .text_color(content(0.74)),
                            ),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .gap(px(3.))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(px(13.))
                                            .line_height(px(18.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(content(0.96))
                                            .child(name),
                                    )
                                    .when(template.popular, |d| {
                                        d.child(
                                            div()
                                                .flex_shrink_0()
                                                .flex()
                                                .items_center()
                                                .gap(px(3.))
                                                .text_size(px(10.5))
                                                .text_color(content(0.69))
                                                .child(icon("star", 11.).text_color(content(0.72)))
                                                .child("Popular"),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(11.))
                                    .line_height(px(15.))
                                    .text_color(content(0.71))
                                    .child(category_label(&template.category).to_owned()),
                            ),
                    ),
            )
            .child(
                div()
                    .text_size(px(12.5))
                    .line_height(px(17.5))
                    .text_color(content(0.71))
                    .line_clamp(2)
                    .min_h(px(35.))
                    .child(template.description.clone()),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_size(px(11.5))
                    .line_height(px(15.5))
                    .text_color(content(0.71))
                    .child(
                        icon(
                            match trigger_kind {
                                "time" => "clock",
                                "github" | "gitlab" | "gitea" | "linear" | "jira"
                                | "azuredevops" => "inbox",
                                _ => "zap",
                            },
                            12.,
                        )
                        .text_color(content(0.66)),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .child(template.trigger_label.clone()),
                    ),
            )
            .child(
                div()
                    .mt_auto()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .pt_1()
                    .border_t_1()
                    .border_color(content(0.05))
                    .child(use_button)
                    .child(details),
            )
            .into_any_element()
    }

    fn template_empty_state(&self, cx: &mut Context<Self>) -> AnyElement {
        let query = self.template_query.trim().to_owned();
        let active_category = normalize_category(&self.template_category);
        let filtering = !query.is_empty() || active_category != "all";
        let empty = if filtering {
            let (title, detail) = if !query.is_empty() {
                (
                    format!("No templates match “{query}”"),
                    "Try another name, trigger or keyword in the template prompt, or clear the filters."
                        .to_owned(),
                )
            } else {
                (
                    "No templates in this category yet".to_owned(),
                    "Pick another category or clear the filters to see every template.".to_owned(),
                )
            };
            crate::primitives::EmptyState::new("search-01", title, detail).action(
                crate::primitives::action_button(
                    "marketplace-templates-empty-clear",
                    "Clear filters",
                    true,
                    cx.listener(|this, _, _, cx| this.clear_template_filters(cx)),
                )
                .debug_selector(|| "marketplace-templates-clear-filters".into()),
            )
        } else {
            crate::primitives::EmptyState::new(
                "clock",
                "No templates available",
                "Automation templates ship with Native Code; open Automations to start one from scratch.",
            )
            .action(
                crate::primitives::action_button(
                    "marketplace-templates-empty-open",
                    "Open Automations",
                    true,
                    cx.listener(|_, _, _, cx| cx.emit(MarketplaceEvent::OpenAutomations)),
                )
                .debug_selector(|| "marketplace-templates-open-empty".into()),
            )
        };
        div()
            .id("marketplace-templates-empty")
            .debug_selector(|| "marketplace-templates-empty".into())
            .role(gpui::Role::Status)
            .flex()
            .flex_col()
            .items_center()
            .rounded_xl()
            .border_1()
            .border_color(content(0.08))
            .bg(content(0.02))
            .py_4()
            .child(empty.build())
            .into_any_element()
    }

    fn template_detail(
        &mut self,
        template: AutomationTemplate,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = template.id.clone();
        let name = template.name.clone();
        let crumbs = vec![
            "Templates".to_owned(),
            category_label(&template.category).to_owned(),
            name.clone(),
        ];
        let primary_selector = "marketplace-detail-primary".to_owned();
        let primary = primary_button_with_leading(
            "marketplace-template-primary",
            "Use template",
            icon("plus", 13.).text_color(primary_ink()),
            false,
        )
        .debug_selector(move || primary_selector.clone());
        let primary = activate_on_key(primary, cx, {
            let id = id.clone();
            move |this, cx| this.use_template(&id, cx)
        });
        let open = secondary_button_with_leading(
            "marketplace-template-open-automations",
            "Open Automations",
            icon("clock", 13.),
            false,
            false,
        )
        .debug_selector(|| "marketplace-template-open-automations".into());
        let open = activate_on_key(open, cx, |_, cx| {
            cx.emit(MarketplaceEvent::OpenAutomations);
        });
        let trigger_kind = template
            .trigger
            .get("kind")
            .and_then(|value| value.as_str())
            .unwrap_or("time");
        let trigger_event = template
            .trigger
            .get("event")
            .and_then(|value| value.as_str())
            .unwrap_or("");
        let mut body: Vec<AnyElement> = Vec::new();
        body.push(self.detail_back(&crumbs, cx));
        body.push(
            div()
                .flex()
                .flex_wrap()
                .items_start()
                .gap_5()
                .pt_5()
                .pb_5()
                .child(
                    div()
                        .size(px(64.))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(16.))
                        .border_1()
                        .border_color(content(0.09))
                        .bg(content(0.045))
                        .child(
                            icon(crate::automations::template_icon(&template.icon), 30.)
                                .text_color(content(0.78)),
                        ),
                )
                .child(
                    div()
                        .min_w(px(240.))
                        .flex_1()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap_3()
                                .child(
                                    div()
                                        .debug_selector(|| "marketplace-detail-title".into())
                                        .text_size(px(26.))
                                        .line_height(px(32.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(content(1.))
                                        .child(name.clone()),
                                )
                                .when(template.popular, |d| {
                                    d.child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_1()
                                            .h(px(24.))
                                            .px_2p5()
                                            .rounded_full()
                                            .border_1()
                                            .border_color(content(0.1))
                                            .bg(content(0.04))
                                            .text_size(px(10.5))
                                            .text_color(content(0.65))
                                            .child(icon("star", 11.).text_color(content(0.65)))
                                            .child("Popular"),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .text_size(px(12.))
                                .line_height(px(17.))
                                .text_color(content(0.66))
                                .child(format!(
                                    "{} · {} · {}",
                                    category_label(&template.category),
                                    template.trigger_label,
                                    template.id
                                )),
                        )
                        .child(
                            div()
                                .max_w(px(640.))
                                .text_size(px(14.))
                                .line_height(px(21.))
                                .text_color(content(0.71))
                                .child(template.description.clone()),
                        )
                        .child(
                            div()
                                .pt_2()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap_2()
                                .child(primary)
                                .child(open),
                        ),
                )
                .into_any_element(),
        );
        body.push(
            div()
                .debug_selector(|| "marketplace-template-prompt-section".into())
                .mb_6()
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .text_size(px(13.))
                        .line_height(px(18.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(content(0.9))
                        .child("Prompt"),
                )
                .child(
                    div()
                        .id("marketplace-template-prompt")
                        .debug_selector(|| "marketplace-template-prompt".into())
                        .role(gpui::Role::Region)
                        .aria_label("Template prompt")
                        .rounded_xl()
                        .border_1()
                        .border_color(content(0.09))
                        .bg(content(0.02))
                        .p_4()
                        .child(
                            div()
                                .max_w(px(780.))
                                .text_size(px(12.5))
                                .line_height(px(20.))
                                .text_color(content(0.78))
                                .child(template.prompt.clone()),
                        ),
                )
                .into_any_element(),
        );
        let schedule_rows: Vec<AnyElement> = [
            (
                "Category".to_owned(),
                category_label(&template.category).to_owned(),
            ),
            ("Trigger".to_owned(), template.trigger_label.clone()),
            (
                "Trigger kind".to_owned(),
                if trigger_event.is_empty() {
                    trigger_kind.to_owned()
                } else {
                    format!("{trigger_kind} · {trigger_event}")
                },
            ),
            ("Template ID".to_owned(), template.id.clone()),
        ]
        .into_iter()
        .map(|(label, value)| {
            div()
                .flex()
                .items_start()
                .justify_between()
                .gap_4()
                .px_4()
                .py_2p5()
                .border_t_1()
                .border_color(content(0.05))
                .child(
                    div()
                        .flex_shrink_0()
                        .w(px(96.))
                        .text_size(px(11.5))
                        .text_color(content(0.64))
                        .child(label),
                )
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .text_right()
                        .text_size(px(12.))
                        .text_color(content(0.74))
                        .child(value),
                )
                .into_any_element()
        })
        .collect();
        body.push(
            div()
                .debug_selector(|| "marketplace-template-schedule".into())
                .mb_6()
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .text_size(px(13.))
                        .line_height(px(18.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(content(0.9))
                        .child("Schedule & details"),
                )
                .child(
                    div()
                        .overflow_hidden()
                        .rounded_xl()
                        .border_1()
                        .border_color(content(0.08))
                        .bg(content(0.02))
                        .children(schedule_rows),
                )
                .into_any_element(),
        );
        body.push(
            div()
                .debug_selector(|| "marketplace-template-howto".into())
                .rounded_xl()
                .border_1()
                .border_color(content(0.08))
                .bg(content(0.02))
                .p_4()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .text_size(px(12.5))
                        .line_height(px(18.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(content(0.85))
                        .child("What happens next"),
                )
                .child(
                    div()
                        .text_size(px(12.))
                        .line_height(px(18.))
                        .text_color(content(0.68))
                        .child(
                            "Use template opens a new automation pre-filled with this prompt and schedule. Review it, pick the project folders it can access and save; nothing runs until you save it.",
                        ),
                )
                .into_any_element(),
        );
        div()
            .id("marketplace-detail-template")
            .debug_selector(|| "marketplace-detail".into())
            .role(Role::Region)
            .aria_label("Template details")
            .flex()
            .flex_col()
            .min_w_0()
            .children(body)
            .into_any_element()
    }

    pub(crate) fn templates_section(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let derived = self.templates_derived();
        let total = derived.total;
        let active_category = derived.active_category.clone();
        let has_query = derived.has_query;
        let counts = &derived.counts;
        let filtered_count = derived.filtered_count;
        let sections = &derived.sections;
        let detail_template = match &self.detail {
            Some(MarketplaceDetail::Template(id)) => self
                .templates
                .iter()
                .find(|template| &template.id == id)
                .cloned(),
            _ => None,
        };

        let mut section: Vec<AnyElement> = Vec::new();
        let open = secondary_button_with_leading(
            "marketplace-templates-open",
            "Open Automations",
            icon("clock", 13.),
            false,
            false,
        )
        .debug_selector(|| "marketplace-templates-open".into());
        let open = activate_on_key(open, cx, |_, cx| {
            cx.emit(MarketplaceEvent::OpenAutomations);
        });
        let show_detail = detail_template.is_some();
        if let Some(template) = detail_template {
            section.push(self.template_detail(template, cx));
        }
        if !show_detail {
            let toolbar = div()
                .debug_selector(|| "marketplace-templates-toolbar".into())
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .w_full()
                .pb_3()
                .child(self.template_search_bar(cx))
                .child(self.template_sort_button(cx))
                .child(open)
                .into_any_element();
            section.push(toolbar);
            let show_chips = !has_query
                || counts
                    .iter()
                    .filter(|(id, _, count)| *id != "all" && *count > 0)
                    .count()
                    > 1;
            let mut meta_row: Vec<AnyElement> = vec![
                div()
                    .debug_selector(|| "marketplace-templates-count".into())
                    .text_size(px(11.5))
                    .line_height(px(16.))
                    .text_color(content(0.66))
                    .child(format!("{total} templates"))
                    .into_any_element(),
            ];
            if show_chips {
                for &(id, label, count) in counts.iter() {
                    if count == 0 {
                        continue;
                    }
                    let selected = active_category == id;
                    let chip = div()
                        .id(SharedString::from(format!("templates-chip-{id}")))
                        .debug_selector(move || format!("marketplace-templates-category-{id}"))
                        .role(gpui::Role::Button)
                        .aria_label(format!("Filter templates by {label}: {count} templates"))
                        .aria_selected(selected)
                        .flex()
                        .items_center()
                        .gap(px(5.))
                        .h(px(28.))
                        .px(px(10.))
                        .rounded_full()
                        .border_1()
                        .border_color(if selected {
                            content(0.0)
                        } else {
                            content(0.09)
                        })
                        .when(selected, |d| {
                            d.bg(content(0.92)).text_color(background_base())
                        })
                        .when(!selected, |d| {
                            d.bg(content(0.02))
                                .text_color(content(0.72))
                                .hover(|s| s.bg(content(0.07)).text_color(content(1.)))
                        })
                        .text_size(px(11.5))
                        .line_height(px(16.))
                        .font_weight(FontWeight::MEDIUM)
                        .child(label)
                        .child(
                            div()
                                .text_size(px(10.5))
                                .text_color(if selected {
                                    background_base().opacity(0.65)
                                } else {
                                    content(0.62)
                                })
                                .child(count.to_string()),
                        );
                    let id_owned = id.to_owned();
                    let chip = activate_on_key(chip, cx, move |this, cx| {
                        this.template_category = id_owned.clone();
                        cx.notify();
                    })
                    .when(selected, |d| {
                        d.focus(|s| s.bg(content(0.82)).border_color(accent_color()))
                    });
                    meta_row.push(chip.into_any_element());
                }
            }
            if has_query || active_category != "all" {
                let clear_inline = secondary_button(
                    "marketplace-templates-clear-filters-inline",
                    "Clear filters",
                    false,
                    false,
                )
                .debug_selector(|| "marketplace-templates-clear-filters-inline".into());
                let clear_inline =
                    activate_on_key(clear_inline, cx, |this, cx| this.clear_template_filters(cx));
                let summary_text = if has_query {
                    format!(
                        "Showing {} of {} matching templates",
                        filtered_count.min(SEARCH_RESULT_LIMIT),
                        filtered_count
                    )
                } else {
                    format!(
                        "Showing {} of {} templates in {}",
                        filtered_count,
                        total,
                        category_label(&active_category)
                    )
                };
                meta_row.push(
                    div()
                        .id("marketplace-templates-summary")
                        .debug_selector(|| "marketplace-templates-summary".into())
                        .role(gpui::Role::Status)
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_3()
                        .text_size(px(11.5))
                        .line_height(px(16.))
                        .text_color(content(0.66))
                        .child(summary_text)
                        .child(clear_inline)
                        .into_any_element(),
                );
            }
            section.push(
                div()
                    .debug_selector(|| "marketplace-templates-chips".into())
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .pb_1()
                    .children(meta_row)
                    .into_any_element(),
            );
            if sections.is_empty() {
                section.push(self.template_empty_state(cx));
            } else {
                let cols = self.grid_columns();
                let mut section_els: Vec<AnyElement> = Vec::new();
                for template_section in sections {
                    let section_id = template_section.id.clone();
                    let label = template_section.label.clone();
                    let visible = &template_section.templates;
                    let total_in_section = template_section.total;
                    let is_active = active_category == section_id;
                    let see_all = if has_query {
                        None
                    } else {
                        let see_all_label = if is_active {
                            "‹ All templates"
                        } else {
                            "See all ›"
                        };
                        let see_all_id = section_id.clone();
                        let see_all = div()
                            .id(SharedString::from(format!(
                                "templates-see-all-{section_id}"
                            )))
                            .debug_selector(move || {
                                format!("marketplace-templates-see-all-{see_all_id}")
                            })
                            .role(gpui::Role::Button)
                            .aria_label(if is_active {
                                format!("Show every template category instead of {label}")
                            } else {
                                format!("Show all {label} templates")
                            })
                            .flex()
                            .items_center()
                            .h(px(26.))
                            .px_2()
                            .rounded_md()
                            .border_1()
                            .border_color(content(0.0))
                            .text_size(px(11.5))
                            .line_height(px(16.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(content(0.74))
                            .hover(|s| s.bg(content(0.06)).text_color(content(1.)))
                            .child(see_all_label);
                        let next_category = if is_active {
                            "all".to_owned()
                        } else {
                            section_id.clone()
                        };
                        Some(activate_on_key(see_all, cx, move |this, cx| {
                            this.template_category = next_category.clone();
                            cx.notify();
                        }))
                    };
                    let header = div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .child(
                            div()
                                .flex()
                                .items_baseline()
                                .gap_2()
                                .min_w_0()
                                .child(
                                    div()
                                        .text_size(px(14.))
                                        .line_height(px(20.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(content(0.95))
                                        .child(label),
                                )
                                .child(
                                    div()
                                        .debug_selector({
                                            let section_id = section_id.clone();
                                            move || {
                                                format!("marketplace-templates-count-{section_id}")
                                            }
                                        })
                                        .text_size(px(12.))
                                        .line_height(px(16.))
                                        .text_color(content(0.64))
                                        .child(total_in_section.to_string()),
                                ),
                        )
                        .when_some(see_all, |d, see_all| d.child(see_all));
                    let grid_cols = if visible.len() == 1 { 1 } else { cols };
                    let cards: Vec<AnyElement> = visible
                        .iter()
                        .map(|template| self.template_card(template, cx))
                        .collect();
                    let rows = card_rows(cards, usize::from(grid_cols));
                    let grid_id = section_id.clone();
                    section_els.push(
                        div()
                            .debug_selector(move || {
                                format!("marketplace-templates-section-{section_id}")
                            })
                            .flex()
                            .flex_col()
                            .gap_3()
                            .child(header)
                            .child(
                                div()
                                    .debug_selector(move || {
                                        format!("marketplace-templates-grid-{grid_id}")
                                    })
                                    .flex()
                                    .flex_col()
                                    .gap_3()
                                    .children(rows),
                            )
                            .into_any_element(),
                    );
                }
                if !section_els.is_empty() {
                    section.push(
                        div()
                            .flex()
                            .flex_col()
                            .gap_7()
                            .children(section_els)
                            .into_any_element(),
                    );
                }
            }
        }
        div()
            .debug_selector(|| "marketplace-templates-section".into())
            .flex()
            .flex_col()
            .pt_1()
            .children(section)
            .into_any_element()
    }
}
