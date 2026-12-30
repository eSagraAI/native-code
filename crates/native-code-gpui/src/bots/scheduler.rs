use super::panels::{button, empty_state, matches_query, search_bar};
use super::*;
use native_code_core::bot::habits::{Run, Schedule};
use native_code_core::bot::heartbeat;
use native_code_core::proactivity as product;
use native_code_core::time::now_ms;

/// How many Bots may run a habit or heartbeat at the same time.
const MAX_PARALLEL_RUNS: usize = 3;
/// Proactivity checks started per tick, to keep model cost bounded.
const MAX_PROACTIVE_CHECKS: usize = 2;
/// How far back an agent's first proactivity check looks, like heartbeats.
const PROACTIVE_LOOKBACK_MS: u64 = 3 * 24 * 60 * 60 * 1000;
enum Claimed {
    Habit(Box<Habit>),
    Heartbeat(String),
    /// A proactivity check for `agent`; `None` means there was nothing to look
    /// at and no model call was made.
    Proactive {
        agent: String,
        text: Option<String>,
    },
}
/// What a worker needs to decide whether a Bot's heartbeat is due.
struct HeartbeatCandidate {
    bot: Bot,
    /// The Bot's own chat, habit runs and other app-hidden sessions.
    skip: HashSet<i64>,
}
/// The user's inbox across the Bot's projects. Fetched without holding the
/// database: providers are network calls.
fn fetch_inbox(store: &Database, bot: &Bot) -> Vec<native_code_core::inbox::Item> {
    let projects: Vec<std::path::PathBuf> = bot
        .projects
        .iter()
        .filter(|path| !machine::is_remote(path))
        .map(Into::into)
        .collect();
    let Some(cwd) = projects.first().cloned() else {
        return Vec::new();
    };
    let Some((data_dir, state)) = locked(store).ok().and_then(|db| {
        Some((
            db.data_dir()?.to_path_buf(),
            native_code_core::inbox::ViewState::load(&db),
        ))
    }) else {
        return Vec::new();
    };
    let service = native_code_core::inbox::Service { data_dir, cwd };
    service.list(&projects, &state).items
}
/// Runs on a worker. Advances the cursor whenever a heartbeat is due, even when
/// nothing changed, so a quiet Bot costs no model call.
fn prepare_heartbeat(
    store: &Database,
    root: &std::path::Path,
    beat: &HeartbeatCandidate,
    now: u64,
    inbox: fn(&Database, &Bot) -> Vec<native_code_core::inbox::Item>,
) -> Result<Option<String>, String> {
    let bot = &beat.bot;
    let state = heartbeat::load(root, &bot.id)?;
    if state.last_run_at == 0 {
        // Enabling heartbeats or a first launch is not inactivity.
        heartbeat::update(root, &bot.id, |s| s.last_run_at = now)?;
        return Ok(None);
    }
    let (chat, idle, notes) = {
        let db = locked(store)?;
        let chat = bot
            .session_id
            .map(|id| db.bot_session(id))
            .transpose()?
            .flatten();
        // Talking in any thread counts: the Bot is not idle.
        let mut activity = chat.as_ref().map_or(0, |s| s.updated_at);
        for session in bot.thread_sessions() {
            if let Some(summary) = db.bot_session(session)? {
                activity = activity.max(summary.updated_at);
            }
        }
        if !heartbeat::due(bot.heartbeat_minutes, &state, activity, now) {
            return Ok(None);
        }
        if activity > state.last_run_at {
            heartbeat::update(root, &bot.id, |s| s.quiet_streak = 0)?;
        }
        let all = db.sessions()?;
        let since = state.last_run_at;
        let idle: Vec<_> = heartbeat::idle_sessions(
            &all,
            &bot.projects,
            |id| beat.skip.contains(&id),
            since,
            now,
        )
        .into_iter()
        .filter(|session| bot.reaches(&session.cwd))
        .take(5)
        .cloned()
        .collect();
        let notes = heartbeat::changed_notes(&db.list_notes()?, &bot.projects, since, now);
        (chat, idle, notes)
    };
    let rows = chat
        .map(|chat| machine::rows(store, chat.id))
        .transpose()?
        .unwrap_or_default();
    let mut sessions = Vec::new();
    for session in idle {
        let (user, agent) = heartbeat::last_exchange(&machine::rows(store, session.id)?);
        sessions.push(heartbeat::SessionLead {
            idle_ms: now.saturating_sub(session.updated_at),
            id: session.id,
            title: session.title,
            user,
            agent,
        });
    }
    let since = state.last_run_at;
    heartbeat::update(root, &bot.id, |s| s.last_run_at = now)?;
    let inbox = heartbeat::changed_inbox(&inbox(store, bot), &bot.projects, since, now);
    let files = bot::load_files(root, bot)?;
    let standing = files
        .soul
        .as_deref()
        .and_then(heartbeat::standing_instructions);
    let digest = heartbeat::digest(sessions, notes, inbox);
    if digest.is_empty() && standing.is_none() {
        return Ok(None);
    }
    let brief = heartbeat::brief(&rows);
    Ok(Some(heartbeat::message(
        standing.as_deref(),
        &digest,
        &state.recent,
        &brief,
        since,
        now,
    )))
}

fn clip_line(text: &str, max: usize) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.chars().count() <= max {
        return text;
    }
    text.chars().take(max).collect::<String>() + "…"
}

/// Gathers the enabled sources for one agent's proactivity check on a worker.
/// `None` means there was nothing to look at, so no model call is spent.
fn prepare_proactivity(
    store: &Database,
    root: &std::path::Path,
    settings: &product::Settings,
    board: &product::Board,
    bot: &Bot,
    skip: &HashSet<i64>,
    now: u64,
) -> Result<Option<String>, String> {
    let mut input = product::CheckInput {
        now,
        recent: board.recent_titles(8),
        ..Default::default()
    };
    let since = board.agent(&bot.id).map_or(0, |state| state.last_run_at);
    let lookback = since.max(now.saturating_sub(PROACTIVE_LOOKBACK_MS));
    let (email_db, automations_db) = {
        let db = locked(store)?;
        if settings.sources.chats {
            let rows = bot
                .session_id
                .map(|id| db.bot_session(id))
                .transpose()?
                .flatten()
                .map(|summary| db.load(summary.id))
                .transpose()?
                .map(|transcript| transcript.rows)
                .unwrap_or_default();
            input.brief = heartbeat::brief(&rows);
            let all = db.sessions()?;
            for session in heartbeat::idle_sessions(
                &all,
                &bot.projects,
                |id| skip.contains(&id),
                lookback,
                now,
            )
            .into_iter()
            .take(5)
            {
                let (user, agent) = heartbeat::last_exchange(&db.load(session.id)?.rows);
                let mut line = format!(
                    "\"{}\" (sessionId {}) · idle {}m",
                    clip_line(&session.title, 80),
                    session.id,
                    now.saturating_sub(session.updated_at) / 60_000
                );
                if !user.is_empty() {
                    line.push_str(&format!(" · user: \"{}\"", clip_line(&user, 140)));
                }
                if !agent.is_empty() {
                    line.push_str(&format!(" · agent: \"…{}\"", clip_line(&agent, 140)));
                }
                input.sessions.push(line);
            }
        }
        if settings.sources.memory {
            let notes = heartbeat::changed_notes(&db.list_notes()?, &bot.projects, lookback, now);
            for note in notes.into_iter().take(5) {
                let mut line = format!("\"{}\" (id {})", clip_line(&note.title, 100), note.id);
                if !note.preview.is_empty() {
                    line.push_str(&format!(" · \"{}\"", clip_line(&note.preview, 120)));
                }
                input.notes.push(line);
            }
            for todo in db
                .list_todos()?
                .into_iter()
                .filter(|todo| {
                    !todo.status.is_done()
                        && todo
                            .project
                            .as_deref()
                            .is_some_and(|project| bot.works_on(root, project))
                })
                .take(6)
            {
                let mut line = format!(
                    "[{}] {} · {}",
                    todo.status.id(),
                    clip_line(&todo.title, 100),
                    todo.priority.label()
                );
                let preview = todo.preview();
                if !preview.is_empty() {
                    line.push_str(&format!(" · {}", clip_line(&preview, 120)));
                }
                input.todos.push(line);
            }
        }
        (
            db.data_dir().map(|dir| dir.join("email").join("email.db")),
            db.database_path().to_path_buf(),
        )
    };
    if settings.sources.email
        && let Some(path) = email_db
        && path.is_file()
        && let Ok(email) = native_code_core::email::EmailStore::open(&path)
        && !email.list_accounts().unwrap_or_default().is_empty()
    {
        let query = native_code_core::email::MessageQuery {
            unread_only: true,
            limit: 5,
            ..Default::default()
        };
        for message in email.list_messages(&query).unwrap_or_default() {
            let from = if message.from_name.trim().is_empty() {
                message.from_addr.clone()
            } else {
                message.from_name.clone()
            };
            input.emails.push(clip_line(
                &format!("From {from}: {} — {}", message.subject, message.preview),
                200,
            ));
        }
    }
    if settings.sources.automations
        && let Ok(mut service) = native_code_core::automations::Service::open(&automations_db)
    {
        for automation in service
            .list()
            .unwrap_or_default()
            .into_iter()
            .filter(|automation| {
                automation.enabled
                    && (automation.bot_id.as_deref() == Some(bot.id.as_str())
                        || bot.works_on(root, &automation.cwd))
            })
            .take(5)
        {
            input.automations.push(clip_line(
                &format!("{} · {}", automation.name, automation.trigger_label()),
                160,
            ));
        }
    }
    let files = bot::load_files(root, bot)?;
    input.standing = files
        .soul
        .as_deref()
        .and_then(heartbeat::standing_instructions);
    let has_data = !input.brief.trim().is_empty()
        || !input.sessions.is_empty()
        || !input.notes.is_empty()
        || !input.todos.is_empty()
        || !input.emails.is_empty()
        || !input.automations.is_empty();
    if !has_data && input.standing.is_none() {
        return Ok(None);
    }
    Ok(Some(product::check_message(settings, &bot.label(), &input)))
}

#[derive(Default)]
pub(super) struct HabitUi {
    saving: bool,
    revision: u64,
    error: Option<String>,
    picker_field: Option<&'static str>,
    expanded: HashSet<(String, u64)>,
}

fn duration(ms: u64) -> String {
    let seconds = (ms.saturating_add(500) / 1000).max(1);
    if seconds < 60 {
        format!("{seconds}s")
    } else if seconds.is_multiple_of(60) {
        format!("{}m", seconds / 60)
    } else {
        format!("{}m {}s", seconds / 60, seconds % 60)
    }
}
pub(super) fn when(at: u64, now: u64) -> String {
    let Some(at) = chrono::DateTime::from_timestamp_millis(at as i64) else {
        return String::new();
    };
    let at = at.with_timezone(&chrono::Local);
    let today = chrono::DateTime::from_timestamp_millis(now as i64)
        .map(|d| d.with_timezone(&chrono::Local).date_naive());
    if Some(at.date_naive()) == today {
        format!("Today {}", at.format("%H:%M"))
    } else if now.saturating_sub(at.timestamp_millis().max(0) as u64) < 6 * 24 * 60 * 60 * 1000 {
        at.format("%a %H:%M").to_string()
    } else {
        at.format("%b %-d, %H:%M").to_string()
    }
}
fn same_day(a: u64, b: u64) -> bool {
    let day = |at| {
        chrono::DateTime::from_timestamp_millis(at as i64)
            .map(|d| d.with_timezone(&chrono::Local).date_naive())
    };
    day(a).is_some() && day(a) == day(b)
}
/// One row per habit, following HabitsList's today/upcoming/done/later order.
fn grouped_habits(
    habits: &[Habit],
    now: u64,
    running: impl Fn(&Habit) -> Option<u64>,
) -> [Vec<usize>; 3] {
    let mut upcoming = Vec::new();
    let mut done = Vec::new();
    let mut later = Vec::new();
    for (ix, h) in habits.iter().enumerate() {
        if let Some(since) = running(h) {
            upcoming.push((0, since, ix));
        } else if h.run_requested || h.enabled && h.next_run_at <= now {
            upcoming.push((1, now, ix));
        } else if h.enabled && same_day(h.next_run_at, now) {
            upcoming.push((2, h.next_run_at, ix));
        } else if let Some(last) = h
            .runs
            .first()
            .map(|r| r.at)
            .or(h.last_run_at)
            .filter(|at| same_day(*at, now))
        {
            done.push((last, ix));
        } else {
            later.push((!h.enabled, h.next_run_at, ix));
        }
    }
    upcoming.sort_by_key(|item| (item.0, item.1));
    done.sort_by_key(|item| item.0);
    later.sort_by_key(|item| (item.0, item.1));
    [
        upcoming.into_iter().map(|item| item.2).collect(),
        done.into_iter().map(|item| item.1).collect(),
        later.into_iter().map(|item| item.2).collect(),
    ]
}
fn section(title: &'static str) -> gpui::Div {
    div()
        .w_full()
        .min_w_0()
        .flex_shrink_0()
        .border_t_1()
        .border_color(content(0.1))
        .px_2()
        .pt_3()
        .pb_4()
        .flex()
        .flex_col()
        .gap_2()
        .child(
            div()
                .px_2()
                .text_size(px(11.))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(content(0.4))
                .child(title),
        )
}
fn property(label: &'static str, value: impl IntoElement) -> gpui::Div {
    div()
        .w_full()
        .min_w_0()
        .flex_shrink_0()
        .flex()
        .items_start()
        .gap_2()
        .text_size(px(12.))
        .line_height(px(28.))
        .child(
            div()
                .w(px(80.))
                .flex_shrink_0()
                .text_color(content(0.45))
                .child(label),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_color(content(0.85))
                .child(value),
        )
}
/// Fixed controls must never be compressed by a large, scrollable draft.
fn habit_field(field: Entity<Input>) -> gpui::Div {
    div()
        .px_2()
        .py_1()
        .rounded_md()
        .hover(|s| s.bg(content(0.05)))
        .w_full()
        .min_w_0()
        .flex_shrink_0()
        .overflow_hidden()
        .child(field)
}
fn habit_icon_button(
    id: SharedString,
    label: &'static str,
    glyph: &'static str,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(label)
        .flex_shrink_0()
        .size(px(24.))
        .flex()
        .items_center()
        .justify_center()
        .rounded_md()
        .text_color(content(0.5))
        .hover(|s| s.bg(content(0.08)).text_color(content(1.)))
        .child(icon(glyph, 14.))
}
impl Bots {
    pub(super) fn attention_views(&self, id: &str, cx: &App) -> Vec<Entity<Conversation>> {
        let mut views = Vec::new();
        for (&session, run) in self.running.iter().filter(|(_, r)| r.bot == id) {
            if run.view.read(cx).needs_approval() {
                views.push(run.view.clone());
            }
            if let Some(owner) = self.owner.upgrade() {
                for launch in self
                    .roster
                    .bots
                    .iter()
                    .flat_map(|m| m.launches.iter())
                    .filter(|l| {
                        (l.origin_turn >> 32) as i64 == session && !l.completed && !l.dismissed
                    })
                {
                    if let Some(view) = owner
                        .read(cx)
                        .bot_session_entity(launch.session_id)
                        .filter(|v| v.read(cx).needs_approval())
                    {
                        views.push(view);
                    }
                }
            }
        }
        views
    }

    pub(super) fn habit_running_since(&self, habit: &Habit) -> Option<u64> {
        self.running
            .values()
            .find(|r| r.habit == habit.id && self.active.as_deref() == Some(r.bot.as_str()))
            .map(|r| r.launched)
            .or(habit.running_since)
    }
    fn habit_busy(&self, habit: &Habit) -> bool {
        self.habit_running_since(habit).is_some()
            || habit.run_requested
            || habit.enabled && habit.next_run_at <= now_ms()
    }
    pub(super) fn habits_list(&mut self, bot: &Bot, cx: &mut Context<Self>) -> AnyElement {
        let filter = self.field(
            "bot-habit-search",
            "Search habits…",
            String::new(),
            false,
            cx,
        );
        let query = filter.read(cx).content.to_string();
        let groups =
            grouped_habits(&self.habits, now_ms(), |h| self.habit_running_since(h)).map(|items| {
                items
                    .into_iter()
                    .filter(|ix| {
                        let h = &self.habits[*ix];
                        matches_query(
                            &query,
                            &format!("{} {} {}", h.name, h.instructions, h.schedule.label()),
                        )
                    })
                    .collect::<Vec<_>>()
            });
        let no_matches = !self.habits.is_empty() && groups.iter().all(|items| items.is_empty());
        let list = div().id("bot-habits-list").debug_selector(|| "bot-habits-list".into())
            .flex_1().min_h_0().min_w_0().overflow_y_scroll().p_2().flex().flex_col().gap_4()
            .when(no_matches, |d| d.child(empty_state("search-01", "No habits match this search.")))
            .when(self.habits.is_empty(), |d| d.child(
                div().flex_1().min_h(px(160.)).flex().flex_col().items_center().justify_center()
                    .gap_3().px_6().py_10().text_center().text_size(px(12.)).line_height(px(18.))
                    .text_color(content(0.55)).child(icon("clock", 18.))
                    .child(format!("Ask {} to put recurring work on a schedule, like a morning digest or a weekly report.", bot.label()))))
            .children(["Up next today", "Done today", "Later"].into_iter().zip(groups).filter(|(_, items)| !items.is_empty()).map(|(title, items)| {
                div().flex_shrink_0().w_full().min_w_0().flex().flex_col().gap_1p5()
                    .child(div().px_2().text_size(px(11.)).text_color(content(0.4)).child(title))
                    .children(items.into_iter().map(|ix| self.habit_row(&self.habits[ix], bot, cx)))
            }));
        div()
            .size_full()
            .min_w_0()
            .flex()
            .flex_col()
            .when(!self.habits.is_empty(), |d| d.child(search_bar(filter)))
            .child(list)
            .into_any_element()
    }
    fn habit_row(&self, h: &Habit, bot: &Bot, cx: &mut Context<Self>) -> AnyElement {
        let id = h.id.clone();
        let since = self.habit_running_since(h);
        let subtitle = if let Some(since) = since {
            format!("Running now · {}", duration(now_ms().saturating_sub(since)))
        } else if self.habit_busy(h) {
            "Starting…".into()
        } else if h.enabled {
            h.schedule.label()
        } else {
            format!("Paused · {}", h.schedule.label())
        };
        super::panels::outlined(div().id(SharedString::from(format!("bot-habit-{id}"))))
            .debug_selector({
                let id = id.clone();
                move || format!("bot-habit-{id}")
            })
            .group("bot-habit")
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .flex()
            .items_center()
            .child(
                div()
                    .id(SharedString::from(format!("bot-habit-open-{id}")))
                    .role(Role::Button)
                    .aria_label(h.name.clone())
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap_2p5()
                    .px(px(10.))
                    .py_2()
                    .child(
                        div()
                            .size(px(28.))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_md()
                            .bg(content(0.06))
                            .child(if since.is_some() {
                                div()
                                    .size(px(8.))
                                    .rounded_full()
                                    .bg(floating::status_fill("working", bot.color))
                                    .into_any_element()
                            } else {
                                icon("clock", 14.)
                                    .text_color(content(if h.enabled { 0.6 } else { 0.3 }))
                                    .into_any_element()
                            }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .line_height(px(20.))
                                    .truncate()
                                    .text_color(content(if h.enabled || since.is_some() {
                                        0.85
                                    } else {
                                        0.45
                                    }))
                                    .child(h.name.clone()),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .line_height(px(16.))
                                    .truncate()
                                    .text_color(content(0.4))
                                    .child(subtitle),
                            ),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.route = Some(Route::Habit(id.clone()));
                        this.clear_habit_fields();
                        cx.notify();
                    })),
            )
            .child(self.habit_actions(h, false, cx).pr_2())
            .into_any_element()
    }
    fn habit_actions(&self, h: &Habit, page: bool, cx: &mut Context<Self>) -> gpui::Div {
        let busy = self.habit_busy(h);
        let running = self.habit_running_since(h).is_some();
        let run = h.id.clone();
        let toggle = h.id.clone();
        let remove = h.id.clone();
        let suffix = if page {
            String::new()
        } else {
            format!("-{}", h.id)
        };
        div()
            .when(!page, |d| {
                d.opacity(0.).group_hover("bot-habit", |s| s.opacity(1.))
            })
            .flex_shrink_0()
            .flex()
            .items_center()
            .child(
                habit_icon_button(
                    SharedString::from(format!("bot-habit-run{suffix}")),
                    if running {
                        "Already running"
                    } else if busy {
                        "Starting"
                    } else {
                        "Run now"
                    },
                    "zap",
                )
                .debug_selector({
                    let suffix = suffix.clone();
                    move || format!("bot-habit-run{suffix}")
                })
                .when(busy, |d| d.opacity(0.35))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !busy {
                        this.request_habit(&run, cx);
                    }
                })),
            )
            .child(
                habit_icon_button(
                    SharedString::from(format!("bot-habit-toggle{suffix}")),
                    if h.enabled { "Pause" } else { "Resume" },
                    if h.enabled {
                        "queue-pause"
                    } else {
                        "queue-play"
                    },
                )
                .debug_selector({
                    let suffix = suffix.clone();
                    move || format!("bot-habit-toggle{suffix}")
                })
                .on_click(cx.listener(move |this, _, _, cx| this.habit_toggle(&toggle, cx))),
            )
            .child(
                habit_icon_button(
                    SharedString::from(format!("bot-habit-delete{suffix}")),
                    "Remove",
                    "trash",
                )
                .debug_selector(move || format!("bot-habit-delete{suffix}"))
                .on_click(cx.listener(move |this, _, _, cx| this.remove_habit(&remove, cx))),
            )
    }
    pub(super) fn clear_habit_fields(&mut self) {
        self.fields.retain(|key, _| !key.starts_with("habit-"));
        self.habit_ui.error = None;
        self.habit_ui.revision = self.habit_ui.revision.wrapping_add(1);
    }
    pub(super) fn habit_toggle(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(bot) = self.active.clone() else {
            return;
        };
        let root = self.root.clone();
        let target = bot.clone();
        let id = id.to_string();
        self.file_work(
            bot,
            move || {
                habits::update(&root, &target, |all| {
                    let h = all
                        .iter_mut()
                        .find(|h| h.id == id)
                        .ok_or("Habit not found")?;
                    h.enabled = !h.enabled;
                    if h.enabled {
                        h.next_run_at = h.schedule.next(now_ms())?;
                    }
                    Ok(())
                })
            },
            cx,
        );
    }
    pub(super) fn habit_page(
        &mut self,
        bot: &Bot,
        id: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if let Some(id) = id {
            let Some(h) = self.habits.iter().find(|h| h.id == id).cloned() else {
                return div()
                    .size_full()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(self.page_header("Habit", cx))
                    .child(
                        div()
                            .p_4()
                            .text_size(px(12.))
                            .text_color(content(0.45))
                            .child("This habit is no longer available."),
                    )
                    .into_any_element();
            };
            return self.habit_detail(bot, h, cx);
        }
        self.new_habit_page(window, cx)
    }
    fn habit_detail(&self, bot: &Bot, h: Habit, cx: &mut Context<Self>) -> AnyElement {
        let since = self.habit_running_since(&h);
        let mut info = div()
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .px_4()
            .py_3()
            .flex()
            .flex_col()
            .gap_0p5()
            .child(property(
                "Runs",
                if h.enabled {
                    h.schedule.label()
                } else {
                    "Paused".into()
                },
            ));
        if since.is_none() && self.habit_busy(&h) {
            info = info.child(property("Next", "Starting…"));
        } else if h.enabled {
            info = info.child(property("Next", when(h.next_run_at, now_ms())));
        }
        let mut history = section("Recent runs");
        if let Some(since) = since {
            history = history.child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap_2p5()
                    .px_2()
                    .py_2()
                    .text_size(px(12.))
                    .child(
                        div()
                            .size(px(8.))
                            .flex_shrink_0()
                            .rounded_full()
                            .bg(floating::status_fill("working", bot.color)),
                    )
                    .child(div().flex_1().min_w_0().child("Running now"))
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_color(content(0.4))
                            .child(duration(now_ms().saturating_sub(since))),
                    ),
            );
        }
        if h.runs.is_empty() && since.is_none() {
            history = history.child(
                div()
                    .px_2()
                    .py_3()
                    .text_size(px(12.))
                    .text_color(content(0.4))
                    .child("It hasn't run yet."),
            );
        }
        for run in &h.runs {
            history = history.child(self.habit_run_row(bot, &h, run, cx));
        }
        div()
            .size_full()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .flex()
            .flex_col()
            .child(
                self.page_header(&h.name, cx)
                    .child(self.habit_actions(&h, true, cx)),
            )
            .child(
                div()
                    .id("bot-habit-editor")
                    .debug_selector(|| "bot-habit-editor".into())
                    .w_full()
                    .min_w_0()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .child(info)
                    .child(
                        section("What it does").child(
                            div()
                                .id("bot-habit-instructions")
                                .debug_selector(|| "bot-habit-instructions".into())
                                .w_full()
                                .min_w_0()
                                .flex_shrink_0()
                                .px_2()
                                .text_size(px(12.))
                                .line_height(px(20.))
                                .text_color(content(0.75))
                                .child(h.instructions.clone()),
                        ),
                    )
                    .child(history),
            )
            .into_any_element()
    }
    fn habit_run_row(&self, bot: &Bot, h: &Habit, run: &Run, cx: &mut Context<Self>) -> AnyElement {
        let key = (h.id.clone(), run.at);
        let expanded = self.habit_ui.expanded.contains(&key);
        let detail = run
            .report
            .as_ref()
            .or(run.error.as_ref())
            .is_some_and(|text| !text.is_empty());
        let (label, color) = match run.outcome.as_str() {
            // The bot's color marks its own report only under color
            // palettes; the monochrome default reads it as quiet ink.
            "posted" => (
                "Messaged you",
                if crate::theme::accent_is_neutral() {
                    content(0.6)
                } else {
                    rgb(bot.color).into()
                },
            ),
            "quiet" => ("Nothing to report", content(0.25)),
            _ => ("Couldn't finish", rgb(0xf87171).into()),
        };
        let time = format!(
            "{}{}",
            when(run.at, now_ms()),
            if run.duration_ms > 0 {
                format!(" · {}", duration(run.duration_ms))
            } else {
                String::new()
            }
        );
        let mut card = div()
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .rounded_md()
            .when(expanded && detail, |d| d.bg(content(0.05)))
            .child(
                div()
                    .id(SharedString::from(format!(
                        "bot-habit-history-{}-{}",
                        h.id, run.at
                    )))
                    .debug_selector({
                        let id = h.id.clone();
                        let at = run.at;
                        move || format!("bot-habit-history-{id}-{at}")
                    })
                    .role(Role::Button)
                    .aria_label(format!("{label}, {time}"))
                    .w_full()
                    .min_w_0()
                    .px_2()
                    .py_2()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2p5()
                    .text_size(px(12.))
                    .when(detail, |d| {
                        d.aria_expanded(expanded).hover(|s| s.bg(content(0.05)))
                    })
                    .child(div().size(px(8.)).flex_shrink_0().rounded_full().bg(color))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(72.))
                            .truncate()
                            .text_color(content(0.85))
                            .child(label),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(content(0.4))
                            .child(time),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if detail {
                            if !this.habit_ui.expanded.remove(&key) {
                                this.habit_ui.expanded.insert(key.clone());
                            }
                            cx.notify();
                        }
                    })),
            );
        if expanded && detail {
            let mut body = div()
                .id(SharedString::from(format!(
                    "bot-habit-report-{}-{}",
                    h.id, run.at
                )))
                .debug_selector({
                    let id = h.id.clone();
                    let at = run.at;
                    move || format!("bot-habit-report-{id}-{at}")
                })
                .w_full()
                .min_w_0()
                .flex_shrink_0()
                .overflow_hidden()
                .pl(px(26.))
                .pr_3()
                .pb_3()
                .text_size(px(12.))
                .line_height(px(20.));
            if let Some(report) = &run.report {
                for (ix, mut row) in crate::markdown_model::parse_full(report)
                    .blocks
                    .iter()
                    .flat_map(|b| crate::markdown::rows(&b.block))
                    .enumerate()
                {
                    crate::markdown::resolve_file_links(
                        &mut row,
                        &bot.projects.first().cloned().unwrap_or_default(),
                    );
                    body = body.child(div().w_full().min_w_0().flex_shrink_0().child(
                        crate::markdown::body(
                            &row,
                            format!("habit-report-{}-{}-{ix}", h.id, run.at).into(),
                            crate::markdown::Tone::Normal,
                            None,
                            std::time::Instant::now(),
                        ),
                    ));
                }
            } else if let Some(error) = &run.error {
                body = body.child(div().text_color(rgb(0xf87171)).child(error.clone()));
            }
            card = card.child(body);
        }
        card.into_any_element()
    }
    fn new_habit_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let fresh = !self.fields.contains_key("habit-name");
        let name = self.field("habit-name", "Name", String::new(), false, cx);
        let instructions = if let Some(field) = self.fields.get("habit-instructions") {
            field.clone()
        } else {
            let field = cx.new(Input::habit_instructions);
            self.observations
                .push(cx.subscribe(&field, |_, _, _: &input::Changed, cx| cx.notify()));
            self.fields
                .insert("habit-instructions".into(), field.clone());
            field
        };
        if fresh {
            // Views are rendered lazily during prepaint. The chat composer may
            // already have claimed this frame's accessibility focus, so moving
            // focus here would let the new field claim it a second time.
            let manager = cx.weak_entity();
            let focus = name.focus_handle(cx);
            let field_id = name.entity_id();
            let revision = self.habit_ui.revision;
            window.on_next_frame(move |window, cx| {
                let _ = manager.update(cx, |this, cx| {
                    if this.route == Some(Route::NewHabit)
                        && this.habit_ui.revision == revision
                        && this
                            .fields
                            .get("habit-name")
                            .is_some_and(|field| field.entity_id() == field_id)
                    {
                        window.focus(&focus, cx);
                    }
                });
            });
            name.update(cx, |f, _| f.set_max_chars(80));
            instructions.update(cx, |f, _| {
                f.set_max_chars(4000);
                f.set_font_size(12.);
                f.set_line_height(20.);
            });
            for field in [&name, &instructions] {
                self.observations
                    .push(cx.subscribe(field, |this, _, _: &input::Submitted, cx| {
                        this.save_habit(cx)
                    }));
            }
        }
        for (key, text) in [
            ("habit-kind", "daily"),
            ("habit-time", "09:00"),
            ("habit-minute", "0"),
            ("habit-weekday", "1"),
        ] {
            self.field(key, key, text.into(), false, cx);
        }
        self.fields["habit-time"].update(cx, |f, _| f.set_max_chars(5));
        let ready = !self.habit_ui.saving
            && !self.value("habit-name", cx).trim().is_empty()
            && !self.value("habit-instructions", cx).trim().is_empty();
        let next = self
            .habit_schedule(cx)
            .next(now_ms())
            .map(|at| when(at, now_ms()))
            .unwrap_or_else(|_| "Choose a valid time (HH:MM)".into());
        div()
            .size_full()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .flex()
            .flex_col()
            .child(
                self.page_header("New habit", cx).child(
                    button(
                        "bot-habit-save",
                        if self.habit_ui.saving {
                            "Creating…"
                        } else {
                            "Create"
                        },
                    )
                    .debug_selector(|| "bot-habit-save".into())
                    .flex_shrink_0()
                    .h(px(24.))
                    .py_0()
                    .px_2()
                    .bg(content(0.1))
                    .when(!ready, |d| d.opacity(0.4))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if ready {
                            this.save_habit(cx);
                        }
                    })),
                ),
            )
            .child(
                div()
                    .id("bot-habit-editor")
                    .debug_selector(|| "bot-habit-editor".into())
                    .w_full()
                    .min_w_0()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .id("bot-habit-name-field")
                            .debug_selector(|| "bot-habit-name-field".into())
                            .w_full()
                            .min_w_0()
                            .flex_shrink_0()
                            .px_2()
                            .pt_3()
                            .child(
                                habit_field(name)
                                    .h(px(32.))
                                    .py_1p5()
                                    .font_weight(gpui::FontWeight::MEDIUM),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .flex_shrink_0()
                            .px_4()
                            .py_3()
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .child(property("Runs", self.schedule_controls(cx)))
                            .child(property("Next", next)),
                    )
                    .child(
                        section("What it does")
                            .child(
                                div()
                                    .id("bot-habit-prompt-field")
                                    .debug_selector(|| "bot-habit-prompt-field".into())
                                    .w_full()
                                    .min_w_0()
                                    .flex_shrink_0()
                                    .child(habit_field(instructions)),
                            )
                            .when_some(self.habit_ui.error.clone(), |d, error| {
                                d.child(
                                    div()
                                        .px_2()
                                        .pt_2()
                                        .text_size(px(12.))
                                        .text_color(rgb(0xf87171))
                                        .child(error),
                                )
                            }),
                    ),
            )
            .into_any_element()
    }
    fn habit_schedule(&self, cx: &App) -> Schedule {
        Schedule {
            schedule_kind: self.value("habit-kind", cx),
            time: self.value("habit-time", cx).trim().into(),
            minute: self.value("habit-minute", cx).parse().unwrap_or(60),
            day_of_week: self.value("habit-weekday", cx).parse().unwrap_or(7),
        }
    }
    fn schedule_picker(
        &self,
        field: &'static str,
        label: &'static str,
        current: String,
        choices: Vec<(String, String)>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let selected = choices
            .iter()
            .find(|(value, _)| value == &current)
            .map(|(_, label)| label.clone())
            .unwrap_or_else(|| current.clone());
        let anchor = AnchorSlot::default();
        let focus = self.fields[field].focus_handle(cx);
        let keyboard_choices = choices.clone();
        let keyboard_anchor = anchor.clone();
        let expanded = self.picker.is_some() && self.habit_ui.picker_field == Some(field);
        div()
            .id(field)
            .debug_selector(move || format!("bot-{field}-picker"))
            .role(Role::ComboBox)
            .aria_label(format!("{label}: {selected}"))
            .aria_expanded(expanded)
            .track_focus(&focus)
            .tab_index(0)
            .relative()
            .h(px(28.))
            .max_w_full()
            .flex_shrink_0()
            .px_2()
            .rounded_md()
            .bg(content(0.1))
            .hover(|s| s.bg(content(0.14)))
            .flex()
            .items_center()
            .gap_1()
            .text_size(px(12.))
            .line_height(px(16.))
            .child(anchor.probe())
            .child(div().min_w_0().truncate().child(selected))
            .child(icon("chevron-down", 12.))
            .on_key_down(
                cx.listener(move |this, event: &gpui::KeyDownEvent, window, cx| {
                    if matches!(
                        event.keystroke.key.as_str(),
                        "enter" | "space" | "down" | "up"
                    ) {
                        this.open_schedule_picker(
                            field,
                            label,
                            keyboard_choices.clone(),
                            keyboard_anchor.clone(),
                            window,
                            cx,
                        );
                        window.prevent_default();
                        cx.stop_propagation();
                    }
                }),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                window.focus(&this.fields[field].focus_handle(cx), cx);
                this.open_schedule_picker(
                    field,
                    label,
                    choices.clone(),
                    anchor.clone(),
                    window,
                    cx,
                );
            }))
            .into_any_element()
    }
    fn open_schedule_picker(
        &mut self,
        field: &'static str,
        label: &'static str,
        choices: Vec<(String, String)>,
        anchor: AnchorSlot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let current = self.value(field, cx);
        let items = choices
            .into_iter()
            .map(|(value, label)| {
                crate::popover::MenuAction::new(value.clone(), label)
                    .checked(value == current)
                    .into()
            })
            .collect();
        let menu = cx.new(|cx| {
            Menu::new(label, items, window, cx)
                .width(240.)
                .select_value(&current)
        });
        let picked = cx.subscribe(&menu, move |this, _, event: &MenuEvent, cx| {
            if let MenuEvent::Picked(value, _) = event
                && let Some(input) = this.fields.get(field)
            {
                input.update(cx, |input, cx| input.set_text(value.to_string(), cx));
            }
            this.picker = None;
            this.habit_ui.picker_field = None;
            cx.notify();
        });
        self.habit_ui.picker_field = Some(field);
        self.picker = Some(OpenPicker {
            menu,
            anchor: Anchor::Slot(anchor),
            width: 240.,
            align: crate::popover::Align::Start,
            _events: vec![picked],
        });
        cx.notify();
    }
    fn schedule_controls(&self, cx: &mut Context<Self>) -> AnyElement {
        let kind = self.value("habit-kind", cx);
        let choices = |items: &[(&str, &str)]| {
            items
                .iter()
                .map(|(value, label)| (value.to_string(), label.to_string()))
                .collect()
        };
        let days = [
            "Sunday",
            "Monday",
            "Tuesday",
            "Wednesday",
            "Thursday",
            "Friday",
            "Saturday",
        ];
        div()
            .id("bot-habit-schedule")
            .debug_selector(|| "bot-habit-schedule".into())
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1p5()
            .py_0p5()
            .child(self.schedule_picker(
                "habit-kind",
                "Repeats",
                kind.clone(),
                choices(&[
                    ("daily", "Daily"),
                    ("weekdays", "Weekdays"),
                    ("weekly", "Weekly"),
                    ("hourly", "Hourly"),
                ]),
                cx,
            ))
            .when(kind == "weekly", |d| {
                d.child(div().text_color(content(0.45)).child("on")).child(
                    self.schedule_picker(
                        "habit-weekday",
                        "Day",
                        self.value("habit-weekday", cx),
                        days.into_iter()
                            .enumerate()
                            .map(|(ix, label)| (ix.to_string(), label.into()))
                            .collect(),
                        cx,
                    ),
                )
            })
            .child(div().text_color(content(0.45)).child("at"))
            .when(kind == "hourly", |d| {
                d.child(
                    self.schedule_picker(
                        "habit-minute",
                        "Minute",
                        self.value("habit-minute", cx),
                        [0, 15, 30, 45]
                            .into_iter()
                            .map(|minute| (minute.to_string(), format!(":{minute:02}")))
                            .collect(),
                        cx,
                    ),
                )
            })
            .when(kind != "hourly", |d| {
                d.child(
                    habit_field(self.fields["habit-time"].clone())
                        .w(px(84.))
                        .h(px(28.))
                        .bg(content(0.1)),
                )
            })
            .into_any_element()
    }
    fn save_habit(&mut self, cx: &mut Context<Self>) {
        if self.habit_ui.saving || self.route != Some(Route::NewHabit) {
            return;
        }
        let Some(bot) = self.active.clone() else {
            return;
        };
        let name = self
            .value("habit-name", cx)
            .trim()
            .chars()
            .take(80)
            .collect();
        let instructions = self
            .value("habit-instructions", cx)
            .trim()
            .chars()
            .take(4000)
            .collect();
        let habit = match Habit::new(name, instructions, self.habit_schedule(cx), now_ms()) {
            Ok(h) => h,
            Err(error) => {
                self.habit_ui.error = Some(error);
                cx.notify();
                return;
            }
        };
        self.habit_ui.saving = true;
        self.habit_ui.error = None;
        let root = self.root.clone();
        let target = bot.clone();
        let revision = self.habit_ui.revision;
        let work = cx.background_executor().spawn(async move {
            habits::update(&root, &target, |all| {
                all.push(habit.clone());
                Ok(())
            })
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                this.habit_ui.saving = false;
                match result {
                    Ok(()) => {
                        this.reload_files(&bot, cx);
                        if this.active.as_deref() == Some(&bot)
                            && this.route == Some(Route::NewHabit)
                            && this.habit_ui.revision == revision
                        {
                            this.route = None;
                            this.clear_habit_fields();
                        }
                    }
                    Err(error) => {
                        if this.active.as_deref() == Some(&bot)
                            && this.habit_ui.revision == revision
                        {
                            this.habit_ui.error = Some(error);
                        }
                    }
                }
                this.changed(cx);
            });
        })
        .detach();
        cx.notify();
    }
    fn request_habit(&mut self, id: &str, cx: &mut Context<Self>) {
        if self
            .habits
            .iter()
            .find(|h| h.id == id)
            .is_none_or(|h| self.habit_busy(h))
        {
            return;
        }
        let Some(bot) = self.active.clone() else {
            return;
        };
        let root = self.root.clone();
        let target = bot.clone();
        let id = id.to_string();
        if let Some(h) = self.habits.iter_mut().find(|h| h.id == id) {
            h.run_requested = true;
        }
        let work = cx.background_executor().spawn(async move {
            habits::update(&root, &target, |all| {
                all.iter_mut()
                    .find(|h| h.id == id)
                    .ok_or("Habit not found")?
                    .run_requested = true;
                Ok(())
            })
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                if let Err(error) = result {
                    this.error = Some(error);
                }
                this.reload_files(&bot, cx);
                this.check_habits(cx);
                this.changed(cx);
            });
        })
        .detach();
        cx.notify();
    }
    fn remove_habit(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(bot) = self.active.clone() else {
            return;
        };
        let root = self.root.clone();
        let target = bot.clone();
        let id = id.to_string();
        let removed = id.clone();
        let work = cx.background_executor().spawn(async move {
            habits::update(&root, &target, |all| {
                all.retain(|h| h.id != id);
                Ok(())
            })
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(()) => {
                        this.reload_files(&bot, cx);
                        if this.active.as_deref() == Some(&bot)
                            && this.route == Some(Route::Habit(removed.clone()))
                        {
                            this.route = None;
                            this.clear_habit_fields();
                        }
                    }
                    Err(error) => this.error = Some(error),
                }
                this.changed(cx);
            });
        })
        .detach();
    }
    /// Bots whose chat is idle with nothing queued; habits run first.
    fn heartbeat_candidates(
        &self,
        budget_blocked: &HashSet<String>,
        cx: &App,
    ) -> Vec<HeartbeatCandidate> {
        let mut skip: HashSet<i64> = self.roster.hidden_sessions.iter().copied().collect();
        for m in &self.roster.bots {
            skip.extend(m.thread_sessions());
            skip.extend(m.habit_sessions.iter().copied());
        }
        self.roster
            .bots
            .iter()
            .filter(|m| !m.archived)
            .filter(|m| !budget_blocked.contains(&m.id))
            .filter(|m| m.heartbeat_minutes > 0 && m.session_id.is_some() && m.outbox.is_empty())
            // A heartbeat is the Bot's own idea, so it waits out quiet hours.
            .filter(|m| !m.quiet_at(now_ms()))
            .filter(|m| !self.running.values().any(|run| run.bot == m.id))
            .filter(|m| !self.bot_busy(&m.id, cx))
            .filter(|m| {
                !self
                    .chats
                    .get(&m.id)
                    .is_some_and(|v| v.read(cx).settings.usage_limit.is_some())
            })
            .filter(|m| !self.inflight.keys().any(|key| split_key(key).0 == m.id))
            .map(|m| HeartbeatCandidate {
                bot: m.clone(),
                skip: skip.clone(),
            })
            .collect()
    }
    /// A quiet heartbeat leaves nothing behind: no hidden session, no history.
    fn discard_quiet_heartbeat(&mut self, bot: &str, session: i64, cx: &mut Context<Self>) {
        if let Some(m) = self.roster.get_mut(bot) {
            m.habit_sessions.retain(|&s| s != session);
        }
        self.roster.hidden_sessions.retain(|&s| s != session);
        self.save(cx);
        let store = self.store.clone();
        cx.background_executor()
            .spawn(async move {
                let _ = machine::delete(&store, session);
            })
            .detach();
    }
    pub(super) fn tick(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        crate::hang_watchdog::mark_ui_op("bots:tick");
        let before = self.tick_fingerprint();
        if self.budget_spend_epoch != crate::runtime::usage_epoch() {
            self.budget_spend_epoch = crate::runtime::usage_epoch();
            // Background read: no store lock on the interface thread.
            self.refresh_budgets(cx);
        }
        self.check_habits(cx);
        if self.tick_fingerprint() != before {
            cx.notify();
        }
    }
    /// Cheap summary of what the scheduler tick can change on screen, so a
    /// quiet tick does not redraw every Bot view.
    fn tick_fingerprint(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        let mut running: Vec<_> = self.running.iter().collect();
        running.sort_by_key(|(id, _)| **id);
        for (id, run) in running {
            (
                id,
                &run.bot,
                run.started,
                run.launched,
                run.waiting_since,
                run.failure.is_some(),
            )
                .hash(&mut hasher);
        }
        for habit in &self.habits {
            (
                &habit.id,
                habit.enabled,
                habit.next_run_at,
                habit.running_since,
                habit.run_requested,
            )
                .hash(&mut hasher);
        }
        for bot in &self.roster.bots {
            (
                &bot.id,
                bot.archived,
                bot.heartbeat_minutes,
                bot.session_id,
                bot.outbox.len(),
            )
                .hash(&mut hasher);
        }
        (
            self.scheduling,
            self.inflight.len(),
            self.completion_work.len(),
            self.active_run,
            self.error.is_some(),
            self.error.as_deref(),
            self.proactivity.enabled,
        )
            .hash(&mut hasher);
        hasher.finish()
    }
    fn check_habits(&mut self, cx: &mut Context<Self>) {
        let now = now_ms();
        self.flush_proactivity_notices(cx);
        if let Some(id) = self.active.clone() {
            self.refresh_work(&id, cx);
        }
        self.refresh_cards(cx);
        let waiting_bots = self
            .running
            .values()
            .filter(|r| !self.attention_views(&r.bot, cx).is_empty())
            .map(|r| r.bot.clone())
            .collect::<HashSet<_>>();
        let timed_out: Vec<_> = self
            .running
            .iter_mut()
            .filter_map(|(&id, run)| {
                let waiting = waiting_bots.contains(&run.bot);
                if waiting {
                    let since = *run.waiting_since.get_or_insert(now);
                    (now.saturating_sub(since) > habits::APPROVAL_WAIT_MS).then_some(id)
                } else {
                    if let Some(since) = run.waiting_since.take() {
                        run.started += now.saturating_sub(since);
                    }
                    (now.saturating_sub(run.started) > habits::TIMEOUT_MS).then_some(id)
                }
            })
            .collect();
        for id in timed_out {
            if let Some(run) = self.running.get_mut(&id) {
                run.failure = Some("Habit timed out while waiting for work or an answer".into());
                run.mailbox.clear();
                run.view.update(cx, |v, cx| v.bot_stop(cx));
            }
            let children = self
                .roster
                .bots
                .iter_mut()
                .flat_map(|m| m.launches.iter_mut())
                .filter(|l| (l.origin_turn >> 32) as i64 == id && !l.completed && !l.dismissed)
                .map(|l| {
                    l.dismissed = true;
                    l.session_id
                })
                .collect::<Vec<_>>();
            if let Some(owner) = self.owner.upgrade() {
                for child in children {
                    if let Some(view) = owner.read(cx).bot_session_entity(child) {
                        view.update(cx, |v, cx| v.stop_if_busy(cx));
                    }
                }
            }
            self.habit_changed(id, cx);
        }
        self.check_completions(cx);
        // Scheduled runs are independent per Bot: several Bots may check in or
        // run habits at once, while each Bot keeps at most one active run so
        // its own heartbeat and habits never overlap.
        let slots = MAX_PARALLEL_RUNS.saturating_sub(self.running.len());
        if self.scheduling || slots == 0 {
            return;
        }
        self.scheduling = true;
        let root = self.root.clone();
        let busy: HashSet<String> = self.running.values().map(|run| run.bot.clone()).collect();
        let limited: HashSet<String> = self
            .chats
            .iter()
            .filter(|(_, view)| view.read(cx).settings.usage_limit.is_some())
            .map(|(id, _)| id.clone())
            .collect();
        let budget_blocked = self.blocked_bot_ids();
        let away: HashSet<String> = self
            .roster
            .bots
            .iter()
            .filter(|bot| !self.machine_ready(bot, cx))
            .map(|bot| bot.id.clone())
            .collect();
        let ids: Vec<String> = self
            .roster
            .bots
            .iter()
            .filter(|m| !m.archived)
            .filter(|m| !busy.contains(&m.id))
            .filter(|m| !limited.contains(&m.id))
            .filter(|m| !budget_blocked.contains(&m.id))
            .filter(|m| !away.contains(&m.id))
            .map(|m| m.id.clone())
            .collect();
        let all_ids: Vec<String> = self.roster.bots.iter().map(|m| m.id.clone()).collect();
        let bot_names: HashMap<String, String> = self
            .roster
            .bots
            .iter()
            .map(|m| (m.id.clone(), m.label()))
            .collect();
        let mut beats = self.heartbeat_candidates(&budget_blocked, cx);
        beats.retain(|beat| !away.contains(&beat.bot.id));
        let proactive = if self.proactivity.enabled
            && self.proactivity.topics.any()
            && self.proactivity.notices.is_open_at(now)
        {
            let settings = self.proactivity.clone();
            let board = self.proactivity_board.clone();
            let mut skip: HashSet<i64> = self.roster.hidden_sessions.iter().copied().collect();
            for bot in &self.roster.bots {
                skip.extend(bot.thread_sessions());
                skip.extend(bot.habit_sessions.iter().copied());
            }
            let mut candidates = Vec::new();
            for id in board.agents_due(&settings, &self.roster, now) {
                let Some(bot) = self.roster.get(&id) else {
                    continue;
                };
                let allowed = !bot.archived
                    && bot.session_id.is_some()
                    && bot.outbox.is_empty()
                    && !bot.quiet_at(now)
                    && !busy.contains(&bot.id)
                    && !limited.contains(&bot.id)
                    && !budget_blocked.contains(&bot.id)
                    && !away.contains(&bot.id)
                    && !self.running.values().any(|run| run.bot == bot.id)
                    && !self.bot_busy(&bot.id, cx)
                    && !self.inflight.keys().any(|key| split_key(key).0 == bot.id)
                    && !self
                        .chats
                        .get(&bot.id)
                        .is_some_and(|view| view.read(cx).settings.usage_limit.is_some());
                if allowed {
                    candidates.push(HeartbeatCandidate {
                        bot: bot.clone(),
                        skip: skip.clone(),
                    });
                }
                if candidates.len() >= MAX_PROACTIVE_CHECKS {
                    break;
                }
            }
            (!candidates.is_empty()).then_some((settings, board, candidates))
        } else {
            None
        };
        let store = self.store.clone();
        let work = cx.background_executor().spawn(async move {
            let mut claims: Vec<(String, Claimed)> = Vec::new();
            let eligible: HashSet<String> = ids.iter().cloned().collect();
            // The in-memory check ran earlier; confirm against storage right
            // before launching a run so a budget spent since then still blocks.
            // Use the read connection and a fresh timestamp: the claim task can
            // queue behind other work, and the writer lock may be busy saving.
            let reader = crate::runtime::read_store(&store);
            let budget_allows = |bot_id: &str| -> bool {
                let name = bot_names.get(bot_id).map(String::as_str).unwrap_or(bot_id);
                let Ok(db) = reader.lock() else {
                    return false;
                };
                let now = now_ms().min(i64::MAX as u64) as i64;
                matches!(db.usage_budget_block(Some((bot_id, name)), now), Ok(None))
            };
            for id in all_ids {
                let allowed = eligible.contains(&id) && claims.len() < slots && budget_allows(&id);
                let claimed = habits::update(&root, &id, |all| {
                    // A process restart cannot resume an old provider turn.
                    // Record the interruption instead of leaving it claimed forever.
                    for h in all.iter_mut() {
                        if let Some(start) = h.running_since {
                            h.finish(Run {
                                at: start,
                                duration_ms: now.saturating_sub(start),
                                outcome: "interrupted".into(),
                                report: None,
                                error: Some("The app closed before this run finished".into()),
                            })?;
                        }
                        if h.enabled
                            && h.next_run_at < now
                            && now - h.next_run_at > habits::GRACE_MS
                        {
                            h.next_run_at = h.schedule.next(now)?;
                        }
                    }
                    if !allowed {
                        return Ok(None);
                    }
                    if let Some(h) = all.iter_mut().find(|h| h.due(now)) {
                        h.running_since = Some(now);
                        let manual = std::mem::take(&mut h.run_requested);
                        if !manual || h.next_run_at <= now {
                            h.next_run_at = h.schedule.next(now)?;
                        }
                        return Ok(Some(h.clone()));
                    }
                    Ok(None)
                })?;
                if let Some(h) = claimed {
                    claims.push((id, Claimed::Habit(Box::new(h))));
                }
            }
            for beat in beats {
                if claims.len() >= slots {
                    break;
                }
                if claims.iter().any(|(id, _)| id == &beat.bot.id) {
                    continue;
                }
                if !budget_allows(&beat.bot.id) {
                    continue;
                }
                if let Some(text) = prepare_heartbeat(&store, &root, &beat, now, fetch_inbox)? {
                    claims.push((beat.bot.id.clone(), Claimed::Heartbeat(text)));
                }
            }
            if let Some((settings, board, candidates)) = proactive {
                for candidate in candidates {
                    if claims.len() >= slots {
                        break;
                    }
                    if claims.iter().any(|(id, _)| id == &candidate.bot.id) {
                        continue;
                    }
                    if !budget_allows(&candidate.bot.id) {
                        continue;
                    }
                    let text = prepare_proactivity(
                        &store,
                        &root,
                        &settings,
                        &board,
                        &candidate.bot,
                        &candidate.skip,
                        now,
                    )?;
                    claims.push((
                        candidate.bot.id.clone(),
                        Claimed::Proactive {
                            agent: candidate.bot.id.clone(),
                            text,
                        },
                    ));
                }
            }
            Ok::<_, String>(claims)
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                this.scheduling = false;
                match result {
                    Ok(claims) => {
                        for (id, claimed) in claims {
                            match claimed {
                                Claimed::Habit(habit) => this.start_habit(&id, *habit, cx),
                                Claimed::Heartbeat(text) => this.start_heartbeat(&id, text, cx),
                                Claimed::Proactive {
                                    agent,
                                    text: Some(text),
                                } => {
                                    this.mark_proactivity_started(&agent, now, cx);
                                    this.start_proactivity(&agent, text, cx);
                                }
                                Claimed::Proactive { agent, text: None } => {
                                    this.mark_proactivity_quiet(&agent, now, cx);
                                }
                            }
                        }
                    }
                    Err(e) => {
                        this.error = Some(e);
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }
    pub(super) fn start_habit(&mut self, id: &str, habit: Habit, cx: &mut Context<Self>) {
        let text = format!(
            "[Scheduled habit: {}]\n{}\n\nDo this scheduled work independently. Return a concise report; if nothing requires attention, reply exactly NOTHING_TO_REPORT. Any session you start belongs to this habit. Do not change the habit unless asked.",
            habit.name, habit.instructions
        );
        self.start_run(id, habit.id, habit.name, text, false, cx);
    }
    pub(super) fn start_heartbeat(&mut self, id: &str, text: String, cx: &mut Context<Self>) {
        self.start_run(
            id,
            heartbeat::RUN_ID.into(),
            "Heartbeat".into(),
            text,
            true,
            cx,
        );
    }
    pub(super) fn start_proactivity(&mut self, id: &str, text: String, cx: &mut Context<Self>) {
        self.start_run(
            id,
            product::RUN_ID.into(),
            "Proactivity".into(),
            text,
            true,
            cx,
        );
    }
    /// Habits and heartbeats run alike: a hidden side session that reports
    /// back into the Bot's chat only when it has something to say.
    fn start_run(
        &mut self,
        id: &str,
        run_id: String,
        name: String,
        text: String,
        triage: bool,
        cx: &mut Context<Self>,
    ) {
        self.active_run = Some(-1);
        let Some(bot) = self.roster.get(id).cloned() else {
            return;
        };
        self.ensure_chat(id, cx);
        // The Bot chat's own settings are the Bot's effective permissions and
        // model. When the chat is not loaded yet (for example after a restart
        // before opening the Bot), the background worker reads the persisted
        // conversation settings instead of inventing a default.
        let live = self.chats.get(id).map(|v| {
            (
                v.read(cx).summary.provider.clone(),
                v.read(cx).settings.clone(),
            )
        });
        let store = self.store.clone();
        let target = id.to_string();
        let workspace = bot::workspace(&self.root, &bot.id);
        let work = cx.background_executor().spawn(async move {
            let home = machine::open_home(&store, &bot)?;
            let db = locked(&store)?;
            let (provider, mut inherited) = match live {
                Some(live) => live,
                None => {
                    let saved = bot
                        .session_id
                        .map(|session| {
                            let provider = db
                                .bot_session(session)?
                                .map(|summary| summary.provider)
                                .unwrap_or_else(|| "codex".into());
                            let settings = db.agent_settings(session)?.unwrap_or_default();
                            Ok::<_, String>((provider, settings))
                        })
                        .transpose()?;
                    saved.unwrap_or_else(|| ("codex".into(), Settings::default()))
                }
            };
            let cwd = match &home {
                Some(home) => {
                    home.provider(Kind::parse(&provider))
                        .ok()
                        .filter(|kind| kind.id() == provider)
                        .ok_or_else(|| {
                            format!("{provider} is not installed on this Bot's machine")
                        })?;
                    home.project.key.clone()
                }
                None => {
                    std::fs::create_dir_all(&workspace)
                        .map_err(|e| format!("Cannot create Bot workspace: {e}"))?;
                    workspace.to_string_lossy().into_owned()
                }
            };
            let mut s = db.create(&provider, &cwd)?;
            s.title = format!("{} · {}", bot.label(), name);
            db.title(s.id, &s.title)?;
            drop(db);
            if triage && inherited.usage_limit.is_none() {
                // The catalog is cached for a few minutes; a miss keeps the Bot's model.
                let models = if home.is_some() {
                    native_code_core::catalog::remote_models(&cwd, &provider).ok()
                } else {
                    Kind::parse(&provider).and_then(|kind| {
                        native_code_core::catalog::models_for(kind, &inherited.account).ok()
                    })
                }
                .unwrap_or_default();
                if let Some((model, effort)) =
                    heartbeat::model(&provider, inherited.model.as_deref(), &models)
                {
                    inherited.model = Some(model);
                    inherited.effort = effort;
                    inherited.model_settings.clear();
                    inherited.fast = false;
                    inherited.service_tier = None;
                }
            }
            if home.is_some() {
                // Its conversation there opens with the settings kept here.
                inherited = machine::settings_there(inherited, true);
                locked(&store)?.configure_agent(s.id, &provider, &inherited)?;
            }
            Ok::<_, String>((s, bot, inherited))
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Err(e) => {
                        this.active_run = this.running.keys().next().copied();
                        this.error = Some(e);
                    }
                    Ok((summary, bot, mut settings)) => {
                        let session = summary.id;
                        let away = machine::is_remote(&summary.cwd);
                        let view = cx.new(|cx| Conversation::new(summary, this.store.clone(), cx));
                        let root = this.root.clone();
                        let env = this
                            .bridge
                            .as_ref()
                            .map(|b| b.environment(session))
                            .unwrap_or_default();
                        // Habits and heartbeats run under the Bot's effective
                        // permissions; scheduling never elevates a Bot on its
                        // own. Explicit FullAccess in its chat is respected.
                        settings.internal_message = true;
                        settings.bot = None;
                        settings.environment.clear();
                        view.update(cx, |v, cx| {
                            v.install_transfer(settings, None, cx);
                            v.configure_bot(bot, root, env, cx);
                        });
                        this.observations.push(
                            cx.subscribe(&view, move |this, _, _: &SessionChanged, cx| {
                                this.habit_changed(session, cx)
                            }),
                        );
                        this.running.insert(
                            session,
                            RunningHabit {
                                bot: target.clone(),
                                habit: run_id,
                                view: view.clone(),
                                started: now_ms(),
                                launched: now_ms(),
                                failure: None,
                                waiting_since: None,
                                cards: Vec::new(),
                                mailbox: Vec::new(),
                                opening: None,
                            },
                        );
                        this.active_run = Some(session);
                        this.roster.hidden_sessions.push(session);
                        if let Some(m) = this.roster.get_mut(&target) {
                            m.habit_sessions.push(session);
                        }
                        this.save(cx);
                        let message = Message {
                            sent_at: Some(native_code_core::time::now_ms()),
                            id: bot::new_id(),
                            text,
                            internal: true,
                            unattended: false,
                            error: None,
                            attachments: Vec::new(),
                            delegation: None,
                            room: None,
                            thread: None,
                            mode: native_code_core::delivery::SendMode::Queue,
                            delivery: native_code_core::delivery::DeliveryStatus::Queued,
                            telegram: None,
                        };
                        let sent = view.update(cx, |v, cx| v.bot_dispatch(&message, cx));
                        if !sent
                            && away
                            && let Some(run) = this.running.get_mut(&session)
                        {
                            run.opening = Some(message);
                        }
                    }
                }
                this.changed(cx);
            });
        })
        .detach();
    }
    pub(super) fn habit_changed(&mut self, session: i64, cx: &mut Context<Self>) {
        cx.emit(NotificationChanged);
        let Some(run) = self.running.get(&session) else {
            return;
        };
        if run.view.read(cx).busy {
            self.changed(cx);
            return;
        }
        // Its conversation on a machine opens before it takes the message.
        if let Some(message) = run.opening.clone().filter(|_| run.failure.is_none()) {
            let sent = run
                .view
                .clone()
                .update(cx, |view, cx| view.bot_dispatch(&message, cx));
            if sent && let Some(run) = self.running.get_mut(&session) {
                run.opening = None;
            }
            self.changed(cx);
            return;
        }
        if let Some(text) = self.running.get_mut(&session).and_then(|r| {
            if r.mailbox.is_empty() {
                None
            } else {
                Some(r.mailbox.remove(0))
            }
        }) {
            let view = self.running[&session].view.clone();
            let message = Message {
                id: bot::new_id(),
                text,
                sent_at: Some(native_code_core::time::now_ms()),
                internal: true,
                unattended: false,
                error: None,
                attachments: Vec::new(),
                delegation: None,
                room: None,
                thread: None,
                mode: native_code_core::delivery::SendMode::Queue,
                delivery: native_code_core::delivery::DeliveryStatus::Queued,
                telegram: None,
            };
            view.update(cx, |v, cx| v.bot_dispatch(&message, cx));
            return;
        }
        if self
            .roster
            .bots
            .iter()
            .flat_map(|m| m.launches.iter())
            .any(|l| {
                (l.origin_turn >> 32) as i64 == session
                    && l.notify_on_complete
                    && !l.completed
                    && !l.dismissed
            })
        {
            self.changed(cx);
            return;
        }
        let run = self.running.remove(&session).unwrap();
        self.active_run = self.running.keys().next().copied();
        let completion = {
            let view = run.view.read(cx);
            NotificationFinished {
                summary: view.summary.clone(),
                body: view.notification_reply_body(cx),
                habit: true,
                was_cancelled: view.notification_was_cancelled(),
            }
        };
        cx.emit(completion);
        let (mut ok, mut text) = run.view.read(cx).external_outcome(cx);
        if let Some(error) = run.failure {
            ok = false;
            text = error;
        }
        let prose =
            ok.then(|| native_code_core::response::final_prose(run.view.read(cx).bot_rows(cx)));
        let report = prose.clone().and_then(|text| habits::report(&text));
        let root = self.root.clone();
        let id = run.bot.clone();
        let habit = run.habit.clone();
        let at = run.launched;
        let duration = now_ms().saturating_sub(at);
        let error = (!ok).then_some(text);
        let stored = report.clone();
        let result = Run {
            at,
            duration_ms: duration,
            outcome: if ok {
                if report.is_some() { "posted" } else { "quiet" }
            } else {
                "failed"
            }
            .into(),
            report: stored,
            error,
        };
        let beat = habit == heartbeat::RUN_ID;
        let proactive = habit == product::RUN_ID;
        if proactive {
            // A proactivity check records its outcome on the follow-up board;
            // it never writes a habit's run history.
        } else if beat {
            let remembered = report.clone();
            let quiet = ok && report.is_none();
            self.file_work(
                id.clone(),
                move || {
                    heartbeat::update(&root, &id, |state| {
                        if let Some(report) = &remembered {
                            state.remember(report);
                            state.quiet_streak = 0;
                        } else if quiet {
                            state.quiet_streak = state.quiet_streak.saturating_add(1);
                        }
                    })
                },
                cx,
            );
            if ok && report.is_none() && run.cards.is_empty() {
                self.discard_quiet_heartbeat(&run.bot, session, cx);
            }
        } else {
            self.file_work(
                id.clone(),
                move || {
                    habits::update(&root, &id, |all| {
                        if let Some(h) = all.iter_mut().find(|h| h.id == habit) {
                            h.finish(result.clone())?;
                        }
                        Ok(())
                    })
                },
                cx,
            );
        }
        if proactive {
            let raws = if ok {
                product::parse_output(prose.as_deref().unwrap_or_default())
            } else {
                Vec::new()
            };
            self.finish_proactivity_run(&run.bot, raws, cx);
            self.discard_quiet_heartbeat(&run.bot, session, cx);
            self.changed(cx);
            return;
        }
        // Cards from a run that said nothing still reach the chat, with a line
        // from the Bot when it may speak unprompted.
        let report = report.map(|report| {
            if beat {
                report
            } else {
                format!("**Habit report**\n\n{report}")
            }
        });
        if report.is_some() || (ok && !run.cards.is_empty()) {
            if let Some(m) = self.roster.get_mut(&run.bot) {
                let note = report.or_else(|| {
                    m.speaks_unprompted(now_ms()).then(|| {
                        if beat {
                            "I checked in and left this for you.".to_owned()
                        } else {
                            "A scheduled habit left this for you.".to_owned()
                        }
                    })
                });
                m.pending_reports.extend(note);
                for card in &run.cards {
                    m.pending_reports.push(format!("bot-card:{card}"));
                }
            }
            self.ensure_chat(&run.bot, cx);
            self.save(cx);
            self.dispatch(&run.bot, cx);
        }
        self.changed(cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn heartbeat_seeds_waits_for_quiet_then_raises_a_left_session_once() {
        let dir = std::env::temp_dir().join(format!("bot-heartbeat-{}", bot::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let project = dir.to_string_lossy().to_string();
        let store: Database = std::sync::Arc::new(std::sync::Mutex::new(
            native_code_core::store::Store::open(&dir.join("native.sqlite")).unwrap(),
        ));
        let root = dir.join("bots");
        let (chat, left) = {
            let mut db = locked(&store).unwrap();
            let chat = db.create("codex", &project).unwrap();
            let left = db.create("codex", &project).unwrap();
            db.title(left.id, "Hermes effort").unwrap();
            let mut t = native_code_core::transcript::Transcript::default();
            t.begin("user");
            t.append("lets do option B");
            t.begin("assistant");
            t.append("Plan ready. Want me to start?");
            db.write_rows(left.id, 0, &t.rows).unwrap();
            (chat.id, left.id)
        };
        let beat = HeartbeatCandidate {
            bot: Bot {
                session_id: Some(chat),
                projects: vec![project.clone()],
                ..Default::default()
            },
            skip: HashSet::from([chat]),
        };
        let no_inbox: fn(&Database, &Bot) -> Vec<native_code_core::inbox::Item> = |_, _| Vec::new();
        let t = now_ms();
        let min = 60_000;
        let prepare = |at| prepare_heartbeat(&store, &root, &beat, at, no_inbox).unwrap();
        assert_eq!(prepare(t), None, "the first sight only seeds the cursor");
        assert_eq!(prepare(t + 10 * min), None, "not quiet for long enough");
        let text =
            prepare(t + 2 * heartbeat::IDLE_MS).expect("a left session is worth a heartbeat");
        assert!(text.contains(&format!("\"Hermes effort\" (sessionId {left})")));
        assert!(text.contains("lets do option B"));
        assert!(text.contains("Want me to start?"));
        assert_eq!(
            prepare(t + 2 * heartbeat::IDLE_MS + 31 * min),
            None,
            "nothing new and no standing instructions costs no model call"
        );
        assert_eq!(
            heartbeat::load(&root, &beat.bot.id).unwrap().last_run_at,
            t + 2 * heartbeat::IDLE_MS + 31 * min
        );
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn habits_list_groups_today_with_running_first_and_paused_last() {
        let at = |day, hour| {
            chrono::Local
                .with_ymd_and_hms(2026, 10, day, hour, 0, 0)
                .single()
                .unwrap()
                .timestamp_millis() as u64
        };
        let now = at(12, 12);
        let make = |name: &str, next_run_at| {
            let mut h = Habit::new(
                name.into(),
                "Check updates".into(),
                Schedule::default(),
                now,
            )
            .unwrap();
            h.id = name.into();
            h.next_run_at = next_run_at;
            h
        };
        let mut morning = make("Morning", at(13, 9));
        morning.last_run_at = Some(at(12, 8));
        let mut paused = make("Paused", at(13, 7));
        paused.enabled = false;
        let mut starting = make("Starting", at(13, 9));
        starting.run_requested = true;
        let habits = [
            make("Weekly", at(16, 9)),
            make("Evening", at(12, 18)),
            morning,
            paused,
            starting,
            make("Running", at(13, 9)),
        ];
        assert_eq!(
            grouped_habits(&habits, now, |h| (h.id == "Running").then_some(at(12, 11))),
            [vec![5, 4, 1], vec![2], vec![0, 3]]
        );
    }

    #[test]
    fn a_habit_that_ran_and_is_due_again_today_is_only_upcoming() {
        let now = chrono::Local
            .with_ymd_and_hms(2026, 10, 12, 12, 0, 0)
            .single()
            .unwrap()
            .timestamp_millis() as u64;
        let mut h = Habit::new(
            "Hourly".into(),
            "Check builds".into(),
            Schedule {
                schedule_kind: "hourly".into(),
                ..Default::default()
            },
            now,
        )
        .unwrap();
        h.last_run_at = Some(now - 60_000);
        assert_eq!(
            grouped_habits(&[h], now, |_| None),
            [vec![0], vec![], vec![]]
        );
        assert_eq!(duration(72_000), "1m 12s");
        assert_eq!(duration(60_000), "1m");
    }
}
