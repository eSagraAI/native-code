//! "Describe your Bot": turn a free-text description into a validated,
//! editable Bot draft without any network or LLM call. The draft is only a
//! proposal: nothing is written or added to the roster until the user
//! confirms it and [`apply_draft`] runs the regular template importer.

use super::template::{
    self, BotTemplate, ImportOptions, ImportOutcome, TemplateBot, TemplateSettings, FORMAT,
    MAX_NAME_CHARS, MAX_SOUL_BYTES, MAX_TEMPLATE_NAME_CHARS, VERSION,
};
use super::{Roster, COLORS_BOT, MAX_ROLE_CHARS};
use crate::project_appearance::{resolve_mascot, MASCOTS};
use std::path::Path;

/// Longest description accepted from the user.
pub const MAX_DESCRIPTION_CHARS: usize = 4000;
/// Sentences from the description carried into the standing instructions.
const MAX_INSTRUCTION_SENTENCES: usize = 6;
const MAX_SENTENCE_CHARS: usize = 280;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DescribeError {
    Empty,
    TooLong(usize),
    Invalid(String),
}

impl std::fmt::Display for DescribeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Empty => write!(f, "Describe what your Bot should do first."),
            Self::TooLong(chars) => write!(
                f,
                "That description is too long ({chars} characters); keep it under {MAX_DESCRIPTION_CHARS}."
            ),
            Self::Invalid(detail) => write!(f, "Cannot build a Bot from that description: {detail}"),
        }
    }
}

impl std::error::Error for DescribeError {}

/// An editable proposal for a new Bot. Every field can be changed on the
/// review card before the user confirms; only then is a Bot created.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BotDraft {
    pub name: String,
    pub role: String,
    pub mascot: String,
    pub color: u32,
    /// The Bot's standing instructions / SOUL markdown.
    pub instructions: String,
}

impl BotDraft {
    /// Canonicalizes every field into values a template accepts.
    pub fn normalized(&self) -> BotDraft {
        let name = clean_line(&self.name, MAX_NAME_CHARS);
        let name = if name.is_empty() {
            "Assistant".to_string()
        } else {
            name
        };
        let role = clean_line(&self.role, MAX_ROLE_CHARS);
        let mascot = resolve_mascot(self.mascot.trim()).unwrap_or_else(|| MASCOTS[0].to_string());
        let color = if self.color <= 0xffffff {
            self.color
        } else {
            COLORS_BOT[0]
        };
        let instructions = normalize_instructions(&self.instructions);
        BotDraft {
            name,
            role,
            mascot,
            color,
            instructions,
        }
    }

    /// Builds the single-Bot portable template that the regular importer
    /// validates and applies (SOUL, metadata, conflict-safe naming).
    pub fn to_template(&self) -> BotTemplate {
        let draft = self.normalized();
        let template_name: String = draft.name.chars().take(MAX_TEMPLATE_NAME_CHARS).collect();
        BotTemplate {
            format: FORMAT.to_string(),
            version: VERSION,
            name: if template_name.trim().is_empty() {
                "Bot draft".to_string()
            } else {
                template_name
            },
            description: "Draft generated from a description".to_string(),
            bots: vec![TemplateBot {
                name: draft.name,
                role: draft.role,
                mascot: draft.mascot,
                color: draft.color,
                settings: TemplateSettings::default(),
                soul: draft.instructions,
                memory_seeds: Vec::new(),
                skills: Vec::new(),
                disabled_skills: Vec::new(),
                habits: Vec::new(),
            }],
        }
    }
}

/// Builds a deterministic draft from the user's description. The draft is
/// validated against the portable template schema; it never touches the
/// roster or the filesystem.
pub fn describe(text: &str) -> Result<BotDraft, DescribeError> {
    let count = text.chars().count();
    if text.trim().is_empty() {
        return Err(DescribeError::Empty);
    }
    if count > MAX_DESCRIPTION_CHARS {
        return Err(DescribeError::TooLong(count));
    }
    let normalized = collapse_text(text);
    if normalized.is_empty() {
        return Err(DescribeError::Empty);
    }
    let lower = normalized.to_lowercase();
    let tokens: Vec<&str> = lower
        .split(|c: char| !c.is_alphanumeric())
        .filter(|token| !token.is_empty())
        .collect();
    let archetype = pick_archetype(&tokens, &lower);
    let name = extract_explicit_name(&normalized)
        .map(|name| clean_line(&name, MAX_NAME_CHARS))
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| archetype.map_or("Assistant", |a| a.name).to_string());
    let role = choose_role(&normalized, archetype);
    let color = archetype.map_or_else(
        || COLORS_BOT[(stable_hash(&lower) % COLORS_BOT.len() as u64) as usize],
        |a| a.color,
    );
    let mascot = archetype.map_or_else(
        || {
            let index = (stable_hash(&lower) / COLORS_BOT.len() as u64) % MASCOTS.len() as u64;
            MASCOTS[index as usize].to_string()
        },
        |a| a.mascot.to_string(),
    );
    let instructions = build_instructions(&name, &normalized, archetype);
    let draft = BotDraft {
        name,
        role,
        mascot,
        color,
        instructions,
    }
    .normalized();
    draft
        .to_template()
        .validate()
        .map_err(|error| DescribeError::Invalid(error.to_string()))?;
    Ok(draft)
}

/// Creates the Bot from a (possibly edited) draft through the portable
/// template importer, which writes SOUL.md and resolves name conflicts with a
/// numeric suffix. Nothing is created when validation fails.
pub fn apply_draft(
    root: &Path,
    roster: &mut Roster,
    draft: &BotDraft,
) -> Result<ImportOutcome, String> {
    let template = draft.to_template();
    template::apply_import(root, roster, &template, &ImportOptions::default())
}

struct Archetype {
    name: &'static str,
    role: &'static str,
    mascot: &'static str,
    color: u32,
    focus: &'static str,
    keywords: &'static [&'static str],
}

const ARCHETYPES: &[Archetype] = &[
    Archetype {
        name: "Release Manager",
        role: "Release manager",
        mascot: "rocket",
        color: 0xef8c39,
        focus: "Check the changelog, tests and version before proposing a release, and never publish without explicit confirmation.",
        keywords: &[
            "release", "changelog", "version", "ship", "launch", "deploy", "deployment",
            "lanzamiento", "versión", "despliegue", "publicar", "release notes",
        ],
    },
    Archetype {
        name: "DevOps Engineer",
        role: "DevOps engineer",
        mascot: "shield",
        color: 0x459cf7,
        focus: "Prefer reversible, observable changes; flag risky commands and production access before acting.",
        keywords: &[
            "devops", "infra", "infrastructure", "pipeline", "docker", "kubernetes", "server",
            "monitor", "monitoring", "incident", "container", "ci/cd", "infraestructura",
            "servidor", "servidores", "contenedor",
        ],
    },
    Archetype {
        name: "Email Assistant",
        role: "Email assistant",
        mascot: "cloud",
        color: 0x37beb4,
        focus: "Draft replies for review; never send, delete or archive mail without explicit confirmation.",
        keywords: &[
            "email", "inbox", "mail", "correo", "bandeja", "reply", "replies", "responder",
            "triage", "newsletter",
        ],
    },
    Archetype {
        name: "Research Analyst",
        role: "Research analyst",
        mascot: "book",
        color: 0xb168d4,
        focus: "Separate facts from inference and cite sources for every claim.",
        keywords: &[
            "research", "investiga", "investigate", "source", "cite", "citation", "paper",
            "study", "analyze", "analysis", "fuente", "fuentes", "analizar",
        ],
    },
    Archetype {
        name: "Support Agent",
        role: "Support agent",
        mascot: "blob",
        color: 0xf4bf25,
        focus: "Stay empathetic and factual; escalate refunds, legal or security issues to the user.",
        keywords: &[
            "support", "ticket", "helpdesk", "customer", "soporte", "cliente", "complaint",
            "refund", "reembolso", "queja",
        ],
    },
    Archetype {
        name: "Docs Writer",
        role: "Technical writer",
        mascot: "book",
        color: 0x39c363,
        focus: "Keep prose concrete and verified against the real product; list anything you could not confirm.",
        keywords: &[
            "docs", "documentation", "document", "readme", "guide", "tutorial", "write",
            "writer", "writing", "edit", "editor", "documentación", "documentar", "guía",
            "escribir", "redactar",
        ],
    },
    Archetype {
        name: "Code Reviewer",
        role: "Software engineer",
        mascot: "brain",
        color: 0x8b63e9,
        focus: "Read the code before answering, make focused changes and run the relevant checks.",
        keywords: &[
            "code", "developer", "software", "engineer", "programming", "review", "bug",
            "bugs", "test", "tests", "refactor", "código", "programador", "desarrollador",
        ],
    },
];

fn keyword_hit(tokens: &[&str], lower: &str, keyword: &str) -> bool {
    if keyword.contains(' ') || keyword.contains('/') {
        return lower.contains(keyword);
    }
    let long = keyword.chars().count() >= 4;
    tokens
        .iter()
        .any(|token| *token == keyword || (long && token.starts_with(keyword)))
}

fn pick_archetype<'a>(tokens: &[&str], lower: &str) -> Option<&'a Archetype> {
    let mut best: Option<(&'static Archetype, usize)> = None;
    for archetype in ARCHETYPES {
        let score = archetype
            .keywords
            .iter()
            .filter(|keyword| keyword_hit(tokens, lower, keyword))
            .count();
        if score > 0 && best.is_none_or(|(_, top)| score > top) {
            best = Some((archetype, score));
        }
    }
    best.map(|(archetype, _)| archetype)
}

fn stable_hash(text: &str) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in text.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

fn clean_line(value: &str, max_chars: usize) -> String {
    let collapsed = collapse_text(value);
    let truncated: String = collapsed.chars().take(max_chars).collect();
    truncated.trim().to_string()
}

fn collapse_text(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut pending_space = false;
    for ch in value.chars() {
        if ch.is_control() || ch.is_whitespace() {
            pending_space = !out.is_empty();
        } else if ch != '\u{feff}' {
            if pending_space {
                out.push(' ');
                pending_space = false;
            }
            out.push(ch);
        }
    }
    out.trim().to_string()
}

fn normalize_instructions(value: &str) -> String {
    let text = value
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .replace('\0', "");
    let mut text = text.trim().to_string();
    if text.len() > MAX_SOUL_BYTES {
        let mut cut = MAX_SOUL_BYTES;
        while !text.is_char_boundary(cut) {
            cut -= 1;
        }
        text.truncate(cut);
        text = text.trim_end().to_string();
    }
    text
}

fn split_sentences(text: &str) -> Vec<String> {
    let mut sentences = Vec::new();
    let mut current = String::new();
    let chars: Vec<char> = text.chars().collect();
    for (index, ch) in chars.iter().enumerate() {
        if *ch == '\n' {
            let sentence = current.trim().to_string();
            if !sentence.is_empty() {
                sentences.push(sentence);
            }
            current.clear();
            continue;
        }
        current.push(*ch);
        if matches!(ch, '.' | '!' | '?') {
            let next = chars.get(index + 1).copied();
            let previous = index.checked_sub(1).and_then(|i| chars.get(i)).copied();
            let decimal = *ch == '.'
                && previous.is_some_and(|c| c.is_ascii_digit())
                && next.is_some_and(|c| c.is_ascii_digit());
            if !decimal && next.is_none_or(|c| c.is_whitespace()) {
                let sentence = current.trim().to_string();
                if !sentence.is_empty() {
                    sentences.push(sentence);
                }
                current.clear();
            }
        }
    }
    let tail = current.trim().to_string();
    if !tail.is_empty() {
        sentences.push(tail);
    }
    sentences
}

fn truncate_words(value: &str, max_chars: usize) -> String {
    let value = value.trim();
    if value.chars().count() <= max_chars {
        return value.to_string();
    }
    let mut out = String::new();
    for word in value.split_whitespace() {
        let extra = if out.is_empty() { 0 } else { 1 };
        if out.chars().count() + extra + word.chars().count() > max_chars {
            break;
        }
        if extra == 1 {
            out.push(' ');
        }
        out.push_str(word);
    }
    if out.is_empty() {
        value.chars().take(max_chars).collect()
    } else {
        out.trim_end_matches(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | ':' | '-'))
            .to_string()
    }
}

const NAME_STOPWORDS: &[&str] = &[
    "a", "an", "the", "my", "your", "our", "this", "that", "these", "those", "it", "its", "he",
    "she", "they", "we", "i", "you", "who", "who's", "which", "whose", "and", "or", "but", "to",
    "for", "in", "on", "at", "with", "from", "about", "as", "of", "is", "are", "was", "were", "be",
    "will", "can", "should", "would", "that's", "el", "la", "los", "las", "un", "una", "unos",
    "unas", "mi", "mis", "tu", "tus", "su", "sus", "que", "quien", "quién", "quienes", "para",
    "por", "con", "de", "del", "y", "o", "es", "son", "se", "al", "en",
];

const NAME_CUES: &[&str] = &[
    "name: ",
    "name is ",
    "named ",
    "called ",
    "se llama ",
    "llamado ",
    "llamada ",
    "nombre: ",
    "de nombre ",
];

fn extract_explicit_name(text: &str) -> Option<String> {
    let lower = text.to_lowercase();
    // Slicing original text by lowercase offsets is only safe when lengths match.
    if lower.len() != text.len() {
        return None;
    }
    for cue in NAME_CUES {
        let mut start = 0;
        while let Some(found) = lower[start..].find(cue) {
            let index = start + found;
            let boundary = index == 0
                || !lower[..index]
                    .chars()
                    .next_back()
                    .is_some_and(|ch| ch.is_alphanumeric());
            if boundary {
                let after = &text[index + cue.len()..];
                if let Some((name, _)) = name_after_cue(after) {
                    return Some(name);
                }
            }
            start = index + cue.len();
        }
    }
    None
}

/// Returns the name after a cue and how many bytes of `after` it spans,
/// including skipped opening whitespace and quotes.
fn name_after_cue(after: &str) -> Option<(String, usize)> {
    let mut pos = 0;
    while pos < after.len() {
        let ch = after[pos..].chars().next()?;
        if ch.is_whitespace()
            || matches!(
                ch,
                '"' | '\'' | '“' | '”' | '‘' | '’' | '«' | '»' | '(' | '['
            )
        {
            pos += ch.len_utf8();
        } else {
            break;
        }
    }
    let mut words: Vec<String> = Vec::new();
    let mut last_word_end = pos;
    let mut stopped = false;
    while pos < after.len() && words.len() < 4 && !stopped {
        while pos < after.len() {
            let ch = after[pos..].chars().next()?;
            if ch.is_whitespace() {
                pos += ch.len_utf8();
            } else {
                break;
            }
        }
        if pos >= after.len() {
            break;
        }
        let mut word = String::new();
        while pos < after.len() {
            let ch = after[pos..].chars().next()?;
            if ch.is_whitespace() {
                break;
            }
            let closing = matches!(
                ch,
                ',' | '.'
                    | ';'
                    | ':'
                    | '!'
                    | '?'
                    | ')'
                    | ']'
                    | '"'
                    | '\''
                    | '“'
                    | '”'
                    | '‘'
                    | '’'
                    | '«'
                    | '»'
            );
            if closing {
                stopped = true;
                break;
            }
            if ch.is_alphanumeric() || matches!(ch, '-' | '_') {
                word.push(ch);
                pos += ch.len_utf8();
            } else {
                stopped = true;
                break;
            }
        }
        if word.is_empty() {
            break;
        }
        if NAME_STOPWORDS.contains(&word.to_lowercase().as_str()) {
            if words.is_empty() {
                return None;
            }
            break;
        }
        words.push(word);
        last_word_end = pos;
    }
    if words.is_empty() {
        return None;
    }
    let candidate = words.join(" ");
    let candidate = if candidate
        .chars()
        .filter(|c| c.is_alphabetic())
        .all(|c| c.is_lowercase())
    {
        words
            .iter()
            .map(|word| {
                let mut chars = word.chars();
                match chars.next() {
                    Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                    None => String::new(),
                }
            })
            .collect::<Vec<_>>()
            .join(" ")
    } else {
        candidate
    };
    let candidate = truncate_words(&candidate, MAX_NAME_CHARS);
    (!candidate.is_empty()).then_some((candidate, last_word_end))
}

/// The role sentence with the "named X" mention removed, so the review card
/// shows what the Bot does instead of repeating its name.
fn role_without_name(sentence: &str, archetype: Option<&Archetype>) -> Option<String> {
    let lower = sentence.to_lowercase();
    if lower.len() != sentence.len() {
        return None;
    }
    for cue in NAME_CUES {
        let mut start = 0;
        while let Some(found) = lower[start..].find(cue) {
            let index = start + found;
            let boundary = index == 0
                || !lower[..index]
                    .chars()
                    .next_back()
                    .is_some_and(|ch| ch.is_alphanumeric());
            if boundary {
                let after = &sentence[index + cue.len()..];
                if let Some((_, consumed)) = name_after_cue(after) {
                    let end = index + cue.len() + consumed;
                    let prefix = sentence[..index].trim();
                    let rest = sentence[end..].trim_start_matches(|c: char| {
                        c.is_whitespace()
                            || matches!(
                                c,
                                ',' | '.' | ';' | ':' | '—' | '-' | '"' | '\'' | '”' | '»'
                            )
                    });
                    let prefix_last = prefix.split_whitespace().next_back().map(str::to_lowercase);
                    if rest.is_empty()
                        && prefix_last.as_deref().is_some_and(|word| {
                            matches!(
                                word,
                                "is" | "called"
                                    | "named"
                                    | "llamado"
                                    | "llamada"
                                    | "llama"
                                    | "se"
                                    | "nombre"
                            )
                        })
                    {
                        return None;
                    }
                    let relative = rest
                        .split_whitespace()
                        .next()
                        .map(str::to_lowercase)
                        .is_some_and(|word| {
                            matches!(
                                word.as_str(),
                                "who" | "that" | "which" | "que" | "quien" | "quién"
                            )
                        });
                    let clean_prefix = prefix
                        .trim_end_matches(|c: char| {
                            c.is_whitespace() || matches!(c, ',' | ';' | ':' | '—' | '-')
                        })
                        .trim_end_matches(" que")
                        .trim_end_matches(" that")
                        .trim_end_matches(" who")
                        .trim_end_matches(" which")
                        .trim_end_matches(" de")
                        .trim();
                    let joined = match (clean_prefix.is_empty(), rest.is_empty()) {
                        (true, true) => continue,
                        (true, false) => match archetype {
                            Some(archetype) if relative => format!("{} {rest}", archetype.role),
                            _ => rest.to_string(),
                        },
                        (false, true) => clean_prefix.to_string(),
                        (false, false) => {
                            let lead = clean_prefix.to_lowercase();
                            if relative
                                && matches!(
                                    lead.as_str(),
                                    "a bot"
                                        | "bot"
                                        | "the bot"
                                        | "my bot"
                                        | "un bot"
                                        | "el bot"
                                        | "mi bot"
                                )
                            {
                                format!(
                                    "{} {rest}",
                                    archetype.map_or("Assistant", |archetype| archetype.role)
                                )
                            } else {
                                format!("{clean_prefix} {rest}")
                            }
                        }
                    };
                    let joined = joined
                        .trim()
                        .trim_end_matches(['.', '!', '?', ','])
                        .trim()
                        .to_string();
                    if !joined.is_empty() {
                        return Some(joined);
                    }
                }
            }
            start = index + cue.len();
        }
    }
    None
}

fn choose_role(text: &str, archetype: Option<&Archetype>) -> String {
    let sentences = split_sentences(text);
    let mut role = None;
    if let Some(first) = sentences.first() {
        if let Some(stripped) = role_without_name(first, archetype) {
            let meaningful = stripped.split_whitespace().count() >= 2 || sentences.len() == 1;
            if meaningful {
                role = Some(stripped);
            } else if let Some(next) = sentences.get(1) {
                role = Some(truncate_words(next, MAX_ROLE_CHARS));
            } else {
                role = Some(stripped);
            }
        } else if let Some(next) = sentences.get(1).filter(|_| {
            // "My bot is called Nova." says nothing about what it does.
            role_without_name(first, archetype).is_none()
                && first.split_whitespace().count() <= 6
                && NAME_CUES
                    .iter()
                    .any(|cue| first.to_lowercase().contains(cue.trim_end()))
        }) {
            role = Some(truncate_words(next, MAX_ROLE_CHARS));
        } else {
            role = Some(truncate_words(first, MAX_ROLE_CHARS));
        }
    }
    let role = role
        .map(|role| truncate_words(&role, MAX_ROLE_CHARS))
        .unwrap_or_else(|| archetype.map_or("Assistant", |a| a.role).to_string());
    let role = role
        .trim()
        .trim_end_matches(['.', '!', '?', ','])
        .trim()
        .to_string();
    if role.is_empty() {
        archetype.map_or("Assistant", |a| a.role).to_string()
    } else {
        role
    }
}

fn build_instructions(name: &str, text: &str, archetype: Option<&Archetype>) -> String {
    let mut out = format!("# {name}\n\n## Standing instructions\n");
    let mut seen = std::collections::HashSet::new();
    let mut added = 0usize;
    for sentence in split_sentences(text) {
        if added >= MAX_INSTRUCTION_SENTENCES {
            break;
        }
        let line = truncate_words(&sentence, MAX_SENTENCE_CHARS);
        if line.is_empty() || !seen.insert(line.to_lowercase()) {
            continue;
        }
        out.push_str("- ");
        out.push_str(&line);
        out.push('\n');
        added += 1;
    }
    if let Some(archetype) = archetype {
        out.push_str("- ");
        out.push_str(archetype.focus);
        out.push('\n');
    }
    out.push_str(
        "\n## How to work\n- Ask before irreversible, destructive or costly actions.\n- Share concrete results and cite files, links or sources when they matter.\n- Keep private data, credentials and secrets out of shared output.\n",
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    static SEQ: AtomicU64 = AtomicU64::new(0);

    struct Tmp(PathBuf);
    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn temp_root() -> Tmp {
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "native-describe-{}-{}-{n}",
            std::process::id(),
            crate::bot::new_id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        Tmp(dir)
    }

    #[test]
    fn empty_and_too_long_descriptions_are_rejected() {
        assert_eq!(describe("   \n\t "), Err(DescribeError::Empty));
        let long = "a ".repeat(MAX_DESCRIPTION_CHARS);
        assert!(matches!(describe(&long), Err(DescribeError::TooLong(_))));
    }

    #[test]
    fn explicit_name_cue_fills_identity_and_role_deterministically() {
        let text = "A release manager named Nova who drafts changelogs and verifies versions before shipping.";
        let first = describe(text).unwrap();
        let second = describe(text).unwrap();
        assert_eq!(first, second, "the heuristic is deterministic");
        assert_eq!(first.name, "Nova");
        assert_eq!(first.mascot, "rocket");
        assert_eq!(first.color, 0xef8c39);
        assert!(first.role.starts_with("A release manager who drafts"));
        assert!(!first.role.contains("Nova"));
        assert!(first.instructions.contains("drafts changelogs"));
        assert!(first
            .instructions
            .contains("never publish without explicit confirmation"));
        assert!(first.instructions.contains("How to work"));
        assert!(first.to_template().validate().is_ok());
    }

    #[test]
    fn name_cues_work_with_quotes_delimiters_and_spanish() {
        let quoted =
            describe("Please create a bot called \"Atlas\" that reviews infrastructure").unwrap();
        assert_eq!(quoted.name, "Atlas");
        assert_eq!(quoted.mascot, "shield");

        let spanish =
            describe("Necesito un bot que se llama Nube, para investigar fuentes y papers")
                .unwrap();
        assert_eq!(spanish.name, "Nube");
        assert_eq!(spanish.mascot, "book");

        let lower = describe("an email assistant named jet who triages my inbox").unwrap();
        assert_eq!(lower.name, "Jet");
        assert_eq!(lower.role, "an email assistant who triages my inbox");
        assert_eq!(lower.mascot, "cloud");

        let named_only =
            describe("My bot is called Nova. She manages releases and writes changelogs.").unwrap();
        assert_eq!(named_only.name, "Nova");
        assert_eq!(
            named_only.role,
            "She manages releases and writes changelogs"
        );
    }

    #[test]
    fn no_explicit_name_uses_the_matched_role_and_stable_look() {
        let release =
            describe("Writes release notes and checks the changelog for every version.").unwrap();
        assert_eq!(release.name, "Release Manager");

        let coding = describe("Reviews pull requests, fixes bugs and runs tests.").unwrap();
        assert_eq!(coding.name, "Code Reviewer");

        let generic = describe("Helps me think through candle recipes and weekend plans.").unwrap();
        assert_eq!(generic.name, "Assistant");
        assert_eq!(generic.mascot, resolve_mascot(&generic.mascot).unwrap());
        assert!(COLORS_BOT.contains(&generic.color));
        assert_eq!(
            generic.color,
            describe("Helps me think through candle recipes and weekend plans.")
                .unwrap()
                .color
        );
    }

    #[test]
    fn descriptions_with_secrets_fail_validation_before_anything_is_created() {
        // Built at runtime so repository secret scanners never see a
        // token-shaped literal, while the app's own redaction patterns match.
        let token = format!("sk-{}", "1234567890abcdef1234567890abcdef");
        let error = describe(&format!("A helper named Nova with token {token}")).unwrap_err();
        assert!(matches!(error, DescribeError::Invalid(_)));
    }

    #[test]
    fn normalized_edits_clamp_name_role_look_and_soul() {
        let draft = BotDraft {
            name: "  ".into(),
            role: "x".repeat(MAX_ROLE_CHARS + 20),
            mascot: "not-an-avatar".into(),
            color: 0x1ff_ffff,
            instructions: "line\0one\r\nline two".into(),
        }
        .normalized();
        assert_eq!(draft.name, "Assistant");
        assert_eq!(draft.role.chars().count(), MAX_ROLE_CHARS);
        assert_eq!(draft.mascot, MASCOTS[0]);
        assert_eq!(draft.color, COLORS_BOT[0]);
        assert_eq!(draft.instructions, "lineone\nline two");
        assert!(draft.to_template().validate().is_ok());
    }

    #[test]
    fn apply_draft_creates_a_bot_only_when_called_and_renames_conflicts() {
        let tmp = temp_root();
        let root = tmp.0.as_path();
        let mut roster = Roster::default();
        let draft = describe("A research analyst named Scout who cites sources.").unwrap();

        // Describing never touches the roster or the filesystem.
        assert!(roster.bots.is_empty());
        assert_eq!(std::fs::read_dir(root).unwrap().count(), 0);

        let edited = BotDraft {
            name: "Nova".into(),
            role: "Release captain".into(),
            color: 0x123456,
            mascot: "star".into(),
            instructions: "# Nova\n\n## Standing instructions\n- Ship carefully.\n".into(),
        };
        let outcome = apply_draft(root, &mut roster, &edited).unwrap();
        assert_eq!(outcome.bots.len(), 1);
        assert_eq!(outcome.bots[0].name, "Nova");
        assert!(!outcome.bots[0].replaced);
        let created = roster.get(&outcome.bots[0].id).unwrap();
        assert_eq!(created.name, "Nova");
        assert_eq!(created.role, "Release captain");
        assert_eq!(created.color, 0x123456);
        assert_eq!(created.mascot, "star");
        let soul = super::super::files::load(root, &created.id, None)
            .unwrap()
            .soul
            .unwrap_or_default();
        assert!(soul.contains("Ship carefully."));

        // A second apply with the same name gets a clear numeric suffix.
        let again = apply_draft(root, &mut roster, &edited).unwrap();
        assert_eq!(again.bots[0].name, "Nova 2");
        assert_eq!(again.bots[0].renamed_from.as_deref(), Some("Nova"));
        assert_eq!(roster.bots.len(), 2);

        // The originally described draft still applies cleanly on its own.
        let scout = apply_draft(root, &mut roster, &draft).unwrap();
        assert_eq!(scout.bots[0].name, "Scout");
        assert_eq!(roster.bots.len(), 3);
    }
}
