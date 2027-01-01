//! The composer's Environment: this computer, a machine paired in Connections
//! or a cloud sandbox, and moving a thread that has not started yet.
use super::*;
use crate::machines::Paired;
use gpui::App;
use native_code_core::{remote::parse_remote_path, sandbox::Binding};
use std::path::PathBuf;

/// Folders of a machine listed before "Choose a folder…".
const PROJECTS: usize = 8;

/// Where a thread that has not started should run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Place {
    Here,
    /// A folder already opened on a machine, by its `remote://` key.
    Project(String),
    /// A folder still to choose on this machine.
    Folder(String),
}

/// The shell owns projects and tabs, so it does the move.
pub(crate) struct MoveThread(pub(crate) Place);
impl EventEmitter<MoveThread> for Conversation {}

/// A Bot's own folder on a machine is its home, not a project to offer.
fn is_bot_home(path: &str) -> bool {
    path.replace('\\', "/").contains("/Native Code/Bots/")
}

fn folder_name(path: &str) -> &str {
    path.trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .filter(|name| !name.is_empty())
        .unwrap_or(path)
}

/// The end of a path, which is what tells two folders apart.
fn short_path(path: &str) -> String {
    const LONGEST: usize = 34;
    if path.chars().count() <= LONGEST {
        return path.to_owned();
    }
    let mut tail = String::new();
    for part in path.rsplit(['/', '\\']) {
        if !tail.is_empty() && tail.chars().count() + part.chars().count() > LONGEST - 3 {
            break;
        }
        tail = format!("/{part}{tail}");
    }
    format!("…{tail}")
}

impl Conversation {
    /// A thread belongs to the computer it started on. Until then it can move.
    pub(crate) fn movable(&self) -> bool {
        self.settings.bot.is_none()
            && !self.summary.has_messages
            && !self.busy
            && !self.stopping
            && !self.attaching
            && !self.preparing_worktree
            && !self.remote_state.pending
            && !self.has_saved_draft()
            && self.follow_ups.state.messages.is_empty()
    }

    /// What was typed and attached but not sent.
    pub(crate) fn take_unsent(&mut self, cx: &mut Context<Self>) -> (String, Vec<PathBuf>) {
        let text = self.input.read(cx).content.to_string();
        self.input
            .update(cx, |input, cx| input.set_text(String::new(), cx));
        cx.notify();
        (text, std::mem::take(&mut self.attachments))
    }

    pub(crate) fn restore_unsent(
        &mut self,
        (text, attachments): (String, Vec<PathBuf>),
        cx: &mut Context<Self>,
    ) {
        if !text.is_empty() {
            self.input.update(cx, |input, cx| input.set_text(text, cx));
        }
        if !attachments.is_empty() {
            self.attachments = attachments;
        }
        cx.notify();
    }

    fn environment_id(&self) -> Option<String> {
        parse_remote_path(&self.summary.cwd).map(|path| path.environment_id)
    }

    fn sandboxes_offered(&self) -> bool {
        #[cfg(test)]
        if let Some(offer) = self.sandbox_offer_override {
            return self.sandbox_capable && offer;
        }
        let offer = Self::connected_sandbox_offer().unwrap_or(self.sandbox_offer);
        self.sandbox_capable && offer
    }

    /// Whether the composer shows the Environment pill. A Bot's machine is
    /// chosen in its settings, so its chats only choose a sandbox here.
    pub(super) fn environment_visible(&self, cx: &App) -> bool {
        self.settings.sandbox.is_some()
            || self.sandboxes_offered()
            || (self.settings.bot.is_none()
                && (self.is_remote() || !self.machines.read(cx).paired.is_empty()))
    }

    /// The machine the thread runs on, or this computer.
    fn computer(&self, cx: &App) -> Option<String> {
        let environment = self.environment_id()?;
        Some(
            self.machines
                .read(cx)
                .find(&environment)
                .map_or_else(|| "Another machine".into(), |one| one.machine.name.clone()),
        )
    }

    pub(super) fn environment_label(&self, cx: &App) -> String {
        match (&self.settings.sandbox, self.computer(cx)) {
            (Some(binding), _) => binding.label(),
            (None, Some(machine)) => machine,
            (None, None) => "Local".into(),
        }
    }

    /// The line over an empty thread's title.
    pub(super) fn workspace_caption(&self, cx: &App) -> SharedString {
        self.computer(cx).map_or_else(
            || "LOCAL AGENT WORKSPACE".into(),
            |machine| format!("RUNS ON {}", machine.to_uppercase()).into(),
        )
    }

    pub(super) fn environment_pill(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.environment_visible(cx) {
            return None;
        }
        let label = self.environment_label(cx);
        let bound = self.settings.sandbox.is_some();
        let away = !bound && self.remote_offline();
        let glyph = if bound {
            "cloud-upload"
        } else if self.is_remote() {
            "desktop"
        } else {
            "laptop"
        };
        let spoken = format!(
            "Environment, {label}{}",
            if away { ", offline" } else { "" }
        );
        Some(
            tool_pill("composer-environment", "Environment")
                .debug_selector(|| "composer-environment".into())
                .bg(gpui::transparent_black())
                .px(px(8.))
                .max_w(px(200.))
                .aria_label(spoken)
                .aria_expanded(self.menu_is(ComposerMenu::Environment))
                .focusable()
                .tab_stop(true)
                .focus_visible(crate::primitives::focus_ring)
                .child(self.environment_anchor.probe())
                .on_click(cx.listener(|this, _, window, cx| {
                    this.toggle_menu(ComposerMenu::Environment, window, cx)
                }))
                .child(icon(glyph, 14.).flex_shrink_0().text_color(if away {
                    crate::theme::status_warn()
                } else {
                    content(0.55)
                }))
                .child(pill_label(label))
                .child(icon("chevron-down", 12.).flex_shrink_0())
                .into_any_element(),
        )
    }

    pub(super) fn environment_items(&self, cx: &App) -> Vec<MenuItem> {
        let mut items = Vec::new();
        let mine = self.settings.bot.is_none();
        let movable = self.movable();
        let here = !self.is_remote();
        if here || !mine {
            items.push(
                MenuAction::new(
                    "environment:local",
                    self.computer(cx).unwrap_or_else(|| "This computer".into()),
                )
                .icon(if here { "laptop" } else { "desktop" })
                .checked(self.settings.sandbox.is_none())
                .into(),
            );
        } else if movable {
            items.push(
                MenuAction::new("environment:local", "This computer")
                    .icon("laptop")
                    .into(),
            );
        }
        if mine {
            self.machine_items(movable, &mut items, cx);
        }
        if self.settings.sandbox.is_some() || (self.sandboxes_offered() && (here || !mine)) {
            self.sandbox_items(&mut items);
        }
        items
    }

    fn machine_items(&self, movable: bool, items: &mut Vec<MenuItem>, cx: &App) {
        let current = self.environment_id();
        let paired = &self.machines.read(cx).paired;
        if paired.is_empty() && current.is_none() {
            return;
        }
        if movable || current.is_some() {
            if !items.is_empty() {
                items.push(MenuItem::Separator);
            }
            items.push(MenuItem::Header("Machines".into()));
        }
        let unknown = current
            .as_deref()
            .filter(|id| !paired.iter().any(|one| one.machine.environment_id == **id));
        if unknown.is_some() {
            items.push(
                MenuAction::new("environment:unknown", "Another machine")
                    .icon("desktop")
                    .icon_color(content(0.3))
                    .description("Not in Settings → Connections any more")
                    .checked(true)
                    .disabled(true)
                    .into(),
            );
        }
        for one in paired {
            let chosen = current.as_deref() == Some(one.machine.environment_id.as_str());
            if movable || chosen {
                items.push(self.machine_row(one, chosen, movable).into());
            }
        }
        if !movable {
            items.push(MenuItem::Note(match self.computer(cx) {
                Some(machine) => format!(
                    "This thread stays on {machine}. Start a new thread to work somewhere else."
                ),
                None => {
                    "This thread stays on this computer. Start a new thread to work on another machine."
                        .into()
                }
            }
            .into()));
            return;
        }
        let guarded: Vec<_> = paired
            .iter()
            .filter(|one| one.online() && one.host.as_ref().is_some_and(|host| !host.allows_bots))
            .map(|one| one.machine.name.as_str())
            .collect();
        if !guarded.is_empty() {
            items.push(MenuItem::Note(
                format!(
                    "Bots are not allowed on {}. Your own threads can still run there.",
                    guarded.join(", ")
                )
                .into(),
            ));
        }
    }

    fn machine_row(&self, one: &Paired, chosen: bool, movable: bool) -> MenuAction {
        let environment = &one.machine.environment_id;
        let (state, usable) = one.for_threads();
        let row = MenuAction::new(
            format!("environment:machine:{environment}"),
            one.machine.name.clone(),
        )
        .icon("desktop")
        .description(state)
        .debug_selector(format!("environment-machine-{environment}"))
        .checked(chosen);
        if !movable {
            return row;
        }
        if !usable {
            return row.icon_color(content(0.3)).disabled(true);
        }
        let mut folders: Vec<MenuAction> = self
            .remote_projects
            .iter()
            .filter(|project| &project.environment_id == environment && !is_bot_home(&project.cwd))
            .take(PROJECTS)
            .map(|project| {
                MenuAction::new(
                    format!("environment:project:{}", project.key),
                    folder_name(&project.cwd).to_owned(),
                )
                .icon("folder")
                .description(short_path(&project.cwd))
                .checked(project.key == self.summary.cwd)
            })
            .collect();
        folders.push(
            MenuAction::new(
                format!("environment:folder:{environment}"),
                "Choose a folder…",
            )
            .icon("folder-open"),
        );
        let row = row.submenu(folders);
        if chosen { row.value("Current") } else { row }
    }

    fn sandbox_items(&self, items: &mut Vec<MenuItem>) {
        let current = self.settings.sandbox.as_ref();
        if self.sandbox_loading {
            items.push(MenuItem::Header("Looking for sandboxes…".into()));
        } else if let Some(sandboxes) = self.sandbox_choices.as_deref() {
            if sandboxes.is_empty() {
                items.push(MenuItem::Header(
                    "No sandboxes yet. Create one in Settings → Sandbox Providers.".into(),
                ));
            } else {
                items.push(MenuItem::Separator);
                items.push(MenuItem::Header("Cloud sandboxes".into()));
                for sandbox in sandboxes {
                    let binding = Binding::new(sandbox.provider, sandbox.id.clone());
                    let mut name = sandbox.name.clone().unwrap_or_else(|| sandbox.id.clone());
                    if name.chars().count() > 28 {
                        name = name.chars().take(27).collect::<String>() + "…";
                    }
                    items.push(
                        MenuAction::new(
                            format!("environment:{}", binding.key()),
                            format!("{} · {name}", sandbox.provider.label()),
                        )
                        .icon("cloud-upload")
                        .value(sandbox.state.label())
                        .checked(current == Some(&binding))
                        .into(),
                    );
                }
            }
        }
        if let Some(error) = &self.sandbox_error {
            items.push(MenuItem::Header(error.clone().into()));
        }
        items.push(MenuItem::Separator);
        items.push(MenuAction::new("environment:refresh", "Refresh sandboxes").into());
    }

    /// Asks the machines how they are and rereads the folders opened on them.
    pub(super) fn open_environment(&mut self, cx: &mut Context<Self>) {
        self.load_sandboxes(false, cx);
        if self.settings.bot.is_some() {
            return;
        }
        self.remote_projects = crate::runtime::read_store(&self.store)
            .lock()
            .and_then(|store| store.remote_projects())
            .map(|projects| projects.into_values().collect())
            .unwrap_or_default();
        self.machines
            .update(cx, |machines, cx| machines.refresh(true, cx));
    }

    /// Keeps an open Environment menu in step with what just changed.
    pub(super) fn sync_environment_menu(&mut self, cx: &mut Context<Self>) {
        if !self.menu_is(ComposerMenu::Environment) {
            return;
        }
        let items = self.environment_items(cx);
        if let Some(open) = &self.menu {
            open.menu.update(cx, |menu, cx| menu.set_items(items, cx));
        }
    }

    pub(super) fn machines_changed(&mut self, cx: &mut Context<Self>) {
        self.sync_environment_menu(cx);
        let shown = self
            .environment_visible(cx)
            .then(|| self.environment_label(cx));
        if self.environment_shown != shown {
            self.environment_shown = shown;
            cx.notify();
        }
    }

    pub(super) fn choose_environment(&mut self, choice: &str, cx: &mut Context<Self>) {
        if choice == "refresh" {
            self.load_sandboxes(true, cx);
            return;
        }
        let mine = self.settings.bot.is_none();
        let place = if let Some(key) = choice.strip_prefix("project:") {
            Some(Place::Project(key.into()))
        } else if let Some(environment) = choice.strip_prefix("folder:") {
            Some(Place::Folder(environment.into()))
        } else if choice == "local" && self.is_remote() && mine {
            Some(Place::Here)
        } else {
            None
        };
        if let Some(place) = place {
            if self.movable() && place != Place::Project(self.summary.cwd.clone()) {
                cx.emit(MoveThread(place));
            }
            return;
        }
        let binding = if choice == "local" {
            None
        } else {
            match Binding::parse(choice) {
                Some(binding) if !(self.is_remote() && mine) => Some(binding),
                _ => return,
            }
        };
        if self.settings.sandbox != binding {
            self.settings.sandbox = binding;
            self.save_settings(cx);
            cx.notify();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::machines::{Machines, host_for_test};
    use gpui::{TestAppContext, WindowHandle};
    use native_code_core::{remote::Machine, store::Store};
    use std::sync::Mutex;

    fn machine(id: &str, name: &str) -> Machine {
        Machine {
            id: format!("m-{id}"),
            name: name.into(),
            endpoint: "http://127.0.0.1:1".into(),
            environment_id: id.into(),
            ssh: None,
            paused: false,
            relay: None,
            relay_online: None,
            last_seen_at: None,
        }
    }

    fn thread(cwd: &str, cx: &mut TestAppContext) -> WindowHandle<Conversation> {
        let store = Store::open(std::path::Path::new(":memory:")).unwrap();
        for (id, cwd) in [
            ("p1", "/Users/me/code/app"),
            ("p2", "/Users/me/Native Code/Bots/abc/workspace"),
        ] {
            store
                .remember_remote_project("mac", &serde_json::json!({"id":id,"cwd":cwd}))
                .unwrap();
        }
        let summary = store.create("claude", cwd).unwrap();
        let store = Arc::new(Mutex::new(store));
        cx.update(|cx| {
            input::bind(cx);
            crate::popover::bind(cx);
            Machines::install_for_test(
                vec![
                    (machine("mac", "MacBook"), Ok(host_for_test())),
                    (machine("box", "Build box"), Err("Unreachable".into())),
                ],
                cx,
            );
            cx.open_window(Default::default(), |_, cx| {
                cx.new(|cx| Conversation::new(summary, store, cx))
            })
            .unwrap()
        })
    }

    fn rows(items: &[MenuItem]) -> Vec<&MenuAction> {
        items
            .iter()
            .filter_map(|item| match item {
                MenuItem::Action(action) => Some(&**action),
                _ => None,
            })
            .collect()
    }

    fn moves(
        window: WindowHandle<Conversation>,
        cx: &mut TestAppContext,
    ) -> std::rc::Rc<std::cell::RefCell<Vec<Place>>> {
        let asked = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let view = window.root(cx).unwrap();
        cx.update(|cx| {
            let asked = asked.clone();
            cx.subscribe(&view, move |_, event: &MoveThread, _| {
                asked.borrow_mut().push(event.0.clone());
            })
            .detach();
        });
        asked
    }

    #[test]
    fn a_long_path_keeps_its_end() {
        assert_eq!(short_path("/Users/me/code/app"), "/Users/me/code/app");
        assert_eq!(
            short_path("/Users/somebody/Projects/clients/storefront/api"),
            "…/Projects/clients/storefront/api"
        );
        assert_eq!(
            short_path(&format!("/a/{}", "x".repeat(60))),
            format!("…/{}", "x".repeat(60))
        );
    }

    #[gpui::test]
    fn an_empty_thread_offers_the_machines_that_answer_and_their_folders(cx: &mut TestAppContext) {
        let window = thread("/work", cx);
        let asked = moves(window, cx);
        window
            .update(cx, |c, _, cx| {
                assert!(c.environment_visible(cx));
                assert_eq!(c.environment_label(cx), "Local");
                c.open_environment(cx);
                let items = c.environment_items(cx);
                let rows = rows(&items);
                assert_eq!(
                    rows.iter().map(|row| &*row.label).collect::<Vec<_>>(),
                    ["This computer", "MacBook", "Build box"]
                );
                assert!(rows[0].checked && !rows[1].disabled);
                assert!(rows[1].description.as_ref().unwrap().contains("Online"));
                assert_eq!(
                    rows[1]
                        .submenu
                        .iter()
                        .map(|row| &*row.label)
                        .collect::<Vec<_>>(),
                    ["app", "Choose a folder…"],
                    "a Bot's own folder is not a project"
                );
                assert!(rows[2].disabled && rows[2].submenu.is_empty());
                assert_eq!(rows[2].description.as_deref(), Some("Offline"));
                let project = rows[1].submenu[0].id.clone();
                c.menu_choice(&project, cx);
                c.menu_choice("environment:folder:mac", cx);
            })
            .unwrap();
        let asked = asked.borrow();
        assert_eq!(asked.len(), 2);
        assert!(matches!(&asked[0], Place::Project(key) if key.starts_with("remote://mac/")));
        assert_eq!(asked[1], Place::Folder("mac".into()));
    }

    #[gpui::test]
    fn a_started_thread_says_where_it_is_and_stays_there(cx: &mut TestAppContext) {
        let window = thread("remote://mac/Users/me/code/app", cx);
        let asked = moves(window, cx);
        window
            .update(cx, |c, _, cx| {
                assert_eq!(c.environment_label(cx), "MacBook");
                assert_eq!(c.workspace_caption(cx), "RUNS ON MACBOOK");
                c.sandbox_capable = true;
                c.sandbox_offer = true;
                let items = c.environment_items(cx);
                assert_eq!(rows(&items)[0].label, "This computer");
                assert!(
                    !rows(&items)
                        .iter()
                        .any(|row| row.id == "environment:refresh"),
                    "a thread on a machine has no sandbox"
                );
                c.menu_choice("environment:instabox:b-1", cx);
                assert!(c.settings.sandbox.is_none());
                c.menu_choice("environment:local", cx);

                c.summary.has_messages = true;
                let items = c.environment_items(cx);
                let rows = rows(&items);
                assert_eq!(rows.len(), 1);
                assert!(rows[0].checked && rows[0].submenu.is_empty());
                assert!(items.iter().any(
                    |item| matches!(item, MenuItem::Note(text) if text.contains("stays on MacBook"))
                ));
                c.menu_choice("environment:local", cx);
                c.menu_choice("environment:folder:mac", cx);
            })
            .unwrap();
        assert_eq!(*asked.borrow(), [Place::Here]);
    }

    #[gpui::test]
    fn a_machine_that_keeps_bots_out_still_takes_the_persons_threads(cx: &mut TestAppContext) {
        let window = thread("/work", cx);
        let machines = cx.update(|cx| {
            Machines::install_for_test(
                vec![(
                    machine("mac", "MacBook"),
                    Ok({
                        let mut host = host_for_test();
                        host.allows_bots = false;
                        host.version = "0.1.0".into();
                        host
                    }),
                )],
                cx,
            )
        });
        window
            .update(cx, |c, _, cx| {
                c.machines = machines;
                let items = c.environment_items(cx);
                let row = rows(&items)[1];
                assert!(!row.disabled);
                assert!(row.description.as_ref().unwrap().contains("Update"));
                assert!(items.iter().any(
                    |item| matches!(item, MenuItem::Note(text) if text.contains("Bots are not allowed on MacBook"))
                ));
            })
            .unwrap();
    }

    #[gpui::test]
    fn the_menu_is_worked_from_the_keyboard(cx: &mut TestAppContext) {
        let window = thread("/work", cx);
        let asked = moves(window, cx);
        window
            .update(cx, |c, window, cx| {
                c.loaded = true;
                window.focus(&c.input.focus_handle(cx), cx);
                c.toggle_menu(ComposerMenu::Environment, window, cx);
            })
            .unwrap();
        let visual = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        visual.run_until_parked();
        assert!(
            visual
                .debug_bounds("environment-machine-mac")
                .is_some_and(|row| row.size.height > gpui::px(0.))
        );
        visual.simulate_keystrokes("down right down enter");
        visual.run_until_parked();
        assert_eq!(*asked.borrow(), [Place::Folder("mac".into())]);
        window
            .update(visual, |c, window, cx| {
                assert!(c.menu.is_none());
                assert!(c.input.focus_handle(cx).is_focused(window));
            })
            .unwrap();
    }
}
