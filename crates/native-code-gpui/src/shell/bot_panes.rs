//! Bots share the session pane tree: a Bot tab pulled onto a pane joins
//! its split, and a tab dropped on the visible Bot splits beside it. A Bot
//! pane renders the same chat as its tab, and becomes that tab again once it
//! stands alone.
use super::*;

/// The drop target standing for the visible Bot, before it becomes a pane.
pub(super) const BOT_VIEW: i64 = i64::MIN + 1;

impl Shell {
    pub(super) fn bot_pane_id(&self, id: i64) -> Option<&str> {
        match self.workspace.bot_panes.get(&id)? {
            TitleTab::Bot { id, .. } => Some(id),
            _ => None,
        }
    }

    /// The visible Bot as a drop target: its whole view, by edge.
    pub(super) fn bot_view_hit(&self, position: Point<Pixels>, cx: &App) -> Option<(i64, Edge)> {
        if !self.bot_active(cx) || self.app_view_open() {
            return None;
        }
        let bounds = self.bot_bounds.get()?;
        if !bounds.contains(&position) {
            return None;
        }
        let rect = Rect {
            x: 0.,
            y: 0.,
            w: bounds.size.width.as_f32(),
            h: bounds.size.height.as_f32(),
        };
        let x = (position.x - bounds.left()).as_f32();
        let y = (position.y - bounds.top()).as_f32();
        Some((BOT_VIEW, crate::pane_layout::edge_from_point(x, y, rect)))
    }

    /// A drop on the visible Bot first turns it into a lone pane in its own
    /// tab, so the drop can split beside it like any other pane.
    pub(super) fn resolve_bot_target(&mut self, target: i64, cx: &mut Context<Self>) -> i64 {
        if target != BOT_VIEW {
            return target;
        }
        let Some(bot) = self
            .active_title_tab(cx)
            .filter(|tab| matches!(tab, TitleTab::Bot { .. }))
        else {
            return target;
        };
        if let Some(bots) = self.bots.clone() {
            bots.update(cx, |m, cx| m.close(cx));
        }
        self.workspace.bot_tab_pane(bot)
    }

    /// A Bot tab released over a pane, or over another visible Bot.
    pub(super) fn drop_bot_tab(
        &mut self,
        bot: TitleTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((target, edge)) = self.pane_drag.take().and_then(|d| d.over) else {
            return;
        };
        self.tabs_frame.update(cx, |_, cx| cx.notify());
        let target = self.resolve_bot_target(target, cx);
        let before = self.active_leaves();
        let Some(pane) = self.workspace.place_bot(bot, target, edge) else {
            return;
        };
        self.begin_pane_motion(before, cx);
        self.fit_sidebar(cx);
        self.open_bot_pane(pane, window, cx);
    }

    /// Focus a Bot's pane, showing the tab that holds it.
    pub(super) fn open_bot_pane(&mut self, pane: i64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.bot_pane_id(pane).map(str::to_owned) else {
            return;
        };
        let Some(tab) = self.workspace.tab_of(pane) else {
            return;
        };
        if let Some(bots) = self.bots.clone() {
            bots.update(cx, |m, cx| {
                m.close(cx);
                m.pane_chat(&id, cx);
            });
        }
        self.navigation_revision += 1;
        self.leave_app_views(cx);
        self.leave_app_search(cx);
        self.close_preview(cx);
        self.history.record(pane);
        self.workspace.open(pane);
        self.review_focused = false;
        self.remember_title_tab(TitleTab::Session(tab));
        self.reveal_active_tab(cx);
        self.focus_active(window, cx);
        self.persist(cx);
        cx.notify();
    }

    /// The focused Bot pane's composer.
    pub(super) fn focus_bot_pane(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(id) = self
            .workspace
            .active
            .and_then(|pane| self.bot_pane_id(pane))
        else {
            return false;
        };
        match self
            .bots
            .as_ref()
            .and_then(|m| m.read(cx).selected_chat(id))
        {
            Some(chat) => window.focus(&chat.read(cx).input.focus_handle(cx), cx),
            None => window.focus(&self.focus, cx),
        }
        true
    }

    /// Opening a Bot that lives in a split focuses its pane instead of
    /// showing the same chat a second time.
    pub(super) fn redirect_bot_to_pane(&mut self, id: &str, cx: &mut Context<Self>) -> bool {
        let Some(pane) = self.workspace.bot_pane(id) else {
            return false;
        };
        if let Some(bots) = self.bots.clone() {
            bots.update(cx, |m, cx| m.close(cx));
        }
        cx.spawn(async move |this, cx| {
            let _ = this.update_in(cx, |this, window, cx| this.open_bot_pane(pane, window, cx));
        })
        .detach();
        true
    }

    pub(super) fn bot_panes_unsettled(&self, cx: &App) -> bool {
        self.workspace.bot_panes.keys().any(|pane| {
            self.workspace
                .tab_of(*pane)
                .is_none_or(|tab| !self.workspace.layout(tab).is_split())
                || self.bot_pane_id(*pane).is_none_or(|id| {
                    self.bots
                        .as_ref()
                        .is_none_or(|m| m.read(cx).roster.get(id).is_none())
                })
        })
    }

    /// Panes whose Bot was deleted close; a Bot left alone in its tab
    /// becomes its Bot tab again, shown when it had focus.
    pub(super) fn settle_bot_panes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.workspace.bot_panes.is_empty() {
            return;
        }
        let gone: Vec<i64> = self
            .workspace
            .bot_panes
            .keys()
            .copied()
            .filter(|pane| {
                self.bot_pane_id(*pane).is_none_or(|id| {
                    self.bots
                        .as_ref()
                        .is_none_or(|m| m.read(cx).roster.get(id).is_none())
                })
            })
            .collect();
        for pane in gone {
            self.workspace.close_pane(pane);
            self.workspace.bot_panes.remove(&pane);
        }
        let Some(bot) = self.workspace.settle_bot_panes() else {
            return;
        };
        self.pane_motion = None;
        self.open_title_tab(&bot, window, cx);
        self.persist(cx);
    }

    /// A Bot pane: its split header over the Bot's chat.
    pub(super) fn bot_pane_surface(
        &mut self,
        pane: i64,
        split: Option<f32>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let chat = self
            .bot_pane_id(pane)
            .and_then(|id| self.bots.as_ref()?.read(cx).selected_chat(id));
        if let Some(chat) = &chat {
            chat.update(cx, |chat, cx| chat.set_beside_pane(split.is_some(), cx));
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .when_some(split.filter(|p| *p > 0.), |d, p| {
                d.child(self.split_header(pane, p, true, cx))
            })
            .child(div().flex_1().min_h_0().flex().flex_col().children(chat))
            .into_any_element()
    }

    pub(super) fn bot_pane_title(&self, pane: i64, cx: &App) -> Option<String> {
        let id = self.bot_pane_id(pane)?;
        Some(self.bots.as_ref()?.read(cx).roster.get(id)?.label())
    }

    pub(super) fn bot_pane_mark(&self, pane: i64, cx: &App) -> Option<PaneMark> {
        let id = self.bot_pane_id(pane)?;
        let bot = self.bots.as_ref()?.read(cx).roster.get(id)?.clone();
        Some(PaneMark::Bot(bot.mascot, bot.color))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::tests::window;
    use gpui::{Modifiers, TestAppContext, VisualTestContext, point};

    fn pull(visual: &mut VisualTestContext, from: Point<Pixels>, to: Point<Pixels>) {
        visual.simulate_mouse_down(from, MouseButton::Left, Modifiers::default());
        visual.simulate_mouse_move(
            point(from.x, px(TITLE_BAR_HEIGHT + PANE_DROP_PULL + 10.)),
            MouseButton::Left,
            Modifiers::default(),
        );
        visual.simulate_mouse_move(to, MouseButton::Left, Modifiers::default());
        visual.run_until_parked();
        visual.simulate_mouse_up(to, MouseButton::Left, Modifiers::default());
        visual.run_until_parked();
        visual.refresh().unwrap();
        visual.run_until_parked();
    }

    #[gpui::test]
    fn a_bot_tab_pulled_onto_a_pane_splits_and_returns_to_its_tab(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_reduce_motion(true));
        let (window, _, first) = window(cx);
        window
            .update(cx, |shell, w, cx| {
                shell.bot_manager().update(cx, |m, cx| m.create(w, cx));
            })
            .unwrap();
        cx.run_until_parked();
        let bot = window
            .update(cx, |shell, w, cx| {
                let bot = shell.active_title_tab(cx).unwrap();
                shell
                    .bot_manager()
                    .update(cx, |m, cx| m.dismiss_settings(w, cx));
                shell.open(first, w, cx);
                bot
            })
            .unwrap();
        let TitleTab::Bot { id, .. } = bot.clone() else {
            panic!("expected a Bot");
        };
        let visual = &mut VisualTestContext::from_window(window.into(), cx);
        visual.run_until_parked();
        let tab = visual
            .debug_bounds(Box::leak(format!("bot-title-tab-{id}").into_boxed_str()))
            .unwrap()
            .center();
        let pane = window
            .update(visual, |shell, _, _| shell.pane_bounds.get().unwrap())
            .unwrap();
        pull(visual, tab, point(pane.right() - px(20.), pane.center().y));
        let bot_pane = window
            .update(visual, |shell, w, cx| {
                let pane = shell
                    .workspace
                    .bot_pane(&id)
                    .expect("the Bot joined the split");
                assert_eq!(shell.workspace.layout(first).leaf_ids(), [first, pane]);
                assert_eq!(shell.workspace.active, Some(pane));
                assert!(!shell.bot_active(cx));
                assert_eq!(shell.visible_tabs(cx), [TitleTab::Session(first)]);
                assert_eq!(shell.tab_copy(first, cx).panes.len(), 2);
                let chat = shell.bot_manager().read(cx).open_chat(&id).unwrap();
                assert!(chat.read(cx).input.focus_handle(cx).is_focused(w));
                pane
            })
            .unwrap();
        assert!(
            visual
                .debug_bounds(Box::leak(
                    format!("split-header-{bot_pane}").into_boxed_str()
                ))
                .is_some()
        );
        // Opening the Bot from elsewhere focuses its pane instead.
        window
            .update(visual, |shell, w, cx| {
                shell.open(first, w, cx);
                shell.bot_manager().update(cx, |m, cx| m.open(&id, w, cx));
            })
            .unwrap();
        visual.run_until_parked();
        window
            .update(visual, |shell, _, cx| {
                assert!(!shell.bot_active(cx));
                assert_eq!(shell.workspace.active, Some(bot_pane));
            })
            .unwrap();
        // Closing the conversation's pane leaves the Bot as its own tab.
        window
            .update(visual, |shell, w, cx| shell.close_pane(first, w, cx))
            .unwrap();
        visual.run_until_parked();
        window
            .update(visual, |shell, _, cx| {
                assert!(shell.workspace.bot_panes.is_empty());
                assert_eq!(shell.active_title_tab(cx), Some(bot.clone()));
                assert!(shell.visible_tabs(cx).contains(&bot));
            })
            .unwrap();
    }

    #[gpui::test]
    fn a_tab_pulled_onto_the_visible_bot_splits_beside_it(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_reduce_motion(true));
        let (window, _, first) = window(cx);
        window
            .update(cx, |shell, w, cx| {
                shell.bot_manager().update(cx, |m, cx| m.create(w, cx));
            })
            .unwrap();
        cx.run_until_parked();
        let bot = window
            .update(cx, |shell, w, cx| {
                shell
                    .bot_manager()
                    .update(cx, |m, cx| m.dismiss_settings(w, cx));
                shell.active_title_tab(cx).unwrap()
            })
            .unwrap();
        let TitleTab::Bot { id, .. } = bot.clone() else {
            panic!("expected a Bot");
        };
        let visual = &mut VisualTestContext::from_window(window.into(), cx);
        visual.run_until_parked();
        let tab = visual
            .debug_bounds(Box::leak(format!("title-tab-{first}").into_boxed_str()))
            .unwrap()
            .center();
        let view = window
            .update(visual, |shell, _, _| shell.bot_bounds.get().unwrap())
            .unwrap();
        pull(visual, tab, point(view.left() + px(20.), view.center().y));
        window
            .update(visual, |shell, _, cx| {
                let pane = shell
                    .workspace
                    .bot_pane(&id)
                    .expect("the Bot became a pane");
                let key = shell.workspace.tab_of(first).unwrap();
                assert_eq!(shell.workspace.layout(key).leaf_ids(), [first, pane]);
                assert_eq!(shell.workspace.active, Some(first));
                assert!(!shell.bot_active(cx));
                assert_eq!(shell.visible_tabs(cx), [TitleTab::Session(key)]);
            })
            .unwrap();
        // Its header pulls it back onto the strip as the Bot tab.
        let pane = window
            .update(visual, |shell, _, _| shell.workspace.bot_pane(&id).unwrap())
            .unwrap();
        let grip = visual
            .debug_bounds(Box::leak(
                format!("drag-session-pane-{pane}").into_boxed_str(),
            ))
            .unwrap()
            .center();
        let key = window
            .update(visual, |shell, _, _| shell.workspace.tab_of(first).unwrap())
            .unwrap();
        let strip = visual
            .debug_bounds(Box::leak(format!("title-tab-{key}").into_boxed_str()))
            .unwrap();
        let after = point(strip.right() - px(4.), strip.center().y);
        visual.simulate_mouse_down(grip, MouseButton::Left, Modifiers::default());
        visual.simulate_mouse_move(
            grip + point(px(0.), px(-20.)),
            MouseButton::Left,
            Modifiers::default(),
        );
        visual.simulate_mouse_move(after, MouseButton::Left, Modifiers::default());
        visual.simulate_mouse_up(after, MouseButton::Left, Modifiers::default());
        visual.run_until_parked();
        window
            .update(visual, |shell, _, cx| {
                assert!(shell.workspace.bot_panes.is_empty());
                let key = shell.workspace.tab_of(first).unwrap();
                assert!(!shell.workspace.layout(key).is_split());
                assert_eq!(
                    shell.visible_tabs(cx),
                    [TitleTab::Session(key), bot.clone()]
                );
                assert_eq!(shell.active_title_tab(cx), Some(bot.clone()));
            })
            .unwrap();
    }
}
