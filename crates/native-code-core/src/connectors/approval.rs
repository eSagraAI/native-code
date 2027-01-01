//! Human approval for connector write actions. An agent cannot approve its
//! own writes: the session turn pauses on a card from the question broker
//! ([`crate::interact`]), the same card users answer in the conversation and
//! in "Needs you". Deny, cancel, timeout, a failed question or the end of the
//! turn all mean nothing was executed.
use super::service::write_verb;
use crate::interact::{
    AskDecision, AskInput, AskItem, AskKind, AskOption, AskService, DEFAULT_WAIT_SECONDS,
};
use crate::tool::{ToolCall, ToolState};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
    time::{Duration, Instant},
};

/// The user allows this one call; the next write asks again.
pub(crate) const ALLOW: &str = "Allow once";
pub(crate) const DENY: &str = "Deny";
/// Identifies the approval item on the card and its answer.
pub(crate) const ITEM_ID: &str = "connectors_approval";
/// Same wait as an `ask_user` question. Nobody at the screen means Deny.
pub const APPROVAL_WAIT: Duration = Duration::from_secs(DEFAULT_WAIT_SECONDS);

/// Turns that ended, per session. A request that outlived its turn is refused
/// even when the answer arrives later.
static ENDED_TURNS: LazyLock<Mutex<HashMap<i64, u64>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Blocks the calling bridge worker until the user decides about `slug`. Ok
/// only for an explicit Allow once; every other outcome is `NOT EXECUTED`.
pub(crate) fn request(
    broker: &AskService,
    session: i64,
    slug: &str,
    arguments: &Value,
    account: Option<&str>,
    wait: Duration,
) -> Result<(), String> {
    let turn = turn_number(session);
    let started = Instant::now();
    let outcome = broker.ask(session, card(slug, arguments, account), wait);
    if turn_number(session) != turn {
        return Err(refused(slug, "The turn ended before the user answered."));
    }
    let allowed = outcome
        .as_ref()
        .is_ok_and(|outcome| outcome.answers.get(ITEM_ID).and_then(Value::as_str) == Some(ALLOW));
    if allowed {
        return Ok(());
    }
    let reason = match &outcome {
        Ok(_) => "The user denied it.".to_owned(),
        Err(_) if started.elapsed() >= wait => {
            "Nobody approved it in time, so it was denied.".to_owned()
        }
        Err(error) => format!("The approval could not be completed: {error}"),
    };
    Err(refused(slug, &reason))
}

/// Ends every approval still waiting in the turn of `session`: the turn is
/// over, so a late Allow must not run anything.
pub(crate) fn cancel_pending(broker: &AskService, session: i64) {
    {
        let mut turns = ENDED_TURNS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *turns.entry(session).or_insert(0) += 1;
    }
    for view in broker.pending_requests() {
        if view.session == session && view.items.iter().any(|item| item.id == ITEM_ID) {
            let _ = broker.resolve_request(&view.id, AskDecision::Cancel);
        }
    }
}

/// A write action reached a caller that has no session turn to ask in.
pub(crate) fn no_session(slug: &str) -> String {
    format!(
        "NOT EXECUTED: {slug} can create, modify, send or delete data, so it needs the user's approval on an in-app card. This call has no session turn to show one, so nothing was asked or run. Call it inside a Native Code session turn."
    )
}

/// The approval card: `Allow <App>: <action>?`, what the action can change,
/// the account and a redacted, bounded summary of the arguments.
fn card(slug: &str, arguments: &Value, account: Option<&str>) -> AskInput {
    // The transcript's connector presentation already resolves the app name
    // and the redacted argument summary for this same call shape.
    let mut call = ToolCall::new(ITEM_ID, "connectors_execute");
    call.input = json!({"tool_slug": slug, "arguments": arguments}).to_string();
    call.state = ToolState::Running;
    let (app, summary) = match call.connector() {
        Some(shown) => (shown.app_name, shown.arguments_summary),
        None => ("this app".to_owned(), String::new()),
    };
    let app = app.as_str();
    let mut description = format!(
        "The agent wants to run {slug} in {app}. It can create, modify, send or delete data in the connected account. Nothing runs unless you allow it."
    );
    if let Some(account) = account.map(str::trim).filter(|account| !account.is_empty()) {
        let account: String = account.split_whitespace().collect::<Vec<_>>().join(" ");
        description.push_str(&format!(" Account: {}.", clip(&account, 120)));
    }
    AskInput {
        title: clip(&format!("Allow {app}: {}?", action_phrase(slug)), 150),
        description,
        items: vec![AskItem {
            id: ITEM_ID.into(),
            prompt: if summary.is_empty() {
                "No arguments.".into()
            } else {
                format!("Arguments: {summary}")
            },
            description: String::new(),
            kind: AskKind::Confirm,
            multiple: false,
            allow_custom: false,
            required: false,
            placeholder: None,
            options: vec![
                AskOption {
                    id: "allow".into(),
                    label: ALLOW.into(),
                    description: "Run this action one time.".into(),
                },
                AskOption {
                    id: "deny".into(),
                    label: DENY.into(),
                    description: "Nothing is executed.".into(),
                },
            ],
        }],
    }
}

/// `SLACK_SEND_MESSAGE` becomes `send message`: the slug from its first write
/// verb on, in plain words.
fn action_phrase(slug: &str) -> String {
    let upper = slug.trim().to_ascii_uppercase();
    let tokens: Vec<&str> = upper.split('_').collect();
    let start = write_verb(slug).unwrap_or(0).min(tokens.len());
    tokens[start..].join(" ").to_lowercase()
}

/// `text` cut to at most `max` bytes on a character boundary.
fn clip(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_owned();
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_owned()
}

fn refused(slug: &str, reason: &str) -> String {
    format!("NOT EXECUTED: {slug}. {reason} Do not call it again unless the user asks you to.")
}

fn turn_number(session: i64) -> u64 {
    ENDED_TURNS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&session)
        .copied()
        .unwrap_or(0)
}

#[cfg(test)]
pub(crate) mod testing {
    use super::*;
    use crate::interact::PendingAskView;
    use std::sync::atomic::{AtomicI64, Ordering};

    /// A question broker of the test's own, so approval tests never meet the
    /// process-wide one (or each other) while tests run in parallel.
    pub(crate) fn private_broker() -> &'static AskService {
        Box::leak(Box::new(AskService::default()))
    }

    /// A session id used by no other approval test. Ended turns are counted
    /// per session in the whole process, so tests that end a turn must not
    /// share one.
    pub(crate) fn session() -> i64 {
        static NEXT: AtomicI64 = AtomicI64::new(4_242_001);
        NEXT.fetch_add(1, Ordering::Relaxed)
    }

    /// Waits until `session` has a pending approval card on `broker`.
    pub(crate) fn pending_approval(broker: &AskService, session: i64) -> Option<PendingAskView> {
        for _ in 0..400 {
            if let Some(view) = broker.pending_requests().into_iter().find(|view| {
                view.session == session && view.items.iter().any(|item| item.id == ITEM_ID)
            }) {
                return Some(view);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connectors::{
        direct::DetectInput,
        http::{HttpResponse, MockTransport},
        service::ConnectorsService,
        tools,
    };
    use crate::vault::{KeyMode, VaultService};
    use std::sync::Arc;

    /// A service with a saved Composio key over a mock transport.
    fn service(dir: &std::path::Path, transport: Arc<MockTransport>) -> Arc<ConnectorsService> {
        let vault = Arc::new(VaultService::start(dir.join("vault")).unwrap());
        vault
            .initialize(KeyMode::Passphrase, Some("fixture-passphrase"))
            .unwrap();
        let service = ConnectorsService::start_with(
            dir.join("connectors"),
            transport,
            Some(vault),
            DetectInput {
                env: HashMap::new(),
                home: dir.to_path_buf(),
                gh_bin: None,
                uvx_bin: None,
                gcloud_bin: None,
            },
            Some("https://backend.composio.dev/api/v3.1".into()),
        )
        .unwrap();
        service.save_composio_key("comp-key-fixture").unwrap();
        Arc::new(service)
    }

    fn reply(body: Value) -> Result<HttpResponse, String> {
        Ok(HttpResponse {
            status: 200,
            body: body.to_string(),
            headers: Vec::new(),
        })
    }

    fn connected(app: &str) -> Result<HttpResponse, String> {
        reply(
            json!({"items": [{"id": "ca_1", "toolkit": {"slug": app}, "status": "ACTIVE", "alias": "team"}]}),
        )
    }

    fn executed(data: Value) -> Result<HttpResponse, String> {
        reply(json!({"successful": true, "data": data, "error": null}))
    }

    /// A write call as an agent makes it, with or without the old flag.
    fn write(confirm: Option<bool>) -> Value {
        let mut call = json!({
            "tool_slug": "slack_send_message",
            "arguments": {
                "channel": "C1",
                "text": "hello",
                "api_key": "sk-live-fixture-secret",
                "token": "ghp_fixture"
            },
            "account": "team"
        });
        if let Some(confirm) = confirm {
            call["confirm"] = json!(confirm);
        }
        call
    }

    fn run(
        service: &Arc<ConnectorsService>,
        broker: &'static AskService,
        session: i64,
        call: Value,
    ) -> std::thread::JoinHandle<Result<String, String>> {
        let service = Arc::clone(service);
        std::thread::spawn(move || {
            tools::execute_in_turn("connectors_execute", &call, &service, session, broker)
        })
    }

    #[derive(Clone, Copy)]
    enum Decision {
        Allow,
        Deny,
        /// Free text instead of an option: it must count as a denial.
        Yes,
        Cancel,
    }

    /// Runs the call on a worker like a bridge does and answers its card.
    fn decide(
        service: &Arc<ConnectorsService>,
        broker: &'static AskService,
        session: i64,
        call: Value,
        decision: Decision,
    ) -> Result<String, String> {
        let worker = run(service, broker, session, call);
        let view = testing::pending_approval(broker, session).expect("no approval card");
        let one = |label: &str| AskDecision::Answer {
            answers: vec![vec![label.to_owned()]],
        };
        let decision = match decision {
            Decision::Allow => one(ALLOW),
            Decision::Deny => one(DENY),
            Decision::Yes => one("Yes"),
            Decision::Cancel => AskDecision::Cancel,
        };
        broker.resolve_request(&view.id, decision).unwrap();
        worker.join().unwrap()
    }

    fn cancel(broker: &AskService, id: &str) {
        broker.resolve_request(id, AskDecision::Cancel).unwrap();
    }

    fn executions(transport: &MockTransport) -> usize {
        transport
            .requests()
            .iter()
            .filter(|request| request.url.contains("/tools/execute/"))
            .count()
    }

    #[test]
    fn action_phrases_start_at_the_write_verb() {
        assert_eq!(action_phrase("SLACK_SEND_MESSAGE"), "send message");
        assert_eq!(action_phrase("GITHUB_CREATE_AN_ISSUE"), "create an issue");
        assert_eq!(
            action_phrase("HUBSPOT_CREATE_OR_UPDATE_CONTACT"),
            "create or update contact"
        );
        assert_eq!(action_phrase("twilio_send_sms"), "send sms");
        // A read keeps its app prefix: there is no verb to start from.
        assert_eq!(action_phrase("GMAIL_FETCH_EMAILS"), "gmail fetch emails");
        assert_eq!(
            clip("Allow Slack: send message?", 150),
            "Allow Slack: send message?"
        );
        // Cuts on a character boundary, never inside a multi-byte one.
        assert_eq!(clip("ación", 3), "aci");
        assert_eq!(clip("ación", 4), "aci");
        assert_eq!(clip("ación", 5), "ació");
        assert_eq!(clip("ación", 6), "ación");
    }

    #[test]
    fn a_write_without_a_session_is_refused_and_a_read_never_asks() {
        let session = testing::session();
        let dir = tempfile::tempdir().unwrap();
        let transport = Arc::new(MockTransport::new(vec![
            connected("gmail"),
            executed(json!({"messages": []})),
            connected("gmail"),
            executed(json!({"messages": []})),
        ]));
        let service = service(dir.path(), transport.clone());
        let broker = testing::private_broker();

        // With and without the old flag: nothing runs and nobody is asked.
        for call in [write(None), write(Some(true)), write(Some(false))] {
            let error = tools::execute("connectors_execute", &call, &service).unwrap_err();
            assert!(
                error.starts_with("NOT EXECUTED: SLACK_SEND_MESSAGE"),
                "{error}"
            );
            assert!(error.contains("approval on an in-app card"), "{error}");
        }
        assert!(transport.requests().is_empty());
        assert!(broker.pending_requests().is_empty());
        // A read runs at once and opens no card, in a session turn or without
        // one; the flag changes nothing for it either.
        let read = json!({"tool_slug": "GMAIL_FETCH_EMAILS", "confirm": true});
        let listed =
            tools::execute_in_turn("connectors_execute", &read, &service, session, broker).unwrap();
        assert!(listed.contains("\"messages\":[]"));
        assert_eq!(executions(&transport), 1);
        assert!(broker.pending_requests().is_empty());
        assert_eq!(
            tools::execute("connectors_execute", &read, &service).unwrap(),
            listed
        );
        assert_eq!(executions(&transport), 2);
        assert!(broker.pending_requests().is_empty());
    }

    #[test]
    fn nothing_runs_until_the_user_allows_and_then_exactly_once() {
        let dir = tempfile::tempdir().unwrap();
        let transport = Arc::new(MockTransport::new(vec![
            connected("slack"),
            executed(json!({"ts": "1.2"})),
            connected("slack"),
            executed(json!({"ts": "1.2"})),
        ]));
        let service = service(dir.path(), transport.clone());
        let broker = testing::private_broker();
        let session = testing::session();

        let worker = run(&service, broker, session, write(Some(true)));
        let view = testing::pending_approval(broker, session).expect("no approval card");
        // The card names the app and the action and summarizes the arguments
        // with secrets redacted; `confirm` never appears.
        assert_eq!(view.title, "Allow Slack: send message?");
        assert!(
            view.description.contains("SLACK_SEND_MESSAGE in Slack"),
            "{}",
            view.description
        );
        assert!(
            view.description.contains("Account: team."),
            "{}",
            view.description
        );
        let [item] = view.items.as_slice() else {
            panic!("one approval item");
        };
        let labels: Vec<&str> = item
            .options
            .iter()
            .map(|option| option.label.as_str())
            .collect();
        assert_eq!(labels, [ALLOW, DENY]);
        assert!(!item.allow_custom && !item.multiple);
        assert!(item.prompt.contains("channel: C1"), "{}", item.prompt);
        assert!(item.prompt.contains("text: hello"), "{}", item.prompt);
        assert!(
            item.prompt.contains("api_key: [redacted]"),
            "{}",
            item.prompt
        );
        assert!(item.prompt.contains("token: [redacted]"), "{}", item.prompt);
        let shown = format!("{} {}", view.description, item.prompt);
        for secret in [
            "sk-live-fixture-secret",
            "ghp_fixture",
            "comp-key-fixture",
            "confirm",
        ] {
            assert!(!shown.contains(secret), "{shown}");
        }
        // While the card waits, nothing reached Composio.
        assert!(transport.requests().is_empty());

        broker
            .resolve_request(
                &view.id,
                AskDecision::Answer {
                    answers: vec![vec![ALLOW.to_owned()]],
                },
            )
            .unwrap();
        let result = worker.join().unwrap().unwrap();
        assert!(result.contains("\"ts\":\"1.2\""));
        assert!(!result.contains("comp-key-fixture"));
        assert_eq!(executions(&transport), 1);
        assert_eq!(transport.requests().len(), 2);
        assert!(broker.pending_requests().is_empty());

        // The allowance was for that one call: the next write asks again.
        let again = decide(&service, broker, session, write(None), Decision::Deny).unwrap_err();
        assert!(again.contains("The user denied it"), "{again}");
        assert_eq!(executions(&transport), 1);
    }

    #[test]
    fn deny_cancel_and_timeout_execute_nothing() {
        let session = testing::session();
        let dir = tempfile::tempdir().unwrap();
        let transport = Arc::new(MockTransport::new(vec![]));
        let service = service(dir.path(), transport.clone());
        let broker = testing::private_broker();

        let denied =
            decide(&service, broker, session, write(Some(true)), Decision::Deny).unwrap_err();
        assert!(
            denied.starts_with("NOT EXECUTED: SLACK_SEND_MESSAGE. The user denied it."),
            "{denied}"
        );
        let cancelled =
            decide(&service, broker, session, write(None), Decision::Cancel).unwrap_err();
        assert!(
            cancelled.starts_with(
                "NOT EXECUTED: SLACK_SEND_MESSAGE. The approval could not be completed: The user cancelled"
            ),
            "{cancelled}"
        );
        // Only the exact Allow once answer counts; free text is a denial.
        let odd = decide(&service, broker, session, write(None), Decision::Yes).unwrap_err();
        assert!(
            odd.starts_with("NOT EXECUTED: SLACK_SEND_MESSAGE. The user denied it."),
            "{odd}"
        );
        // An unattended turn: the card expires and nothing runs.
        let worker = std::thread::spawn(move || {
            request(
                broker,
                session,
                "SLACK_SEND_MESSAGE",
                &json!({}),
                None,
                Duration::from_millis(300),
            )
        });
        let expired = worker.join().unwrap().unwrap_err();
        assert!(
            expired.starts_with("NOT EXECUTED: SLACK_SEND_MESSAGE. Nobody approved it in time"),
            "{expired}"
        );
        assert!(transport.requests().is_empty());
        assert!(broker.pending_requests().is_empty());
    }

    #[test]
    fn the_end_of_the_turn_ends_its_approvals() {
        let dir = tempfile::tempdir().unwrap();
        let transport = Arc::new(MockTransport::new(vec![
            connected("slack"),
            executed(json!({"ts": "1.2"})),
            connected("slack"),
            executed(json!({"ts": "1.2"})),
        ]));
        let service = service(dir.path(), transport.clone());
        let broker = testing::private_broker();
        let session = testing::session();

        let worker = run(&service, broker, session, write(None));
        let view = testing::pending_approval(broker, session).expect("no approval card");
        // An ordinary question of the same session must outlive the turn.
        let question = AskInput {
            title: "Release notes?".into(),
            description: String::new(),
            items: vec![AskItem {
                id: "notes".into(),
                prompt: "Which notes?".into(),
                description: String::new(),
                kind: AskKind::Text,
                multiple: false,
                allow_custom: false,
                required: true,
                placeholder: None,
                options: Vec::new(),
            }],
        };
        let asked =
            std::thread::spawn(move || broker.ask(session, question, Duration::from_secs(30)));
        let other = loop {
            let found = broker
                .pending_requests()
                .into_iter()
                .find(|pending| pending.items.iter().any(|item| item.id == "notes"));
            if let Some(found) = found {
                break found.id;
            }
            std::thread::sleep(Duration::from_millis(5));
        };

        cancel_pending(broker, session);
        // Only this session's approval cards end; the question waits on.
        let ended = worker.join().unwrap().unwrap_err();
        assert!(
            ended.contains("The turn ended before the user answered"),
            "{ended}"
        );
        assert_eq!(executions(&transport), 0);
        let remaining: Vec<String> = broker
            .pending_requests()
            .into_iter()
            .map(|pending| pending.id)
            .collect();
        assert_eq!(remaining, [other.clone()]);
        assert!(broker
            .resolve_request(&view.id, AskDecision::Cancel)
            .is_err());
        cancel(broker, &other);
        assert!(asked.join().unwrap().is_err());

        // The next turn of the same session asks and runs normally again.
        let ran = decide(&service, broker, session, write(None), Decision::Allow).unwrap();
        assert!(ran.contains("\"ts\":\"1.2\""));
        assert_eq!(executions(&transport), 1);
    }
}
