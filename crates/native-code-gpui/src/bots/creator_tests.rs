//! GPUI tests for the "Describe your Bot" flow and ready-made team packs:
//! editable preview before creating anything, preview before applying, and
//! clear suffix naming instead of overwriting.

use super::*;
use gpui::{TestAppContext, WindowHandle};
use native_code_core::bot;
use native_code_core::store::Store;
use std::sync::{Arc, Mutex};

struct Setup {
    window: WindowHandle<Shell>,
    manager: Entity<Bots>,
    root: PathBuf,
    #[allow(dead_code)]
    store: Database,
}

fn setup(cx: &mut TestAppContext) -> Setup {
    let dir = std::env::temp_dir().join(format!("native-creator-{}", bot::new_id()));
    std::fs::create_dir_all(&dir).unwrap();
    let cwd = dir.to_string_lossy().to_string();
    let store = Arc::new(Mutex::new(Store::open(&dir.join("native.sqlite")).unwrap()));
    let db = store.clone();
    let cwd2 = cwd;
    let window = cx.update(|cx| {
        cx.open_window(Default::default(), |_, cx| {
            cx.new(|cx| Shell::new(db, Vec::new(), cwd2, None, cx))
        })
        .unwrap()
    });
    cx.run_until_parked();
    let manager = window
        .update(cx, |shell, _, _| shell.bot_manager())
        .unwrap();
    let root = cx.update(|cx| manager.read(cx).root.clone());
    Setup {
        window,
        manager,
        root,
        store,
    }
}

fn open_creator(cx: &mut TestAppContext, s: &Setup, tab: CreatorTab) {
    s.window
        .update(cx, |_, window, cx| {
            s.manager
                .update(cx, |manager, cx| manager.open_creator(tab, window, cx));
        })
        .unwrap();
}

#[gpui::test]
fn describe_flow_creates_only_after_editing_and_confirming(cx: &mut TestAppContext) {
    let s = setup(cx);
    open_creator(cx, &s, CreatorTab::Describe);
    let visual = &mut gpui::VisualTestContext::from_window(s.window.into(), cx);
    visual.run_until_parked();
    visual.refresh().unwrap();
    assert!(visual.debug_bounds("bot-creator-dialog").is_some());
    assert!(visual.debug_bounds("describe-prompt").is_some());
    assert!(visual.debug_bounds("describe-generate").is_some());
    assert_eq!(s.manager.read_with(visual, |m, _| m.roster.bots.len()), 0);

    let prompt = s.manager.read_with(visual, |m, _| {
        m.creator.as_ref().unwrap().describe.prompt.clone()
    });
    prompt.update(visual, |input, cx| {
        input.set_text(
            "A release manager named Nova who drafts changelogs and verifies versions.".into(),
            cx,
        )
    });
    visual.run_until_parked();
    visual.refresh().unwrap();
    let generate = visual.debug_bounds("describe-generate").unwrap();
    visual.simulate_click(generate.center(), Default::default());
    visual.run_until_parked();
    visual.refresh().unwrap();

    assert!(visual.debug_bounds("describe-review").is_some());
    assert!(visual.debug_bounds("describe-name").is_some());
    assert!(visual.debug_bounds("describe-role").is_some());
    assert!(visual.debug_bounds("describe-instructions").is_some());
    assert!(visual.debug_bounds("describe-create").is_some());
    assert_eq!(
        s.manager.read_with(visual, |m, _| m.roster.bots.len()),
        0,
        "generating and reviewing a draft never creates a Bot"
    );
    s.manager.read_with(visual, |m, cx| {
        let card = m.creator.as_ref().unwrap().describe.draft.as_ref().unwrap();
        assert_eq!(card.name.read(cx).content.to_string(), "Nova");
        assert_eq!(card.mascot, "rocket");
        assert_eq!(card.color, 0xef8c39);
        assert!(
            card.instructions
                .read(cx)
                .content
                .to_string()
                .contains("drafts changelogs")
        );
    });

    // Edit the review card: name, avatar and color.
    let name = s.manager.read_with(visual, |m, _| {
        m.creator
            .as_ref()
            .unwrap()
            .describe
            .draft
            .as_ref()
            .unwrap()
            .name
            .clone()
    });
    name.update(visual, |input, cx| {
        input.set_text("Nova Prime".into(), cx);
    });
    let mascot = visual.debug_bounds("describe-mascot-star").unwrap();
    visual.simulate_click(mascot.center(), Default::default());
    let swatch = visual.debug_bounds("describe-color-8b63e9").unwrap();
    visual.simulate_click(swatch.center(), Default::default());
    visual.run_until_parked();
    visual.refresh().unwrap();
    assert_eq!(
        s.manager.read_with(visual, |m, _| m.roster.bots.len()),
        0,
        "edits are still only a draft"
    );
    s.manager.read_with(visual, |m, _| {
        let card = m.creator.as_ref().unwrap().describe.draft.as_ref().unwrap();
        assert_eq!(card.mascot, "star");
        assert_eq!(card.color, 0x8b63e9);
    });

    let create = visual.debug_bounds("describe-create").unwrap();
    visual.simulate_click(create.center(), Default::default());
    visual.run_until_parked();
    visual.refresh().unwrap();
    assert!(visual.debug_bounds("bot-creator-dialog").is_none());
    let roster = s.manager.read_with(visual, |m, _| m.roster.clone());
    assert_eq!(roster.bots.len(), 1);
    let created = &roster.bots[0];
    assert_eq!(created.name, "Nova Prime");
    assert_eq!(created.mascot, "star");
    assert_eq!(created.color, 0x8b63e9);
    assert!(created.role.contains("release manager"));
    let soul = bot::files::load(&s.root, &created.id, None)
        .unwrap()
        .soul
        .unwrap_or_default();
    assert!(soul.contains("drafts changelogs"));
    let created_id = created.id.clone();
    s.manager.read_with(visual, |m, _| {
        assert_eq!(m.active.as_deref(), Some(created_id.as_str()))
    });
}

#[gpui::test]
fn team_packs_preview_then_apply_creates_room_and_never_overwrites(cx: &mut TestAppContext) {
    let s = setup(cx);
    open_creator(cx, &s, CreatorTab::Packs);
    let visual = &mut gpui::VisualTestContext::from_window(s.window.into(), cx);
    visual.run_until_parked();
    visual.refresh().unwrap();
    assert!(visual.debug_bounds("bot-creator-dialog").is_some());
    for id in ["devops", "email", "research", "release", "support"] {
        let selector: &'static str = Box::leak(format!("team-pack-{id}").into_boxed_str());
        assert!(
            visual.debug_bounds(selector).is_some(),
            "team pack card {id} is rendered"
        );
    }
    assert!(visual.debug_bounds("pack-preview").is_some());
    assert!(visual.debug_bounds("pack-bot-0").is_some());
    assert!(visual.debug_bounds("pack-room-name").is_some());
    assert!(visual.debug_bounds("pack-room-instructions").is_some());
    assert_eq!(
        s.manager.read_with(visual, |m, _| m.roster.bots.len()),
        0,
        "opening team packs creates nothing"
    );

    let release = visual.debug_bounds("team-pack-release").unwrap();
    visual.simulate_click(release.center(), Default::default());
    visual.run_until_parked();
    visual.refresh().unwrap();
    s.manager.read_with(visual, |m, _| {
        assert_eq!(m.creator.as_ref().unwrap().packs.selected, "release");
    });
    assert!(visual.debug_bounds("pack-bot-2").is_some());
    let preview = s.manager.read_with(visual, |m, _| {
        m.creator.as_ref().unwrap().packs.preview.clone().unwrap()
    });
    assert_eq!(preview.room.name, "Release Crew");
    assert_eq!(preview.room.lead, "Captain");
    assert_eq!(preview.template.bots.len(), 3);
    assert_eq!(
        s.manager.read_with(visual, |m, _| m.roster.groups.len()),
        0,
        "previewing a pack creates no room"
    );

    let apply = visual.debug_bounds("pack-apply").unwrap();
    visual.simulate_click(apply.center(), Default::default());
    visual.run_until_parked();
    visual.refresh().unwrap();
    assert!(visual.debug_bounds("bot-creator-dialog").is_none());
    let roster = s.manager.read_with(visual, |m, _| m.roster.clone());
    assert_eq!(roster.bots.len(), 3);
    assert_eq!(roster.groups.len(), 1);
    let group = &roster.groups[0];
    assert_eq!(group.name, "Release Crew");
    assert_eq!(group.bot_ids.len(), 3);
    let lead = roster.get(&group.bot_ids[0]).unwrap();
    assert_eq!(lead.name, "Captain");
    assert_eq!(group.lead_bot_id.as_deref(), Some(lead.id.as_str()));
    assert!(group.instructions.contains("go/no-go"));
    for bot_id in &group.bot_ids {
        let soul = bot::files::load(&s.root, bot_id, None)
            .unwrap()
            .soul
            .unwrap_or_default();
        assert!(soul.contains("## Standing instructions"));
    }
    let group_id = group.id.clone();
    s.manager.read_with(visual, |m, _| {
        assert_eq!(m.active_room.as_deref(), Some(group_id.as_str()))
    });
    assert!(visual.debug_bounds("room-view").is_some());

    // Applying again previews a clearly suffixed room and Bots; Cancel writes nothing.
    open_creator(cx, &s, CreatorTab::Packs);
    visual.run_until_parked();
    visual.refresh().unwrap();
    let release = visual.debug_bounds("team-pack-release").unwrap();
    visual.simulate_click(release.center(), Default::default());
    visual.run_until_parked();
    visual.refresh().unwrap();
    let preview = s.manager.read_with(visual, |m, _| {
        m.creator.as_ref().unwrap().packs.preview.clone().unwrap()
    });
    assert_eq!(preview.room.name, "Release Crew 2");
    let names: Vec<String> = preview
        .template
        .bots
        .iter()
        .map(|bot| bot.final_name.clone())
        .collect();
    assert_eq!(names, vec!["Captain 2", "Notes 2", "Gatekeeper 2"]);
    let cancel = visual.debug_bounds("creator-cancel").unwrap();
    visual.simulate_click(cancel.center(), Default::default());
    visual.run_until_parked();
    visual.refresh().unwrap();
    assert!(visual.debug_bounds("bot-creator-dialog").is_none());
    assert_eq!(s.manager.read_with(visual, |m, _| m.roster.bots.len()), 3);
    assert_eq!(s.manager.read_with(visual, |m, _| m.roster.groups.len()), 1);
}

#[gpui::test]
fn empty_sidebar_offers_both_creation_flows_and_escape_dismisses(cx: &mut TestAppContext) {
    let s = setup(cx);
    let visual = &mut gpui::VisualTestContext::from_window(s.window.into(), cx);
    visual.run_until_parked();
    visual.refresh().unwrap();
    let describe = visual
        .debug_bounds("describe-bot")
        .expect("empty state offers Describe your Bot");
    visual.simulate_click(describe.center(), Default::default());
    visual.run_until_parked();
    visual.refresh().unwrap();
    assert!(visual.debug_bounds("bot-creator-dialog").is_some());
    assert!(visual.debug_bounds("describe-prompt").is_some());
    assert_eq!(s.manager.read_with(visual, |m, _| m.roster.bots.len()), 0);
    visual.simulate_keystrokes("escape");
    visual.run_until_parked();
    visual.refresh().unwrap();
    assert!(
        visual.debug_bounds("bot-creator-dialog").is_none(),
        "Escape closes the flow without creating anything"
    );
    assert_eq!(s.manager.read_with(visual, |m, _| m.roster.bots.len()), 0);

    let packs = visual
        .debug_bounds("team-packs")
        .expect("empty state offers Team packs");
    visual.simulate_click(packs.center(), Default::default());
    visual.run_until_parked();
    visual.refresh().unwrap();
    assert!(visual.debug_bounds("bot-creator-dialog").is_some());
    assert!(visual.debug_bounds("pack-preview").is_some());
    let cancel = visual.debug_bounds("creator-cancel").unwrap();
    visual.simulate_click(cancel.center(), Default::default());
    visual.run_until_parked();
    visual.refresh().unwrap();
    assert!(visual.debug_bounds("bot-creator-dialog").is_none());
    assert_eq!(s.manager.read_with(visual, |m, _| m.roster.groups.len()), 0);
}
