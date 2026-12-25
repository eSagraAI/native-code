//! Settings → Usage: spending budgets evaluated from the local usage ledger.
//! Edits the global cap and optional per-Bot overrides, shows progress and
//! remaining USD, and offers a manual resume for the current period.
use super::super::widgets::{note, primary_button, secondary_button};
use super::super::{MonoSetting, Section, SettingsEvent, SettingsView};
use crate::budget_ui::{progress_bar, status_summary, warning_banner};
use crate::input::Input;
use crate::theme::*;
use gpui::{AnyElement, App, Context, FontWeight, Role, SharedString, div, prelude::*, px};
use native_code_core::usage_ledger::{
    BudgetConfig, BudgetOverview, BudgetPeriod, BudgetRule, BudgetStatus, BudgetTarget,
};

#[derive(Clone, Debug, Default)]
pub(crate) struct UsageBudgetState {
    pub overview: BudgetOverview,
    pub loaded: bool,
    pub error: Option<String>,
    pub notice: Option<String>,
}

fn scope_slug(target: &BudgetTarget) -> String {
    match target {
        BudgetTarget::Global => "global".into(),
        BudgetTarget::Bot { id, .. } => format!("bot-{id}"),
    }
}

fn amount_key(target: &BudgetTarget) -> String {
    format!("usage-{}-amount", scope_slug(target))
}

fn warning_key(target: &BudgetTarget) -> String {
    format!("usage-{}-warning", scope_slug(target))
}

impl SettingsView {
    fn usage_bots(&self) -> Vec<(String, String)> {
        self.ctx
            .monos
            .iter()
            .map(|mono| (mono.id.clone(), mono.name.clone()))
            .collect()
    }

    fn usage_store(&self) -> Result<crate::runtime::Database, String> {
        self.ctx
            .store
            .clone()
            .ok_or_else(|| "The settings store is unavailable on this machine.".to_owned())
    }

    fn usage_reload(&mut self, cx: &mut Context<Self>) {
        let bots = self.usage_bots();
        let result = self.usage_store().and_then(|store| {
            let db = crate::runtime::locked(&store)?;
            let now = native_code_core::time::now_ms().min(i64::MAX as u64) as i64;
            db.usage_budget_overview(&bots, now)
        });
        self.usage.loaded = true;
        match result {
            Ok(overview) => {
                self.usage.overview = overview;
                self.usage.error = None;
                self.usage_seed_fields(cx);
            }
            Err(error) => {
                self.usage.error = Some(error);
            }
        }
        cx.notify();
    }

    /// Runs a store mutation, then reloads the overview and notifies the Shell
    /// so profile/usage surfaces and the budget watcher update.
    fn usage_apply(
        &mut self,
        notice: String,
        change: impl FnOnce(&native_code_core::store::Store) -> Result<(), String>,
        cx: &mut Context<Self>,
    ) {
        let result = self.usage_store().and_then(|store| {
            let db = crate::runtime::locked(&store)?;
            change(&db)
        });
        match result {
            Ok(()) => {
                self.usage.error = None;
                self.usage.notice = Some(notice);
                self.usage_reload(cx);
                cx.emit(SettingsEvent::BudgetsChanged);
            }
            Err(error) => {
                self.usage.error = Some(error);
                self.usage.notice = None;
                cx.notify();
            }
        }
    }

    fn usage_seed_fields(&mut self, cx: &mut Context<Self>) {
        let config = self.usage.overview.config.clone();
        if let Some(rule) = &config.global {
            self.usage_set_field(
                &amount_key(&BudgetTarget::Global),
                "Global budget amount (USD)",
                "10.00",
                &format!("{:.2}", rule.amount_usd),
                cx,
            );
            self.usage_set_field(
                &warning_key(&BudgetTarget::Global),
                "Global warning threshold (%)",
                "80",
                &format!("{:.0}", rule.warning_percent),
                cx,
            );
        }
        for (id, rule) in &config.bots {
            let target = BudgetTarget::bot(id.clone(), String::new());
            self.usage_set_field(
                &amount_key(&target),
                "Bot budget amount (USD)",
                "10.00",
                &format!("{:.2}", rule.amount_usd),
                cx,
            );
            self.usage_set_field(
                &warning_key(&target),
                "Bot warning threshold (%)",
                "80",
                &format!("{:.0}", rule.warning_percent),
                cx,
            );
        }
    }

    fn usage_value(&self, key: &str, cx: &App) -> String {
        self.fields
            .get(key)
            .map(|input| input.read(cx).content.to_string())
            .unwrap_or_default()
    }

    fn usage_set_field(
        &mut self,
        key: &str,
        label: &'static str,
        placeholder: &'static str,
        text: &str,
        cx: &mut Context<Self>,
    ) {
        if self.usage_value(key, cx) == text {
            return;
        }
        let input = self.usage_input(key, label, placeholder, cx);
        input.update(cx, |input, cx| input.set_text(text.to_owned(), cx));
    }

    fn usage_input(
        &mut self,
        key: &str,
        label: &'static str,
        placeholder: &'static str,
        cx: &mut Context<Self>,
    ) -> gpui::Entity<Input> {
        if let Some(input) = self.fields.get(key) {
            return input.clone();
        }
        let input = cx.new(|cx| {
            let mut input = Input::field(label, placeholder, content(0.35), cx);
            input.set_font_size(12.);
            input
        });
        self.fields.insert(key.to_owned(), input.clone());
        input
    }

    fn usage_field(
        &mut self,
        key: &str,
        label: &'static str,
        placeholder: &'static str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let input = self.usage_input(key, label, placeholder, cx);
        let selector = format!("settings-{key}");
        div()
            .debug_selector(move || selector.clone())
            .w(px(168.))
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

    fn usage_period_picker(
        &self,
        id: &str,
        selected: BudgetPeriod,
        cx: &mut Context<Self>,
        change: impl Fn(&mut Self, BudgetPeriod, &mut Context<Self>) + Clone + 'static,
    ) -> AnyElement {
        div()
            .id(SharedString::from(format!("usage-period-{id}")))
            .role(Role::RadioGroup)
            .aria_label("Budget period")
            .flex()
            .items_center()
            .gap(px(2.))
            .rounded_md()
            .border_1()
            .border_color(content(0.1))
            .p(px(2.))
            .text_size(px(12.))
            .line_height(px(16.))
            .children(BudgetPeriod::ALL.into_iter().map(|period| {
                let is_selected = selected == period;
                let change = change.clone();
                let button_id = format!("usage-period-{id}-{}", period.id());
                div()
                    .id(SharedString::from(button_id.clone()))
                    .debug_selector({
                        let selector = format!("settings-{button_id}");
                        move || selector.clone()
                    })
                    .role(Role::RadioButton)
                    .aria_label(period.label())
                    .aria_selected(is_selected)
                    .px(px(10.))
                    .py_1()
                    .rounded(px(5.))
                    .tab_index(0)
                    .focus(crate::primitives::focus_ring)
                    .cursor_pointer()
                    .map(|d| {
                        if is_selected {
                            d.bg(content(0.1)).text_color(content(1.))
                        } else {
                            d.text_color(content(0.5))
                                .hover(|s| s.text_color(content(1.)))
                        }
                    })
                    .child(period.label())
                    .on_click(cx.listener(move |this, _, _, cx| change(this, period, cx)))
            }))
            .into_any_element()
    }

    fn usage_parse_rule(
        &self,
        target: &BudgetTarget,
        period: BudgetPeriod,
        cx: &App,
    ) -> Result<BudgetRule, String> {
        let amount_text = self
            .usage_value(&amount_key(target), cx)
            .trim()
            .trim_start_matches('$')
            .replace(',', "");
        let amount_usd = amount_text
            .parse::<f64>()
            .map_err(|_| "Enter a positive USD amount (for example 25.00).".to_owned())?;
        let warning_text = self
            .usage_value(&warning_key(target), cx)
            .trim()
            .trim_end_matches('%')
            .to_owned();
        let warning_percent = warning_text.parse::<f64>().map_err(|_| {
            "Enter a warning threshold between 1 and 100 (for example 80).".to_owned()
        })?;
        let rule = BudgetRule::new(period, amount_usd, warning_percent);
        rule.validate()?;
        Ok(rule)
    }

    fn usage_current_rule(&self, target: &BudgetTarget) -> Option<BudgetRule> {
        match target {
            BudgetTarget::Global => self.usage.overview.config.global.clone(),
            BudgetTarget::Bot { id, .. } => self.usage.overview.config.bots.get(id).cloned(),
        }
    }

    fn usage_add_global(&mut self, cx: &mut Context<Self>) {
        self.usage_apply(
            "Global budget created.".into(),
            |store| {
                store.set_usage_budget(&BudgetTarget::Global, Some(BudgetRule::default()))?;
                Ok(())
            },
            cx,
        );
    }

    fn usage_add_bot(&mut self, id: String, name: String, cx: &mut Context<Self>) {
        let target = BudgetTarget::bot(id, name);
        self.usage_apply(
            format!("{} budget created.", target.display_name()),
            |store| {
                store.set_usage_budget(&target, Some(BudgetRule::default()))?;
                Ok(())
            },
            cx,
        );
    }

    fn usage_remove_bot(&mut self, target: BudgetTarget, cx: &mut Context<Self>) {
        self.usage_apply(
            format!("{} budget removed.", target.display_name()),
            |store| {
                store.set_usage_budget(&target, None)?;
                Ok(())
            },
            cx,
        );
    }

    fn usage_save_target(
        &mut self,
        target: BudgetTarget,
        period: BudgetPeriod,
        cx: &mut Context<Self>,
    ) {
        let rule = match self.usage_parse_rule(&target, period, cx) {
            Ok(rule) => rule,
            Err(error) => {
                self.usage.error = Some(error);
                self.usage.notice = None;
                cx.notify();
                return;
            }
        };
        self.usage_apply(
            format!("{} budget saved.", target.display_name()),
            move |store| {
                store.set_usage_budget(&target, Some(rule))?;
                Ok(())
            },
            cx,
        );
    }

    fn usage_set_period(
        &mut self,
        target: BudgetTarget,
        period: BudgetPeriod,
        cx: &mut Context<Self>,
    ) {
        let Some(mut rule) = self.usage_current_rule(&target) else {
            return;
        };
        if rule.period == period {
            return;
        }
        rule.period = period;
        self.usage_apply(
            "Budget period updated.".into(),
            move |store| {
                store.set_usage_budget(&target, Some(rule))?;
                Ok(())
            },
            cx,
        );
    }

    fn usage_resume(&mut self, target: BudgetTarget, cx: &mut Context<Self>) {
        let notice = format!("{} resumed for this period.", target.display_name());
        self.usage_apply(
            notice,
            move |store| {
                let now = native_code_core::time::now_ms().min(i64::MAX as u64) as i64;
                store.resume_usage_budget(&target, now)?;
                Ok(())
            },
            cx,
        );
    }

    fn usage_status_block(
        &self,
        status: &BudgetStatus,
        bar_selector: &str,
        banner_selector: &str,
    ) -> AnyElement {
        let mut block = div()
            .px(px(16.))
            .py(px(12.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(content(0.9))
                            .child(status.target.scope_label(status.period)),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(11.5))
                            .text_color(content(0.55))
                            .child(status_summary(status)),
                    ),
            )
            .child(progress_bar(bar_selector, status, 7.));
        if status.warning || status.paused {
            block = block.child(warning_banner(banner_selector, status));
        }
        if status.unpriced_turns > 0 {
            block = block.child(
                div()
                    .text_size(px(11.))
                    .line_height(px(16.))
                    .text_color(content(0.45))
                    .child(format!(
                        "{} turn(s) had no known price and are excluded from spend.",
                        status.unpriced_turns
                    )),
            );
        }
        block.into_any_element()
    }

    fn usage_actions(
        &self,
        target: &BudgetTarget,
        paused: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id_prefix = match target {
            BudgetTarget::Global => "usage-global".to_owned(),
            BudgetTarget::Bot { id, .. } => format!("usage-bot-{id}"),
        };
        let save_id = format!("{id_prefix}-save");
        let remove_id = format!("{id_prefix}-remove");
        let resume_id = format!("{id_prefix}-resume");
        let save = primary_button(SharedString::from(save_id.clone()), "Save budget", false)
            .debug_selector({
                let selector = format!("settings-{save_id}");
                move || selector.clone()
            })
            .h(px(28.))
            .on_click({
                let target = target.clone();
                let period = self
                    .usage_current_rule(&target)
                    .map(|rule| rule.period)
                    .unwrap_or_default();
                cx.listener(move |this, _, _, cx| {
                    this.usage_save_target(target.clone(), period, cx);
                })
            });
        let remove = secondary_button(SharedString::from(remove_id.clone()), "Remove", true, false)
            .debug_selector({
                let selector = format!("settings-{remove_id}");
                move || selector.clone()
            })
            .h(px(28.))
            .on_click({
                let target = target.clone();
                cx.listener(move |this, _, _, cx| this.usage_remove_bot(target.clone(), cx))
            });
        let mut row = div().flex().items_center().gap(px(8.));
        if paused {
            let resume_target = target.clone();
            row = row.child(
                secondary_button(
                    SharedString::from(resume_id.clone()),
                    "Resume for this period",
                    false,
                    false,
                )
                .debug_selector({
                    let selector = format!("settings-{resume_id}");
                    move || selector.clone()
                })
                .h(px(28.))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.usage_resume(resume_target.clone(), cx);
                })),
            );
        }
        row.child(remove).child(save).into_any_element()
    }

    fn usage_form_children(
        &mut self,
        target: BudgetTarget,
        rule: &BudgetRule,
        status: Option<&BudgetStatus>,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let scope = scope_slug(&target);
        let amount = self.usage_field(&amount_key(&target), "Budget amount (USD)", "10.00", cx);
        let warning = self.usage_field(&warning_key(&target), "Warning threshold (%)", "80", cx);
        let period_change = {
            let target = target.clone();
            move |this: &mut Self, period: BudgetPeriod, cx: &mut Context<Self>| {
                this.usage_set_period(target.clone(), period, cx);
            }
        };
        let period = self.usage_period_picker(&scope, rule.period, cx, period_change);
        let pinned = target.clone();
        let period_row = self.row(
            None,
            false,
            "Period",
            Some("Local calendar period. Weekly starts Monday; monthly starts on the 1st.".into()),
            vec![period],
        );
        let amount_row = self.row(
            None,
            false,
            "Amount (USD)",
            Some("Estimated local list-price spend from the usage ledger.".into()),
            vec![amount],
        );
        let warning_row = self.row(
            None,
            false,
            "Warning threshold",
            Some("Percentage of the cap that triggers the one-time warning.".into()),
            vec![warning],
        );
        let actions = self.usage_actions(&pinned, status.is_some_and(|status| status.paused), cx);
        let action_row = div()
            .px(px(16.))
            .py(px(12.))
            .flex()
            .justify_end()
            .child(actions)
            .into_any_element();
        vec![period_row, amount_row, warning_row, action_row]
    }

    pub(in crate::settings) fn watch_usage(&mut self, cx: &mut Context<Self>) {
        if self.section != Section::Usage {
            return;
        }
        if !self.usage.loaded {
            self.usage.loaded = true;
            self.usage_reload(cx);
        } else {
            cx.notify();
        }
    }

    pub(in crate::settings) fn leave_usage(&mut self, _cx: &mut Context<Self>) {
        self.usage = UsageBudgetState::default();
    }

    fn usage_bot_card(
        &mut self,
        mono: MonoSetting,
        global: Option<&BudgetStatus>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let target = BudgetTarget::bot(mono.id.clone(), mono.name.clone());
        let override_status = self
            .usage
            .overview
            .bot_effective
            .get(&mono.id)
            .and_then(|view| view.override_status.clone());
        let mut card = div()
            .debug_selector({
                let selector = format!("settings-usage-bot-{}", mono.id);
                move || selector.clone()
            })
            .px(px(16.))
            .py(px(14.))
            .border_t_1()
            .border_color(content(0.06))
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        div()
                            .text_size(px(12.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(content(0.92))
                            .child(mono.name.clone()),
                    )
                    .when_some(override_status.as_ref(), |d, status| {
                        d.child(crate::settings::widgets::status_badge(
                            if status.paused {
                                "Paused"
                            } else if status.warning {
                                "Warning"
                            } else {
                                "Active"
                            },
                            content(0.72),
                            true,
                        ))
                    }),
            );
        match override_status {
            Some(status) => {
                let bar = format!("usage-bot-bar-{}", mono.id);
                let banner = format!("usage-bot-banner-{}", mono.id);
                card = card
                    .child(self.usage_status_block(&status, &bar, &banner))
                    .when_some(global.filter(|global| global.paused && !status.paused), |d, global| {
                        d.child(
                            div()
                                .debug_selector(|| "usage-bot-global-paused".into())
                                .text_size(px(11.))
                                .line_height(px(16.))
                                .text_color(content(0.62))
                                .child(format!(
                                    "The global budget is also paused ({}); resume it above to unblock every Bot.",
                                    status_summary(global)
                                )),
                        )
                    });
                let Some(rule) = self.usage_current_rule(&target) else {
                    return card.into_any_element();
                };
                let children = self.usage_form_children(target.clone(), &rule, Some(&status), cx);
                card = card.children(children);
            }
            None => {
                let description = match global {
                    Some(global) if global.paused => format!(
                        "No Bot override · global budget paused ({})",
                        status_summary(global)
                    ),
                    Some(global) => format!(
                        "No Bot override · global budget applies ({})",
                        status_summary(global)
                    ),
                    None => "No Bot override · no global budget applies.".to_owned(),
                };
                let add_id = format!("usage-bot-add-{}", mono.id);
                let target_add = target.clone();
                card = card
                    .child(
                        div()
                            .text_size(px(11.5))
                            .line_height(px(17.))
                            .text_color(content(0.5))
                            .child(description),
                    )
                    .child(
                        secondary_button(
                            SharedString::from(add_id.clone()),
                            "Add Bot budget",
                            false,
                            false,
                        )
                        .debug_selector({
                            let selector = format!("settings-{add_id}");
                            move || selector.clone()
                        })
                        .h(px(28.))
                        .on_click({
                            let id = target_add.bot_id().unwrap_or_default().to_owned();
                            let name = mono.name.clone();
                            cx.listener(move |this, _, _, cx| {
                                this.usage_add_bot(id.clone(), name.clone(), cx);
                            })
                        }),
                    );
            }
        }
        card.into_any_element()
    }

    pub(super) fn usage_page(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut page = Vec::new();
        if let Some(error) = self.usage.error.clone() {
            page.push(note(error));
        }
        if let Some(notice) = self.usage.notice.clone() {
            page.push(note(notice));
        }
        if !self.usage.loaded {
            page.push(note("Loading budgets…"));
            return page;
        }
        let config: BudgetConfig = self.usage.overview.config.clone();
        let global_status = self.usage.overview.global.clone();
        let mut global_children = Vec::new();
        if let Some(status) = &global_status {
            global_children.push(self.usage_status_block(
                status,
                "usage-global-bar",
                "usage-global-banner",
            ));
        }
        match config.global.clone() {
            Some(rule) => {
                let children = self.usage_form_children(
                    BudgetTarget::Global,
                    &rule,
                    global_status.as_ref(),
                    cx,
                );
                global_children.extend(children);
                // The global action row uses the static ids the tests expect.
                // (usage_form_children already emitted the Save/Remove controls.)
            }
            None => {
                global_children.push(
                    div()
                        .px(px(16.))
                        .py(px(14.))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(12.))
                        .child(
                            div()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(2.))
                                .child(
                                    div()
                                        .debug_selector(|| "usage-global-empty".into())
                                        .text_size(px(12.))
                                        .text_color(content(0.82))
                                        .child("No global budget set."),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.))
                                        .line_height(px(16.))
                                        .text_color(content(0.45))
                                        .child(
                                            "New turns are not capped globally. Per-Bot overrides still apply.",
                                        ),
                                ),
                        )
                        .child(
                            secondary_button(
                                "usage-global-add",
                                "Set global budget",
                                false,
                                false,
                            )
                            .debug_selector(|| "settings-usage-global-add".into())
                            .h(px(28.))
                            .on_click(cx.listener(|this, _, _, cx| this.usage_add_global(cx))),
                        )
                        .into_any_element(),
                );
            }
        }
        page.push(self.group(
            Some("usage-global"),
            true,
            "Global budget",
            Some(
                "Caps every local turn across models and Bots. Cost comes from the local usage ledger; turns without token data or known price are excluded from USD spend."
                    .into(),
            ),
            None,
            global_children,
        ));

        let bots: Vec<MonoSetting> = self
            .ctx
            .monos
            .iter()
            .filter(|mono| !mono.archived)
            .cloned()
            .collect();
        let mut bot_children = Vec::new();
        if bots.is_empty() {
            bot_children.push(
                div()
                    .debug_selector(|| "usage-bots-empty".into())
                    .px(px(16.))
                    .py(px(14.))
                    .text_size(px(11.5))
                    .line_height(px(17.))
                    .text_color(content(0.45))
                    .child("No active Bots yet. Create a Bot to give it its own budget.")
                    .into_any_element(),
            );
        } else {
            for mono in bots {
                bot_children.push(self.usage_bot_card(mono, global_status.as_ref(), cx));
            }
        }
        page.push(self.group(
            Some("usage-bots"),
            false,
            "Bot budgets",
            Some(
                "Optional per-Bot overrides. The global cap still applies on top of each Bot budget."
                    .into(),
            ),
            None,
            bot_children,
        ));
        page.push(
            div()
                .px(px(2.))
                .pt(px(10.))
                .text_size(px(11.))
                .line_height(px(16.))
                .text_color(content(0.4))
                .child(
                    "Budgets pause new turns/messages and scheduled Bot runs while over the cap. Raise the limit or resume manually for the current period from this page or the Bot profile.",
                )
                .into_any_element(),
        );
        page
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::locked;
    use crate::settings::{Preferences, SettingsContext};
    use gpui::{
        Bounds, TestAppContext, VisualTestContext, WindowBounds, WindowOptions, point, px, size,
    };
    use native_code_core::store::Store;
    use native_code_core::usage_ledger::{Tokens, UsageRecord, local_day};
    use std::sync::{Arc, Mutex};

    fn seeded_store() -> (crate::runtime::Database, String) {
        let store = Store::open(std::path::Path::new(":memory:")).unwrap();
        let day = local_day(native_code_core::time::now_ms().min(i64::MAX as u64) as i64);
        let pricing = store.usage_pricing().unwrap();
        store
            .set_usage_budget(
                &BudgetTarget::Global,
                Some(BudgetRule::new(BudgetPeriod::Daily, 2., 80.)),
            )
            .unwrap();
        store
            .set_usage_budget(
                &BudgetTarget::bot("bot-memoria", "Memoria"),
                Some(BudgetRule::new(BudgetPeriod::Daily, 10., 80.)),
            )
            .unwrap();
        for (session, agent, agent_id, turn) in
            [(1, "Memoria", "bot-memoria", "t1"), (2, "Main", "", "t2")]
        {
            let mut record = UsageRecord {
                session_id: session,
                turn_key: turn.into(),
                at_ms: 0,
                day: day.clone(),
                project: "/repo".into(),
                agent: agent.into(),
                agent_id: agent_id.into(),
                model: "claude-sonnet-5".into(),
                harness: "claude".into(),
                tokens: Tokens {
                    input: 1_000_000,
                    ..Default::default()
                },
                user_messages: 1,
                assistant_messages: 1,
                has_token_data: true,
                cost_usd: None,
            };
            record.estimate_cost(&pricing);
            store.record_usage(&record).unwrap();
        }
        (Arc::new(Mutex::new(store)), day)
    }

    fn mono_setting(id: &str, name: &str) -> MonoSetting {
        MonoSetting {
            id: id.into(),
            name: name.into(),
            mascot: "bloub".into(),
            color: 0xffffff,
            projects: Vec::new(),
            show: true,
            folders: true,
            archived: false,
            heartbeat_minutes: 0,
            max_active_sessions: 2,
        }
    }

    fn window(
        context: SettingsContext,
        cx: &mut TestAppContext,
    ) -> gpui::WindowHandle<SettingsView> {
        let window = cx.update(|cx| {
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        point(px(0.), px(0.)),
                        size(px(1200.), px(3000.)),
                    ))),
                    ..Default::default()
                },
                |_, cx| {
                    cx.new(|cx| {
                        let mut view = SettingsView::new(
                            Section::Usage,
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

    #[gpui::test]
    fn usage_page_renders_global_and_bot_budgets_and_resumes_globally(cx: &mut TestAppContext) {
        let (store, _day) = seeded_store();
        let context = SettingsContext {
            store: Some(store.clone()),
            monos: vec![mono_setting("bot-memoria", "Memoria")],
            ..Default::default()
        };
        let first = window(context, cx);
        let visual = &mut VisualTestContext::from_window(first.into(), cx);
        visual.run_until_parked();
        visual.refresh().unwrap();

        for selector in [
            "settings-page-header",
            "settings-group-usage-global",
            "usage-global-bar",
            "usage-global-banner",
            "settings-usage-global-amount",
            "settings-usage-global-warning",
            "settings-usage-global-save",
            "settings-usage-global-remove",
            "settings-usage-global-resume",
            "settings-usage-bot-bot-memoria",
            "usage-bot-bar-bot-memoria",
            "settings-usage-bot-bot-memoria-save",
            "settings-usage-bot-bot-memoria-remove",
        ] {
            assert!(
                visual.debug_bounds(selector).is_some(),
                "{selector} should render in Settings -> Usage"
            );
        }
        // $4 spent against a $2 daily cap: paused until the user resumes.
        let before = locked(&store)
            .unwrap()
            .usage_budget_status(&BudgetTarget::Global, now_ms())
            .unwrap()
            .unwrap();
        assert_eq!(
            before.state,
            native_code_core::usage_ledger::BudgetState::Paused
        );
        assert!(before.paused_message().contains("Budget exceeded"));

        let resume = visual.debug_bounds("settings-usage-global-resume").unwrap();
        visual.simulate_click(resume.center(), Default::default());
        visual.run_until_parked();
        visual.refresh().unwrap();
        let after = locked(&store)
            .unwrap()
            .usage_budget_status(&BudgetTarget::Global, now_ms())
            .unwrap()
            .unwrap();
        assert_eq!(
            after.state,
            native_code_core::usage_ledger::BudgetState::Active
        );
        assert!(after.resumed);
        assert!(
            visual
                .debug_bounds("settings-usage-global-resume")
                .is_none(),
            "the resume control disappears once the current period is resumed"
        );
        assert!(visual.debug_bounds("usage-global-bar").is_some());
    }

    #[gpui::test]
    fn usage_page_empty_states_offer_creating_global_and_bot_budgets(cx: &mut TestAppContext) {
        let store = Store::open(std::path::Path::new(":memory:")).unwrap();
        let context = SettingsContext {
            store: Some(Arc::new(Mutex::new(store))),
            monos: vec![],
            ..Default::default()
        };
        let first_window = window(context.clone(), cx);
        let visual = &mut VisualTestContext::from_window(first_window.into(), cx);
        visual.run_until_parked();
        visual.refresh().unwrap();
        assert!(visual.debug_bounds("usage-global-empty").is_some());
        assert!(visual.debug_bounds("settings-usage-global-add").is_some());
        assert!(visual.debug_bounds("usage-bots-empty").is_some());

        let add = visual.debug_bounds("settings-usage-global-add").unwrap();
        visual.simulate_click(add.center(), Default::default());
        visual.run_until_parked();
        visual.refresh().unwrap();
        assert!(visual.debug_bounds("usage-global-empty").is_none());
        assert!(visual.debug_bounds("usage-global-bar").is_some());
        assert!(visual.debug_bounds("settings-usage-global-save").is_some());
        let saved = locked(context.store.as_ref().unwrap())
            .unwrap()
            .usage_budget_config()
            .unwrap();
        assert_eq!(saved.global.unwrap().period, BudgetPeriod::Monthly);

        // Editing the amount/warning and choosing a period persists on Save.
        let global_target = BudgetTarget::Global;
        first_window
            .update(visual, |view, _, cx| {
                view.usage_set_field(
                    &amount_key(&global_target),
                    "Global budget amount (USD)",
                    "10.00",
                    "7.50",
                    cx,
                );
                view.usage_set_field(
                    &warning_key(&global_target),
                    "Global warning threshold (%)",
                    "80",
                    "75",
                    cx,
                );
                view.usage_save_target(global_target.clone(), BudgetPeriod::Daily, cx);
            })
            .unwrap();
        visual.run_until_parked();
        let saved = locked(context.store.as_ref().unwrap())
            .unwrap()
            .usage_budget_config()
            .unwrap()
            .global
            .unwrap();
        assert_eq!(saved.amount_usd, 7.5);
        assert_eq!(saved.warning_percent, 75.);
        assert_eq!(saved.period, BudgetPeriod::Daily);

        // A Bot with no override offers adding one; it then renders its own bar.
        let context = SettingsContext {
            store: context.store.clone(),
            monos: vec![mono_setting("bot-dev", "Developer")],
            ..Default::default()
        };
        let second = window(context.clone(), cx);
        let visual = &mut VisualTestContext::from_window(second.into(), cx);
        visual.run_until_parked();
        visual.refresh().unwrap();
        assert!(visual.debug_bounds("settings-usage-bot-bot-dev").is_some());
        let add = visual
            .debug_bounds("settings-usage-bot-add-bot-dev")
            .expect("Add Bot budget button");
        visual.simulate_click(add.center(), Default::default());
        visual.run_until_parked();
        visual.refresh().unwrap();
        assert!(visual.debug_bounds("usage-bot-bar-bot-dev").is_some());
        assert!(
            visual
                .debug_bounds("settings-usage-bot-bot-dev-save")
                .is_some()
        );
        let saved = locked(context.store.as_ref().unwrap())
            .unwrap()
            .usage_budget_config()
            .unwrap();
        assert!(saved.bots.contains_key("bot-dev"));

        let bot_target = BudgetTarget::bot("bot-dev", "Developer");
        second
            .update(visual, |view, _, cx| {
                view.usage_set_field(
                    &amount_key(&bot_target),
                    "Bot budget amount (USD)",
                    "10.00",
                    "3.00",
                    cx,
                );
                view.usage_set_field(
                    &warning_key(&bot_target),
                    "Bot warning threshold (%)",
                    "80",
                    "90",
                    cx,
                );
                view.usage_save_target(bot_target.clone(), BudgetPeriod::Weekly, cx);
            })
            .unwrap();
        visual.run_until_parked();
        let saved = locked(context.store.as_ref().unwrap())
            .unwrap()
            .usage_budget_config()
            .unwrap();
        let rule = &saved.bots["bot-dev"];
        assert_eq!(rule.amount_usd, 3.);
        assert_eq!(rule.warning_percent, 90.);
        assert_eq!(rule.period, BudgetPeriod::Weekly);
    }

    fn now_ms() -> i64 {
        native_code_core::time::now_ms().min(i64::MAX as u64) as i64
    }
}
