//! MIME parsing built on `mailparse`: headers (with RFC 2047 decoding),
//! addresses, dates, multipart walking, charset-aware text bodies and
//! attachment extraction. Also the subject/threading helpers the sync
//! engine uses.
use super::types::Mailbox;
use mailparse::{DispositionType, MailAddr, MailHeaderMap, ParsedMail};

/// One decoded attachment (or inline part with a Content-ID).
#[derive(Clone, Debug)]
pub struct ParsedAttachment {
    pub filename: String,
    pub content_type: String,
    pub cid: Option<String>,
    pub data: Vec<u8>,
}

/// Everything the sync engine and the reading pane need from a raw message.
#[derive(Clone, Debug, Default)]
pub struct ParsedMessage {
    pub subject: String,
    pub from: Vec<Mailbox>,
    pub to: Vec<Mailbox>,
    pub cc: Vec<Mailbox>,
    pub date_ms: i64,
    pub message_id: String,
    pub in_reply_to: Option<String>,
    pub references: Vec<String>,
    pub text: Option<String>,
    pub html: Option<String>,
    pub attachments: Vec<ParsedAttachment>,
}

impl ParsedMessage {
    pub fn sender_name(&self) -> String {
        self.from
            .first()
            .map(|mailbox| {
                if mailbox.name.trim().is_empty() {
                    mailbox.address.clone()
                } else {
                    mailbox.name.clone()
                }
            })
            .unwrap_or_default()
    }

    pub fn sender_addr(&self) -> String {
        self.from
            .first()
            .map(|mailbox| mailbox.address.clone())
            .unwrap_or_default()
    }

    pub fn has_attachments(&self) -> bool {
        !self.attachments.is_empty()
    }

    /// A short plain-text preview for the message list.
    pub fn preview(&self) -> String {
        let source = self
            .text
            .as_deref()
            .filter(|text| !text.trim().is_empty())
            .or(self.html.as_deref())
            .unwrap_or("");
        preview_text(source, 160)
    }
}

/// Parses a raw RFC 822 message. Never fails hard on malformed input: the
/// error is returned and the caller decides (sync skips the message).
pub fn parse_message(raw: &[u8]) -> Result<ParsedMessage, String> {
    let mail = mailparse::parse_mail(raw).map_err(|error| format!("MIME parse: {error}"))?;
    let mut message = headers_of(&mail);
    walk(&mail, &mut message)?;
    if message.text.is_none() && message.html.is_none() && message.subject.is_empty() {
        // A completely empty parse usually means garbage input.
        return Err("MIME parse: no content found".into());
    }
    Ok(message)
}

/// Parses only the header block (as returned by `BODY.PEEK[HEADER]`).
pub fn parse_header_block(raw: &[u8]) -> Result<ParsedMessage, String> {
    let mail = mailparse::parse_mail(raw).map_err(|error| format!("MIME parse: {error}"))?;
    Ok(headers_of(&mail))
}

fn headers_of(mail: &ParsedMail) -> ParsedMessage {
    ParsedMessage {
        subject: header(mail, "Subject").unwrap_or_default(),
        from: addresses(mail, "From"),
        to: addresses(mail, "To"),
        cc: addresses(mail, "Cc"),
        date_ms: header(mail, "Date")
            .and_then(|value| mailparse::dateparse(&value).ok())
            .map(|seconds| seconds.saturating_mul(1000))
            .unwrap_or(0),
        message_id: header(mail, "Message-ID")
            .map(|value| strip_angle(&value))
            .unwrap_or_default(),
        in_reply_to: header(mail, "In-Reply-To").map(|value| strip_angle(&value)),
        references: header(mail, "References")
            .map(|value| {
                value
                    .split_whitespace()
                    .map(strip_angle)
                    .filter(|id| !id.is_empty())
                    .collect()
            })
            .unwrap_or_default(),
        ..Default::default()
    }
}

fn header(mail: &ParsedMail, name: &str) -> Option<String> {
    mail.headers
        .get_first_value(name)
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
}

fn addresses(mail: &ParsedMail, name: &str) -> Vec<Mailbox> {
    let Some(value) = mail.headers.get_first_value(name) else {
        return Vec::new();
    };
    let Ok(list) = mailparse::addrparse(&value) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in list.iter() {
        match entry {
            MailAddr::Single(info) => out.push(Mailbox {
                name: info.display_name.clone().unwrap_or_default(),
                address: info.addr.clone(),
            }),
            MailAddr::Group(group) => {
                for info in &group.addrs {
                    out.push(Mailbox {
                        name: info.display_name.clone().unwrap_or_default(),
                        address: info.addr.clone(),
                    });
                }
            }
        }
    }
    out
}

fn walk(mail: &ParsedMail, message: &mut ParsedMessage) -> Result<(), String> {
    if !mail.subparts.is_empty() {
        for subpart in &mail.subparts {
            walk(subpart, message)?;
        }
        return Ok(());
    }
    let mimetype = mail.ctype.mimetype.to_ascii_lowercase();
    let disposition = mail.get_content_disposition();
    let is_attachment = disposition.disposition == DispositionType::Attachment
        || disposition
            .params
            .get("filename")
            .is_some_and(|name| !name.is_empty());
    let cid = mail
        .headers
        .get_first_value("Content-ID")
        .map(|value| strip_angle(&value))
        .filter(|value| !value.is_empty());
    if mimetype == "text/plain" && !is_attachment && message.text.is_none() {
        message.text = Some(mail.get_body().unwrap_or_default());
        return Ok(());
    }
    if mimetype == "text/html" && !is_attachment && message.html.is_none() {
        message.html = Some(mail.get_body().unwrap_or_default());
        return Ok(());
    }
    // Anything else with a filename, an attachment disposition or a Content-ID
    // (inline images) is kept as an attachment.
    if is_attachment || cid.is_some() || !mimetype.starts_with("text/") {
        let filename = disposition
            .params
            .get("filename")
            .cloned()
            .or_else(|| mail.ctype.params.get("name").cloned())
            .filter(|name| !name.trim().is_empty())
            .unwrap_or_else(|| format!("part.{}", extension_for(&mimetype)));
        let data = mail.get_body_raw().unwrap_or_default();
        if !data.is_empty() || is_attachment {
            message.attachments.push(ParsedAttachment {
                filename,
                content_type: mimetype,
                cid,
                data,
            });
        }
    }
    Ok(())
}

fn extension_for(mimetype: &str) -> &'static str {
    match mimetype {
        "image/png" => "png",
        "image/jpeg" => "jpg",
        "image/gif" => "gif",
        "image/webp" => "webp",
        "application/pdf" => "pdf",
        "text/plain" => "txt",
        "text/html" => "html",
        "application/zip" => "zip",
        _ => "bin",
    }
}

fn strip_angle(value: &str) -> String {
    value
        .trim()
        .trim_start_matches('<')
        .trim_end_matches('>')
        .trim()
        .to_owned()
}

/// Builds a list preview from a partial `BODY.PEEK[TEXT]<0.N>` fetch. The
/// partial bytes can start mid-MIME (part headers, boundaries), so this is a
/// heuristic: skip header-like lines and boundaries, then collapse. The
/// preview is replaced by a proper one when the full body is fetched.
pub fn preview_from_partial(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    let mut body_started = false;
    let mut kept = String::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if !body_started {
            // Skip MIME/part headers until the first blank line.
            if trimmed.is_empty() {
                body_started = true;
            } else if trimmed.contains(": ")
                && (trimmed.starts_with("Content-")
                    || trimmed.starts_with("MIME-Version")
                    || trimmed.starts_with("Content-Transfer"))
            {
                continue;
            } else {
                body_started = true;
            }
        }
        if trimmed.starts_with("--") && trimmed.ends_with("--") {
            continue;
        }
        if trimmed.starts_with("--") && trimmed.len() > 2 && !trimmed.contains(' ') {
            // Boundary marker line.
            continue;
        }
        if !kept.is_empty() {
            kept.push(' ');
        }
        kept.push_str(trimmed);
        if kept.chars().count() >= 512 {
            break;
        }
    }
    preview_text(&kept, 160)
}

/// Collapses whitespace and cuts to `max` chars for list previews. HTML
/// input is stripped of tags first (a cheap pass; the reading pane uses the
/// real sanitizer).
pub fn preview_text(source: &str, max: usize) -> String {
    let mut text = String::with_capacity(source.len().min(max * 2));
    let mut in_tag = false;
    for ch in source.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => text.push(ch),
            _ => {}
        }
    }
    let collapsed: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.chars().count() > max {
        format!(
            "{}…",
            collapsed
                .chars()
                .take(max.saturating_sub(1))
                .collect::<String>()
        )
    } else {
        collapsed
    }
}

/// Normalizes a subject for threading: strips leading Re:/Fwd: markers
/// (any repetition, any case) and lowercases.
pub fn normalize_subject(subject: &str) -> String {
    let mut rest = subject.trim();
    loop {
        let lower = rest.to_ascii_lowercase();
        let prefix_len = ["re:", "fw:", "fwd:", "rv:"]
            .iter()
            .find_map(|prefix| lower.strip_prefix(prefix).map(|_| prefix.len()));
        match prefix_len {
            // The prefixes are ASCII, so byte slicing stays on char boundaries.
            Some(len) => rest = rest[len..].trim_start(),
            None => break,
        }
    }
    rest.trim().to_ascii_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIMPLE: &str = "From: Alice <alice@example.com>\r\n\
         To: Bob <bob@example.com>, carol@example.com\r\n\
         Subject: =?UTF-8?Q?Hello_=E2=9C=93?=\r\n\
         Date: Tue, 1 Jul 2025 10:00:00 +0000\r\n\
         Message-ID: <m1@example.com>\r\n\
         Content-Type: text/plain; charset=utf-8\r\n\
         \r\n\
         Hi Bob,\r\nsee you soon.\r\n";

    #[test]
    fn parses_simple_message() {
        let message = parse_message(SIMPLE.as_bytes()).expect("parse");
        assert_eq!(message.subject, "Hello ✓");
        assert_eq!(message.sender_name(), "Alice");
        assert_eq!(message.sender_addr(), "alice@example.com");
        assert_eq!(message.to.len(), 2);
        assert_eq!(message.to[1].address, "carol@example.com");
        assert_eq!(message.message_id, "m1@example.com");
        assert!(message.date_ms > 0);
        assert_eq!(
            message.text.as_deref(),
            Some("Hi Bob,\r\nsee you soon.\r\n")
        );
        assert!(message.html.is_none());
        assert!(!message.has_attachments());
        assert!(message.preview().contains("Hi Bob"));
    }

    const MULTIPART: &str = "From: Alice <alice@example.com>\r\n\
         To: bob@example.com\r\n\
         Subject: Multipart\r\n\
         Message-ID: <m2@example.com>\r\n\
         In-Reply-To: <m1@example.com>\r\n\
         References: <m0@example.com> <m1@example.com>\r\n\
         MIME-Version: 1.0\r\n\
         Content-Type: multipart/mixed; boundary=\"BB\"\r\n\
         \r\n\
         --BB\r\n\
         Content-Type: multipart/alternative; boundary=\"AA\"\r\n\
         \r\n\
         --AA\r\n\
         Content-Type: text/plain; charset=utf-8\r\n\
         \r\n\
         plain body\r\n\
         --AA\r\n\
         Content-Type: text/html; charset=utf-8\r\n\
         \r\n\
         <p>html <b>body</b></p>\r\n\
         --AA--\r\n\
         --BB\r\n\
         Content-Type: application/pdf; name=\"doc.pdf\"\r\n\
         Content-Disposition: attachment; filename=\"doc.pdf\"\r\n\
         Content-Transfer-Encoding: base64\r\n\
         \r\n\
         JVBERi0xLjQK\r\n\
         --BB--\r\n";

    #[test]
    fn parses_multipart_with_attachment() {
        let message = parse_message(MULTIPART.as_bytes()).expect("parse");
        // mailparse excludes the CRLF that precedes a boundary delimiter.
        assert_eq!(
            message.text.as_deref().map(str::trim_end),
            Some("plain body")
        );
        assert_eq!(
            message.html.as_deref().map(str::trim_end),
            Some("<p>html <b>body</b></p>")
        );
        assert_eq!(message.references, vec!["m0@example.com", "m1@example.com"]);
        assert_eq!(message.in_reply_to.as_deref(), Some("m1@example.com"));
        assert_eq!(message.attachments.len(), 1);
        let attachment = &message.attachments[0];
        assert_eq!(attachment.filename, "doc.pdf");
        assert_eq!(attachment.content_type, "application/pdf");
        assert_eq!(attachment.data, b"%PDF-1.4\n");
    }

    #[test]
    fn decodes_quoted_printable_and_charsets() {
        let raw = "From: a@example.com\r\n\
             Subject: QP\r\n\
             Content-Type: text/plain; charset=iso-8859-1\r\n\
             Content-Transfer-Encoding: quoted-printable\r\n\
             \r\n\
             ol=E1 mundo=21\r\n";
        let message = parse_message(raw.as_bytes()).expect("parse");
        assert_eq!(message.text.as_deref(), Some("olá mundo!\r\n"));
    }

    #[test]
    fn inline_image_with_cid_is_an_attachment() {
        let raw = "From: a@example.com\r\n\
             Subject: inline\r\n\
             MIME-Version: 1.0\r\n\
             Content-Type: multipart/related; boundary=\"BB\"\r\n\
             \r\n\
             --BB\r\n\
             Content-Type: text/html\r\n\
             \r\n\
             <img src=\"cid:logo@x\">\r\n\
             --BB\r\n\
             Content-Type: image/png; name=\"logo.png\"\r\n\
             Content-ID: <logo@x>\r\n\
             Content-Transfer-Encoding: base64\r\n\
             \r\n\
             iVBORw0KGgo=\r\n\
             --BB--\r\n";
        let message = parse_message(raw.as_bytes()).expect("parse");
        assert_eq!(message.attachments.len(), 1);
        assert_eq!(message.attachments[0].cid.as_deref(), Some("logo@x"));
    }

    #[test]
    fn normalizes_subjects_for_threading() {
        assert_eq!(normalize_subject("Re: Hello"), "hello");
        assert_eq!(normalize_subject("RE: Fwd: Re: Hello World"), "hello world");
        assert_eq!(normalize_subject("  Hello  "), "hello");
        assert_eq!(normalize_subject(""), "");
    }

    #[test]
    fn preview_collapses_and_strips_tags() {
        assert_eq!(
            preview_text("<p>Hi   there</p>\n<b>all</b>", 160),
            "Hi there all"
        );
        let long = "a".repeat(500);
        assert_eq!(preview_text(&long, 10).chars().count(), 10);
    }
}
