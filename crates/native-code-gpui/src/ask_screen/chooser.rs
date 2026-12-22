//! Quick target chooser for Ask the screen: recent threads and Bots, with a
//! sensible current/most-recent default.

pub(crate) const MAX_RECENT_THREADS: usize = 6;
pub(crate) const MAX_BOTS: usize = 6;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum AskTarget {
    Thread { id: i64, title: String, cwd: String },
    Bot { id: String, name: String },
}

impl AskTarget {
    pub(crate) fn key(&self) -> String {
        match self {
            Self::Thread { id, .. } => format!("thread:{id}"),
            Self::Bot { id, .. } => format!("bot:{id}"),
        }
    }

    pub(crate) fn label(&self) -> &str {
        match self {
            Self::Thread { title, .. } => {
                if title.trim().is_empty() {
                    "New thread"
                } else {
                    title.as_str()
                }
            }
            Self::Bot { name, .. } => name.as_str(),
        }
    }

    pub(crate) fn detail(&self) -> String {
        match self {
            Self::Thread { cwd, .. } => cwd
                .trim_end_matches(['/', '\\'])
                .rsplit(['/', '\\'])
                .next()
                .filter(|name| !name.is_empty())
                .unwrap_or("Thread")
                .to_owned(),
            Self::Bot { .. } => "Bot".into(),
        }
    }

    pub(crate) fn kind_label(&self) -> &'static str {
        match self {
            Self::Thread { .. } => "Thread",
            Self::Bot { .. } => "Bot",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ThreadCandidate {
    pub id: i64,
    pub title: String,
    pub cwd: String,
    pub updated_at: u64,
    pub archived: bool,
    /// Bot chats, Bot-owned launches and other sidebar-hidden sessions.
    pub hidden: bool,
    pub remote: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct BotCandidate {
    pub id: String,
    pub name: String,
    pub archived: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Chooser {
    pub targets: Vec<AskTarget>,
    pub selected: usize,
    pub open: bool,
    pub highlight: usize,
}

impl Chooser {
    pub(crate) fn new(targets: Vec<AskTarget>, selected: usize) -> Self {
        let selected = if targets.is_empty() {
            0
        } else {
            selected.min(targets.len() - 1)
        };
        Self {
            targets,
            selected,
            open: false,
            highlight: selected,
        }
    }

    pub(crate) fn selected_target(&self) -> Option<&AskTarget> {
        self.targets.get(self.selected)
    }

    pub(crate) fn select(&mut self, index: usize) -> bool {
        if index >= self.targets.len() {
            return false;
        }
        self.selected = index;
        self.highlight = index;
        self.open = false;
        true
    }

    pub(crate) fn toggle(&mut self) {
        if self.targets.is_empty() {
            return;
        }
        self.open = !self.open;
        self.highlight = self.selected;
    }

    pub(crate) fn close(&mut self) {
        self.open = false;
        self.highlight = self.selected;
    }

    pub(crate) fn step_highlight(&mut self, delta: isize) {
        if self.targets.is_empty() {
            return;
        }
        let len = self.targets.len() as isize;
        self.highlight = (self.highlight as isize + delta).rem_euclid(len) as usize;
    }

    pub(crate) fn pick_highlighted(&mut self) -> bool {
        if !self.open {
            return false;
        }
        let index = self.highlight;
        self.select(index)
    }

    /// Cycles the chosen target (the Tab shortcut / chooser when closed).
    pub(crate) fn cycle_selected(&mut self, delta: isize) -> bool {
        if self.targets.len() < 2 {
            return false;
        }
        let len = self.targets.len() as isize;
        self.selected = (self.selected as isize + delta).rem_euclid(len) as usize;
        self.highlight = self.selected;
        self.open = false;
        true
    }
}

/// Builds the quick list: the active/most recent regular thread first, then
/// other recent threads, then the active Bot and the remaining Bots. Archived,
/// hidden, Bot-chat and remote threads never become targets.
pub(crate) fn build_chooser(
    active_thread: Option<i64>,
    active_bot: Option<&str>,
    threads: Vec<ThreadCandidate>,
    bots: Vec<BotCandidate>,
) -> Chooser {
    let mut valid_threads: Vec<ThreadCandidate> = Vec::new();
    let mut seen_threads = std::collections::HashSet::new();
    for thread in threads {
        if thread.archived || thread.hidden || thread.remote || !seen_threads.insert(thread.id) {
            continue;
        }
        valid_threads.push(thread);
    }
    valid_threads.sort_by(|a, b| {
        b.updated_at
            .cmp(&a.updated_at)
            .then_with(|| b.id.cmp(&a.id))
    });
    let active_thread = active_thread.filter(|id| valid_threads.iter().any(|t| t.id == *id));

    let mut selected_threads: Vec<ThreadCandidate> = Vec::new();
    if let Some(thread) = active_thread.and_then(|id| valid_threads.iter().find(|t| t.id == id)) {
        selected_threads.push(thread.clone());
    }
    for thread in &valid_threads {
        if selected_threads.len() >= MAX_RECENT_THREADS {
            break;
        }
        if active_thread == Some(thread.id) {
            continue;
        }
        selected_threads.push(thread.clone());
    }

    let mut valid_bots: Vec<BotCandidate> = Vec::new();
    let mut seen_bots = std::collections::HashSet::new();
    for bot in bots {
        if bot.archived || !seen_bots.insert(bot.id.clone()) {
            continue;
        }
        valid_bots.push(bot);
    }
    let active_bot = active_bot.filter(|id| valid_bots.iter().any(|b| b.id == *id));
    let mut selected_bots: Vec<BotCandidate> = Vec::new();
    if let Some(bot) = active_bot.and_then(|id| valid_bots.iter().find(|b| b.id == id)) {
        selected_bots.push(bot.clone());
    }
    for bot in &valid_bots {
        if selected_bots.len() >= MAX_BOTS {
            break;
        }
        if active_bot == Some(bot.id.as_str()) {
            continue;
        }
        selected_bots.push(bot.clone());
    }

    let mut targets: Vec<AskTarget> = selected_threads
        .into_iter()
        .map(|thread| AskTarget::Thread {
            id: thread.id,
            title: thread.title,
            cwd: thread.cwd,
        })
        .collect();
    let bot_start = targets.len();
    targets.extend(selected_bots.into_iter().map(|bot| AskTarget::Bot {
        id: bot.id,
        name: bot.name,
    }));

    let selected = if active_thread.is_some() {
        0
    } else if active_bot.is_some() {
        bot_start
    } else {
        0
    };
    Chooser::new(targets, selected)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn thread(id: i64, title: &str, updated_at: u64) -> ThreadCandidate {
        ThreadCandidate {
            id,
            title: title.into(),
            cwd: format!("C:/work/project-{id}"),
            updated_at,
            archived: false,
            hidden: false,
            remote: false,
        }
    }

    fn bot(id: &str, name: &str) -> BotCandidate {
        BotCandidate {
            id: id.into(),
            name: name.into(),
            archived: false,
        }
    }

    #[test]
    fn defaults_to_the_active_thread_then_active_bot_then_most_recent() {
        let chooser = build_chooser(
            Some(2),
            Some("ghost"),
            vec![thread(1, "Newest", 300), thread(2, "Current", 100)],
            vec![bot("ghost", "Ghost"), bot("nova", "Nova")],
        );
        assert_eq!(
            chooser.selected_target(),
            Some(&AskTarget::Thread {
                id: 2,
                title: "Current".into(),
                cwd: "C:/work/project-2".into(),
            })
        );
        assert_eq!(chooser.targets.len(), 4);
        assert!(matches!(
            chooser.targets[1],
            AskTarget::Thread { id: 1, .. }
        ));
        assert!(matches!(&chooser.targets[2], AskTarget::Bot { id, .. } if id == "ghost"));

        let chooser = build_chooser(
            None,
            Some("ghost"),
            vec![thread(1, "Newest", 300), thread(2, "Older", 100)],
            vec![bot("nova", "Nova"), bot("ghost", "Ghost")],
        );
        assert_eq!(
            chooser.selected_target(),
            Some(&AskTarget::Bot {
                id: "ghost".into(),
                name: "Ghost".into(),
            })
        );
        assert!(matches!(
            chooser.targets[0],
            AskTarget::Thread { id: 1, .. }
        ));

        let chooser = build_chooser(
            None,
            None,
            vec![thread(1, "Older", 100), thread(2, "Newest", 300)],
            vec![bot("nova", "Nova")],
        );
        assert_eq!(
            chooser.selected_target(),
            Some(&AskTarget::Thread {
                id: 2,
                title: "Newest".into(),
                cwd: "C:/work/project-2".into(),
            })
        );
    }

    #[test]
    fn filters_archived_hidden_remote_and_duplicate_targets() {
        let mut archived = thread(3, "Archived", 999);
        archived.archived = true;
        let mut hidden = thread(4, "Hidden bot chat", 999);
        hidden.hidden = true;
        let mut remote = thread(5, "Remote", 999);
        remote.remote = true;
        let mut archived_bot = bot("old", "Old");
        archived_bot.archived = true;
        let chooser = build_chooser(
            Some(3),
            Some("old"),
            vec![
                thread(1, "One", 100),
                thread(1, "Duplicate", 500),
                archived,
                hidden,
                remote,
            ],
            vec![
                bot("ghost", "Ghost"),
                bot("ghost", "Duplicate"),
                archived_bot,
            ],
        );
        assert_eq!(chooser.targets.len(), 2);
        assert!(
            matches!(&chooser.targets[0], AskTarget::Thread { id: 1, title, .. } if title == "One")
        );
        assert!(matches!(&chooser.targets[1], AskTarget::Bot { id, .. } if id == "ghost"));
        assert_eq!(
            chooser.selected_target(),
            Some(&AskTarget::Thread {
                id: 1,
                title: "One".into(),
                cwd: "C:/work/project-1".into(),
            })
        );
    }

    #[test]
    fn falls_back_to_the_first_bot_when_there_are_no_threads_and_limits_lists() {
        let threads = (1..=10)
            .map(|id| thread(id, &format!("T{id}"), id as u64))
            .collect();
        let bots = (1..=10)
            .map(|id| bot(&format!("b{id}"), &format!("Bot {id}")))
            .collect();
        let chooser = build_chooser(None, None, threads, bots);
        assert_eq!(chooser.targets.len(), MAX_RECENT_THREADS + MAX_BOTS);
        assert!(matches!(
            chooser.targets[0],
            AskTarget::Thread { id: 10, .. }
        ));

        let chooser = build_chooser(None, None, Vec::new(), vec![bot("ghost", "Ghost")]);
        assert_eq!(
            chooser.selected_target(),
            Some(&AskTarget::Bot {
                id: "ghost".into(),
                name: "Ghost".into(),
            })
        );
        let empty = build_chooser(None, None, Vec::new(), Vec::new());
        assert_eq!(empty.selected_target(), None);
    }

    #[test]
    fn chooser_selection_and_highlight_wrap_and_close_on_pick() {
        let mut chooser = build_chooser(
            None,
            None,
            vec![thread(1, "One", 200), thread(2, "Two", 100)],
            vec![bot("ghost", "Ghost")],
        );
        assert!(!chooser.open);
        assert!(!chooser.pick_highlighted(), "closed chooser never picks");
        chooser.toggle();
        assert!(chooser.open);
        assert_eq!(chooser.highlight, 0);
        chooser.step_highlight(-1);
        assert_eq!(chooser.highlight, 2);
        chooser.step_highlight(1);
        assert_eq!(chooser.highlight, 0);
        chooser.step_highlight(1);
        assert_eq!(chooser.highlight, 1);
        assert!(chooser.pick_highlighted());
        assert!(!chooser.open);
        assert_eq!(
            chooser.selected_target(),
            Some(&AskTarget::Thread {
                id: 2,
                title: "Two".into(),
                cwd: "C:/work/project-2".into(),
            })
        );
        assert!(chooser.select(2));
        assert!(
            matches!(chooser.selected_target(), Some(AskTarget::Bot { id, .. }) if id == "ghost")
        );
        assert!(!chooser.select(99));
        assert!(matches!(
            chooser.selected_target(),
            Some(AskTarget::Bot { .. })
        ));

        assert!(chooser.cycle_selected(1));
        assert_eq!(chooser.selected, 0);
        assert!(chooser.cycle_selected(-1));
        assert_eq!(chooser.selected, 2);
    }

    #[test]
    fn active_thread_is_kept_even_when_older_than_the_recent_limit() {
        let mut threads = vec![thread(99, "Old active", 1)];
        for id in 1..=MAX_RECENT_THREADS as i64 {
            threads.push(thread(id, "Recent", 100 + id as u64));
        }
        let chooser = build_chooser(Some(99), None, threads, Vec::new());
        assert_eq!(chooser.targets.len(), MAX_RECENT_THREADS);
        assert!(matches!(
            &chooser.targets[0],
            AskTarget::Thread { id: 99, .. }
        ));
    }
}
