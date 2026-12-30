//! Shell-side budget evaluation, one-shot threshold notices and Settings/UI
//! refresh hooks. Evaluation itself lives in core (`Store::evaluate_usage_budgets`).
use super::*;
use native_code_core::usage_ledger::{BudgetEvent, BudgetEventKind};

impl Shell {
    /// Evaluate every configured budget at most once at a time. The core
    /// helper persists `warnedPeriod`/`pausedPeriod`, so repeated polls and
    /// app restarts never duplicate a notice for the same period.
    pub(super) fn poll_budgets(&mut self, cx: &mut Context<Self>) {
        if self.notification_state.budget_polling {
            return;
        }
        self.notification_state.budget_polling = true;
        let bots: Vec<(String, String)> = self
            .bots
            .as_ref()
            .map(|bots| {
                bots.read(cx)
                    .roster
                    .bots
                    .iter()
                    .map(|bot| (bot.id.clone(), bot.label()))
                    .collect()
            })
            .unwrap_or_default();
        let store = self.store.clone();
        let work = cx.background_executor().spawn(async move {
            let db = locked(&store)?;
            let now = native_code_core::time::now_ms().min(i64::MAX as u64) as i64;
            db.evaluate_usage_budgets(&bots, now)
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                this.notification_state.budget_polling = false;
                match result {
                    Ok(evaluation) => {
                        let mut changed = false;
                        if let Some(bots) = &this.bots {
                            let overview = evaluation.overview;
                            let epoch = crate::runtime::usage_epoch();
                            bots.update(cx, |bots, cx| {
                                bots.budget_spend_epoch = epoch;
                                if bots.budget_overview != overview {
                                    bots.budget_overview = overview;
                                    cx.notify();
                                }
                            });
                        }
                        if !evaluation.events.is_empty() {
                            this.notification_state
                                .budget_notices
                                .extend(evaluation.events);
                            changed = true;
                        }
                        if changed {
                            cx.notify();
                        }
                    }
                    Err(error) => {
                        this.error = Some(format!("Could not evaluate spending budgets: {error}"));
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    pub(super) fn global_budget_block(&self, cx: &App) -> Option<String> {
        if let Some(bots) = &self.bots {
            return bots
                .read(cx)
                .budget_block_for(None)
                .map(|block| block.message);
        }
        let now = native_code_core::time::now_ms().min(i64::MAX as u64) as i64;
        locked(&self.store)
            .ok()
            .and_then(|store| store.usage_budget_block(None, now).ok().flatten())
            .map(|block| block.message)
    }

    /// Settings saved/removed a budget or resumed a scope.
    pub(super) fn budgets_changed(&mut self, cx: &mut Context<Self>) {
        if let Some(bots) = &self.bots {
            bots.update(cx, |bots, cx| bots.refresh_budgets(cx));
        }
        self.usage_footer
            .update(cx, |footer, cx| footer.refresh_budget(cx));
        self.poll_budgets(cx);
    }

    /// A discrete glass toast for a threshold warning or auto-pause notice.
    pub(super) fn budget_notice_card(
        &self,
        event: BudgetEvent,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let paused = event.kind == BudgetEventKind::Paused;
        let title = if paused {
            "Budget exceeded"
        } else {
            "Budget warning"
        };
        crate::notifications::surface::toast_frame()
            .id("budget-notice")
            .debug_selector(|| "budget-notice".into())
            .role(if paused { Role::Alert } else { Role::Status })
            .aria_label(event.message.clone())
            .when(paused, |d| d.border_color(content(0.32)))
            .child(
                div()
                    .px(px(14.))
                    .py_3()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(icon("circle-alert", 16.).text_color(content(0.85)))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(px(13.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(content(0.95))
                                    .child(title),
                            )
                            .child(
                                icon_button(
                                    "budget-notice-dismiss",
                                    "Dismiss budget notice",
                                    "close",
                                )
                                .debug_selector(|| "budget-notice-dismiss".into())
                                .on_click(cx.listener(
                                    |this, _, _, cx| {
                                        if !this.notification_state.budget_notices.is_empty() {
                                            this.notification_state.budget_notices.remove(0);
                                        }
                                        cx.notify();
                                    },
                                )),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .line_height(px(19.5))
                            .text_color(content(0.78))
                            .child(event.message),
                    )
                    .child(
                        div().flex().justify_end().child(
                            crate::settings::widgets::secondary_button(
                                "budget-notice-open",
                                "Open Usage",
                                false,
                                false,
                            )
                            .debug_selector(|| "budget-notice-open".into())
                            .h(px(26.))
                            .on_click(cx.listener(
                                |this, _, window, cx| {
                                    this.notification_state.budget_notices.clear();
                                    this.open_settings(crate::settings::Section::Usage, window, cx);
                                },
                            )),
                        ),
                    ),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::TestAppContext;
    use native_code_core::usage_ledger::{
        BudgetPeriod, BudgetRule, BudgetTarget, Tokens, UsageRecord, local_day,
    };

    #[gpui::test]
    fn threshold_warns_once_and_the_notice_opens_usage_settings(cx: &mut TestAppContext) {
        let (window, _, _) = crate::shell::tests::window(cx);
        window
            .update(cx, |shell, _, cx| {
                {
                    let db = locked(&shell.store).unwrap();
                    let now = native_code_core::time::now_ms().min(i64::MAX as u64) as i64;
                    let day = local_day(now);
                    db.set_usage_budget(
                        &BudgetTarget::Global,
                        Some(BudgetRule::new(BudgetPeriod::Daily, 10., 80.)),
                    )
                    .unwrap();
                    let pricing = db.usage_pricing().unwrap();
                    for session in 1..=4 {
                        let mut row = UsageRecord {
                            session_id: session,
                            turn_key: "t".into(),
                            at_ms: 0,
                            day: day.clone(),
                            project: "/repo".into(),
                            agent: "Main".into(),
                            agent_id: String::new(),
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
                        row.estimate_cost(&pricing);
                        db.record_usage(&row).unwrap();
                    }
                }
                shell.poll_budgets(cx);
            })
            .unwrap();
        cx.run_until_parked();
        cx.run_until_parked();
        let visual = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        visual.refresh().unwrap();
        visual.run_until_parked();
        assert!(
            visual.debug_bounds("budget-notice").is_some(),
            "80% threshold shows the discrete budget toast"
        );
        assert!(visual.debug_bounds("budget-notice-open").is_some());
        window
            .update(visual, |shell, _, _| {
                assert_eq!(shell.notification_state.budget_notices.len(), 1);
                assert_eq!(
                    shell.notification_state.budget_notices[0].kind,
                    BudgetEventKind::Warning
                );
            })
            .unwrap();

        // Polling again does not duplicate the warning for the same period.
        window
            .update(visual, |shell, _, cx| shell.poll_budgets(cx))
            .unwrap();
        visual.run_until_parked();
        visual.run_until_parked();
        window
            .update(visual, |shell, _, _| {
                assert_eq!(
                    shell.notification_state.budget_notices.len(),
                    1,
                    "one warning per period"
                );
            })
            .unwrap();

        let open = visual.debug_bounds("budget-notice-open").unwrap();
        visual.simulate_click(open.center(), Default::default());
        visual.run_until_parked();
        visual.refresh().unwrap();
        window
            .update(visual, |shell, _, _| {
                assert!(shell.settings.is_some(), "Open Usage opens Settings");
                assert!(shell.notification_state.budget_notices.is_empty());
            })
            .unwrap();
        assert!(visual.debug_bounds("settings-group-usage-global").is_some());
    }
}
