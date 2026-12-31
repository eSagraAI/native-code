use super::*;
use crate::provider_runtimes::RuntimePhase;
use gpui::{
    Bounds, Context, Render, TestAppContext, VisualTestContext, Window, WindowBounds, WindowHandle,
    WindowOptions, div, point, prelude::*, px, size,
};
use native_code_core::provider::Kind;

struct ButtonFixture;

impl Render for ButtonFixture {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(widgets::secondary_button(
                "fixture-refresh",
                "Refresh",
                false,
                false,
            ))
            .child(widgets::primary_button("fixture-add", "Add server", false))
            .child(widgets::secondary_button_with_leading(
                "fixture-browse",
                "Browse",
                crate::theme::icon("plus", 12.),
                false,
                false,
            ))
            .child(widgets::secondary_icon_button(
                "fixture-more",
                "More actions",
                "more-horizontal",
                14.,
                false,
                false,
            ))
    }
}

#[gpui::test]
fn buttons_paint_their_visible_label_in_the_rendered_tree(cx: &mut TestAppContext) {
    let (_view, visual) = cx.add_window_view(|_, _| ButtonFixture);
    visual.run_until_parked();
    for selector in [
        "settings-button-label-Refresh",
        "settings-button-label-Add server",
        "settings-button-label-Browse",
    ] {
        let bounds = visual
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} should be painted inside its button"));
        assert!(bounds.size.width > px(0.));
        assert!(bounds.size.height > px(0.));
    }
    assert!(
        visual
            .debug_bounds("settings-button-label-More actions")
            .is_none(),
        "icon-only buttons keep their label as accessible name only"
    );
}

fn window(section: Section, cx: &mut TestAppContext) -> WindowHandle<SettingsView> {
    window_sized(section, 1200., 800., cx)
}

fn tall_window(section: Section, cx: &mut TestAppContext) -> WindowHandle<SettingsView> {
    window_sized(section, 1200., 3600., cx)
}

fn window_sized(
    section: Section,
    width: f32,
    height: f32,
    cx: &mut TestAppContext,
) -> WindowHandle<SettingsView> {
    let window = cx.update(|cx| {
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    point(px(0.), px(0.)),
                    size(px(width), px(height)),
                ))),
                ..Default::default()
            },
            |_, cx| {
                cx.new(|cx| {
                    let mut view = SettingsView::new(
                        section,
                        Preferences::default(),
                        SettingsContext::default(),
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

fn click_selector(visual: &mut VisualTestContext, selector: &'static str) {
    let bounds = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} should be rendered"));
    visual.simulate_click(bounds.center(), Default::default());
    visual.run_until_parked();
}

/// Closes whatever is open over the page, the way Escape does.
fn dismiss(window: gpui::WindowHandle<SettingsView>, visual: &mut VisualTestContext) {
    window
        .update(visual, |view, window, cx| {
            assert!(view.dismiss_transient(window, cx));
        })
        .unwrap();
    visual.run_until_parked();
}

#[gpui::test]
fn workspace_style_is_only_offered_under_the_new_layout(cx: &mut TestAppContext) {
    let window = window(Section::Appearance, cx);
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    for classic in [false, true, false] {
        window
            .update(visual, |view, _, cx| {
                view.ctx.classic = classic;
                view.ctx.new_layout_boxy = true;
                cx.notify();
            })
            .unwrap();
        visual.run_until_parked();
        assert_eq!(
            visual
                .debug_bounds("settings-new-layout-style-boxy")
                .is_some(),
            !classic
        );
        assert_eq!(
            visual
                .debug_bounds("settings-new-layout-style-rounded")
                .is_some(),
            !classic
        );
        assert!(
            visual
                .debug_bounds("settings-collapsed-project-rail-hidden")
                .is_none()
        );
    }
}

#[gpui::test]
fn webhooks_page_lists_registry_masks_secrets_and_creates_from_the_dialog(cx: &mut TestAppContext) {
    let dir = std::env::temp_dir().join(format!(
        "nc-webhooks-ui-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let secrets = std::sync::Arc::new(native_code_core::webhooks::MemorySecrets::new());
    let service = std::sync::Arc::new(
        native_code_core::webhooks::WebhookService::open(&dir.join("webhooks.db"), secrets)
            .unwrap(),
    );
    service
        .create(
            &native_code_core::webhooks::WebhookInput {
                id: String::new(),
                name: "GitHub deploys".into(),
                description: "CI events".into(),
                enabled: true,
                destination: native_code_core::webhooks::Destination::Bot,
                target: "bot-1".into(),
                template: String::new(),
            },
            1_000,
        )
        .unwrap();
    let context = SettingsContext {
        webhooks: Some(service.clone()),
        ..Default::default()
    };
    let window = cx.update(|cx| {
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    point(px(0.), px(0.)),
                    size(px(1200.), px(900.)),
                ))),
                ..Default::default()
            },
            |_, cx| {
                cx.new(|cx| {
                    SettingsView::new(Section::Webhooks, Preferences::default(), context, cx)
                })
            },
        )
        .unwrap()
    });
    cx.refresh().unwrap();
    cx.run_until_parked();
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    assert!(visual.debug_bounds("settings-page-header").is_some());
    assert!(
        visual
            .debug_bounds("settings-group-webhooks-receiver")
            .is_some()
    );
    assert!(
        visual
            .debug_bounds("settings-group-webhooks-list")
            .is_some()
    );
    assert!(visual.debug_bounds("settings-webhook-port").is_some());
    assert!(visual.debug_bounds("settings-toggle-webhook-lan").is_some());
    assert!(visual.debug_bounds("webhooks-new").is_some());
    for selector in [
        "webhook-card",
        "webhook-url",
        "webhook-toggle",
        "webhook-actions",
    ] {
        assert!(
            visual.debug_bounds(selector).is_some(),
            "{selector} should be rendered"
        );
    }
    // The registry view never leaks the secret value, only a mask.
    let views = serde_json::to_string(&service.views().unwrap()).unwrap();
    assert!(!views.contains("whsec_"));
    assert!(views.contains("••••"));
    // The page and dialog are keyboard-focusable surfaces.
    window
        .update(visual, |view, _, cx| {
            assert!(view.webhooks.loaded);
            assert!(view.webhooks.editor.is_none());
            cx.notify();
        })
        .unwrap();

    // Create a new webhook from the dialog.
    click_selector(visual, "webhooks-new");
    assert!(visual.debug_bounds("webhook-editor-overlay").is_some());
    assert!(visual.debug_bounds("webhook-editor-dialog").is_some());
    assert!(visual.debug_bounds("settings-webhook-name").is_some());
    assert!(visual.debug_bounds("settings-webhook-target").is_some());
    assert!(visual.debug_bounds("settings-webhook-template").is_some());
    window
        .update(visual, |view, _, cx| {
            for (key, text) in [
                ("webhook-name", "Deploy hook"),
                ("webhook-target", "deploy"),
                ("webhook-template", "Ref {{ref}}"),
            ] {
                if let Some(input) = view.fields.get(key) {
                    input.update(cx, |input, cx| input.set_text(text.to_string(), cx));
                }
            }
            cx.notify();
        })
        .unwrap();
    visual.run_until_parked();
    // Switch destination to an automation event with the segmented control.
    click_selector(visual, "settings-webhook-destination-automation");
    window
        .update(visual, |view, _, cx| {
            assert_eq!(
                view.webhooks.editor.as_ref().unwrap().destination,
                native_code_core::webhooks::Destination::Automation
            );
            if let Some(input) = view.fields.get("webhook-target") {
                input.update(cx, |input, cx| input.set_text("deploy".into(), cx));
            }
            cx.notify();
        })
        .unwrap();
    visual.run_until_parked();
    click_selector(visual, "webhook-edit-save");
    visual.run_until_parked();
    let saved = service.list().unwrap();
    let created = saved
        .iter()
        .find(|item| item.name == "Deploy hook")
        .expect("the dialog saved the new webhook");
    assert_eq!(
        created.destination,
        native_code_core::webhooks::Destination::Automation
    );
    assert_eq!(created.target, "deploy");
    assert_eq!(created.template, "Ref {{ref}}");
    assert!(visual.debug_bounds("webhook-editor-dialog").is_none());
    assert!(visual.debug_bounds("webhook-card").is_some());

    // Escape closes the editor without saving.
    click_selector(visual, "webhooks-new");
    assert!(visual.debug_bounds("webhook-editor-dialog").is_some());
    window
        .update(visual, |view, window, cx| {
            assert!(view.dismiss_transient(window, cx));
        })
        .unwrap();
    visual.run_until_parked();
    assert!(visual.debug_bounds("webhook-editor-dialog").is_none());
    // The registry still holds exactly the two webhooks.
    assert_eq!(service.list().unwrap().len(), 2);
    let _ = std::fs::remove_dir_all(&dir);
}

fn telegram_mock_base() -> (
    String,
    std::sync::Arc<std::sync::atomic::AtomicBool>,
    std::thread::JoinHandle<()>,
) {
    use std::io::{Read, Write};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let addr = listener.local_addr().unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let loop_stop = stop.clone();
    let handle = std::thread::spawn(move || {
        while !loop_stop.load(Ordering::SeqCst) {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(2)));
                    let mut buf = [0u8; 4096];
                    let n = stream.read(&mut buf).unwrap_or(0);
                    let request = String::from_utf8_lossy(&buf[..n]);
                    let method = request
                        .lines()
                        .next()
                        .and_then(|line| line.split_whitespace().nth(1))
                        .and_then(|path| path.rsplit('/').next())
                        .unwrap_or("");
                    let result = match method {
                        "getMe" => serde_json::json!({
                            "id": 1,
                            "is_bot": true,
                            "first_name": "Test Bot",
                            "username": "telegram_test_bot",
                        }),
                        "getWebhookInfo" => serde_json::json!({"url": ""}),
                        _ => serde_json::json!(true),
                    };
                    let body = serde_json::json!({"ok": true, "result": result}).to_string();
                    let response = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = stream.write_all(response.as_bytes());
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                Err(_) => break,
            }
        }
    });
    (format!("http://{addr}"), stop, handle)
}

#[gpui::test]
fn telegram_page_guides_botfather_masks_token_and_lists_pairing_and_chats(cx: &mut TestAppContext) {
    let (base, stop, join) = telegram_mock_base();
    let dir = std::env::temp_dir().join(format!(
        "nc-telegram-ui-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let secrets = std::sync::Arc::new(native_code_core::webhooks::MemorySecrets::new());
    let service = std::sync::Arc::new(
        native_code_core::telegram::TelegramService::open_with_base(
            &dir.join("telegram.db"),
            secrets,
            &base,
        )
        .unwrap(),
    );
    let token = "123456789:TEST-token-abcdefghijklmnop";
    service.connect("bot-1", token, false, 1_000).unwrap();
    let code = service
        .view("bot-1")
        .unwrap()
        .unwrap()
        .pairing_code
        .unwrap();
    let update = serde_json::json!({
        "update_id": 1,
        "message": {
            "message_id": 1,
            "chat": {"id": 500, "type": "private"},
            "from": {"id": 77, "is_bot": false, "first_name": "Ana", "username": "ana"},
            "text": format!("/start {code}"),
        }
    });
    let _ = service.route_update("bot-1", &update, 1_001).unwrap();
    // Leave a fresh code visible after pairing.
    service.regenerate_code("bot-1", 1_002).unwrap();
    let bot = |id: &str, name: &str| BotSetting {
        id: id.into(),
        name: name.into(),
        mascot: "ghost".into(),
        color: 0x4f8ef7,
        projects: Vec::new(),
        show: false,
        folders: false,
        archived: false,
        heartbeat_minutes: 0,
        max_active_sessions: 6,
    };
    let context = SettingsContext {
        bots: vec![bot("bot-1", "Aria"), bot("bot-2", "Bolt")],
        telegram: Some(service.clone()),
        ..Default::default()
    };
    let window = cx.update(|cx| {
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    point(px(0.), px(0.)),
                    size(px(1200.), px(1500.)),
                ))),
                ..Default::default()
            },
            |_, cx| {
                cx.new(|cx| {
                    SettingsView::new(Section::Telegram, Preferences::default(), context, cx)
                })
            },
        )
        .unwrap()
    });
    cx.refresh().unwrap();
    cx.run_until_parked();
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    for selector in [
        "settings-page-header",
        "telegram-setup",
        "settings-group-telegram-bots",
        "telegram-bot-bot-1",
        "telegram-bot-bot-2",
        "telegram-connected-body-bot-1",
        "telegram-pairing-code-bot-1",
        "telegram-deep-link-bot-1",
        "telegram-chat-bot-1-500",
        "telegram-unlink-bot-1-500",
        "telegram-disconnect-bot-1",
        "telegram-connect-body-bot-2",
        "settings-telegram-token-bot-2",
        "telegram-connect-bot-2",
        "telegram-open-botfather",
    ] {
        assert!(
            visual.debug_bounds(selector).is_some(),
            "{selector} should be rendered"
        );
    }
    window
        .update(visual, |view, _, cx| {
            // Views never leak the token, and the token field is masked.
            assert!(
                !serde_json::to_string(&service.views().unwrap())
                    .unwrap()
                    .contains(token)
            );
            let field = view
                .fields
                .get("telegram-token-bot-2")
                .expect("token field for the unconnected Bot")
                .read(cx);
            assert!(field.is_secret(), "token input must be masked");
        })
        .unwrap();
    // Connect the second Bot through the real page + mock Bot API.
    window
        .update(visual, |view, _, cx| {
            if let Some(input) = view.fields.get("telegram-token-bot-2") {
                input.update(cx, |input, cx| input.set_text(token.to_string(), cx));
            }
            cx.notify();
        })
        .unwrap();
    visual.run_until_parked();
    click_selector(visual, "telegram-connect-bot-2");
    visual.run_until_parked();
    window
        .update(visual, |view, _, cx| {
            let connected = view
                .telegram
                .views
                .get("bot-2")
                .expect("Bot-2 is connected after the mock getMe");
            assert_eq!(connected.username.as_deref(), Some("telegram_test_bot"));
            let emptied = view
                .fields
                .get("telegram-token-bot-2")
                .expect("field kept for reuse")
                .read(cx);
            assert!(emptied.content.is_empty(), "token is cleared after connect");
            assert!(emptied.is_secret());
            assert!(
                view.telegram
                    .notice
                    .as_ref()
                    .is_some_and(|(_, error)| !*error)
            );
        })
        .unwrap();
    visual.run_until_parked();
    assert!(
        visual
            .debug_bounds("telegram-connected-body-bot-2")
            .is_some()
    );
    // Disconnect asks for confirmation and Escape dismisses it without disconnecting.
    click_selector(visual, "telegram-disconnect-bot-1");
    window
        .update(visual, |view, _, _| {
            assert_eq!(view.telegram.confirm_disconnect.as_deref(), Some("bot-1"));
        })
        .unwrap();
    dismiss(window, visual);
    window
        .update(visual, |view, _, _| {
            assert!(view.telegram.confirm_disconnect.is_none());
            assert!(service.connection("bot-1").unwrap().is_some());
        })
        .unwrap();
    stop.store(true, std::sync::atomic::Ordering::SeqCst);
    let _ = join.join();
    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui::test]
fn long_skill_lists_only_build_the_rows_in_view(cx: &mut TestAppContext) {
    let window = window(Section::Skills, cx);
    window
        .update(cx, |view, _, cx| {
            view.discovery.skills = (0..500)
                .map(|ix| data::Skill {
                    name: format!("skill-{ix:03}"),
                    description: "Does one thing".into(),
                    path: format!("/project/.agents/skills/skill-{ix:03}/SKILL.md").into(),
                    scope: "project".into(),
                    provider: "agents".into(),
                })
                .collect();
            cx.notify();
        })
        .unwrap();
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    let painted = |visual: &mut VisualTestContext| {
        (0..500)
            .filter(|ix| {
                let selector: &'static str =
                    Box::leak(format!("settings-skill-preview-{ix}").into_boxed_str());
                visual.debug_bounds(selector).is_some()
            })
            .collect::<Vec<_>>()
    };
    let first = painted(visual);
    assert_eq!(first.first(), Some(&0));
    assert!(first.len() < 60, "{} rows were built", first.len());
    // The rows left out still take their room, so the end is reachable.
    window
        .update(visual, |view, _, cx| {
            view.scroll.scroll_to_bottom();
            cx.notify();
        })
        .unwrap();
    for _ in 0..3 {
        visual.update(|window, cx| window.simulate_next_frame(cx));
        window.update(visual, |_, _, cx| cx.notify()).unwrap();
        visual.run_until_parked();
    }
    let last = painted(visual);
    assert_eq!(last.last(), Some(&499));
    assert!(last.len() < 60, "{} rows were built", last.len());
}

#[gpui::test]
fn skills_document_has_its_own_full_height_pane_and_compact_actions(cx: &mut TestAppContext) {
    let window = window(Section::Skills, cx);
    window
        .update(cx, |view, _, cx| {
            let path = std::path::PathBuf::from("/project/.agents/skills/review/SKILL.md");
            view.discovery.skills = vec![data::Skill {
                name: "review".into(),
                description: "Review changes".into(),
                path: path.clone(),
                scope: "project".into(),
                provider: "agents".into(),
            }];
            view.skill_preview = Some(path);
            view.skill_preview_text = Some(Ok(skill_document::DocumentData::new(format!(
                "---\nname: review\n---\n# Review\n\n{}",
                "Instructions.\n\n".repeat(150)
            ))));
            cx.notify();
        })
        .unwrap();
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    let left = visual.debug_bounds("skills-list-scroll").unwrap();
    let right = visual.debug_bounds("skill-preview-pane").unwrap();
    let body = visual.debug_bounds("skill-document").unwrap();
    assert_eq!(left.size.height, px(800.));
    assert_eq!(right.size.height, px(800.));
    assert!(right.left() >= left.right());
    assert!(body.bottom() <= right.bottom());
    assert!(body.size.height > px(600.));
    assert!(visual.debug_bounds("transcript").is_none());
    assert!(visual.debug_bounds("settings-skill-preview-0").is_some());
    // Copying the path and showing the folder wait in the row's menu.
    assert!(visual.debug_bounds("skill-copy-action").is_none());
    click_selector(visual, "settings-skill-more-0");
    for id in ["skill-copy-action", "skill-reveal-action"] {
        assert!(visual.debug_bounds(id).is_some(), "{id}");
    }
    dismiss(window, visual);
    let source = visual
        .debug_bounds("settings-skill-document-source")
        .unwrap();
    assert!(source.size.width < px(100.));
    visual.simulate_click(source.center(), Default::default());
    visual.run_until_parked();
    window
        .update(visual, |view, _, _| {
            assert_eq!(view.prefs.skill_source_paths.len(), 1)
        })
        .unwrap();
    visual.simulate_resize(size(px(700.), px(800.)));
    visual.run_until_parked();
    // Deliver the frame that applies the measured Skills container breakpoint.
    visual.update(|window, cx| {
        window.simulate_next_frame(cx);
    });
    visual.run_until_parked();
    let left = visual.debug_bounds("skills-list-scroll").unwrap();
    let right = visual.debug_bounds("skill-preview-pane").unwrap();
    assert!(
        right.top() >= left.bottom(),
        "list={left:?}, preview={right:?}"
    );
    assert_eq!(left.size.width, px(700.));
    assert_eq!(right.size.width, px(700.));
    assert!(visual.debug_bounds("skill-document").unwrap().size.height > px(200.));
}

#[gpui::test]
fn bot_mascot_is_beside_name_and_sidebar_switch_stays_visible(cx: &mut TestAppContext) {
    let window = window(Section::Bots, cx);
    window
        .update(cx, |view, _, cx| {
            view.ctx.bots = vec![BotSetting {
                id: "layout-bot".into(),
                name: "Big Boss".into(),
                mascot: "ghost".into(),
                color: 0xee99bb,
                projects: vec!["native-code".into(), "bot-web".into()],
                show: false,
                folders: false,
                archived: false,
                heartbeat_minutes: 30,
                max_active_sessions: 6,
            }];
            cx.notify();
        })
        .unwrap();
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    let mascot = visual.debug_bounds("settings-bot-mascot").unwrap();
    let switch = visual
        .debug_bounds("settings-toggle-bot-sidebar-show")
        .unwrap();
    let more = visual.debug_bounds("settings-bot-more-layout-bot").unwrap();
    assert_eq!(switch.size, size(px(36.), px(20.)));
    let name = visual.debug_bounds("settings-bot-name").unwrap();
    assert!(mascot.right() < name.left());
    assert!(mascot.left() < px(300.));
    assert!(switch.left() > px(700.));
    assert!(switch.right() <= more.left());
    assert!(more.right() <= px(1200.));
    assert!((mascot.center().y - switch.center().y).abs() < px(14.));
    assert!(
        visual
            .debug_bounds("settings-toggle-bot-sidebar-folders")
            .is_none()
    );
    click_selector(visual, "settings-bot-more-layout-bot");
    click_selector(visual, "settings-bot-reset");
    assert!(visual.debug_bounds("settings-management-dialog").is_some());
    window
        .update(visual, |view, window, cx| {
            view.close_management(window, cx);
            cx.notify();
        })
        .unwrap();
    visual.simulate_resize(size(px(700.), px(800.)));
    visual.run_until_parked();
    let switch = visual
        .debug_bounds("settings-toggle-bot-sidebar-show")
        .unwrap();
    assert_eq!(switch.size, size(px(36.), px(20.)));
    assert!(switch.right() <= px(700.));
}

#[gpui::test]
fn sandbox_page_opens_a_provider_form_only_when_asked(cx: &mut TestAppContext) {
    let window = window(Section::Sandbox, cx);
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    assert!(visual.debug_bounds("settings-page-header").is_some());
    assert!(
        visual
            .debug_bounds("settings-row-sandbox-enabled")
            .is_some()
    );
    assert!(
        visual
            .debug_bounds("settings-toggle-sandbox-tools")
            .is_some()
    );
    assert!(
        visual
            .debug_bounds("settings-sandbox-instabox-key")
            .is_none()
    );
    click_selector(visual, "settings-sandbox-open-instabox");
    for selector in [
        "settings-sandbox-instabox-key",
        "settings-sandbox-instabox-base",
        "settings-sandbox-connect-instabox",
    ] {
        assert!(
            visual.debug_bounds(selector).is_some(),
            "{selector} should be rendered while its provider is open"
        );
    }
    // Instabox has no separate per-sandbox host field.
    assert!(
        visual
            .debug_bounds("settings-sandbox-instabox-data")
            .is_none()
    );
}

#[gpui::test]
fn bot_desktops_page_shows_docker_limits_and_confirms_a_removal(cx: &mut TestAppContext) {
    use crate::desktop_view::Desktops;
    use native_code_core::desktops::{ContainerState, DesktopView, EngineState, Overview};
    let mut overview = Overview {
        checked: true,
        ..Default::default()
    };
    overview.engine.state = EngineState::Ready;
    overview.desktops.push(DesktopView {
        name: "native-code-bot-gone".into(),
        bot: "gone".into(),
        state: ContainerState::Stopped,
        ..Default::default()
    });
    let view = cx.update(|cx| Desktops::install_for_test(overview.clone(), cx));
    let window = tall_window(Section::Desktops, cx);
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    for selector in [
        "settings-page-header",
        "settings-row-bot-workplace",
        "settings-toggle-bot-desktops-enabled",
        "settings-toggle-bot-desktop-full-input",
        "settings-toggle-bot-desktop-reset",
        "settings-row-bot-desktop-memory",
        "settings-row-bot-desktop-cpus",
        "settings-row-bot-desktop-idle",
        "settings-row-bot-desktop-private",
        "settings-desktops-check",
        "settings-desktops-download",
    ] {
        assert!(visual.debug_bounds(selector).is_some(), "{selector}");
    }
    // Choosing it only asks; nothing is deleted yet.
    click_selector(visual, "settings-desktop-more-0");
    click_selector(visual, "settings-desktop-remove-0");
    assert!(
        visual
            .debug_bounds("settings-desktop-remove-confirm-0")
            .is_some()
    );
    window
        .update(visual, |view, _, _| {
            assert_eq!(
                view.desktops.confirm.as_deref(),
                Some("native-code-bot-gone")
            );
        })
        .unwrap();
    click_selector(visual, "settings-toggle-bot-desktop-full-input");
    window
        .update(visual, |view, _, _| {
            assert!(view.prefs.bot_desktop_full_input);
            assert!(view.prefs.desktop_config().full_input);
        })
        .unwrap();
    // Once the image is there the download is no longer the thing to do.
    overview.image = Some(Default::default());
    view.update(visual, |desktops, cx| {
        desktops.overview = overview;
        cx.notify();
    });
    visual.run_until_parked();
    assert!(visual.debug_bounds("settings-desktops-download").is_none());
}

#[gpui::test]
fn archived_bots_list_in_their_own_settings_group_with_restore(cx: &mut TestAppContext) {
    let window = window(Section::Bots, cx);
    window
        .update(cx, |view, _, cx| {
            view.ctx.bots = vec![
                BotSetting {
                    id: "active-bot".into(),
                    name: "Atlas".into(),
                    mascot: "ghost".into(),
                    color: 0x4f8ef7,
                    projects: vec!["repo".into()],
                    show: false,
                    folders: false,
                    archived: false,
                    heartbeat_minutes: 30,
                    max_active_sessions: 6,
                },
                BotSetting {
                    id: "archived-bot".into(),
                    name: "Old Atlas".into(),
                    mascot: "rocket".into(),
                    color: 0xee99bb,
                    projects: vec![],
                    show: false,
                    folders: false,
                    archived: true,
                    heartbeat_minutes: 0,
                    max_active_sessions: 4,
                },
            ];
            cx.notify();
        })
        .unwrap();
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    click_selector(visual, "settings-bot-more-active-bot");
    assert!(visual.debug_bounds("settings-bot-archive").is_some());
    dismiss(window, visual);
    assert!(
        visual.debug_bounds("settings-bot-restore").is_none(),
        "archived bots wait inside the Advanced disclosure"
    );
    assert!(
        visual.debug_bounds("settings-bot-sidebar-switch").is_some(),
        "the active Bot keeps its sidebar switch"
    );
    click_selector(visual, "settings-disclosure-bots-advanced");
    assert!(visual.debug_bounds("settings-bot-restore").is_some());
}

#[gpui::test]
fn advanced_disclosures_keep_secondary_controls_collapsed(cx: &mut TestAppContext) {
    let window = tall_window(Section::General, cx);
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    assert!(visual.debug_bounds("settings-page-header").is_some());
    assert!(visual.debug_bounds("settings-toggle-sounds").is_some());
    assert!(
        visual
            .debug_bounds("settings-toggle-notifications")
            .is_some()
    );
    assert!(
        visual
            .debug_bounds("settings-disclosure-general-advanced")
            .is_some()
    );
    // Advanced controls stay hidden until the disclosure opens.
    assert!(
        visual
            .debug_bounds("settings-toggle-search-panel")
            .is_none()
    );
    assert!(visual.debug_bounds("settings-toggle-top-dock").is_none());
    assert!(
        visual
            .debug_bounds("settings-terminal-placement-bottom")
            .is_none()
    );
    click_selector(visual, "settings-disclosure-general-advanced");
    for selector in [
        "settings-toggle-search-panel",
        "settings-toggle-top-dock",
        "settings-toggle-action-opens-terminal",
        "settings-terminal-placement-bottom",
        "settings-terminal-placement-panel",
        "settings-terminal-placement-title",
    ] {
        assert!(
            visual.debug_bounds(selector).is_some(),
            "{selector} should appear when Advanced opens"
        );
    }
    // Clicking the header again collapses it.
    click_selector(visual, "settings-disclosure-general-advanced");
    assert!(
        visual
            .debug_bounds("settings-toggle-search-panel")
            .is_none()
    );
}

#[gpui::test]
fn appearance_advanced_hides_color_and_theme_file_controls(cx: &mut TestAppContext) {
    let window = tall_window(Section::Appearance, cx);
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    let dark = visual.debug_bounds("settings-theme-dark").unwrap();
    let light = visual.debug_bounds("settings-theme-light").unwrap();
    assert_eq!(dark.top(), light.top());
    assert!(light.left() > dark.left());
    assert!(
        (dark.size.width - light.size.width).abs() <= px(1.),
        "dark {} light {}",
        dark.size.width,
        light.size.width
    );
    assert!(
        visual
            .debug_bounds("settings-select-workspace-theme")
            .is_some()
    );
    assert!(visual.debug_bounds("settings-slider-hue").is_none());
    assert!(visual.debug_bounds("export-theme").is_none());
    click_selector(visual, "settings-disclosure-appearance-advanced");
    for selector in [
        "settings-slider-hue",
        "settings-slider-saturation",
        "settings-slider-dark-lightness",
        "export-theme",
        "import-theme",
    ] {
        assert!(
            visual.debug_bounds(selector).is_some(),
            "{selector} should appear inside Appearance → Advanced"
        );
    }
}

#[gpui::test]
fn connector_capability_stays_in_settings_without_thread_lists(cx: &mut TestAppContext) {
    let window = tall_window(Section::ComputerUse, cx);
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    // Settings → Computer Use no longer enumerates threads or Bots.
    assert!(visual.debug_bounds("capability-threads").is_none());
    assert!(visual.debug_bounds("capability-bots").is_none());
    // Connectors is a capability: its global toggle and the link to the
    // Marketplace live with the other capability controls.
    assert!(
        visual
            .debug_bounds("settings-toggle-connectors-tools")
            .is_some()
    );
    assert!(visual.debug_bounds("settings-open-marketplace").is_some());
    // The capability page has no embedded catalog or key management.
    assert!(visual.debug_bounds("marketplace").is_none());
    assert!(visual.debug_bounds("settings-connectors-filter").is_none());
    assert!(
        visual
            .debug_bounds("settings-connectors-composio-key")
            .is_none()
    );
    click_selector(visual, "settings-toggle-connectors-tools");
    window
        .update(visual, |view, _, _| {
            assert!(view.prefs.connectors_enabled);
        })
        .unwrap();
    // Toggling again persists the opt-in back off.
    click_selector(visual, "settings-toggle-connectors-tools");
    window
        .update(visual, |view, _, _| {
            assert!(!view.prefs.connectors_enabled);
        })
        .unwrap();
    // Per-thread/Bot overrides are gone; only global capability controls live here.
    assert!(
        visual
            .debug_bounds("settings-cap-thread-7-connectors-inherit")
            .is_none()
    );
    assert!(visual.debug_bounds("settings-cap-bot-").is_none());
}

#[gpui::test]
fn settings_navigation_has_no_connectors_section(cx: &mut TestAppContext) {
    assert!(
        Section::ALL
            .iter()
            .all(|section| section.id() != "connectors" && section.label() != "Connectors")
    );
    assert!(
        model::GROUPS
            .iter()
            .flat_map(|(_, sections)| sections.iter())
            .all(|section| section.label() != "Connectors")
    );
    let window = tall_window(Section::General, cx);
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    assert!(visual.debug_bounds("settings-page-header").is_some());
}

#[gpui::test]
fn voice_page_shows_dictation_models_and_shortcut(cx: &mut TestAppContext) {
    let data = std::env::temp_dir().join(format!(
        "native-code-voice-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    std::fs::create_dir_all(data.join("stt/models")).unwrap();
    let context = SettingsContext {
        data_dir: Some(data.clone()),
        ..Default::default()
    };
    let window = cx.update(|cx| {
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    point(px(0.), px(0.)),
                    size(px(1200.), px(1600.)),
                ))),
                ..Default::default()
            },
            |_, cx| {
                cx.new(|cx| SettingsView::new(Section::Voice, Preferences::default(), context, cx))
            },
        )
        .unwrap()
    });
    cx.refresh().unwrap();
    cx.run_until_parked();
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    for selector in [
        "settings-row-dictation",
        "settings-toggle-dictation",
        "settings-row-dictation-language",
        "settings-select-dictation-language",
        "settings-row-dictation-pack",
        "settings-select-dictation-pack",
        "voice-pack-download",
        "settings-row-dictation-storage",
        "voice-delete-all",
        "shortcut-Chat: Toggle Dictation",
    ] {
        assert!(
            visual.debug_bounds(selector).is_some(),
            "{selector} should be rendered in Settings -> Voice"
        );
    }
    click_selector(visual, "settings-toggle-dictation");
    window
        .update(visual, |view, _, _| assert!(!view.prefs.dictation))
        .unwrap();
    std::fs::write(data.join("stt/models/en-es-it-pt.tzf"), b"pack").unwrap();
    window
        .update(visual, |view, _, cx| view.refresh_voice(cx))
        .unwrap();
    visual.run_until_parked();
    assert!(visual.debug_bounds("voice-pack-delete").is_some());
    assert!(visual.debug_bounds("voice-pack-download").is_none());
    let _ = std::fs::remove_dir_all(&data);
}

#[gpui::test]
fn diagnostics_page_exposes_log_actions(cx: &mut TestAppContext) {
    let window = tall_window(Section::Diagnostics, cx);
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    for selector in [
        "settings-row-diagnostics-folder",
        "settings-row-diagnostics-current",
        "settings-row-diagnostics-summary",
        "diagnostics-open-folder",
        "diagnostics-open-log",
        "diagnostics-copy-summary",
        "diagnostics-report-problem",
    ] {
        assert!(
            visual.debug_bounds(selector).is_some(),
            "{selector} should be rendered in Settings -> Diagnostics"
        );
    }
}

#[gpui::test]
fn privacy_page_defaults_off_and_toggles_without_sending(cx: &mut TestAppContext) {
    let window = tall_window(Section::Privacy, cx);
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    for selector in [
        "settings-row-voluntary-reports",
        "settings-toggle-voluntary-reports",
        "settings-row-install-id",
        "settings-row-feedback-manual",
        "settings-send-feedback",
    ] {
        assert!(
            visual.debug_bounds(selector).is_some(),
            "{selector} should be rendered in Settings -> Privacy & feedback"
        );
    }
    window
        .read_with(visual, |view, _| {
            assert!(!view.prefs.voluntary_reports, "default is OFF")
        })
        .unwrap();
    click_selector(visual, "settings-toggle-voluntary-reports");
    window
        .read_with(visual, |view, _| {
            assert!(view.prefs.voluntary_reports, "toggle turns it on")
        })
        .unwrap();
    click_selector(visual, "settings-toggle-voluntary-reports");
    window
        .read_with(visual, |view, _| {
            assert!(!view.prefs.voluntary_reports, "toggle turns it back off")
        })
        .unwrap();
}

#[gpui::test]
fn keybindings_page_lists_the_live_shortcut_table(cx: &mut TestAppContext) {
    let window = tall_window(Section::Keybindings, cx);
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    for selector in [
        "shortcut-App: Settings",
        "shortcut-App: Command Palette",
        "shortcut-App: Search",
        "shortcut-App: Find in Files",
        "shortcut-Tab: New Claude",
        "shortcut-View: Toggle Layout",
        "shortcut-Terminal: Split Right",
    ] {
        assert!(
            visual.debug_bounds(selector).is_some(),
            "{selector} should be listed in Settings → Keybindings"
        );
    }
    assert!(
        visual.debug_bounds("shortcut-App: New Window").is_none(),
        "stale shortcut rows must not be listed"
    );
}

#[gpui::test]
fn skills_library_shows_installed_metadata_install_preview_and_cancel(cx: &mut TestAppContext) {
    let window = window(Section::Skills, cx);
    window
        .update(cx, |view, _, cx| {
            view.ctx.data_dir = Some(std::env::temp_dir().join("nc-skills-ui-test-data"));
            let installed = native_code_core::skills::library::InstalledSkill {
                definition: native_code_core::skills::library::SkillDefinition {
                    name: "review-pr".into(),
                    description: "Review pull requests carefully".into(),
                    version: "1.2.3".into(),
                    tags: vec!["review".into(), "git".into()],
                    author: Some("Team".into()),
                    source: Some("catalog".into()),
                    entry: "SKILL.md".into(),
                    instructions: "Read the diff before commenting.".into(),
                    resources: vec![native_code_core::skills::library::SkillResource {
                        path: "references/checklist.md".into(),
                        content: "- Check tests".into(),
                    }],
                },
                installed_at: 1,
                updated_at: 2,
            };
            let mut candidate = installed.definition.clone();
            candidate.name = "security-audit".into();
            candidate.version = "2.0.0".into();
            candidate.description = "Audit a change for security issues".into();
            candidate.instructions = "Check inputs, secrets and authorization.".into();
            view.skill_library.loaded = true;
            view.skill_library.items = vec![installed];
            view.skill_library.preview = Some(native_code_core::skills::library::ImportPreview {
                source: std::path::PathBuf::from("security-audit/SKILL.md"),
                candidates: vec![native_code_core::skills::library::CandidatePreview {
                    definition: candidate,
                    action: native_code_core::skills::library::InstallAction::Install,
                    warnings: vec!["Skipped binary file assets/logo.png".into()],
                }],
                warnings: Vec::new(),
            });
            cx.notify();
        })
        .unwrap();
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    assert!(visual.debug_bounds("skills-library").is_some());
    assert!(visual.debug_bounds("settings-installed-skill-0").is_some());
    click_selector(visual, "settings-install-skill");
    assert!(visual.debug_bounds("settings-install-skill-file").is_some());
    assert!(
        visual
            .debug_bounds("settings-install-skill-folder")
            .is_some()
    );
    dismiss(window, visual);
    let preview = visual.debug_bounds("skill-import-preview").unwrap();
    assert!(preview.size.height > px(100.));
    assert!(
        visual
            .debug_bounds("skill-import-instructions")
            .unwrap()
            .size
            .width
            > px(100.)
    );
    let cancel = visual.debug_bounds("skill-import-cancel").unwrap();
    visual.simulate_click(cancel.center(), Default::default());
    visual.run_until_parked();
    window
        .update(visual, |view, _, _| {
            assert!(view.skill_library.preview.is_none())
        })
        .unwrap();
    assert!(visual.debug_bounds("skill-import-preview").is_none());
    // The installed skill's uninstall asks for inline confirmation first.
    click_selector(visual, "settings-installed-skill-more-0");
    click_selector(visual, "skill-uninstall");
    window
        .update(visual, |view, _, _| {
            assert_eq!(
                view.skill_library.confirm_uninstall.as_deref(),
                Some("review-pr")
            )
        })
        .unwrap();
    assert!(visual.debug_bounds("skill-uninstall-confirm").is_some());
    assert!(visual.debug_bounds("skill-uninstall-warning").is_some());
}

#[gpui::test]
fn mcp_page_shows_registry_health_form_and_compact_cli_discovery(cx: &mut TestAppContext) {
    let data = std::env::temp_dir().join(format!("native-code-mcp-ui-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&data);
    std::fs::create_dir_all(&data).unwrap();
    let mut registry = native_code_core::mcp_registry::McpRegistry::default();
    let def: native_code_core::mcp_registry::McpServerDef =
        serde_json::from_value(serde_json::json!({
            "name": "searxng",
            "description": "Local search",
            "transport": {
                "type": "stdio",
                "command": "docker",
                "args": ["run", "-i", "--rm", "searxng"],
                "env": {"API_TOKEN": "vault:search-token"}
            }
        }))
        .unwrap();
    registry.add(def).unwrap();
    native_code_core::mcp_registry::save_at(
        &native_code_core::mcp_registry::path_for_data(&data),
        &registry,
    )
    .unwrap();
    let window = tall_window(Section::Mcp, cx);
    window
        .update(cx, |view, _, cx| {
            view.ctx.data_dir = Some(data.clone());
            view.selected_project = data.to_string_lossy().into_owned();
            view.refresh_mcp_registry(cx);
        })
        .unwrap();
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    visual.refresh().unwrap();
    window
        .update(visual, |view, _, cx| {
            let connection =
                |provider: &str, name: &str, scope: &str| native_code_core::mcp::McpConnection {
                    provider: provider.into(),
                    name: name.into(),
                    scope: scope.into(),
                    config_path: String::new(),
                    transport: "stdio".into(),
                    enabled: true,
                };
            view.mcp.discovered = vec![
                connection("claude", "xkit", "user"),
                connection("claude", "xkit", "local"),
                connection("codex", "xkit", "user"),
                connection("opencode", "xkit", "user"),
                connection("cursor", "docs", "user"),
                connection("codex", "searxng", "user"),
            ];
            cx.notify();
        })
        .unwrap();
    visual.run_until_parked();
    assert!(visual.debug_bounds("settings-page-header").is_some());
    assert!(visual.debug_bounds("settings-group-mcp-registry").is_some());
    assert!(
        visual
            .debug_bounds("settings-group-mcp-discovered")
            .is_some()
    );
    assert!(visual.debug_bounds("settings-toggle-mcp-enabled").is_some());
    assert!(visual.debug_bounds("settings-mcp-refresh").is_some());
    assert!(visual.debug_bounds("settings-mcp-server-searxng").is_some());
    assert!(visual.debug_bounds("settings-mcp-health-searxng").is_some());
    assert!(
        visual
            .debug_bounds("settings-mcp-toggle-server-searxng")
            .is_some()
    );
    assert!(visual.debug_bounds("settings-mcp-menu-searxng").is_some());
    assert!(visual.debug_bounds("settings-add-mcp").is_some());
    assert!(
        visual
            .debug_bounds("settings-button-label-Add server")
            .is_some()
    );
    // CLI discovery starts collapsed: no Import all and no grouped rows yet.
    assert!(visual.debug_bounds("settings-mcp-import-all").is_none());
    assert!(visual.debug_bounds("settings-mcp-import-xkit").is_none());
    assert!(
        visual
            .debug_bounds("settings-mcp-discovered-xkit")
            .is_none()
    );
    click_selector(visual, "settings-disclosure-mcp-discovered");
    assert!(visual.debug_bounds("settings-mcp-import-all").is_some());
    // Three xkit copies across Claude, Codex and OpenCode collapse into one row.
    assert!(
        visual
            .debug_bounds("settings-mcp-discovered-xkit")
            .is_some()
    );
    assert!(visual.debug_bounds("settings-mcp-import-xkit").is_some());
    assert!(
        visual
            .debug_bounds("settings-mcp-discovered-docs")
            .is_some()
    );
    // The ellipsis menu owns every action of a server.
    click_selector(visual, "settings-mcp-menu-searxng");
    for selector in [
        "settings-mcp-test-searxng",
        "settings-mcp-edit-searxng",
        "settings-mcp-remove-searxng",
    ] {
        assert!(visual.debug_bounds(selector).is_some(), "{selector}");
    }
    window
        .update(visual, |view, window, cx| {
            assert!(view.dismiss_transient(window, cx));
        })
        .unwrap();
    visual.run_until_parked();
    assert!(visual.debug_bounds("settings-mcp-remove-searxng").is_none());
    // The registry list is compact: no per-thread or per-Bot capability rows.
    assert!(visual.debug_bounds("capability-threads").is_none());
    // Opening the form renders the stdio fields and the Docker help note.
    click_selector(visual, "settings-mcp-menu-searxng");
    click_selector(visual, "settings-mcp-edit-searxng");
    for selector in [
        "settings-mcp-form-name",
        "settings-mcp-form-command",
        "settings-mcp-form-args",
        "settings-mcp-form-env",
        "settings-mcp-save",
        "settings-mcp-cancel",
        "settings-button-label-Save server",
        "settings-button-label-Cancel",
    ] {
        assert!(
            visual.debug_bounds(selector).is_some(),
            "{selector} should appear in the MCP form"
        );
    }
    let _ = std::fs::remove_dir_all(&data);
}

#[gpui::test]
fn mcp_empty_states_offer_real_ctas(cx: &mut TestAppContext) {
    let data =
        std::env::temp_dir().join(format!("native-code-mcp-empty-ui-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&data);
    std::fs::create_dir_all(&data).unwrap();
    let registry = native_code_core::mcp_registry::McpRegistry::default();
    native_code_core::mcp_registry::save_at(
        &native_code_core::mcp_registry::path_for_data(&data),
        &registry,
    )
    .unwrap();
    let window = tall_window(Section::Mcp, cx);
    window
        .update(cx, |view, _, cx| {
            view.ctx.data_dir = Some(data.clone());
            view.selected_project = data.to_string_lossy().into_owned();
            view.refresh_mcp_registry(cx);
        })
        .unwrap();
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    visual.refresh().unwrap();
    window
        .update(visual, |view, _, cx| {
            view.mcp.discovered.clear();
            cx.notify();
        })
        .unwrap();
    visual.run_until_parked();
    assert!(visual.debug_bounds("settings-mcp-empty-add").is_some());
    click_selector(visual, "settings-mcp-empty-add");
    assert!(visual.debug_bounds("settings-mcp-form-name").is_some());
    click_selector(visual, "settings-disclosure-mcp-discovered");
    assert!(
        visual.debug_bounds("settings-mcp-empty-refresh").is_some(),
        "an empty CLI discovery section offers Refresh"
    );
    let _ = std::fs::remove_dir_all(&data);
}

#[gpui::test]
fn agent_instructions_page_has_global_field_toggle_and_project_preview(cx: &mut TestAppContext) {
    let project = std::env::temp_dir().join(format!(
        "native-code-instructions-ui-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&project);
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(project.join("AGENTS.md"), "Project rule from AGENTS.md\n").unwrap();
    let window = tall_window(Section::Instructions, cx);
    window
        .update(cx, |view, _, cx| {
            view.selected_project = project.to_string_lossy().into_owned();
            cx.notify();
        })
        .unwrap();
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    visual.refresh().unwrap();
    assert!(visual.debug_bounds("settings-agent-instructions").is_some());
    assert!(
        visual
            .debug_bounds("settings-toggle-project-instructions")
            .is_some()
    );
    assert!(
        visual
            .debug_bounds("settings-instructions-preview")
            .is_none()
    );
    click_selector(visual, "settings-disclosure-instructions-preview");
    assert!(
        visual
            .debug_bounds("settings-instructions-preview")
            .is_some()
    );
    click_selector(visual, "settings-toggle-project-instructions");
    window
        .update(visual, |view, _, _| {
            assert!(!view.prefs.project_instructions);
        })
        .unwrap();
    let _ = std::fs::remove_dir_all(&project);
}

#[gpui::test]
fn providers_page_shows_managed_install_update_progress_and_errors(cx: &mut TestAppContext) {
    let window = tall_window(Section::Providers, cx);
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    visual.refresh().unwrap();
    assert!(
        visual.debug_bounds("runtime-check-updates").is_some(),
        "Agent CLIs exposes Check for updates"
    );
    let entry = native_code_core::runtimes::Entry {
        version: "1.11.0".into(),
        url: "https://example.invalid/pi.zip".into(),
        sha256: "a".repeat(64),
        size: 62_100_000,
        archive: native_code_core::runtimes::ArchiveFormat::Zip,
        entry: Some("pi.exe".into()),
        update_url: None,
    };
    window
        .update(visual, |view, _, cx| {
            if let Some((_, binary)) = view
                .discovery
                .binaries
                .iter_mut()
                .find(|(kind, _)| *kind == Kind::Pi)
            {
                *binary = None;
            }
            view.discovery.runtimes.insert(
                Kind::Pi,
                native_code_core::provider::ProviderRuntimeStatus {
                    resolved: native_code_core::provider::ResolvedRuntime {
                        path: None,
                        source: native_code_core::provider::RuntimeSource::Missing,
                    },
                    managed: None,
                    locked: Some(entry.clone()),
                    update_available: false,
                },
            );
            cx.notify();
        })
        .unwrap();
    visual.run_until_parked();
    assert!(
        visual.debug_bounds("runtime-action-pi").is_some(),
        "not-installed managed providers show Install"
    );

    window
        .update(visual, |view, _, cx| {
            view.runtime_phases.insert(
                Kind::Pi,
                RuntimePhase::Downloading {
                    downloaded: 31_000_000,
                    total: Some(62_100_000),
                },
            );
            cx.notify();
        })
        .unwrap();
    visual.run_until_parked();
    assert!(visual.debug_bounds("runtime-progress-pi").is_some());
    assert!(
        visual.debug_bounds("runtime-action-pi").is_none(),
        "install button is hidden while downloading"
    );

    window
        .update(visual, |view, _, cx| {
            view.runtime_phases.insert(
                Kind::Pi,
                RuntimePhase::Failed {
                    error: "SHA-256 verification failed".into(),
                },
            );
            cx.notify();
        })
        .unwrap();
    visual.run_until_parked();
    assert!(visual.debug_bounds("runtime-error-pi").is_some());
    assert!(
        visual.debug_bounds("runtime-action-pi").is_some(),
        "failed installs offer Retry"
    );

    let dir = std::env::temp_dir().join(format!("native-code-runtime-ui-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let old = native_code_core::runtimes::InstalledRuntime {
        kind: Kind::Pi,
        version: "1.10.0".into(),
        sha256: "b".repeat(64),
        path: dir.join("pi.exe"),
        root: dir.clone(),
    };
    window
        .update(visual, |view, _, cx| {
            view.runtime_phases.remove(&Kind::Pi);
            view.discovery.runtimes.insert(
                Kind::Pi,
                native_code_core::provider::ProviderRuntimeStatus {
                    resolved: native_code_core::provider::ResolvedRuntime {
                        path: Some(old.path.clone()),
                        source: native_code_core::provider::RuntimeSource::Managed {
                            version: old.version.clone(),
                        },
                    },
                    managed: Some(old),
                    locked: Some(entry),
                    update_available: true,
                },
            );
            cx.notify();
        })
        .unwrap();
    visual.run_until_parked();
    assert!(
        visual.debug_bounds("runtime-action-pi").is_some(),
        "outdated managed runtimes show Update"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

fn backup_settle(visual: &mut VisualTestContext) {
    for _ in 0..4 {
        visual.run_until_parked();
    }
}

fn backup_temp_dir(label: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "nc-{label}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[gpui::test]
fn backup_page_creates_previews_stages_and_clears_passphrases(cx: &mut TestAppContext) {
    let source = backup_temp_dir("backup-ui-source");
    let target = backup_temp_dir("backup-ui-target");
    let destination = backup_temp_dir("backup-ui-dest");
    let archive = destination.join("fixture.ncbak");
    std::fs::create_dir_all(source.join("bots/bot-1")).unwrap();
    std::fs::write(source.join("bots/bot-1/SOUL.md"), "# Soul").unwrap();
    std::fs::write(source.join("bots/bot-1/MEMORY.md"), "- remembered").unwrap();
    std::fs::write(source.join("engines.json"), "{\"source\":true}").unwrap();
    std::fs::create_dir_all(target.join("bots/old-bot")).unwrap();
    std::fs::write(target.join("bots/old-bot/SOUL.md"), "# Old").unwrap();
    std::fs::write(target.join("engines.json"), "{\"current\":true}").unwrap();

    let context = SettingsContext {
        data_dir: Some(source.clone()),
        ..Default::default()
    };
    let window = cx.update(|cx| {
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    point(px(0.), px(0.)),
                    size(px(1200.), px(900.)),
                ))),
                ..Default::default()
            },
            |_, cx| {
                cx.new(|cx| {
                    let mut view =
                        SettingsView::new(Section::Backup, Preferences::default(), context, cx);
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
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    assert!(visual.debug_bounds("settings-page-header").is_some());
    assert!(visual.debug_bounds("settings-row-backup-create").is_some());
    assert!(visual.debug_bounds("settings-row-backup-restore").is_some());
    assert!(visual.debug_bounds("settings-group-backup-scope").is_some());
    assert!(visual.debug_bounds("backup-create-open").is_some());
    assert!(visual.debug_bounds("backup-restore-choose").is_some());

    click_selector(visual, "backup-create-open");
    assert!(visual.debug_bounds("backup-export-dialog").is_some());
    for selector in [
        "settings-backup-export-passphrase",
        "settings-backup-export-confirm",
        "backup-export-save",
        "backup-export-cancel",
    ] {
        assert!(
            visual.debug_bounds(selector).is_some(),
            "{selector} should render"
        );
    }

    // Mismatched confirmation fails inside the dialog before any file is written.
    window
        .update(visual, |view, _, cx| {
            for (key, text) in [
                ("backup-export-passphrase", "passphrase-one"),
                ("backup-export-confirm", "passphrase-two"),
            ] {
                if let Some(input) = view.fields.get(key) {
                    input.update(cx, |input, cx| input.set_text(text.to_string(), cx));
                }
            }
            view.backup_export_to(archive.clone(), cx);
            cx.notify();
        })
        .unwrap();
    backup_settle(visual);
    window
        .update(visual, |view, _, _| {
            assert!(
                view.backup
                    .dialog_error
                    .as_deref()
                    .is_some_and(|error| error.contains("do not match"))
            );
            assert!(view.backup.busy.is_none());
            assert!(view.backup.notice.is_none());
        })
        .unwrap();
    visual.run_until_parked();
    assert!(visual.debug_bounds("backup-export-error").is_some());
    assert!(!archive.exists());

    // Correct confirmation exports through the real core path.
    window
        .update(visual, |view, _, cx| {
            if let Some(input) = view.fields.get("backup-export-confirm") {
                input.update(cx, |input, cx| input.set_text("passphrase-one".into(), cx));
            }
            view.backup_export_to(archive.clone(), cx);
            cx.notify();
        })
        .unwrap();
    backup_settle(visual);
    window
        .update(visual, |view, _, cx| {
            assert!(view.backup.busy.is_none(), "export should finish");
            assert!(!view.backup.export_open);
            assert!(
                view.backup
                    .notice
                    .as_ref()
                    .is_some_and(|(_, error)| !*error),
                "notice: {:?}",
                view.backup.notice
            );
            assert!(
                view.fields
                    .get("backup-export-passphrase")
                    .unwrap()
                    .read(cx)
                    .content
                    .is_empty()
            );
            assert!(
                view.fields
                    .get("backup-export-confirm")
                    .unwrap()
                    .read(cx)
                    .content
                    .is_empty()
            );
            cx.notify();
        })
        .unwrap();
    visual.run_until_parked();
    assert!(visual.debug_bounds("backup-export-dialog").is_none());
    assert!(visual.debug_bounds("backup-notice").is_some());
    assert!(archive.is_file());
    let info = native_code_core::backup::inspect(&archive).unwrap();
    assert_eq!(info.summary.bots, 1);
    assert_eq!(info.summary.threads, 0);

    // The create dialog is dismissed with Escape before Settings closes.
    click_selector(visual, "backup-create-open");
    assert!(visual.debug_bounds("backup-export-dialog").is_some());
    window
        .update(visual, |view, window, cx| {
            assert!(view.dismiss_transient(window, cx));
        })
        .unwrap();
    visual.run_until_parked();
    assert!(visual.debug_bounds("backup-export-dialog").is_none());

    // Point the same page at the target data folder and preview the backup.
    window
        .update(visual, |view, _, cx| {
            view.ctx.data_dir = Some(target.clone());
            view.backup_inspect_path(archive.clone(), cx);
            cx.notify();
        })
        .unwrap();
    backup_settle(visual);
    window
        .update(visual, |view, _, cx| {
            assert!(view.backup.busy.is_none());
            assert!(
                view.backup.inspected.is_some(),
                "notice: {:?}",
                view.backup.notice
            );
            assert_eq!(view.backup.inspected.as_ref().unwrap().summary.bots, 1);
            cx.notify();
        })
        .unwrap();
    visual.run_until_parked();
    for selector in [
        "backup-restore-preview",
        "backup-restore-warning",
        "settings-backup-restore-passphrase",
        "backup-restore-confirm",
        "backup-restore-cancel",
    ] {
        assert!(
            visual.debug_bounds(selector).is_some(),
            "{selector} should render"
        );
    }

    // Wrong passphrase: error, preview kept, live data and pending dir untouched.
    window
        .update(visual, |view, _, cx| {
            if let Some(input) = view.fields.get("backup-restore-passphrase") {
                input.update(cx, |input, cx| {
                    input.set_text("wrong-passphrase".into(), cx)
                });
            }
            view.backup_confirm_restore(cx);
            cx.notify();
        })
        .unwrap();
    backup_settle(visual);
    window
        .update(visual, |view, _, cx| {
            assert!(view.backup.busy.is_none());
            assert!(view.backup.inspected.is_some());
            assert!(view.backup.pending.is_none());
            assert!(
                view.backup.notice.as_ref().is_some_and(
                    |(message, error)| *error && message.contains("Incorrect passphrase")
                ),
                "notice: {:?}",
                view.backup.notice
            );
            assert_eq!(
                std::fs::read_to_string(target.join("engines.json")).unwrap(),
                "{\"current\":true}"
            );
            assert!(
                native_code_core::backup::pending_restore(&target)
                    .unwrap()
                    .is_none()
            );
            if let Some(input) = view.fields.get("backup-restore-passphrase") {
                input.update(cx, |input, cx| input.set_text("passphrase-one".into(), cx));
            }
            view.backup_confirm_restore(cx);
            cx.notify();
        })
        .unwrap();
    backup_settle(visual);
    window
        .update(visual, |view, _, cx| {
            assert!(view.backup.busy.is_none());
            assert!(view.backup.inspected.is_none());
            assert!(
                view.backup.pending.is_some(),
                "notice: {:?}",
                view.backup.notice
            );
            assert!(
                view.backup
                    .notice
                    .as_ref()
                    .is_some_and(|(message, error)| !*error && message.contains("Restart")),
                "notice: {:?}",
                view.backup.notice
            );
            assert_eq!(
                std::fs::read_to_string(target.join("engines.json")).unwrap(),
                "{\"current\":true}"
            );
            assert!(
                native_code_core::backup::pending_restore(&target)
                    .unwrap()
                    .is_some()
            );
            let pass = view
                .fields
                .get("backup-restore-passphrase")
                .unwrap()
                .read(cx)
                .content
                .to_string();
            assert!(pass.is_empty(), "restore passphrase must be wiped");
            cx.notify();
        })
        .unwrap();
    visual.run_until_parked();
    assert!(visual.debug_bounds("backup-pending-banner").is_some());
    assert!(visual.debug_bounds("backup-restart").is_some());
    assert!(visual.debug_bounds("backup-pending-cancel").is_some());

    // Discarding the pending restore leaves current data in place.
    click_selector(visual, "backup-pending-cancel");
    window
        .update(visual, |_, _, _| {
            assert!(
                native_code_core::backup::pending_restore(&target)
                    .unwrap()
                    .is_none()
            );
            assert_eq!(
                std::fs::read_to_string(target.join("engines.json")).unwrap(),
                "{\"current\":true}"
            );
        })
        .unwrap();
    visual.run_until_parked();
    assert!(visual.debug_bounds("backup-pending-banner").is_none());
    assert!(visual.debug_bounds("backup-notice").is_some());
    let _ = std::fs::remove_dir_all(&source);
    let _ = std::fs::remove_dir_all(&target);
    let _ = std::fs::remove_dir_all(&destination);
}

#[gpui::test]
fn pages_never_repeat_an_element_id_for_screen_readers(cx: &mut TestAppContext) {
    let mut repeated = Vec::new();
    for section in Section::ALL {
        let window = tall_window(section, cx);
        window
            .update(cx, |_, window, cx| {
                window.activate_a11y();
                cx.notify();
            })
            .unwrap();
        cx.refresh().unwrap();
        cx.run_until_parked();
        window
            .update(cx, |_, window, _| {
                for id in window.repeated_element_ids() {
                    repeated.push(format!("{section:?}: {id}"));
                }
            })
            .unwrap();
    }
    assert!(repeated.is_empty(), "{repeated:#?}");
}

fn proactivity_bot(id: &str, name: &str) -> BotSetting {
    BotSetting {
        id: id.into(),
        name: name.into(),
        mascot: "ghost".into(),
        color: 0x4f8ef7,
        projects: vec!["native-code".into()],
        show: false,
        folders: false,
        archived: false,
        heartbeat_minutes: 30,
        max_active_sessions: 6,
    }
}

#[gpui::test]
fn proactivity_page_switches_topics_notices_sources_and_agents(cx: &mut TestAppContext) {
    let window = tall_window(Section::Proactivity, cx);
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    window
        .update(cx, |view, _, cx| {
            let mut settings = native_code_core::proactivity::Settings {
                enabled: true,
                ..Default::default()
            };
            view.ctx.bots = vec![
                proactivity_bot("bot-a", "Aria"),
                proactivity_bot("bot-b", "Bolt"),
            ];
            settings.set_lead("bot-a");
            settings.set_agent("bot-b", true);
            view.ctx.proactivity = settings;
            cx.notify();
        })
        .unwrap();
    visual.run_until_parked();
    for selector in [
        "settings-proactivity-master",
        "settings-toggle-proactivity-enabled",
        "settings-proactivity-tabs-topics",
        "settings-proactivity-tabs-following",
        "settings-proactivity-tabs-notices",
        "settings-proactivity-tabs-sources",
        "settings-proactivity-privacy",
        "settings-toggle-proactivity-topic-deadlines",
        "settings-toggle-proactivity-topic-replies",
        "settings-toggle-proactivity-topic-next-steps",
        "settings-toggle-proactivity-topic-ideas",
        "settings-select-proactivity-lead",
        "settings-toggle-proactivity-agent-bot-b",
    ] {
        assert!(
            visual.debug_bounds(selector).is_some(),
            "{selector} should be rendered on the Topics tab"
        );
    }
    assert!(
        visual
            .debug_bounds("settings-toggle-proactivity-agent-bot-a")
            .is_none(),
        "the lead is shown by the selector, not as a member switch"
    );
    click_selector(visual, "settings-toggle-proactivity-topic-ideas");
    window
        .update(cx, |view, _, _| {
            assert!(!view.ctx.proactivity.topics.ideas);
            assert!(view.ctx.proactivity.topics.deadlines);
        })
        .unwrap();
    click_selector(visual, "settings-toggle-proactivity-enabled");
    window
        .update(cx, |view, _, _| assert!(!view.ctx.proactivity.enabled))
        .unwrap();
    click_selector(visual, "settings-toggle-proactivity-enabled");
    window
        .update(cx, |view, _, _| assert!(view.ctx.proactivity.enabled))
        .unwrap();

    click_selector(visual, "settings-proactivity-tabs-notices");
    for selector in [
        "settings-toggle-proactivity-notices",
        "proactivity-from-earlier",
        "proactivity-from-later",
        "proactivity-to-earlier",
        "proactivity-to-later",
        "settings-proactivity-level-normal",
    ] {
        assert!(
            visual.debug_bounds(selector).is_some(),
            "{selector} should be rendered on the Notices tab"
        );
    }
    assert!(visual.debug_bounds("settings-proactivity-master").is_some());
    click_selector(visual, "proactivity-from-later");
    click_selector(visual, "settings-proactivity-level-quiet");
    window
        .update(cx, |view, _, _| {
            assert_eq!(view.ctx.proactivity.notices.from, "09:30");
            assert_eq!(view.ctx.proactivity.notices.to, "19:00");
            assert_eq!(
                view.ctx.proactivity.notices.level,
                native_code_core::proactivity::NoticeLevel::Quiet
            );
        })
        .unwrap();
    click_selector(visual, "proactivity-to-earlier");
    click_selector(visual, "settings-toggle-proactivity-notices");
    window
        .update(cx, |view, _, _| {
            assert_eq!(view.ctx.proactivity.notices.to, "18:30");
            assert!(!view.ctx.proactivity.notices.enabled);
        })
        .unwrap();

    click_selector(visual, "settings-proactivity-tabs-sources");
    for selector in [
        "settings-toggle-proactivity-source-chats",
        "settings-toggle-proactivity-source-memory",
        "settings-toggle-proactivity-source-email",
        "settings-toggle-proactivity-source-automations",
    ] {
        assert!(
            visual.debug_bounds(selector).is_some(),
            "{selector} should be rendered on the Sources tab"
        );
    }
    click_selector(visual, "settings-toggle-proactivity-source-email");
    window
        .update(cx, |view, _, _| {
            assert!(!view.ctx.proactivity.sources.email);
            assert!(view.ctx.proactivity.sources.chats);
        })
        .unwrap();

    // Agent selection: lead wins duplicates and members are optional.
    click_selector(visual, "settings-toggle-proactivity-agent-bot-b");
    window
        .update(cx, |view, _, _| {
            assert!(!view.ctx.proactivity.is_selected("bot-b"));
            assert!(view.ctx.proactivity.is_lead("bot-a"));
        })
        .unwrap();
    click_selector(visual, "settings-select-proactivity-lead");
    click_selector(visual, "settings-option-proactivity-lead-1");
    window
        .update(cx, |view, _, _| {
            assert!(view.ctx.proactivity.is_lead("bot-b"));
            assert!(view.ctx.proactivity.is_selected("bot-a"));
        })
        .unwrap();

    // Narrow windows still paint every control inside the page.
    visual.simulate_resize(size(px(520.), px(1200.)));
    visual.run_until_parked();
    let master = visual.debug_bounds("settings-proactivity-master").unwrap();
    assert!(master.right() <= px(520.));
    assert!(
        visual
            .debug_bounds("settings-toggle-proactivity-source-chats")
            .is_some()
    );
}

#[gpui::test]
fn proactivity_following_board_settles_filters_and_clears(cx: &mut TestAppContext) {
    use native_code_core::proactivity::{Board, Proposal, Status, Topic};
    let window = tall_window(Section::Proactivity, cx);
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    window
        .update(cx, |view, _, cx| {
            let mut settings = native_code_core::proactivity::Settings {
                enabled: true,
                ..Default::default()
            };
            view.ctx.bots = vec![
                proactivity_bot("bot-a", "Aria"),
                proactivity_bot("bot-b", "Bolt"),
            ];
            settings.set_lead("bot-a");
            settings.set_agent("bot-b", true);
            view.ctx.proactivity = settings;
            let item =
                |id: &str, agent: &str, topic: Topic, title: &str, status: Status| Proposal {
                    id: id.into(),
                    agent_id: agent.into(),
                    topic,
                    title: title.into(),
                    detail: "Concrete detail".into(),
                    key: format!("{id}-key"),
                    source: "Note: budget".into(),
                    created_at: 100,
                    updated_at: 100,
                    status,
                    ..Default::default()
                };
            view.ctx.proactivity_board = Board {
                pending: vec![
                    item(
                        "one",
                        "bot-a",
                        Topic::Deadlines,
                        "Budget due at 15:00",
                        Status::Pending,
                    ),
                    item(
                        "two",
                        "bot-b",
                        Topic::Ideas,
                        "Try a changelog",
                        Status::Pending,
                    ),
                    item(
                        "three",
                        "bot-a",
                        Topic::NextSteps,
                        "Plan launch",
                        Status::Pending,
                    ),
                ],
                history: vec![item(
                    "old",
                    "bot-b",
                    Topic::Replies,
                    "Did Maya answer?",
                    Status::Dismissed,
                )],
                ..Default::default()
            };
            cx.notify();
        })
        .unwrap();
    visual.run_until_parked();
    click_selector(visual, "settings-proactivity-tabs-following");
    for selector in [
        "settings-proactivity-following-tabs-pending",
        "settings-proactivity-following-tabs-history",
        "settings-select-proactivity-agent-filter",
        "proactivity-clear",
        "proactivity-item-one",
        "proactivity-item-two",
        "proactivity-done-one",
        "proactivity-dismiss-two",
        "proactivity-open-one",
    ] {
        assert!(
            visual.debug_bounds(selector).is_some(),
            "{selector} should be rendered in Following → Pending"
        );
    }
    assert!(
        visual.debug_bounds("proactivity-item-old").is_none(),
        "history stays on the History tab"
    );

    // Filtering by the first agent keeps only its pending follow-ups.
    click_selector(visual, "settings-select-proactivity-agent-filter");
    click_selector(visual, "settings-option-proactivity-agent-filter-1");
    assert!(visual.debug_bounds("proactivity-item-one").is_some());
    assert!(visual.debug_bounds("proactivity-item-two").is_none());
    click_selector(visual, "settings-select-proactivity-agent-filter");
    click_selector(visual, "settings-option-proactivity-agent-filter-0");
    assert!(visual.debug_bounds("proactivity-item-two").is_some());

    // Marking done moves the item to history and out of Pending.
    click_selector(visual, "proactivity-done-one");
    window
        .update(cx, |view, _, _| {
            let board = &view.ctx.proactivity_board;
            assert!(board.pending.iter().all(|item| item.id != "one"));
            assert_eq!(board.history[0].id, "one");
            assert_eq!(board.history[0].status, Status::Done);
        })
        .unwrap();
    visual.run_until_parked();
    assert!(visual.debug_bounds("proactivity-item-one").is_none());

    // History lists what was done or dismissed, newest first.
    click_selector(visual, "settings-proactivity-following-tabs-history");
    assert!(visual.debug_bounds("proactivity-item-one").is_some());
    assert!(visual.debug_bounds("proactivity-item-old").is_some());
    assert!(visual.debug_bounds("proactivity-done-one").is_none());
    assert!(visual.debug_bounds("proactivity-open-one").is_some());

    // Clear asks first, can be cancelled, then empties history.
    click_selector(visual, "proactivity-clear");
    assert!(visual.debug_bounds("proactivity-clear-confirm").is_some());
    click_selector(visual, "proactivity-clear-cancel");
    assert!(visual.debug_bounds("proactivity-clear-confirm").is_none());
    assert!(visual.debug_bounds("proactivity-item-one").is_some());
    click_selector(visual, "proactivity-clear");
    click_selector(visual, "proactivity-clear-confirm");
    window
        .update(cx, |view, _, _| {
            assert!(view.ctx.proactivity_board.history.is_empty());
            assert_eq!(view.ctx.proactivity_board.pending.len(), 2);
        })
        .unwrap();
    visual.run_until_parked();
    assert!(visual.debug_bounds("proactivity-empty-history").is_some());

    // Clearing pending removes only pending follow-ups.
    click_selector(visual, "settings-proactivity-following-tabs-pending");
    click_selector(visual, "proactivity-dismiss-two");
    window
        .update(cx, |view, _, _| {
            assert_eq!(view.ctx.proactivity_board.pending.len(), 1);
            assert_eq!(
                view.ctx.proactivity_board.history[0].status,
                Status::Dismissed
            );
        })
        .unwrap();
    visual.run_until_parked();
    assert!(visual.debug_bounds("proactivity-item-two").is_none());
    assert!(visual.debug_bounds("proactivity-item-three").is_some());
    click_selector(visual, "proactivity-clear");
    click_selector(visual, "proactivity-clear-confirm");
    window
        .update(cx, |view, _, _| {
            assert!(view.ctx.proactivity_board.pending.is_empty())
        })
        .unwrap();
    visual.run_until_parked();
    assert!(visual.debug_bounds("proactivity-empty-pending").is_some());
}

#[gpui::test]
fn proactivity_is_searchable_and_opens_the_matching_tab(cx: &mut TestAppContext) {
    let window = window(Section::General, cx);
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    let results = model::search("proactivity", "");
    assert!(
        results
            .iter()
            .any(|result| result.section == Section::Proactivity),
        "settings search should surface the Proactivity page"
    );
    window
        .update(cx, |view, _, cx| {
            view.ctx.proactivity = native_code_core::proactivity::Settings {
                enabled: true,
                ..Default::default()
            };
            view.reveal(Section::Proactivity, "proactivity-notices-enabled", cx);
        })
        .unwrap();
    visual.run_until_parked();
    assert!(
        visual
            .debug_bounds("settings-toggle-proactivity-notices")
            .is_some(),
        "revealing a notice row switches to the Notices tab"
    );
    assert!(
        visual
            .debug_bounds("settings-toggle-proactivity-topic-ideas")
            .is_none(),
        "only the revealed tab's rows stay on screen"
    );
    window
        .update(cx, |view, _, cx| {
            view.reveal(Section::Proactivity, "proactivity-following", cx);
        })
        .unwrap();
    visual.run_until_parked();
    assert!(
        visual
            .debug_bounds("settings-proactivity-following-tabs-pending")
            .is_some(),
        "revealing a Following row switches to the Following tab"
    );
}
