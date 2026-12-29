use super::*;

fn origin(session: i64) -> Origin {
    Origin {
        session,
        title: format!("Thread {session}"),
        project: "/project".into(),
        provider: "claude".into(),
        bot: None,
    }
}

fn bot_origin(session: i64) -> Origin {
    Origin {
        bot: Some(BotRef {
            id: "bot-1".into(),
            name: "Ada".into(),
        }),
        ..origin(session)
    }
}

fn approval(session: i64, id: &str, can_remember: bool) -> Item {
    Item::approval(
        origin(session),
        &Approval {
            id: id.into(),
            title: "Run cargo build?".into(),
            detail: "cargo build".into(),
            can_remember,
        },
    )
}

fn ask(session: i64) -> Item {
    Item::ask(
        origin(session),
        &PendingAskView {
            id: "ask_1".into(),
            session,
            title: "The agent has a question".into(),
            description: String::new(),
            items: vec![crate::interact::AskItem {
                id: "db".into(),
                prompt: "Which database?".into(),
                description: String::new(),
                kind: AskKind::Select,
                multiple: false,
                allow_custom: false,
                required: true,
                placeholder: None,
                options: vec![crate::interact::AskOption {
                    id: "o1".into(),
                    label: "SQLite".into(),
                    description: String::new(),
                }],
            }],
            created_ms: 5_000,
        },
    )
}

fn row(role: &str, text: &str) -> Row {
    Row {
        role: role.into(),
        text: text.into(),
        first: true,
        sent_at: None,
    }
}

const GRANTED: Actor = Actor::Agent {
    session: 0,
    may_grant: true,
};
const PLAIN: Actor = Actor::Agent {
    session: 0,
    may_grant: false,
};

#[test]
fn board_keeps_the_first_seen_time_and_reports_what_changed() {
    let mut board = Board::default();
    assert!(!board.ready());
    let delta = board.sync(vec![approval(1, "a", false)], 1_000);
    assert_eq!(delta.added, ["provider:1:a"]);
    assert!(delta.changed && board.ready());
    let revision = board.revision();

    let delta = board.sync(vec![approval(1, "a", false)], 9_000);
    assert!(!delta.changed && delta.added.is_empty());
    assert_eq!(board.items()[0].since_ms, 1_000);
    assert_eq!(board.revision(), revision);

    let delta = board.sync(vec![ask(2)], 9_000);
    assert_eq!(delta.removed, ["provider:1:a"]);
    assert_eq!(delta.added, ["ask_user:2:ask_1"]);
    assert_eq!(board.revision(), revision + 1);
}

#[test]
fn an_empty_first_read_still_marks_the_board_ready() {
    let mut board = Board::default();
    assert!(board.sync(Vec::new(), 0).changed);
    assert!(board.ready() && board.is_empty());
    assert!(!board.sync(Vec::new(), 1).changed);
}

#[test]
fn a_resolved_item_stays_hidden_until_its_source_drops_it() {
    let mut board = Board::default();
    board.sync(vec![approval(1, "a", false)], 1_000);
    board.resolve("provider:1:a");
    assert!(board.is_empty());
    assert!(board
        .sync(vec![approval(1, "a", false)], 2_000)
        .added
        .is_empty());
    assert!(board.is_empty());
    board.sync(Vec::new(), 3_000);
    // The provider reusing the id is a new request.
    assert_eq!(
        board.sync(vec![approval(1, "a", false)], 4_000).added.len(),
        1
    );
}

#[test]
fn items_group_by_bot_or_thread_with_the_longest_wait_first() {
    let mut board = Board::default();
    let mut newer = approval(7, "n", false);
    newer.since_ms = 9_000;
    let mut first_card = Item::card(
        bot_origin(3),
        &PendingCard {
            id: "c1".into(),
            options: vec!["Yes".into()],
            context: "Done.\nShip it?".into(),
            sent_at: Some(1_000),
        },
    );
    first_card.since_ms = 1_000;
    let mut second = approval(4, "s", false);
    second.origin = bot_origin(4);
    second.since_ms = 20_000;
    board.sync(vec![newer, second, first_card], 30_000);
    let groups = board.groups();
    assert_eq!(groups.len(), 2);
    assert_eq!(groups[0].label, "Ada");
    assert_eq!(groups[0].items.len(), 2);
    assert_eq!(groups[0].items[0].title, "Ship it?");
    assert_eq!(groups[1].label, "Thread 7");
    assert_eq!(
        board.ordered()[2].request_id,
        "n",
        "a group's items stay together"
    );
}

#[test]
fn only_choices_below_the_users_last_reply_are_pending() {
    let choices =
        |id: &str| json!({"id": id, "type": "choices", "options": ["Yes", "No"]}).to_string();
    let rows = vec![
        row("assistant", "Old question"),
        row("bot-card", &choices("old")),
        row("user", "Yes"),
        row("assistant", "Deploy now?"),
        row("bot-card", &choices("open")),
        row("user", "[Heartbeat] check"),
        row(
            "bot-card",
            &json!({"id": "gone", "type": "choices", "options": ["x"], "dismissed": true})
                .to_string(),
        ),
        row(
            "bot-card",
            &json!({"id": "pr", "type": "pr", "number": 1}).to_string(),
        ),
    ];
    let pending = pending_cards(&rows);
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].id, "open");
    assert_eq!(pending[0].context, "Deploy now?");
}

#[test]
fn the_user_may_take_every_applicable_action() {
    let item = approval(1, "a", true);
    for action in [Action::Allow, Action::AllowSession, Action::Deny] {
        assert!(authorize(&item, &action, Actor::User).is_ok());
    }
    assert!(authorize(&item, &Action::Dismiss, Actor::User).is_err());
    assert!(authorize(&approval(1, "a", false), &Action::AllowSession, Actor::User).is_err());
}

#[test]
fn agents_cannot_grant_without_the_users_opt_in() {
    let item = approval(1, "a", true);
    assert_eq!(actions_for(&item, PLAIN), ["deny"]);
    assert_eq!(actions_for(&item, GRANTED), ["allow", "deny"]);
    let error = authorize(&item, &Action::Allow, PLAIN).unwrap_err();
    assert!(error.contains("Settings"), "{error}");
    assert!(authorize(&item, &Action::AllowSession, GRANTED).is_err());

    let question = ask(2);
    assert_eq!(actions_for(&question, PLAIN), ["dismiss"]);
    let answer = Action::Answer(vec![vec!["SQLite".into()]]);
    assert!(authorize(&question, &answer, PLAIN).is_err());
    assert!(authorize(&question, &answer, GRANTED).is_ok());
}

#[test]
fn an_agent_never_resolves_its_own_request() {
    let own = Actor::Agent {
        session: 1,
        may_grant: true,
    };
    let item = approval(1, "a", false);
    assert!(actions_for(&item, own).is_empty());
    assert!(authorize(&item, &Action::Deny, own).is_err());
}

#[test]
fn a_secret_can_only_be_denied_through_the_api() {
    let item = Item::secret(
        origin(1),
        &PendingRequestView {
            id: "req".into(),
            session: 1,
            name: "GitHub token".into(),
            kind: crate::vault::EntryKind::Token,
            description: String::new(),
            reason: "Open the PR".into(),
            scope: crate::vault::Scope::Global,
            created_ms: 1,
            suggested_ttl_seconds: 600,
            suggested_env_name: None,
            machine: None,
        },
    );
    assert_eq!(actions_for(&item, GRANTED), ["deny"]);
    for action in [Action::Allow, Action::Answer(vec![vec!["x".into()]])] {
        assert!(authorize(&item, &action, Actor::User)
            .unwrap_err()
            .contains("Vault card"));
    }
}

#[test]
fn answers_must_fit_the_questions() {
    let item = ask(1);
    let answer = |values: Vec<Vec<&str>>| {
        authorize(
            &item,
            &Action::Answer(
                values
                    .into_iter()
                    .map(|list| list.into_iter().map(str::to_owned).collect())
                    .collect(),
            ),
            Actor::User,
        )
    };
    assert!(answer(vec![vec!["SQLite"]]).is_ok());
    assert!(answer(vec![vec!["Oracle"]]).is_err());
    assert!(answer(vec![vec!["SQLite", "SQLite"]]).is_err());
    assert!(answer(vec![Vec::new()]).is_err());
    assert!(answer(vec![vec!["SQLite"], vec!["x"]]).is_err());
}

#[test]
fn resolve_input_reads_every_answer_shape() {
    let item = ask(1);
    let expected = Action::Answer(vec![vec!["SQLite".into()]]);
    for answers in [
        json!("SQLite"),
        json!(["SQLite"]),
        json!([["SQLite"]]),
        json!({"db": "SQLite"}),
    ] {
        let input = json!({"action": "answer", "answers": answers});
        assert_eq!(parse_action(&item, &input).unwrap(), expected, "{input}");
    }
    assert!(parse_action(
        &item,
        &json!({"action": "answer", "answers": {"nope": "a"}})
    )
    .is_err());
    assert!(parse_action(&item, &json!({"action": "choose"})).is_err());
    assert!(parse_action(&item, &json!({"action": "run"})).is_err());
    assert_eq!(
        parse_action(&item, &json!({"action": "approve"})).unwrap(),
        Action::Allow
    );
}

#[test]
fn listing_filters_scopes_and_says_what_the_caller_may_do() {
    let mut board = Board::default();
    let mut bot_item = approval(2, "b", false);
    bot_item.origin = bot_origin(2);
    board.sync(vec![approval(1, "a", false), bot_item, ask(3)], 10_000);
    let list = |input: Value| {
        list_json(
            &board,
            &Filter::parse(&input).unwrap(),
            |_| PLAIN,
            12_000,
            |item| item.origin.session != 3,
        )
    };
    let all = list(json!({}));
    assert_eq!(all["total"], 2);
    assert_eq!(all["items"][0]["actions"], json!(["deny"]));
    assert_eq!(all["items"][0]["ageSeconds"], 2);
    assert_eq!(list(json!({"botId": "bot-1"}))["total"], 1);
    assert_eq!(list(json!({"sessionId": "1"}))["total"], 1);
    assert_eq!(list(json!({"kind": "question"}))["total"], 0);
    assert_eq!(
        list(json!({"limit": 1}))["items"].as_array().unwrap().len(),
        1
    );
    assert!(Filter::parse(&json!({"kind": "nope"})).is_err());
}

#[test]
fn ages_read_compactly() {
    assert_eq!(age_label(1_000, 30_000), "now");
    assert_eq!(age_label(0, 240_000), "4m");
    assert_eq!(age_label(0, 7_200_000), "2h");
    assert_eq!(age_label(0, 3 * 86_400_000), "3d");
}
