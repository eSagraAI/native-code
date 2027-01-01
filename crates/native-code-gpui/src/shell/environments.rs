//! Moves a thread that has not started yet to a machine paired in Connections,
//! between its folders, or back to this computer.
use super::*;
use crate::{
    conversation::environment::{MoveThread, Place},
    machines,
};
use native_code_core::remote::parse_remote_path;

impl Shell {
    pub(super) fn watch_environment(
        &mut self,
        view: &Entity<Conversation>,
        id: i64,
        cx: &mut Context<Self>,
    ) {
        self.session_observations
            .entry(id)
            .or_default()
            .push(cx.subscribe(view, move |_, _, event: &MoveThread, cx| {
                let place = event.0.clone();
                // The menu that asked closes first, so focus lands on the thread.
                cx.spawn(async move |this, cx| {
                    let _ = this.update_in(cx, |this, window, cx| {
                        this.change_environment(id, place, window, cx)
                    });
                })
                .detach();
            }));
    }

    fn change_environment(
        &mut self,
        id: i64,
        place: Place,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match place {
            Place::Folder(environment) => self.pick_thread_folder(id, environment, window, cx),
            Place::Project(key) => self.move_thread(id, key, cx),
            Place::Here => {
                let project = self.local_project(id);
                self.move_thread(id, project, cx);
            }
        }
    }

    /// The project a thread left, else the first one on this computer.
    fn local_project(&self, id: i64) -> String {
        self.thread_origins
            .get(&id)
            .cloned()
            .or_else(|| {
                self.workspace
                    .visible_project_order()
                    .into_iter()
                    .find(|path| path != "~" && parse_remote_path(path).is_none())
            })
            .unwrap_or_else(|| "~".into())
    }

    pub(super) fn thread_can_move(&self, id: i64, cx: &App) -> bool {
        self.sessions
            .get(&id)
            .is_some_and(|view| view.read(cx).movable())
    }

    /// The usual choice for the project, with an agent that machine has.
    fn choice_there(
        &self,
        from: i64,
        project: &str,
        cx: &mut Context<Self>,
    ) -> new_chat_choice::NewChatChoice {
        let choice = self.new_chat_choice(project);
        let Some(path) = parse_remote_path(project) else {
            return choice;
        };
        let machines = machines::get(cx);
        let there = machines
            .read(cx)
            .find(&path.environment_id)
            .and_then(|one| one.host.as_ref())
            .map(|host| host.providers.clone())
            .unwrap_or_default();
        if there.is_empty() || there.contains(&choice.kind) {
            return choice;
        }
        let current = self
            .sessions
            .get(&from)
            .map(|view| view.read(cx).summary.provider.clone())
            .filter(|kind| there.contains(kind));
        current
            .iter()
            .chain(&there)
            .find_map(|id| Kind::parse(id))
            .map_or(choice, |kind| {
                new_chat_choice::NewChatChoice::explicit(&self.workspace.preferences, project, kind)
            })
    }

    /// Continues an empty thread in another project, in the same tab and with
    /// what was typed in it. The thread it leaves is as empty as it was.
    pub(super) fn move_thread(&mut self, from: i64, project: String, cx: &mut Context<Self>) {
        if !self.thread_can_move(from, cx) {
            return;
        }
        self.workspace.add_project(&project);
        let focus = self.worktree_focus.get(&project).cloned();
        let copy = focus.filter(|focus| {
            native_code_core::files::path_key(&focus.path)
                != native_code_core::files::path_key(&project)
        });
        let choice = self.choice_there(from, &project, cx);
        let working_copy = copy
            .as_ref()
            .map_or(project.as_str(), |copy| copy.path.as_str());
        if let Some(spare) = self
            .spare_thread(&project, working_copy, cx)
            .filter(|id| self.session_metadata(*id, cx).summary.provider == choice.kind)
        {
            cx.spawn(async move |this, cx| {
                let _ = this.update_in(cx, |this, window, cx| {
                    this.settle_thread(from, spare, window, cx)
                });
            })
            .detach();
            return;
        }
        let defaults = session_loading::NewSessionDefaults::read(choice, &project, cx);
        let store = self.store.clone();
        let worktree = copy.as_ref().map(|copy| copy.path.clone());
        let work = cx
            .background_executor()
            .spawn(async move { defaults.create(&*locked(&store)?, &project, worktree) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update_in(cx, |this, window, cx| match result {
                Ok((summary, settings)) => {
                    let id = summary.id;
                    this.add(summary, cx);
                    if let Some(view) = this.sessions.get(&id) {
                        view.update(cx, |view, cx| view.seed_new_settings(settings, cx));
                    }
                    this.seed_worktree(id, copy.as_ref(), cx);
                    this.settle_thread(from, id, window, cx);
                }
                Err(error) => {
                    log::error!("Could not move the thread: {error}");
                    this.error = Some(error);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn settle_thread(&mut self, from: i64, to: i64, window: &mut Window, cx: &mut Context<Self>) {
        // It was sent meanwhile: it stays where it started.
        if !self.thread_can_move(from, cx) || self.ensure_session(to, cx).is_none() {
            return;
        }
        let (Some(old), Some(new)) = (
            self.sessions.get(&from).cloned(),
            self.sessions.get(&to).cloned(),
        ) else {
            return;
        };
        let shown = self.workspace.active == Some(from);
        let unsent = old.update(cx, |view, cx| view.take_unsent(cx));
        new.update(cx, |view, cx| view.restore_unsent(unsent, cx));
        let left = old.read(cx).summary.cwd.clone();
        let origin = if parse_remote_path(&left).is_none() {
            Some(left)
        } else {
            self.thread_origins.get(&from).cloned()
        };
        if let Some(origin) = origin {
            self.thread_origins.insert(to, origin);
        }
        if let Some(tab) = self.workspace.tab_of(from) {
            self.workspace.swap_session(from, to);
            if let Some(next) = self.workspace.tab_of(to) {
                self.replace_title_tab_key(tab, next);
            }
        }
        self.order.retain(|id| *id != to);
        self.order.insert(0, to);
        if shown {
            self.navigation_revision += 1;
            self.activate_session(to, window, cx);
        }
        self.persist(cx);
        self.invalidate_chrome(cx);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::machines::{Machines, host_for_test};
    use native_code_core::{remote::Machine, store::Store};

    type Opened = (gpui::WindowHandle<Shell>, i64, String);

    fn opened(cx: &mut gpui::TestAppContext) -> Opened {
        let store = Store::open_desktop(std::path::Path::new(":memory:")).unwrap();
        let first = store.create("codex", "/work/app").unwrap();
        let id = first.id;
        let key = store
            .remember_remote_project(
                "mac",
                &serde_json::json!({"id":"p1","cwd":"/Users/me/code/app"}),
            )
            .unwrap()
            .key;
        let window = cx.update(|cx| {
            input::bind(cx);
            crate::popover::bind(cx);
            Machines::install_for_test(
                vec![(
                    Machine {
                        id: "m".into(),
                        name: "MacBook".into(),
                        endpoint: "http://127.0.0.1:1".into(),
                        environment_id: "mac".into(),
                        ssh: None,
                        paused: false,
                        relay: None,
                        relay_online: None,
                        last_seen_at: None,
                    },
                    Ok(host_for_test()),
                )],
                cx,
            );
            cx.open_window(Default::default(), |_, cx| {
                cx.new(|cx| {
                    Shell::new(
                        Arc::new(Mutex::new(store)),
                        vec![first],
                        "/work/app".into(),
                        None,
                        cx,
                    )
                })
            })
            .unwrap()
        });
        window
            .update(cx, |shell, window, cx| {
                shell.activate_session(id, window, cx);
                let view = shell.sessions[&id].clone();
                view.update(cx, |view, cx| {
                    view.restore_unsent(
                        ("Fix the build".into(), vec!["/work/app/log.txt".into()]),
                        cx,
                    )
                });
            })
            .unwrap();
        cx.run_until_parked();
        (window, id, key)
    }

    #[gpui::test]
    fn an_empty_thread_moves_to_a_machine_and_back_with_its_draft(cx: &mut gpui::TestAppContext) {
        let (window, first, key) = opened(cx);
        window
            .update(cx, |shell, window, cx| {
                shell.change_environment(first, Place::Project(key.clone()), window, cx)
            })
            .unwrap();
        cx.run_until_parked();
        let there = window
            .update(cx, |shell, _, cx| {
                let there = shell.workspace.active.unwrap();
                assert_ne!(there, first);
                assert_eq!(shell.workspace.project, key);
                assert!(shell.workspace.projects.contains(&key));
                assert!(
                    shell.workspace.tab_of(first).is_none(),
                    "it keeps the same tab"
                );
                assert_eq!(shell.visible_tabs(cx).len(), 1);
                let view = shell.sessions[&there].clone();
                let (text, files) = view.update(cx, |view, cx| {
                    assert_eq!(view.summary.cwd, key);
                    assert_eq!(view.summary.provider, "claude", "Codex is not there");
                    let unsent = view.take_unsent(cx);
                    view.restore_unsent(unsent.clone(), cx);
                    unsent
                });
                assert_eq!(text, "Fix the build");
                assert_eq!(files, [std::path::PathBuf::from("/work/app/log.txt")]);
                assert!(
                    shell.sessions[&first]
                        .update(cx, |view, cx| view.take_unsent(cx))
                        .0
                        .is_empty()
                );
                there
            })
            .unwrap();
        window
            .update(cx, |shell, window, cx| {
                shell.change_environment(there, Place::Here, window, cx)
            })
            .unwrap();
        cx.run_until_parked();
        window
            .update(cx, |shell, _, cx| {
                assert_eq!(shell.workspace.project, "/work/app");
                assert_eq!(
                    shell.workspace.active,
                    Some(first),
                    "the empty thread it left is used again"
                );
                let text = shell.sessions[&first].update(cx, |view, cx| view.take_unsent(cx));
                assert_eq!(text.0, "Fix the build");
            })
            .unwrap();
    }

    #[gpui::test]
    fn a_thread_that_started_never_moves(cx: &mut gpui::TestAppContext) {
        let (window, first, key) = opened(cx);
        window
            .update(cx, |shell, window, cx| {
                shell.sessions[&first].update(cx, |view, _| view.summary.has_messages = true);
                shell.change_environment(first, Place::Project(key.clone()), window, cx);
            })
            .unwrap();
        cx.run_until_parked();
        window
            .update(cx, |shell, _, _| {
                assert_eq!(shell.workspace.active, Some(first));
                assert_eq!(shell.workspace.project, "/work/app");
            })
            .unwrap();
    }

    #[gpui::test]
    fn choosing_a_folder_opens_the_browser_for_that_machine(cx: &mut gpui::TestAppContext) {
        let (window, first, _) = opened(cx);
        window
            .update(cx, |shell, window, cx| {
                shell.change_environment(first, Place::Folder("mac".into()), window, cx)
            })
            .unwrap();
        let visual = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        visual.run_until_parked();
        assert!(visual.debug_bounds("remote-project-picker").is_some());
        visual.simulate_keystrokes("escape");
        visual.run_until_parked();
        window
            .update(visual, |shell, _, _| {
                assert_eq!(shell.workspace.active, Some(first));
                assert_eq!(shell.workspace.project, "/work/app");
            })
            .unwrap();
    }
}
