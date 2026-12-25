//! The Bot profile: one popover with identity, role, projects, model and
//! harness, memory, recent activity and actions. It opens from the Bot's
//! card menu or the chat topbar, over the Bot's own conversation. Basic
//! editing (name, role, project removal) happens here; advanced
//! configuration stays in the Bot's settings, which the profile links to.

use super::*;
use crate::popover::Side;
use gpui::{ClipboardItem, FontWeight};

/// Applied to the roster as the profile's fields change.
pub(super) struct ProfileChanged {
    pub(super) mono: Mono,
}

/// The profile's live name and role editor. It writes through to the roster
/// on every change, the way the options menu's LookEditor does.
pub(super) struct ProfileEditor {
    mono: Mono,
    pub(super) name: Entity<Input>,
    pub(super) role: Entity<Input>,
    _events: Vec<Subscription>,
}

impl EventEmitter<ProfileChanged> for ProfileEditor {}

impl ProfileEditor {
    fn new(mono: Mono, cx: &mut Context<Self>) -> Self {
        let name = cx.new(|cx| {
            let mut field = Input::field("Bot name", mono.label(), content(0.45), cx);
            field.set_text(mono.name.clone(), cx);
            field
        });
        let role = cx.new(|cx| {
            let mut field = Input::field("Bot role", "What this Bot does", content(0.4), cx);
            field.set_text(mono.role.clone(), cx);
            field
        });
        let events = vec![
            cx.subscribe(&name, |this, input, _: &input::Changed, cx| {
                this.mono.name = input.read(cx).content.chars().take(40).collect();
                cx.emit(ProfileChanged {
                    mono: this.mono.clone(),
                });
            }),
            cx.subscribe(&role, |this, input, _: &input::Changed, cx| {
                this.mono.role = input
                    .read(cx)
                    .content
                    .chars()
                    .take(mono::MAX_ROLE_CHARS)
                    .collect();
                cx.emit(ProfileChanged {
                    mono: this.mono.clone(),
                });
            }),
        ];
        Self {
            mono,
            name,
            role,
            _events: events,
        }
    }

    fn focus_handle(&self, cx: &App) -> gpui::FocusHandle {
        self.name.read(cx).focus_handle(cx)
    }
}

impl Render for ProfileEditor {
    fn render(&mut self, _: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let field = |label: &'static str, input: &Entity<Input>, id: &'static str| {
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(
                    div()
                        .text_size(px(10.))
                        .text_color(content(0.4))
                        .child(label),
                )
                .child(
                    div()
                        .debug_selector(move || id.to_string())
                        .px_2p5()
                        .py_1p5()
                        .rounded_lg()
                        .border_1()
                        .border_color(content(0.1))
                        .bg(content(0.05))
                        .text_size(px(13.))
                        .child(input.clone()),
                )
        };
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(field("Name", &self.name, "mono-profile-name"))
            .child(field("Role", &self.role, "mono-profile-role"))
    }
}

fn section_label(text: &'static str) -> AnyElement {
    div()
        .text_size(px(10.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(content(0.4))
        .child(text)
        .into_any_element()
}

fn divider() -> AnyElement {
    div()
        .h(px(1.))
        .w_full()
        .bg(content(0.07))
        .into_any_element()
}

impl Monos {
    /// Opens the Bot's profile over its conversation. Opening a Bot always
    /// lands in its chat first, so the profile never floats over another
    /// Bot's conversation.
    pub(super) fn open_profile(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(mono) = self.roster.get(id).cloned() else {
            return;
        };
        self.refresh_skill_library();
        if self.active.as_deref() != Some(id) {
            self.open(id, window, cx);
        }
        self.menu = None;
        self.picker = None;
        let editor = cx.new(|cx| ProfileEditor::new(mono, cx));
        let focus = editor.read(cx).focus_handle(cx);
        let changed = cx.subscribe(&editor, |this, _, event: &ProfileChanged, cx| {
            if let Some(mono) = this.roster.get_mut(&event.mono.id) {
                mono.name = event.mono.name.clone();
                mono.role = event.mono.role.clone();
            }
            this.configure_chat(&event.mono.id, cx);
            this.save(cx);
        });
        self.profile_anchor = self
            .rail_bounds
            .get(id)
            .cloned()
            .map(Anchor::Slot)
            .unwrap_or_else(|| Anchor::Slot(self.settings_anchor.clone()));
        self.profile_restore = window.focused(cx);
        self.profile = Some((id.into(), editor, vec![changed]));
        self.refresh_budgets(cx);
        window.focus(&focus, cx);
        cx.notify();
    }

    /// Closes the Bot profile and returns focus to the control that opened it
    /// (or the Bot's composer when that control is gone).
    pub(super) fn close_profile(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.profile.take().is_some() {
            if let Some(restore) = self.profile_restore.take() {
                window.focus(&restore, cx);
            } else if let Some(chat) = self.chat() {
                window.focus(&chat.read(cx).input.focus_handle(cx), cx);
            }
            cx.notify();
        } else {
            self.profile_restore = None;
        }
    }

    /// The profile popover, anchored like the options menu. A press outside
    /// it closes the profile.
    pub(super) fn profile_surface(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (id, editor, _) = self.profile.as_ref()?;
        let mono = self.roster.get(id)?.clone();
        let panel = self.profile_panel(&mono, editor, cx);
        let weak = cx.entity().downgrade();
        Some(
            popover("mono-profile", self.profile_anchor.clone())
                .width(380.)
                .max_height(620.)
                .side(Side::Right)
                .priority(90)
                .gap(0.)
                .on_dismiss(move |window, cx| {
                    let _ = weak.update(cx, |monos, cx| monos.close_profile(window, cx));
                })
                .child(panel)
                .into_any_element(),
        )
    }

    /// The profile's content: identity, live name/role editing, projects,
    /// model and harness, memory, recent activity and actions.
    fn profile_panel(
        &self,
        mono: &Mono,
        editor: &Entity<ProfileEditor>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = mono.id.clone();
        let chat = self.selected_chat(&id);
        let state = chat
            .as_ref()
            .map(|chat| chat.read(cx).bot_state())
            .unwrap_or("idle");
        let updated_at = chat
            .as_ref()
            .map(|chat| chat.read(cx).summary.updated_at)
            .unwrap_or(0);
        let active = self.active.as_deref() == Some(&id);
        // Workspace-linked controls (settings sections, overview) only make
        // sense for the Bot whose conversation is open.
        let linked = active && !mono.archived;
        let archived = mono.archived;

        let header = div()
            .flex()
            .items_center()
            .gap(px(14.))
            .child(
                div()
                    .size(px(64.))
                    .relative()
                    .flex_shrink_0()
                    .child(super::avatar::avatar(
                        &mono.mascot,
                        mono.color,
                        state,
                        64.,
                        false,
                    ))
                    .when(
                        matches!(state, "thinking" | "working" | "waiting" | "blocked"),
                        |d| {
                            d.child(
                                div()
                                    .absolute()
                                    .right(px(0.))
                                    .bottom(px(0.))
                                    .size(px(14.))
                                    .rounded_full()
                                    .border_2()
                                    .border_color(shell_fill())
                                    .bg(super::floating::status_fill(state, mono.color)),
                            )
                        },
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .debug_selector({
                                let id = id.clone();
                                move || format!("mono-profile-title-{id}")
                            })
                            .truncate()
                            .text_size(px(16.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(content(0.95))
                            .child(mono.label()),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .line_height(px(17.))
                            .text_color(content(0.5))
                            .child(if mono.role.trim().is_empty() {
                                "No role yet".into()
                            } else {
                                mono.role.clone()
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .text_size(px(11.))
                            .text_color(content(0.45))
                            .child(crate::shell::bot_word(state).to_string())
                            .when(archived, |d| d.child(div().child("· Archived")))
                            .when(updated_at > 0, |d| {
                                d.child(div().child(format!(
                                    "· {}",
                                    crate::artifacts::relative_time(updated_at)
                                )))
                            }),
                    ),
            );

        let edit = div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(section_label("Identity"))
            .child(editor.clone());

        let projects = div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(section_label("Projects"))
            .when(mono.projects.is_empty(), |d| {
                d.child(
                    div()
                        .text_size(px(12.))
                        .text_color(content(0.45))
                        .child("No projects assigned yet."),
                )
            })
            .children(mono.projects.iter().enumerate().map(|(ix, project)| {
                let remove = project.clone();
                let target = id.clone();
                let name = std::path::Path::new(project)
                    .file_name()
                    .map(|name| name.to_string_lossy().to_string())
                    .unwrap_or_else(|| project.clone());
                div()
                    .id(("mono-profile-project", ix))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(12.5))
                            .text_color(content(0.8))
                            .child(name),
                    )
                    .when(linked, |d| {
                        d.child(
                            icon_button("mono-profile-remove-project", "Remove project", "close")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some(m) = this.roster.get_mut(&target) {
                                        m.projects.retain(|p| p != &remove);
                                    }
                                    this.configure_chat(&target, cx);
                                    this.save(cx);
                                    cx.notify();
                                })),
                        )
                    })
                    .into_any_element()
            }))
            .when(linked, |d| {
                let target = id.clone();
                d.child(
                    crate::settings::widgets::secondary_button(
                        "mono-profile-manage-projects",
                        "Manage projects…",
                        false,
                        false,
                    )
                    .aria_label("Manage projects")
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.profile = None;
                        this.settings = Some(SettingsSection::General);
                        window.focus(&this.settings_focus, cx);
                        this.reload_files(&target, cx);
                        cx.notify();
                    })),
                )
            });

        let workspace_path = mono.workspace(&self.root);
        let workspace_label = workspace_path.to_string_lossy().into_owned();
        let workspace_root = self.root.clone();
        let workspace_id = id.clone();
        let workspace = div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(section_label("Workspace"))
            .child(
                div()
                    .debug_selector(|| "mono-profile-workspace".into())
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .rounded_lg()
                    .border_1()
                    .border_color(content(0.08))
                    .bg(content(0.03))
                    .px_2()
                    .py_1p5()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(11.5))
                            .text_color(content(0.7))
                            .child(workspace_label.clone()),
                    )
                    .child(
                        icon_button("mono-profile-copy-workspace", "Copy workspace path", "copy")
                            .on_click({
                                let workspace_label = workspace_label.clone();
                                cx.listener(move |_, _, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        workspace_label.clone(),
                                    ));
                                })
                            }),
                    )
                    .child(
                        icon_button(
                            "mono-profile-open-workspace",
                            "Open workspace folder",
                            "folder-open",
                        )
                        .on_click({
                            let root = workspace_root.clone();
                            let id = workspace_id.clone();
                            cx.listener(move |_, _, _, _| {
                                if let Ok(dir) =
                                    native_code_core::mono::ensure_workspace(&root, &id)
                                {
                                    let _ = native_code_core::files::reveal_path(&dir);
                                }
                            })
                        }),
                    ),
            )
            .child(
                div()
                    .text_size(px(11.))
                    .line_height(px(16.))
                    .text_color(content(0.4))
                    .child(
                        "Its own working folder, always available even without assigned projects.",
                    ),
            );

        let model = chat
            .as_ref()
            .map(|chat| chat.read(cx).mono_model_label().to_string())
            .filter(|label| !label.is_empty())
            .or_else(|| {
                mono.subsessions
                    .as_ref()
                    .and_then(|subsessions| subsessions.model.clone())
            })
            .unwrap_or_else(|| "Default".into());
        let harness = chat
            .as_ref()
            .map(|chat| chat.read(cx).summary.provider.clone())
            .or_else(|| {
                mono.subsessions
                    .as_ref()
                    .and_then(|subsessions| subsessions.harness.clone())
            })
            .unwrap_or_else(|| "Default".into());
        let row = |label: &'static str, value: String| {
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(content(0.45))
                        .child(label),
                )
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(px(12.))
                        .text_color(content(0.8))
                        .child(value),
                )
                .into_any_element()
        };
        let fallback = mono
            .fallback
            .as_ref()
            .map(|target| {
                let kind = Kind::parse(&target.harness).unwrap_or(Kind::Codex);
                let name = crate::pickers::cached_model_name(kind, Some(&target.model));
                format!(
                    "{} · {name}{}",
                    kind.label(),
                    target
                        .effort
                        .as_deref()
                        .map(|effort| format!(" · {}", crate::conversation::effort_name(effort)))
                        .unwrap_or_default()
                )
            })
            .unwrap_or_else(|| "Off".into());
        let details = div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(section_label("Details"))
            .child(row("Model", model))
            .child(row("Harness", harness))
            .child(row("Fallback on quota limit", fallback))
            .child(row(
                "Sub-agents",
                format!("up to {} at once", mono.max_active_sessions),
            ));

        // The active Bot's loaded memory, newest facts first.
        let facts: Vec<String> = if active {
            self.files
                .as_ref()
                .filter(|files| files.id == id)
                .map(|files| {
                    files
                        .memory
                        .lines()
                        .filter(|line| !line.trim().is_empty() && !line.trim().starts_with('#'))
                        .rev()
                        .take(3)
                        .map(native_code_core::mono::memory::fact)
                        .collect()
                })
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        let memory = div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(section_label("Memory"))
            .children(facts.iter().map(|fact| {
                div()
                    .truncate()
                    .text_size(px(12.))
                    .line_height(px(18.))
                    .text_color(content(0.7))
                    .child(fact.clone())
                    .into_any_element()
            }))
            .when(facts.is_empty(), |d| {
                d.child(
                    div()
                        .text_size(px(12.))
                        .text_color(content(0.45))
                        .child("No facts yet."),
                )
            });

        // Recent activity: the Bot's latest documents and launched sessions.
        let busy: HashSet<i64> = self
            .owner
            .upgrade()
            .map(|shell| {
                shell
                    .read(cx)
                    .mono_session_views(cx)
                    .iter()
                    .filter(|view| view.busy)
                    .map(|view| view.id)
                    .collect()
            })
            .unwrap_or_default();
        let mut documents: Vec<&native_code_core::mono::Document> = mono.documents.iter().collect();
        documents.sort_by_key(|document| std::cmp::Reverse(document.updated_at));
        let activity = div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(section_label("Recent activity"))
            .children(documents.iter().take(3).map(|document| {
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(12.))
                            .text_color(content(0.8))
                            .child(document.title.clone()),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(11.))
                            .text_color(content(0.4))
                            .child(crate::artifacts::relative_time(document.updated_at)),
                    )
                    .into_any_element()
            }))
            .children(mono.launches.iter().rev().take(3).map(|launch| {
                let state = if busy.contains(&launch.session_id) {
                    "Working"
                } else if launch.completed {
                    "Done"
                } else {
                    "Stopped"
                };
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(12.))
                            .text_color(content(0.8))
                            .child(launch.title.clone()),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(11.))
                            .text_color(content(0.4))
                            .child(state),
                    )
                    .into_any_element()
            }))
            .when(mono.documents.is_empty() && mono.launches.is_empty(), |d| {
                d.child(
                    div()
                        .text_size(px(12.))
                        .text_color(content(0.45))
                        .child("No activity yet."),
                )
            })
            .when(linked, |d| {
                d.child(
                    crate::settings::widgets::secondary_button(
                        "mono-profile-overview",
                        "Open overview",
                        false,
                        false,
                    )
                    .aria_label("Overview")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.profile = None;
                        this.show_overview(cx);
                        cx.notify();
                    })),
                )
            });

        let actions = div()
            .flex()
            .flex_wrap()
            .gap(px(8.))
            .child(
                crate::settings::widgets::secondary_button(
                    "mono-profile-new-conversation",
                    "New conversation",
                    false,
                    false,
                )
                .on_click({
                    let target = id.clone();
                    cx.listener(move |this, _, window, cx| {
                        this.profile = None;
                        this.reset_conversation(&target, window, cx);
                    })
                }),
            )
            .when(linked, |d| {
                d.child(
                    crate::settings::widgets::secondary_button(
                        "mono-profile-settings",
                        "Settings",
                        false,
                        false,
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.profile = None;
                        this.open_current_settings(window, cx);
                    })),
                )
            })
            .child(
                crate::settings::widgets::secondary_button(
                    "mono-profile-export-template",
                    "Export template…",
                    false,
                    false,
                )
                .aria_label("Export template")
                .on_click({
                    let target = id.clone();
                    cx.listener(move |this, _, _, cx| {
                        this.profile = None;
                        this.export_template_dialog(Some(target.clone()), cx);
                    })
                }),
            )
            .child(
                crate::settings::widgets::secondary_button(
                    "mono-profile-import-template",
                    "Import template…",
                    false,
                    false,
                )
                .aria_label("Import template")
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.profile = None;
                    this.choose_template_import(cx);
                })),
            )
            .child(
                crate::settings::widgets::secondary_button(
                    "mono-profile-archive",
                    if archived {
                        "Restore bot"
                    } else {
                        "Archive bot"
                    },
                    false,
                    false,
                )
                .on_click({
                    let target = id.clone();
                    cx.listener(move |this, _, _, cx| {
                        this.profile = None;
                        this.archive_mono(&target, !archived, cx);
                    })
                }),
            )
            .child(
                crate::settings::widgets::secondary_button(
                    "mono-profile-delete",
                    "Delete bot…",
                    true,
                    false,
                )
                .aria_label("Delete bot")
                .on_click({
                    let target = id.clone();
                    cx.listener(move |this, _, window, cx| {
                        this.profile = None;
                        this.delete_mono(&target, window, cx);
                    })
                }),
            );

        div()
            .id("mono-profile-scroll")
            .debug_selector(|| "mono-profile".into())
            .role(Role::Dialog)
            .aria_label("Bot profile")
            .w_full()
            .max_h(px(580.))
            .overflow_y_scroll()
            .p(px(16.))
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(header)
            .child(divider())
            .child(self.profile_budget(mono, cx))
            .child(divider())
            .child(self.profile_workplace(mono, cx))
            .child(divider())
            .child(self.profile_chats(mono, cx))
            .child(divider())
            .child(edit)
            .child(divider())
            .child(projects)
            .child(divider())
            .child(workspace)
            .child(divider())
            .child(details)
            .child(divider())
            .child(memory)
            .child(divider())
            .child(activity)
            .child(divider())
            .child(self.profile_webhooks(mono))
            .child(divider())
            .child(self.profile_skills(mono, cx))
            .child(divider())
            .child(actions)
            .into_any_element()
    }

    /// The incoming webhooks that wake this Bot, read from the shared
    /// registry when it is available. Names and state only; the secret and
    /// URL are managed in Settings → Webhooks.
    fn profile_webhooks(&self, mono: &Mono) -> AnyElement {
        let webhooks: Vec<native_code_core::webhooks::Webhook> =
            native_code_core::webhooks::global()
                .and_then(|service| service.list().ok())
                .unwrap_or_default()
                .into_iter()
                .filter(|webhook| {
                    webhook.destination == native_code_core::webhooks::Destination::Bot
                        && webhook.target == mono.id
                })
                .collect();
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(section_label("Webhooks"))
            .children(webhooks.iter().take(5).map(|webhook| {
                let state = if webhook.enabled { "Active" } else { "Paused" };
                div()
                    .debug_selector({
                        let id = webhook.id.clone();
                        move || format!("mono-profile-webhook-{id}")
                    })
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .min_w_0()
                            .child(icon("zap", 13.).text_color(content(0.55)))
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(12.))
                                    .text_color(content(0.8))
                                    .child(webhook.name.clone()),
                            ),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(11.))
                            .text_color(content(0.4))
                            .child(state),
                    )
                    .into_any_element()
            }))
            .when(webhooks.is_empty(), |d| {
                d.child(
                    div()
                        .text_size(px(12.))
                        .text_color(content(0.45))
                        .child("No webhooks wake this Bot yet."),
                )
            })
            .child(
                div()
                    .text_size(px(11.))
                    .text_color(content(0.38))
                    .child("Manage URLs, secrets and deliveries in Settings → Webhooks."),
            )
            .into_any_element()
    }
}
