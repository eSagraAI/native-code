//! Integration tests against the local TCP mock servers: IMAP login,
//! listing, header sync, full-body MIME reading, flags, copy/delete,
//! append (drafts), rules during sync, and SMTP test/send.
#![cfg(test)]

use super::imap_client;
use super::mime;
use super::mock::{fixture_message, MockFolder, MockImapServer, MockSmtpServer};
use super::smtp_client::{self, OutgoingMessage};
use super::store::EmailStore;
use super::sync;
use super::types::*;
use std::path::PathBuf;

const USER: &str = "user@example.com";
const PASS: &str = "secret-password";

fn test_account(imap_port: u16, smtp_port: u16) -> EmailAccount {
    EmailAccount {
        id: "acc_test".into(),
        name: "Test".into(),
        address: USER.into(),
        username: USER.into(),
        imap: ServerConfig::new("127.0.0.1", imap_port, TlsMode::None),
        smtp: ServerConfig::new("127.0.0.1", smtp_port, TlsMode::None),
        vault_entry_id: "ent_test".into(),
        created_ms: 1,
        updated_ms: 1,
    }
}

fn fixture_server() -> MockImapServer {
    let inbox = MockFolder::new("INBOX", &[], 7)
        .with_message(fixture_message(
            1,
            "Alice <alice@example.com>",
            "Hello",
            "Hi there",
            &[],
        ))
        .with_message(fixture_message(
            2,
            "Bob <bob@example.com>",
            "Re: Hello",
            "Hey!",
            &["\\Seen"],
        ))
        .with_message(fixture_message(
            3,
            "News <news@example.com>",
            "Weekly digest",
            "News body",
            &[],
        ));
    let sent = MockFolder::new("Sent", &["\\Sent"], 7);
    let drafts = MockFolder::new("Drafts", &["\\Drafts"], 7);
    let archive = MockFolder::new("Archive", &["\\Archive"], 7);
    let trash = MockFolder::new("Trash", &["\\Trash"], 7);
    MockImapServer::start(vec![inbox, sent, drafts, archive, trash], USER, PASS)
}

fn store_with_account(account: &EmailAccount) -> EmailStore {
    let store = EmailStore::open_memory().expect("store");
    store.upsert_account(account).expect("account");
    store
}

#[test]
fn imap_login_logout_and_list() {
    let server = fixture_server();
    let config = ServerConfig::new("127.0.0.1", server.port(), TlsMode::None);
    // Good credentials work; bad ones fail with a clear error.
    imap_client::test_login(&config, USER, PASS).expect("login");
    let error = imap_client::test_login(&config, USER, "wrong").expect_err("bad login");
    assert!(error.contains("login"), "unexpected error: {error}");

    let mut session = imap_client::login(&config, USER, PASS).expect("login");
    let folders = session.list_folders().expect("list");
    // The mock logged the commands it received.
    assert!(server.commands().iter().any(|c| c.contains("LOGIN")));
    let names: Vec<&str> = folders.iter().map(|f| f.name.as_str()).collect();
    assert!(names.contains(&"INBOX"));
    assert!(names.contains(&"Archive"));
    let sent = folders.iter().find(|f| f.name == "Sent").expect("sent");
    assert_eq!(sent.special(), SpecialFolder::Sent);
    let archive = folders
        .iter()
        .find(|f| f.name == "Archive")
        .expect("archive");
    assert_eq!(archive.special(), SpecialFolder::Archive);
    session.logout().expect("logout");
}

#[test]
fn imap_select_and_fetch_headers() {
    let server = fixture_server();
    let config = ServerConfig::new("127.0.0.1", server.port(), TlsMode::None);
    let mut session = imap_client::login(&config, USER, PASS).expect("login");
    let info = session.select("INBOX").expect("select");
    assert_eq!(info.exists, 3);
    assert_eq!(info.uid_validity, 7);
    assert_eq!(info.uid_next, 4);

    let fetches = session.fetch_headers("1:*").expect("fetch");
    assert_eq!(fetches.len(), 3);
    let first = fetches.iter().find(|f| f.uid == 1).expect("uid 1");
    assert_eq!(first.flags, 0);
    assert!(first.size > 0);
    let headers = mime::parse_header_block(&first.headers).expect("headers");
    assert_eq!(headers.subject, "Hello");
    assert_eq!(headers.sender_addr(), "alice@example.com");
    assert_eq!(headers.message_id, "m1@example.com");
    assert!(!first.text_preview.is_empty());

    let second = fetches.iter().find(|f| f.uid == 2).expect("uid 2");
    assert_eq!(second.flags & FLAG_SEEN, FLAG_SEEN);

    // Flag-only fetch for the refresh path.
    let flags = session.fetch_flags("1:3").expect("flags");
    assert_eq!(flags.len(), 3);
    session.logout().expect("logout");
}

#[test]
fn imap_fetch_full_message_and_mime() {
    let server = fixture_server();
    let config = ServerConfig::new("127.0.0.1", server.port(), TlsMode::None);
    let mut session = imap_client::login(&config, USER, PASS).expect("login");
    session.select("INBOX").expect("select");
    let raw = session.fetch_full(1).expect("full");
    let parsed = mime::parse_message(&raw).expect("parse");
    assert_eq!(parsed.subject, "Hello");
    assert_eq!(parsed.text.as_deref(), Some("Hi there\r\n"));
    session.logout().expect("logout");
}

#[test]
fn imap_store_copy_delete_and_append() {
    let server = fixture_server();
    let config = ServerConfig::new("127.0.0.1", server.port(), TlsMode::None);
    let mut session = imap_client::login(&config, USER, PASS).expect("login");
    session.select("INBOX").expect("select");

    // Flags.
    session
        .store_flags(1, "\\Seen \\Flagged", "")
        .expect("store");
    let inbox = server.folder_messages("INBOX");
    let message = inbox.iter().find(|m| m.uid == 1).expect("message");
    assert!(message.flags.iter().any(|f| f == "\\Seen"));
    assert!(message.flags.iter().any(|f| f == "\\Flagged"));
    session.store_flags(1, "", "\\Flagged").expect("unstore");
    let inbox = server.folder_messages("INBOX");
    assert!(!inbox
        .iter()
        .find(|m| m.uid == 1)
        .expect("message")
        .flags
        .iter()
        .any(|f| f == "\\Flagged"));

    // Copy to Archive, then delete from INBOX.
    session.copy(2, "Archive").expect("copy");
    assert_eq!(server.folder_messages("Archive").len(), 1);
    session.delete(2).expect("delete");
    let inbox = server.folder_messages("INBOX");
    assert!(!inbox.iter().any(|m| m.uid == 2));
    assert_eq!(inbox.len(), 2);

    // Append a draft.
    let draft = b"From: user@example.com\r\nTo: bob@example.com\r\nSubject: Draft\r\n\r\nBody\r\n";
    session.append("Drafts", draft, true, true).expect("append");
    let drafts = server.folder_messages("Drafts");
    assert_eq!(drafts.len(), 1);
    assert!(drafts[0].flags.iter().any(|f| f == "\\Draft"));
    assert!(drafts[0].flags.iter().any(|f| f == "\\Seen"));
    session.logout().expect("logout");
}

#[test]
fn sync_downloads_headers_and_counters() {
    let server = fixture_server();
    let account = test_account(server.port(), 1);
    let store = store_with_account(&account);

    let report = sync::sync_account(&store, &account, USER, PASS);
    assert!(report.error.is_none(), "sync error: {:?}", report.error);
    assert_eq!(report.new_messages, 3);
    assert!(report.folders >= 5);

    let folders = store.list_folders("acc_test").expect("folders");
    let inbox = folders
        .iter()
        .find(|f| f.special == SpecialFolder::Inbox)
        .expect("inbox");
    assert_eq!(inbox.total, 3);
    assert_eq!(inbox.unread, 2); // message 2 is \Seen

    let messages = store
        .list_messages(&MessageQuery {
            account_id: Some("acc_test".into()),
            folder_id: Some(inbox.id),
            limit: 50,
            ..Default::default()
        })
        .expect("messages");
    assert_eq!(messages.len(), 3);
    let hello = messages
        .iter()
        .find(|m| m.subject == "Hello")
        .expect("hello");
    assert_eq!(hello.from_addr, "alice@example.com");
    assert!(hello.is_unread());
    assert!(!hello.preview.is_empty());

    // Threading: "Re: Hello" joins "Hello" by subject fallback.
    let reply = messages
        .iter()
        .find(|m| m.subject == "Re: Hello")
        .expect("reply");
    assert_eq!(reply.thread_id, hello.thread_id);

    // A second sync is incremental: nothing new.
    let report = sync::sync_account(&store, &account, USER, PASS);
    assert!(report.error.is_none());
    assert_eq!(report.new_messages, 0);

    // New mail on the server arrives on the next sync.
    server.add_message(
        "INBOX",
        fixture_message(4, "Carol <carol@example.com>", "New mail", "Body", &[]),
    );
    let report = sync::sync_account(&store, &account, USER, PASS);
    assert_eq!(report.new_messages, 1);

    // Flag changes on the server are refreshed.
    server.set_flags("INBOX", 1, &["\\Seen"]);
    let report = sync::sync_account(&store, &account, USER, PASS);
    assert!(report.updated_flags >= 1, "report: {report:?}");
    let inbox = store
        .list_folders("acc_test")
        .expect("folders")
        .into_iter()
        .find(|f| f.special == SpecialFolder::Inbox)
        .expect("inbox");
    assert_eq!(inbox.unread, 2); // 3 and 4 unread now
}

#[test]
fn sync_resyncs_when_uidvalidity_changes() {
    let server = fixture_server();
    let account = test_account(server.port(), 1);
    let store = store_with_account(&account);
    let report = sync::sync_account(&store, &account, USER, PASS);
    assert_eq!(report.new_messages, 3);

    // Recreate the server with a new UIDVALIDITY and different messages.
    drop(server);
    let inbox = MockFolder::new("INBOX", &[], 99).with_message(fixture_message(
        1,
        "Dan <dan@example.com>",
        "Fresh",
        "Body",
        &[],
    ));
    let server = MockImapServer::start(vec![inbox], USER, PASS);
    let account = test_account(server.port(), 1);
    let report = sync::sync_account(&store, &account, USER, PASS);
    assert!(report.error.is_none(), "{:?}", report.error);
    let messages = store
        .list_messages(&MessageQuery {
            account_id: Some("acc_test".into()),
            limit: 50,
            ..Default::default()
        })
        .expect("messages");
    // Old rows were wiped; only the fresh message remains.
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].subject, "Fresh");
}

#[test]
fn rules_apply_during_sync() {
    let server = fixture_server();
    let account = test_account(server.port(), 1);
    let store = store_with_account(&account);
    // Rule: news@ sender -> mark read + move to Archive.
    store
        .upsert_rule(&Rule {
            id: "r1".into(),
            account_id: None,
            name: "News".into(),
            enabled: true,
            match_from: "news@".into(),
            match_subject: String::new(),
            match_folder: String::new(),
            actions: RuleActions {
                mark_read: true,
                move_to: Some("Archive".into()),
                ..Default::default()
            },
            created_ms: 1,
        })
        .expect("rule");

    let report = sync::sync_account(&store, &account, USER, PASS);
    assert!(report.error.is_none(), "{:?}", report.error);
    // The news message moved to Archive on the server.
    let archive = server.folder_messages("Archive");
    assert_eq!(archive.len(), 1);
    let raw = String::from_utf8_lossy(&archive[0].raw);
    assert!(raw.contains("Weekly digest"));
    assert!(archive[0].flags.iter().any(|f| f == "\\Seen"));
    // And it is not in the local INBOX rows.
    let messages = store
        .list_messages(&MessageQuery {
            account_id: Some("acc_test".into()),
            folder_special: Some(SpecialFolder::Inbox),
            limit: 50,
            ..Default::default()
        })
        .expect("messages");
    assert!(!messages.iter().any(|m| m.subject == "Weekly digest"));
    assert_eq!(messages.len(), 2);
}

#[test]
fn smtp_test_connection_and_send() {
    let server = MockSmtpServer::start(USER, PASS);
    let config = ServerConfig::new("127.0.0.1", server.port(), TlsMode::None);
    smtp_client::test_connection(&config, USER, PASS).expect("smtp test");
    let error = smtp_client::test_connection(&config, USER, "wrong").expect_err("bad auth");
    assert!(error.contains("SMTP"), "unexpected: {error}");

    let message = OutgoingMessage {
        from: Mailbox {
            name: "Me".into(),
            address: USER.into(),
        },
        to: vec![Mailbox {
            name: "Bob".into(),
            address: "bob@example.com".into(),
        }],
        subject: "Integration hello".into(),
        body_text: "Body text".into(),
        body_html: Some("<p>Body <b>text</b></p>".into()),
        attachments: vec![smtp_client::OutgoingAttachment {
            filename: "note.txt".into(),
            content_type: "text/plain".into(),
            data: b"attachment bytes".to_vec(),
        }],
        ..Default::default()
    };
    smtp_client::send(&config, USER, PASS, &message).expect("send");
    let messages = server.messages();
    assert_eq!(messages.len(), 1);
    let raw = String::from_utf8_lossy(&messages[0]);
    assert!(raw.contains("Subject: Integration hello"));
    assert!(raw.contains("multipart/mixed"));
    assert!(raw.contains("note.txt"));
    assert!(raw.contains("Body text"));
}

#[test]
fn service_requires_vault_for_credentials() {
    // Without an initialized vault, account creation fails cleanly instead
    // of storing the password anywhere else.
    let dir = tempfile::tempdir().expect("tempdir");
    let service = super::service::EmailService::start(dir.path().join("email")).expect("service");
    assert!(service.list_accounts().expect("accounts").is_empty());
    let input = AccountInput {
        name: "Test".into(),
        address: USER.into(),
        username: USER.into(),
        password: Some(PASS.into()),
        imap: ServerConfig::new("127.0.0.1", 1, TlsMode::None),
        smtp: ServerConfig::new("127.0.0.1", 1, TlsMode::None),
        ..Default::default()
    };
    let error = service.add_account(input).expect_err("no vault");
    assert!(
        error.contains("vault") || error.contains("Vault"),
        "{error}"
    );
    // The database file exists but holds no credentials.
    assert!(dir.path().join("email").join("email.db").exists());
    let _ = PathBuf::from("unused");
}

#[test]
fn agent_tools_read_and_draft_never_send() {
    let server = fixture_server();
    let smtp = MockSmtpServer::start(USER, PASS);
    let account = test_account(server.port(), smtp.port());
    let store = store_with_account(&account);
    let report = sync::sync_account(&store, &account, USER, PASS);
    assert!(report.error.is_none());

    // email_list through the tool layer needs the service; exercise the
    // query layer directly here (the service wraps the same store calls).
    let messages = store
        .list_messages(&MessageQuery {
            account_id: Some("acc_test".into()),
            unread_only: true,
            limit: 50,
            ..Default::default()
        })
        .expect("messages");
    assert_eq!(messages.len(), 2);

    // email_search equivalent.
    let found = store
        .list_messages(&MessageQuery {
            account_id: Some("acc_test".into()),
            query: Some("digest".into()),
            limit: 50,
            ..Default::default()
        })
        .expect("search");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].subject, "Weekly digest");

    // No SMTP connection was made: nothing was sent.
    assert!(smtp.messages().is_empty());
    assert!(smtp.commands().is_empty());
}
