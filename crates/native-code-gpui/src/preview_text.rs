//! Plain one-line previews of Markdown messages for Bot cards, the
//! Projects & threads view and launched-session cards.
use native_code_core::transcript::Row;

/// Strips raw Markdown noise (fences, headings, emphasis, code ticks, link
/// targets, list and quote markers), collapses whitespace and bounds the
/// result to `max_chars`, ending with a single ellipsis when clipped.
pub(crate) fn plain_preview(text: &str, max_chars: usize) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut in_fence = false;
    for raw in text.lines() {
        let line = raw.trim();
        if line.starts_with("```") || line.starts_with("~~~") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            if !line.is_empty() {
                parts.push(line.to_owned());
            }
            continue;
        }
        if line.is_empty() {
            continue;
        }
        // Markdown table rows and separators (| a | b |, | --- | :---: |)
        // are structural noise in a one-line preview.
        if line.starts_with('|') && line.ends_with('|') && line.matches('|').count() >= 2 {
            continue;
        }
        // Horizontal rules.
        if line.chars().count() >= 3
            && line.chars().all(|c| matches!(c, '-' | '*' | '_' | ' '))
            && line.chars().any(|c| c == '-' || c == '*')
        {
            continue;
        }
        let mut body = line.to_owned();
        loop {
            let trimmed = body.trim_start();
            if let Some(rest) = trimmed.strip_prefix('>') {
                body = rest.trim_start().to_owned();
                continue;
            }
            if let Some(rest) = trimmed.strip_prefix('#') {
                body = rest.trim_start().to_owned();
                continue;
            }
            if let Some(rest) = trimmed
                .strip_prefix("- ")
                .or_else(|| trimmed.strip_prefix("* "))
                .or_else(|| trimmed.strip_prefix("+ "))
            {
                body = rest.to_owned();
                continue;
            }
            let digits = trimmed.chars().take_while(char::is_ascii_digit).count();
            if digits > 0 && digits <= 3 {
                let rest = &trimmed[digits..];
                if let Some(rest) = rest.strip_prefix(". ").or_else(|| rest.strip_prefix(") ")) {
                    body = rest.to_owned();
                    continue;
                }
            }
            break;
        }
        if !body.trim().is_empty() {
            parts.push(body);
        }
    }
    let joined = clean_inline(&parts.join(" "));
    let collapsed = joined.split_whitespace().collect::<Vec<_>>().join(" ");
    truncate_chars(&collapsed, max_chars)
}

/// Removes inline Markdown markers while keeping the readable text.
fn clean_inline(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        match c {
            '\\' if i + 1 < chars.len() => {
                out.push(chars[i + 1]);
                i += 2;
            }
            '!' if i + 1 < chars.len() && chars[i + 1] == '[' => {
                if let Some((label, next)) = markdown_link(&chars, i + 1) {
                    out.push_str(&label);
                    i = next;
                } else {
                    out.push(c);
                    i += 1;
                }
            }
            '[' => {
                if let Some((label, next)) = markdown_link(&chars, i) {
                    out.push_str(&label);
                    i = next;
                } else {
                    out.push(c);
                    i += 1;
                }
            }
            '`' | '*' => i += 1,
            '~' if i + 1 < chars.len() && chars[i + 1] == '~' => i += 2,
            '_' => {
                let prev = i.checked_sub(1).and_then(|ix| chars.get(ix));
                let next = chars.get(i + 1);
                let boundary = |c: Option<&char>| c.is_none_or(|c| !c.is_alphanumeric());
                if boundary(prev) || boundary(next) {
                    i += 1;
                } else {
                    out.push(c);
                    i += 1;
                }
            }
            '<' => {
                let tag = chars
                    .get(i + 1)
                    .is_some_and(|next| next.is_ascii_alphabetic() || matches!(next, '/' | '!'));
                if tag
                    && let Some(end) = chars[i + 1..]
                        .iter()
                        .position(|c| *c == '>')
                        .map(|ix| ix + i + 1)
                    && end - i <= 120
                {
                    i = end + 1;
                } else {
                    out.push(c);
                    i += 1;
                }
            }
            _ => {
                out.push(c);
                i += 1;
            }
        }
    }
    out
}

/// Parses `[label](target)` starting at `start` (the `[`). Returns the label
/// and the index after the closing `)`.
fn markdown_link(chars: &[char], start: usize) -> Option<(String, usize)> {
    let close = chars[start + 1..]
        .iter()
        .position(|c| *c == ']')
        .map(|ix| ix + start + 1)?;
    if chars.get(close + 1) != Some(&'(') {
        return None;
    }
    let end = chars[close + 2..]
        .iter()
        .position(|c| *c == ')')
        .map(|ix| ix + close + 2)?;
    let label: String = chars[start + 1..close].iter().collect();
    Some((label, end + 1))
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    let count = text.chars().count();
    if count <= max_chars {
        return text.to_owned();
    }
    let keep = max_chars.saturating_sub(1);
    let mut clipped: String = text.chars().take(keep).collect();
    let trimmed = clipped.trim_end().len();
    clipped.truncate(trimmed);
    clipped.push('…');
    clipped
}

/// The last non-empty assistant prose in a transcript, as a plain snippet.
pub(crate) fn last_assistant_text(rows: &[Row], max_chars: usize) -> Option<String> {
    let usable = |row: &Row| {
        row.role == "assistant"
            && !row.text.trim().is_empty()
            && !row.text.trim_start().starts_with("<reaction>")
    };
    let end = rows.iter().rposition(usable)?;
    let mut start = end;
    while start > 0
        && rows[start - 1].role == "assistant"
        && !rows[start - 1].text.trim().is_empty()
    {
        start -= 1;
    }
    let text: String = rows[start..=end]
        .iter()
        .map(|row| row.text.as_str())
        .collect();
    let plain = plain_preview(&text, max_chars);
    (!plain.is_empty()).then_some(plain)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_markdown_noise_and_bounds_the_preview() {
        assert_eq!(
            plain_preview(
                "## Plan\n\n- **Fix** the [composer](https://example.com) `bug`\n> quoted ~~old~~\n```rust\nfn main() {}\n```\n---\n| a | b |\n| --- | --- |\nDone.",
                120
            ),
            "Plan Fix the composer bug quoted old fn main() {} Done."
        );
        assert_eq!(
            plain_preview("snake_case and _emphasis_ ~/path", 120),
            "snake_case and emphasis ~/path"
        );
        assert_eq!(plain_preview("one    two\n\nthree", 120), "one two three");
        let long = plain_preview(&"palabra ".repeat(40), 20);
        assert!(long.chars().count() <= 20);
        assert!(long.ends_with('…'));
        assert!(!long.contains("palabra palabra palabra"));
        assert_eq!(plain_preview("", 10), "");
    }

    #[test]
    fn last_assistant_text_skips_reactions_and_joins_contiguous_rows() {
        let row = |role: &str, text: &str| Row {
            role: role.into(),
            text: text.into(),
            first: true,
            sent_at: None,
        };
        let rows = vec![
            row("user", "Question"),
            row("assistant", ""),
            row("assistant", "## Result\n**Done**"),
            row("mono-card", "{}"),
            row("assistant", "<reaction>👍</reaction>"),
        ];
        assert_eq!(
            last_assistant_text(&rows, 80).as_deref(),
            Some("Result Done")
        );
    }
}
