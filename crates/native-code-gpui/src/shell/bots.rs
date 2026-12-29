use super::*;
use native_code_core::agent::Settings;
pub(crate) struct BotSession {
    pub id: i64,
    pub title: String,
    pub cwd: String,
    /// Running, waiting on Bot input, or still settling a stop.
    pub busy: bool,
    pub has_messages: bool,
    pub archived: bool,
    pub updated_at: u64,
    pub needs_input: bool,
    pub branch: Option<String>,
    pub model: SharedString,
    pub provider: String,
}
impl Shell {
    pub(crate) fn bot_install_app(
        &mut self,
        summary: Session,
        settings: Settings,
        prompt: String,
        draft: bool,
        cx: &mut Context<Self>,
    ) {
        let id = summary.id;
        self.draft_sessions.insert(id);
        self.session_worktrees
            .insert(id, settings.worktree_cwd.clone());
        self.add_loaded(summary, cx);
        self.sessions[&id].update(cx, |view, cx| {
            if view.summary.cwd.starts_with("remote://") {
                view.install_remote_launch(settings, prompt, !draft, cx);
            } else {
                view.install_app_launch(settings, !draft, cx);
            }
        });
        self.invalidate_chrome(cx);
    }
    pub(crate) fn close_bot_overview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.set_right_panel_open(false, window, cx);
    }
    /// As a restart would: the store's session list omits hidden launches.
    #[cfg(test)]
    pub(crate) fn bot_forget_session(&mut self, id: i64) {
        self.order.retain(|s| *s != id);
        self.session_summaries.remove(&id);
        self.sessions.remove(&id);
    }
    #[cfg(test)]
    pub(crate) fn bot_manager(&self) -> Entity<crate::bots::Bots> {
        self.bots.as_ref().unwrap().clone()
    }
    #[cfg(all(target_os = "macos", not(test)))]
    pub(crate) fn bot_quick_compose(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_quick_composer(window, cx);
    }
    pub(super) fn bot_active(&self, cx: &App) -> bool {
        self.bots
            .as_ref()
            .is_some_and(|m| m.read(cx).showing_view())
    }
    pub(crate) fn bot_session_views(&self, cx: &App) -> Vec<BotSession> {
        // A Bot's launches are usually hidden from the sidebar, so they are
        // known by summary only, outside the sidebar's order.
        let listed: HashSet<_> = self.order.iter().collect();
        let hidden = self
            .session_summaries
            .keys()
            .filter(|id| !listed.contains(id));
        self.order
            .iter()
            .chain(hidden)
            .map(|&id| {
                let metadata = self.session_metadata(id, cx);
                let live = self.sessions.get(&id).map(|v| v.read(cx));
                BotSession {
                    id,
                    title: metadata.summary.title.clone(),
                    cwd: metadata.summary.cwd.clone(),
                    busy: metadata.busy
                        || live.is_some_and(|v| v.bot_external_pending() || v.bot_stopping()),
                    has_messages: metadata.summary.has_messages,
                    archived: metadata.summary.archived,
                    updated_at: metadata.summary.updated_at,
                    needs_input: metadata.needs_approval(),
                    branch: live.and_then(|v| v.branch_name()).map(str::to_owned),
                    model: live.map(|v| v.bot_model_label()).unwrap_or_default(),
                    provider: metadata.summary.provider.clone(),
                }
            })
            .collect()
    }
    /// Load the sessions a Bot launched that the sidebar hides, so its panel
    /// can list and open them. They stay out of the sidebar.
    pub(crate) fn bot_track_sessions(&mut self, ids: Vec<i64>, cx: &mut Context<Self>) {
        let missing: Vec<_> = ids
            .into_iter()
            .filter(|id| !self.session_summaries.contains_key(id) && !self.deleting.contains(id))
            .collect();
        if missing.is_empty() {
            return;
        }
        let store = self.store.clone();
        let work = cx.background_executor().spawn(async move {
            let mut found = Vec::with_capacity(missing.len());
            for id in missing {
                let summary = {
                    let db = locked(&store)?;
                    db.bot_session(id).ok().flatten()
                };
                if let Some(summary) = summary {
                    found.push(summary);
                }
            }
            Ok::<_, String>(found)
        });
        cx.spawn(async move |this, cx| {
            let Ok(found) = work.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                let ids: Vec<i64> = found.iter().map(|summary| summary.id).collect();
                for summary in found {
                    if this.session_summaries.contains_key(&summary.id) {
                        continue;
                    }
                    this.sidebar_hidden_sessions.insert(summary.id);
                    this.session_summaries.insert(summary.id, summary);
                }
                // The summaries are what let a launch card derive its state on
                // reload; refresh right away instead of leaving it unavailable.
                for id in ids {
                    this.refresh_launch_cards_for(id, cx);
                }
                if let Some(bots) = &this.bots {
                    bots.update(cx, |_, cx| cx.notify());
                }
            });
        })
        .detach();
    }
    pub(crate) fn bot_session_entity(&self, id: i64) -> Option<Entity<Conversation>> {
        self.sessions.get(&id).cloned()
    }
    pub(crate) fn session_saved_model(&self, id: i64) -> Option<String> {
        self.session_details
            .get(&id)
            .and_then(|details| details.model.clone())
    }

    /// Refresh the launch card of a Bot-started thread from the session's
    /// live state. Deferred so Bots' persistence and change events never run
    /// inside a Shell update.
    pub(crate) fn refresh_launch_cards_for(&mut self, session: i64, cx: &mut Context<Self>) {
        let Some(bots) = self.bots.clone() else {
            return;
        };
        let owner = bots
            .read(cx)
            .roster
            .bots
            .iter()
            .find(|bot| bot.launches.iter().any(|l| l.session_id == session))
            .cloned();
        if let Some(bot) = owner {
            let launches = crate::bots::cards::launch_views(&bot, self, cx);
            let bot_id = bot.id.clone();
            cx.defer(move |cx| {
                bots.update(cx, |bots, cx| {
                    bots.apply_launch_views(&bot_id, launches, cx)
                });
            });
        } else {
            self.refresh_non_bot_launch_cards(cx);
        }
    }

    /// Updates launch cards in ordinary (non-Bot) caller transcripts from
    /// their launched sessions' live state.
    fn refresh_non_bot_launch_cards(&mut self, cx: &mut Context<Self>) {
        let bot_chats: HashSet<i64> = self
            .bots
            .as_ref()
            .map(|bots| {
                bots.read(cx)
                    .roster
                    .bots
                    .iter()
                    .flat_map(|bot| bot.thread_sessions())
                    .collect()
            })
            .unwrap_or_default();
        let views: Vec<(Entity<crate::transcript::TranscriptView>, Vec<i64>)> = self
            .sessions
            .iter()
            .filter(|(id, _)| !bot_chats.contains(id))
            .map(|(_, view)| {
                let transcript = view.read(cx).transcript.clone();
                (transcript.clone(), transcript.read(cx).launch_ids())
            })
            .filter(|(_, ids)| !ids.is_empty())
            .collect();
        for (transcript, ids) in views {
            let launches = crate::bots::cards::session_launch_views(&ids, self, cx);
            transcript.update(cx, |transcript, cx| transcript.set_launches(launches, cx));
        }
    }
    pub(crate) fn bot_ensure_session(
        &mut self,
        id: i64,
        cx: &mut Context<Self>,
    ) -> Option<Entity<Conversation>> {
        self.ensure_session(id, cx)
    }
    pub(crate) fn bot_groups(&self, project: &str) -> native_code_core::session_groups::Groups {
        self.groups.get(project).cloned().unwrap_or_default()
    }
    pub(crate) fn bot_apply_groups(
        &mut self,
        project: String,
        groups: native_code_core::session_groups::Groups,
        cx: &mut Context<Self>,
    ) {
        self.groups.insert(project, groups);
        self.invalidate_chrome(cx);
    }
    pub(crate) fn bot_remove(
        &mut self,
        id: i64,
        delete: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if delete {
            self.delete_session(id, window, cx);
        } else if self.session_summaries.contains_key(&id)
            && !self.session_metadata(id, cx).summary.archived
        {
            self.toggle_archive(id, cx);
        }
    }
}
