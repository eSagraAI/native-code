//! Spending-budget state, gates and profile surface for Bots.
use super::*;
use crate::budget_ui::{progress_bar, status_summary, warning_banner};
use native_code_core::usage_ledger::{BudgetBlock, BudgetStatus};

pub(super) fn budget_bots(roster: &Roster) -> Vec<(String, String)> {
    roster
        .monos
        .iter()
        .map(|mono| (mono.id.clone(), mono.label()))
        .collect()
}

fn label(text: &'static str) -> AnyElement {
    div()
        .text_size(px(10.5))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(content(0.45))
        .child(text)
        .into_any_element()
}

impl Monos {
    /// Fresh gate check for a Bot (global cap plus its own override). With
    /// `None`, checks only the global budget.
    pub(crate) fn budget_block_for(&self, bot_id: Option<&str>) -> Option<BudgetBlock> {
        let now = native_code_core::time::now_ms().min(i64::MAX as u64) as i64;
        let db = locked(&self.store).ok()?;
        match bot_id {
            Some(id) => {
                let name = self.roster.get(id).map(Mono::label).unwrap_or_default();
                db.usage_budget_block(Some((id, name.as_str())), now)
                    .ok()
                    .flatten()
            }
            None => db.usage_budget_block(None, now).ok().flatten(),
        }
    }

    /// Bots blocked by either the global cap or their own override (used to
    /// keep habits and heartbeats from starting while paused).
    pub(crate) fn blocked_bot_ids(&self) -> HashSet<String> {
        let now = native_code_core::time::now_ms().min(i64::MAX as u64) as i64;
        let bots = budget_bots(&self.roster);
        locked(&self.store)
            .ok()
            .and_then(|db| db.usage_budget_overview(&bots, now).ok())
            .map(|overview| {
                overview
                    .bot_effective
                    .values()
                    .filter(|view| view.block().is_some())
                    .map(|view| view.id.clone())
                    .collect()
            })
            .unwrap_or_default()
    }

    pub(crate) fn refresh_budgets(&mut self, cx: &mut Context<Self>) {
        let bots = budget_bots(&self.roster);
        let store = self.store.clone();
        let work = cx.background_executor().spawn(async move {
            let db = locked(&store)?;
            let now = native_code_core::time::now_ms().min(i64::MAX as u64) as i64;
            db.usage_budget_overview(&bots, now)
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(overview) => {
                    this.budget_error = None;
                    if this.budget_overview != overview {
                        this.budget_overview = overview;
                        cx.notify();
                    }
                }
                Err(error) => {
                    this.budget_error = Some(error);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(crate) fn resume_budget(&mut self, target: BudgetTarget, cx: &mut Context<Self>) {
        let store = self.store.clone();
        let work = cx.background_executor().spawn(async move {
            let db = locked(&store)?;
            let now = native_code_core::time::now_ms().min(i64::MAX as u64) as i64;
            db.resume_usage_budget(&target, now)
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(_) => {
                    this.error = None;
                    this.refresh_budgets(cx);
                }
                Err(error) => {
                    this.error = Some(error);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Open Settings → Usage from a Bot surface.
    pub(crate) fn open_usage_settings(&self, cx: &mut Context<Self>) {
        if self.parent_window.is_none() {
            return;
        }
        let owner = self.owner.clone();
        cx.spawn(async move |_, cx| {
            let _ = owner.update_in(cx, |shell, window, cx| {
                shell.open_settings(crate::settings::Section::Usage, window, cx);
            });
        })
        .detach();
    }

    fn budget_controls(
        &self,
        target: BudgetTarget,
        status: &BudgetStatus,
        prefix: &'static str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let resume_target = target.clone();
        let mut controls = div().flex().items_center().gap(px(8.));
        if status.paused {
            controls = controls.child(
                crate::settings::widgets::primary_button(
                    SharedString::from(format!("{prefix}-resume")),
                    "Resume for this period",
                    false,
                )
                .debug_selector(move || format!("{prefix}-resume"))
                .h(px(28.))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.resume_budget(resume_target.clone(), cx);
                })),
            );
        }
        controls = controls.child(
            crate::settings::widgets::secondary_button(
                SharedString::from(format!("{prefix}-edit")),
                "Edit budget…",
                false,
                false,
            )
            .debug_selector(move || format!("{prefix}-edit"))
            .h(px(28.))
            .on_click(cx.listener(|this, _, _, cx| {
                this.profile = None;
                this.open_usage_settings(cx);
                cx.notify();
            })),
        );
        controls.into_any_element()
    }

    fn budget_status_block(
        &self,
        status: &BudgetStatus,
        title: &'static str,
        prefix: &'static str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let bar_selector = format!("{prefix}-bar");
        let banner_selector = format!("{prefix}-banner");
        let mut block = div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        div()
                            .text_size(px(12.))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(content(0.85))
                            .child(title),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(11.))
                            .text_color(content(0.5))
                            .child(status_summary(status)),
                    ),
            )
            .child(progress_bar(&bar_selector, status, 7.));
        if status.warning || status.paused {
            block = block.child(warning_banner(&banner_selector, status));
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
        block
            .child(self.budget_controls(status.target.clone(), status, prefix, cx))
            .into_any_element()
    }

    /// Budget section shown in the Bot profile.
    pub(super) fn profile_budget(&self, mono: &Mono, cx: &mut Context<Self>) -> AnyElement {
        let view = self.budget_overview.bot_effective.get(&mono.id);
        let override_status = view.and_then(|view| view.override_status.clone());
        let global_status = view
            .and_then(|view| view.global_status.clone())
            .or_else(|| self.budget_overview.global.clone());
        let mut section = div()
            .debug_selector(|| "mono-profile-budget".into())
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(label("Budget"));
        match (override_status, global_status) {
            (Some(override_status), global_status) => {
                section = section.child(self.budget_status_block(
                    &override_status,
                    "Bot budget",
                    "mono-profile-budget",
                    cx,
                ));
                if let Some(global) = global_status {
                    // Global still applies even with a Bot override.
                    if global.warning || global.paused {
                        section = section.child(self.budget_status_block(
                            &global,
                            "Global budget (also applies)",
                            "mono-profile-budget-global",
                            cx,
                        ));
                    }
                }
            }
            (None, Some(global)) => {
                section = section
                    .child(
                        div()
                            .text_size(px(11.))
                            .line_height(px(16.))
                            .text_color(content(0.45))
                            .child("No Bot override; the global budget applies."),
                    )
                    .child(self.budget_status_block(
                        &global,
                        "Global budget",
                        "mono-profile-budget",
                        cx,
                    ));
            }
            (None, None) => {
                section = section.child(
                    div()
                        .debug_selector(|| "mono-profile-budget-empty".into())
                        .text_size(px(12.))
                        .line_height(px(18.))
                        .text_color(content(0.5))
                        .child("No budget set for this Bot."),
                );
                section = section.child(
                    crate::settings::widgets::secondary_button(
                        "mono-profile-budget-edit",
                        "Set a budget…",
                        false,
                        false,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.profile = None;
                        this.open_usage_settings(cx);
                        cx.notify();
                    })),
                );
            }
        }
        if let Some(error) = &self.budget_error {
            section = section.child(
                div()
                    .text_size(px(11.))
                    .text_color(content(0.55))
                    .child(error.clone()),
            );
        }
        section.into_any_element()
    }
}
