//! What a machine may ask of this computer, with real services in a temporary
//! folder. The machine is whatever calls `answer`.
use super::*;
use crate::runtime::remote::tests::Directory;
use native_code_core::vault::{KeyMode, RequestDecision, VaultService};

const SECRET: &str = "the-users-deploy-key";

struct Desk {
    vault: Arc<VaultService>,
    image: Arc<image::ImageService>,
    context: Context,
    _root: Directory,
}

fn desk() -> Desk {
    desk_granting(|_, _| {})
}

/// A desk that also grants what `grant` adds to the services of one turn.
fn desk_granting(grant: impl FnOnce(&Directory, &mut Own)) -> Desk {
    let root = Directory::new();
    let store = root.store();
    let summary = {
        let store = locked(&store).unwrap();
        let project = store
            .remember_remote_project("mac", &json!({"id":"p","cwd":"/Users/ada/app"}))
            .unwrap();
        store.create("claude", &project.key).unwrap()
    };
    let vault = Arc::new(VaultService::start(root.0.join("vault")).unwrap());
    vault
        .initialize(KeyMode::Passphrase, Some("fixture-passphrase"))
        .unwrap();
    let image = Arc::new(image::ImageService::start(root.0.join("images")).unwrap());
    let capabilities = native_code_core::capabilities::resolve(
        Default::default(),
        Default::default(),
        Default::default(),
    );
    let mut own = Own {
        vault: Some(vault.clone()),
        image: Some(image.clone()),
        ..Default::default()
    };
    grant(&root, &mut own);
    let context = Context::new(
        store,
        summary,
        "mac".into(),
        "MacBook".into(),
        &Settings::default(),
        capabilities,
        own,
    );
    Desk {
        vault,
        image,
        context,
        _root: root,
    }
}

fn approve(desk: &Desk) -> Value {
    let context = desk.context.clone();
    let asked = std::thread::spawn(move || {
        context.answer(
            VAULT,
            &json!({"tool":"vault_request","arguments":{
                "name":"Deploy key","kind":"api_key","reason":"Publish the site",
                "env_name":"DEPLOY_KEY","scope":"project","wait_seconds":30,
            }}),
        )
    });
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    let pending = loop {
        if let Some(pending) = desk.vault.pending_requests().pop() {
            break pending;
        }
        assert!(std::time::Instant::now() < deadline, "no request");
        std::thread::sleep(Duration::from_millis(5));
    };
    assert_eq!(pending.session, desk.context.summary.id);
    assert_eq!(pending.machine.as_deref(), Some("MacBook"));
    desk.vault
        .resolve_request(
            &pending.id,
            RequestDecision::Approve {
                value: SECRET.into(),
                save: false,
                ttl_seconds: 600,
                env_name: "DEPLOY_KEY".into(),
            },
        )
        .unwrap();
    let answer = asked.join().unwrap().unwrap();
    let answer = answer.as_str().unwrap();
    assert!(!answer.contains(SECRET));
    serde_json::from_str(answer).unwrap()
}

#[test]
fn a_secret_leaves_only_for_an_approved_handle_of_the_running_turn() {
    let desk = desk();
    let release = |handle: &Value| {
        desk.context
            .answer(VAULT_SECRET, &json!({"handle":handle,"envName":null}))
    };
    assert!(release(&json!("vault_guess")).is_err());
    let handle = approve(&desk)["handle"].clone();
    let secret = release(&handle).unwrap();
    assert_eq!(secret, json!({"value":SECRET,"envName":"DEPLOY_KEY"}));

    // Another session's turn cannot use it, nor run anything on this computer.
    let mut other = desk.context.clone();
    other.summary.id -= 1;
    assert!(
        other
            .answer(VAULT_SECRET, &json!({"handle":handle}))
            .is_err()
    );
    let exec = json!({"tool":"vault_exec","arguments":{"handle":handle,"command":"whoami"}});
    assert!(
        desk.context
            .answer(VAULT, &exec)
            .unwrap_err()
            .contains("not here")
    );

    desk.context.end();
    assert!(release(&handle).unwrap_err().contains("over"));
    assert!(
        desk.vault
            .release(desk.context.summary.id, handle.as_str().unwrap(), None)
            .is_err(),
        "the turn's end revokes its handles"
    );
}

#[test]
fn a_turn_ending_takes_back_the_question_it_was_asking() {
    let desk = desk();
    let context = desk.context.clone();
    let asked = std::thread::spawn(move || {
        context.answer(
            INTERACT,
            &json!({"tool":"ask_user","arguments":{"questions":[{
                "id":"key","type":"secret","label":"Deploy key","reason":"Publish the site",
            }]}}),
        )
    });
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while desk.vault.pending_requests().is_empty() && !asked.is_finished() {
        assert!(std::time::Instant::now() < deadline, "no request");
        std::thread::sleep(Duration::from_millis(5));
    }
    let pending = desk.vault.pending_requests();
    assert_eq!(pending[0].machine.as_deref(), Some("MacBook"));
    desk.context.end();
    assert!(desk.vault.pending_requests().is_empty());
    assert!(!format!("{:?}", asked.join().unwrap()).contains("\"handle\""));
}

/// The approval card of `session` that is waiting on the question broker.
fn approval_card(session: i64) -> native_code_core::interact::PendingAskView {
    use native_code_core::interact::ask_service;
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    loop {
        let found = ask_service()
            .pending_requests()
            .into_iter()
            .find(|view| view.session == session && view.title.starts_with("Allow Slack: "));
        if let Some(found) = found {
            return found;
        }
        assert!(std::time::Instant::now() < deadline, "no approval card");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn a_connected_app_write_waits_for_the_user_here_and_ends_with_the_turn() {
    use native_code_core::interact::{AskDecision, ask_service};
    let _guard = crate::conversation::interaction::INTERACT_TEST_LOCK
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    let desk = desk_granting(|root, own| {
        own.connectors = Some(Arc::new(
            native_code_core::connectors::ConnectorsService::start(root.0.join("connectors"))
                .unwrap(),
        ));
    });
    assert!(desk.context.services.contains(&CONNECTORS));
    let session = desk.context.summary.id;
    let write = json!({"tool":"connectors_execute","arguments":{
        "tool_slug":"SLACK_SEND_MESSAGE","arguments":{"channel":"C1"},"confirm":true
    }});
    let ask = || {
        let context = desk.context.clone();
        let write = write.clone();
        std::thread::spawn(move || context.answer(CONNECTORS, &write))
    };

    // The machine's write opens its approval card here, under this session,
    // and waits: the old flag does not skip it.
    let asking = ask();
    let card = approval_card(session);
    assert_eq!(card.title, "Allow Slack: send message?");
    ask_service()
        .resolve_request(
            &card.id,
            AskDecision::Answer {
                answers: vec![vec!["Deny".to_owned()]],
            },
        )
        .unwrap();
    let denied = asking.join().unwrap().unwrap_err();
    assert!(
        denied.starts_with("NOT EXECUTED: SLACK_SEND_MESSAGE. The user denied it."),
        "{denied}"
    );

    // The end of the turn takes the waiting card back: a late Allow cannot
    // run anything, and nothing of this session stays pending.
    let asking = ask();
    approval_card(session);
    desk.context.end();
    let ended = asking.join().unwrap().unwrap_err();
    assert!(
        ended.contains("The turn ended before the user answered"),
        "{ended}"
    );
    assert!(
        ask_service()
            .pending_requests()
            .iter()
            .all(|view| view.session != session)
    );
    assert!(
        desk.context
            .answer(CONNECTORS, &json!({"tool":"connectors_docs"}))
            .unwrap_err()
            .contains("over")
    );
}

#[test]
fn a_machine_copies_the_pictures_its_turn_made_and_no_other_file() {
    let desk = desk();
    let mut png = std::io::Cursor::new(Vec::new());
    ::image::RgbaImage::from_fn(64, 64, |x, y| ::image::Rgba([x as u8, y as u8, 9, 255]))
        .write_to(&mut png, ::image::ImageFormat::Png)
        .unwrap();
    let made = desk
        .image
        .store_generated(
            png.into_inner(),
            None,
            image::Provider::ALL[0],
            "fixture",
            "64x64",
        )
        .unwrap();
    let part = |id: &str| {
        desk.context
            .answer(IMAGE_FILE, &json!({"id":id,"offset":0}))
    };
    assert!(part(&made.id).is_err(), "not one of this turn's");
    unpoison(&desk.context.held.images).insert(made.id.clone());
    let answer = part(&made.id).unwrap();
    let bytes = std::fs::read(&made.path).unwrap();
    assert_eq!(answer["size"], bytes.len());
    assert_eq!(
        STANDARD.decode(answer["data"].as_str().unwrap()).unwrap(),
        bytes
    );
    assert!(part("../../native.db").is_err());

    // A path in an edit names a file there, so none is opened here.
    let local = made.path.clone();
    let edit = desk.context.answer(
        IMAGE,
        &json!({"tool":"edit_image","arguments":{"prompt":"x","image":local}}),
    );
    assert!(edit.is_err());
}

#[test]
fn a_session_uses_what_it_was_granted_and_an_old_host_what_it_knows() {
    let mut desk = desk();
    let names = |context: &Context| context.services.clone();
    assert_eq!(names(&desk.context), [INTERACT, ARTIFACT, VAULT, IMAGE]);
    for denied in [SANDBOX, MCP, DESKTOP, PC, EMAIL, "anything"] {
        let error = desk
            .context
            .answer(denied, &json!({"tool":"sandbox_providers","arguments":{}}))
            .unwrap_err();
        assert!(error.contains("may not use"), "{denied}: {error}");
    }
    desk.context
        .limit_to(&json!({"capabilities":["bridge","bridge.tools"]}));
    assert!(names(&desk.context).contains(&VAULT));
    desk.context.limit_to(&json!({"capabilities":["bridge"]}));
    assert_eq!(names(&desk.context), [INTERACT, ARTIFACT]);
    assert!(
        desk.context
            .answer(VAULT_SECRET, &json!({"handle":"x"}))
            .unwrap_err()
            .contains("may not use")
    );
}
