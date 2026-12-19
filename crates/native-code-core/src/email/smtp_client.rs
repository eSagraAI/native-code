//! SMTP client built on `lettre` (native-tls). Builds RFC 822 messages
//! (plain text, optional HTML alternative, attachments, reply headers) and
//! sends them over implicit TLS (465), STARTTLS (587) or plain TCP (local
//! test servers only). Credentials are never logged or included in errors.
use super::types::{Mailbox, ServerConfig, TlsMode};
use lettre::message::header::ContentType;
use lettre::message::{Attachment, Mailbox as LettreMailbox, MultiPart, SinglePart};
use lettre::transport::smtp::authentication::Credentials;
use lettre::transport::smtp::client::{Tls, TlsParameters};
use lettre::{Address, Message, SmtpTransport, Transport};
use std::str::FromStr;

/// One attachment to include in an outgoing message.
#[derive(Clone, Debug)]
pub struct OutgoingAttachment {
    pub filename: String,
    pub content_type: String,
    pub data: Vec<u8>,
}

/// A fully-specified outgoing message.
#[derive(Clone, Debug, Default)]
pub struct OutgoingMessage {
    pub from: Mailbox,
    pub to: Vec<Mailbox>,
    pub cc: Vec<Mailbox>,
    pub bcc: Vec<Mailbox>,
    pub subject: String,
    pub body_text: String,
    pub body_html: Option<String>,
    pub in_reply_to: Option<String>,
    pub references: Vec<String>,
    pub attachments: Vec<OutgoingAttachment>,
}

/// Parses one mailbox from `Name <address>` or plain `address` form.
pub fn parse_mailbox(input: &str) -> Result<Mailbox, String> {
    let input = input.trim();
    if input.is_empty() {
        return Err("Empty address".into());
    }
    let (name, address) = match input.rsplit_once('<') {
        Some((name, rest)) => {
            let address = rest.trim_end_matches('>').trim();
            (Some(name.trim().trim_matches('"').to_owned()), address)
        }
        None => (None, input),
    };
    let address = Address::from_str(address).map_err(|_| format!("Invalid address {address:?}"))?;
    Ok(Mailbox {
        name: name.unwrap_or_default(),
        address: address.to_string(),
    })
}

/// Parses a comma-separated address list (To/Cc/Bcc fields).
pub fn parse_address_list(input: &str) -> Result<Vec<Mailbox>, String> {
    let mut out = Vec::new();
    for part in input.split(',') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        out.push(parse_mailbox(part)?);
    }
    Ok(out)
}

fn lettre_mailbox(mailbox: &Mailbox) -> Result<LettreMailbox, String> {
    let address = Address::from_str(&mailbox.address)
        .map_err(|_| format!("Invalid address {:?}", mailbox.address))?;
    let name = if mailbox.name.trim().is_empty() {
        None
    } else {
        Some(mailbox.name.clone())
    };
    Ok(LettreMailbox::new(name, address))
}

fn build_transport(
    config: &ServerConfig,
    username: &str,
    password: &str,
) -> Result<SmtpTransport, String> {
    let tls = match config.tls {
        TlsMode::None => Tls::None,
        TlsMode::Tls => Tls::Wrapper(
            TlsParameters::new_native(config.host.clone())
                .map_err(|error| format!("TLS params: {error}"))?,
        ),
        TlsMode::StartTls => Tls::Required(
            TlsParameters::new_native(config.host.clone())
                .map_err(|error| format!("TLS params: {error}"))?,
        ),
    };
    let builder = SmtpTransport::builder_dangerous(&config.host)
        .port(config.port)
        .tls(tls)
        .credentials(Credentials::new(username.to_owned(), password.to_owned()));
    Ok(builder.build())
}

/// SMTP connection test: connects, authenticates if required, sends NOOP.
pub fn test_connection(
    config: &ServerConfig,
    username: &str,
    password: &str,
) -> Result<(), String> {
    let transport = build_transport(config, username, password)?;
    match transport.test_connection() {
        Ok(true) => Ok(()),
        Ok(false) => Err("The SMTP server refused the connection".into()),
        Err(error) => Err(format!("SMTP connection failed: {error}")),
    }
}

fn content_type_for(filename: &str, declared: &str) -> String {
    if ContentType::from_str(declared).is_ok() {
        return declared.to_owned();
    }
    let extension = filename
        .rsplit('.')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    match extension.as_str() {
        "txt" | "md" | "log" => "text/plain",
        "html" | "htm" => "text/html",
        "csv" => "text/csv",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "pdf" => "application/pdf",
        "zip" => "application/zip",
        "json" => "application/json",
        "doc" => "application/msword",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xls" => "application/vnd.ms-excel",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        _ => "application/octet-stream",
    }
    .to_owned()
}

/// Builds the RFC 822 message. The body is multipart/alternative (plain +
/// optional HTML) inside multipart/mixed when there are attachments.
pub fn build_message(message: &OutgoingMessage) -> Result<Message, String> {
    if message.to.is_empty() && message.cc.is_empty() && message.bcc.is_empty() {
        return Err("Provide at least one recipient".into());
    }
    let mut builder = Message::builder()
        .from(lettre_mailbox(&message.from)?)
        .subject(message.subject.clone());
    for mailbox in &message.to {
        builder = builder.to(lettre_mailbox(mailbox)?);
    }
    for mailbox in &message.cc {
        builder = builder.cc(lettre_mailbox(mailbox)?);
    }
    for mailbox in &message.bcc {
        builder = builder.bcc(lettre_mailbox(mailbox)?);
    }
    if let Some(in_reply_to) = &message.in_reply_to {
        if !in_reply_to.is_empty() {
            builder = builder.in_reply_to(format!("<{in_reply_to}>"));
        }
    }
    if !message.references.is_empty() {
        let references = message
            .references
            .iter()
            .map(|id| format!("<{id}>"))
            .collect::<Vec<_>>()
            .join(" ");
        builder = builder.references(references);
    }

    let has_html = message
        .body_html
        .as_deref()
        .is_some_and(|html| !html.trim().is_empty());
    let body = if has_html {
        MultiPart::alternative()
            .singlepart(SinglePart::plain(message.body_text.clone()))
            .singlepart(SinglePart::html(
                message.body_html.clone().unwrap_or_default(),
            ))
    } else {
        MultiPart::mixed().singlepart(SinglePart::plain(message.body_text.clone()))
    };

    let message = if message.attachments.is_empty() {
        if has_html {
            builder.multipart(body)
        } else {
            // No attachments and no HTML: a simple plain-text message.
            builder.body(message.body_text.clone())
        }
    } else {
        let mut mixed = MultiPart::mixed().multipart(body);
        for attachment in &message.attachments {
            let content_type = ContentType::from_str(&content_type_for(
                &attachment.filename,
                &attachment.content_type,
            ))
            .unwrap_or_else(|_| {
                ContentType::from_str("application/octet-stream").expect("constant")
            });
            mixed = mixed.singlepart(
                Attachment::new(attachment.filename.clone())
                    .body(attachment.data.clone(), content_type),
            );
        }
        builder.multipart(mixed)
    }
    .map_err(|error| format!("Cannot build message: {error}"))?;
    Ok(message)
}

/// The raw RFC 822 bytes, for IMAP APPEND (Drafts/Sent copies).
pub fn build_raw(message: &OutgoingMessage) -> Result<Vec<u8>, String> {
    Ok(build_message(message)?.formatted())
}

/// Sends the message. The caller is responsible for user confirmation.
pub fn send(
    config: &ServerConfig,
    username: &str,
    password: &str,
    message: &OutgoingMessage,
) -> Result<(), String> {
    let email = build_message(message)?;
    let transport = build_transport(config, username, password)?;
    transport
        .send(&email)
        .map_err(|error| format!("SMTP send failed: {error}"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_mailboxes() {
        let mailbox = parse_mailbox("Alice <alice@example.com>").expect("mailbox");
        assert_eq!(mailbox.name, "Alice");
        assert_eq!(mailbox.address, "alice@example.com");
        let plain = parse_mailbox("bob@example.com").expect("mailbox");
        assert_eq!(plain.name, "");
        assert_eq!(plain.address, "bob@example.com");
        assert!(parse_mailbox("not-an-address").is_err());
        assert!(parse_mailbox("").is_err());
        let list = parse_address_list("a@example.com, B <b@example.com>").expect("list");
        assert_eq!(list.len(), 2);
        assert_eq!(list[1].name, "B");
    }

    fn sample() -> OutgoingMessage {
        OutgoingMessage {
            from: Mailbox {
                name: "Me".into(),
                address: "me@example.com".into(),
            },
            to: vec![Mailbox {
                name: String::new(),
                address: "you@example.com".into(),
            }],
            subject: "Hello".into(),
            body_text: "Hi there".into(),
            ..Default::default()
        }
    }

    #[test]
    fn builds_plain_message() {
        let raw = build_raw(&sample()).expect("raw");
        let text = String::from_utf8_lossy(&raw);
        assert!(text.contains("From: Me <me@example.com>"));
        assert!(text.contains("To: you@example.com"));
        assert!(text.contains("Subject: Hello"));
        assert!(text.contains("Hi there"));
    }

    #[test]
    fn builds_alternative_and_attachments() {
        let mut message = sample();
        message.body_html = Some("<p>Hi <b>there</b></p>".into());
        message.attachments.push(OutgoingAttachment {
            filename: "doc.pdf".into(),
            content_type: "application/pdf".into(),
            data: b"%PDF-1.4".to_vec(),
        });
        message.in_reply_to = Some("m1@example.com".into());
        message.references = vec!["m0@example.com".into(), "m1@example.com".into()];
        let raw = build_raw(&message).expect("raw");
        let text = String::from_utf8_lossy(&raw);
        assert!(text.contains("multipart/mixed"));
        assert!(text.contains("multipart/alternative"));
        assert!(text.contains("text/html"));
        assert!(text.contains("doc.pdf"));
        assert!(text.contains("In-Reply-To: <m1@example.com>"));
        assert!(text.contains("References: <m0@example.com> <m1@example.com>"));
    }

    #[test]
    fn requires_a_recipient() {
        let mut message = sample();
        message.to.clear();
        assert!(build_message(&message).is_err());
    }

    #[test]
    fn content_type_guessing() {
        assert_eq!(content_type_for("a.png", ""), "image/png");
        assert_eq!(
            content_type_for("a.bin", "application/x-custom"),
            "application/x-custom"
        );
        assert_eq!(
            content_type_for("a.unknownext", ""),
            "application/octet-stream"
        );
    }
}
