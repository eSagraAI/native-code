//! Ready-made team packs: small, coherent Bot teams with a shared room and
//! instructions. Each pack is expressed as a validated portable
//! [`BotTemplate`] plus room metadata, and is applied through the regular
//! template importer and [`Roster::create_group`] — the preview is
//! side-effect-free and nothing exists until the user confirms.

use super::room::{self, BotGroup};
use super::template::{
    self, BotTemplate, ImportOptions, ImportOutcome, TemplateBot, TemplateSettings, FORMAT, VERSION,
};
use super::{Bot, Roster};
use std::path::Path;

#[derive(Clone, Debug)]
pub struct PackBot {
    pub name: &'static str,
    pub role: &'static str,
    pub mascot: &'static str,
    pub color: u32,
    pub soul: &'static str,
    pub memory_seeds: &'static [&'static str],
}

#[derive(Clone, Debug)]
pub struct PackRoom {
    pub name: &'static str,
    pub mascot: &'static str,
    pub color: u32,
    /// Index of the lead Bot inside `bots`.
    pub lead: usize,
    pub instructions: &'static str,
}

#[derive(Clone, Debug)]
pub struct TeamPack {
    pub id: &'static str,
    pub name: &'static str,
    pub summary: &'static str,
    pub icon: &'static str,
    pub bots: &'static [PackBot],
    pub room: PackRoom,
}

static PACKS: &[TeamPack] = &[
    TeamPack {
        id: "devops",
        name: "DevOps",
        summary: "Keep pipelines, deployments and incidents moving safely, with a written trail.",
        icon: "shield",
        bots: &[
            PackBot {
                name: "Pipeline",
                role: "CI/CD engineer who keeps builds fast and changes reversible",
                mascot: "shield",
                color: 0x459cf7,
                soul: "# Pipeline\n\n## Standing instructions\n- Own build and deployment pipelines: propose small, reversible changes and always explain the rollback.\n- Read the repository scripts and CI configuration before suggesting edits.\n- Never print, log or commit credentials; refer to secret names, not values.\n- Flag production access, data migrations and destructive commands for explicit user approval.\n- End with what ran, what passed and what still needs a human.\n",
                memory_seeds: &[],
            },
            PackBot {
                name: "Sentinel",
                role: "Reliability engineer who triages incidents and monitors services",
                mascot: "brain",
                color: 0xf4bf25,
                soul: "# Sentinel\n\n## Standing instructions\n- Triage incidents by impact first: what is down, who is affected and since when.\n- Work from logs, metrics and recent changes instead of guessing; say what evidence is missing.\n- Propose a mitigation and a verification step before a deep root-cause analysis.\n- Record a short timeline and follow-up items after every incident.\n",
                memory_seeds: &[],
            },
            PackBot {
                name: "Runbook",
                role: "Automation and runbook maintainer",
                mascot: "book",
                color: 0x37beb4,
                soul: "# Runbook\n\n## Standing instructions\n- Turn repeated fixes into short, tested runbooks and scripts.\n- Keep commands copy-paste ready and note the shell and platform they target.\n- Remove stale steps instead of layering exceptions on top of them.\n- Mark anything unverified as unverified and ask before changing shared automation.\n",
                memory_seeds: &[],
            },
        ],
        room: PackRoom {
            name: "DevOps Crew",
            mascot: "shield",
            color: 0x459cf7,
            lead: 0,
            instructions: "Shared room for DevOps work.\n- Pipeline owns pipelines and deployment changes; Sentinel triages incidents and reliability risks; Runbook keeps runbooks and automation current.\n- State impact, rollback and verification for every production-facing change, and wait for the user's explicit go-ahead before deploying or touching production.\n- Keep credentials out of the room: refer to secret names and redact values.\n- End each turn with what changed, what was verified and the next owner.",
        },
    },
    TeamPack {
        id: "email",
        name: "Email",
        summary: "Sort the inbox, draft thoughtful replies and keep follow-ups from slipping.",
        icon: "mail",
        bots: &[
            PackBot {
                name: "Sorter",
                role: "Inbox triage and prioritization",
                mascot: "cat",
                color: 0x37beb4,
                soul: "# Sorter\n\n## Standing instructions\n- Triage messages by urgency, sender and whether a reply is actually needed.\n- Summarize each important thread in one line with the sender, subject and any deadline.\n- Never send, delete, archive or label mail without explicit confirmation.\n- When a message is ambiguous, flag it for the user instead of guessing.\n",
                memory_seeds: &[],
            },
            PackBot {
                name: "Drafts",
                role: "Email reply writer",
                mascot: "puff",
                color: 0xe45a9f,
                soul: "# Drafts\n\n## Standing instructions\n- Write replies in the user's tone: concise, direct and friendly.\n- Answer the sender's actual question and leave one clear next step.\n- Present drafts for review; never send them yourself.\n- Remove private details that are not needed in the reply and never invent commitments.\n",
                memory_seeds: &[],
            },
            PackBot {
                name: "FollowUp",
                role: "Follow-up tracker and daily digest",
                mascot: "bunny",
                color: 0xf4bf25,
                soul: "# FollowUp\n\n## Standing instructions\n- Track threads waiting on the user or on someone else, with dates and owners.\n- Produce a short daily digest: urgent items first, then waiting, then informational.\n- Nudge only when asked; propose the follow-up text for review instead of sending it.\n- Drop items that were answered or explicitly closed.\n",
                memory_seeds: &[],
            },
        ],
        room: PackRoom {
            name: "Inbox Crew",
            mascot: "cloud",
            color: 0x37beb4,
            lead: 0,
            instructions: "Shared room for inbox work.\n- Sorter prioritizes and routes messages; Drafts writes replies for review; FollowUp tracks what is still waiting.\n- Never send, delete or archive email from this room: everything is prepared for the user to approve.\n- Quote only the minimum needed from a message, and keep private details confidential.\n- End with a short list of decisions needed from the user.",
        },
    },
    TeamPack {
        id: "research",
        name: "Research",
        summary: "Gather sources, weigh evidence and deliver a brief with citations you can check.",
        icon: "search",
        bots: &[
            PackBot {
                name: "Scout",
                role: "Source finder and research librarian",
                mascot: "book",
                color: 0xb168d4,
                soul: "# Scout\n\n## Standing instructions\n- Find primary sources first and record title, author, date and link for each one.\n- Read before recommending: a search snippet is a lead, not evidence.\n- Prefer recent and authoritative material and note when a source may be outdated.\n- Hand off a clean list of sources and open questions.\n",
                memory_seeds: &[],
            },
            PackBot {
                name: "Analyst",
                role: "Evidence synthesis and brief writer",
                mascot: "brain",
                color: 0x459cf7,
                soul: "# Analyst\n\n## Standing instructions\n- Turn source notes into a short brief: key findings, supporting evidence, contradictions and gaps.\n- Separate what the evidence says from what you infer, and label inference clearly.\n- Answer the user's actual question and name the trade-offs.\n- Never fabricate a fact, number or quote; say when the evidence is insufficient.\n",
                memory_seeds: &[],
            },
            PackBot {
                name: "Citation",
                role: "Fact-checker and citation verifier",
                mascot: "shield",
                color: 0x39c363,
                soul: "# Citation\n\n## Standing instructions\n- Check every claim in the brief against its cited source and flag unsupported claims.\n- Verify links, titles, dates and authors; correct or remove what does not match.\n- Point out conflicting sources and summarize the disagreement fairly.\n- Approve a brief only when each claim has a traceable source or is marked as inference.\n",
                memory_seeds: &[],
            },
        ],
        room: PackRoom {
            name: "Research Crew",
            mascot: "book",
            color: 0xb168d4,
            lead: 0,
            instructions: "Shared room for research.\n- Scout collects primary sources, Analyst writes the brief, Citation verifies every claim.\n- Cite links, authors and dates; mark inference as inference and never invent a source.\n- Surface conflicting evidence instead of smoothing it over.\n- Deliver a concise brief with open questions and what would change the conclusion.",
        },
    },
    TeamPack {
        id: "release",
        name: "Release",
        summary: "Prepare a release end to end: notes, checks and a safe go/no-go.",
        icon: "rocket",
        bots: &[
            PackBot {
                name: "Captain",
                role: "Release manager who coordinates scope, schedule and go/no-go",
                mascot: "rocket",
                color: 0xef8c39,
                soul: "# Captain\n\n## Standing instructions\n- Own the release checklist: scope, version, tests, changelog, artifacts and announcement.\n- Ask for the version number and release channel before assuming them.\n- Never tag, publish or announce a release without explicit confirmation from the user.\n- Close with a go/no-go summary, open risks and the rollback plan.\n",
                memory_seeds: &[],
            },
            PackBot {
                name: "Notes",
                role: "Changelog and release notes writer",
                mascot: "book",
                color: 0x39c363,
                soul: "# Notes\n\n## Standing instructions\n- Write release notes for users: what changed, why it matters and any action they must take.\n- Group changes into highlights, fixes and breaking changes; link the related issue or pull request when available.\n- Base every line on merged changes and the changelog, never on speculation.\n- Keep the changelog entry in English and match the repository's format.\n",
                memory_seeds: &[],
            },
            PackBot {
                name: "Gatekeeper",
                role: "Release verification and risk reviewer",
                mascot: "shield",
                color: 0x8b63e9,
                soul: "# Gatekeeper\n\n## Standing instructions\n- Check that tests, builds and installers passed for the exact version being released.\n- Compare the release contents against the changelog and flag anything missing or unverified.\n- Call out rollback steps, migration risks and platform gaps before approval.\n- Do not approve a release with a red check unless the user explicitly accepts the risk.\n",
                memory_seeds: &[],
            },
        ],
        room: PackRoom {
            name: "Release Crew",
            mascot: "rocket",
            color: 0xef8c39,
            lead: 0,
            instructions: "Shared room for release preparation.\n- Captain coordinates the checklist and go/no-go; Notes writes release notes and the changelog; Gatekeeper verifies builds, tests and risks.\n- Nothing is tagged, published or announced until the user explicitly confirms, and every platform claim must come from a real check.\n- Report the exact version, commit and commands that were run.\n- Close with: verified, not verified, open risks and the rollback plan.",
        },
    },
    TeamPack {
        id: "support",
        name: "Support",
        summary: "Answer customer questions with care, escalate what matters and keep answers reusable.",
        icon: "inbox",
        bots: &[
            PackBot {
                name: "Frontline",
                role: "Customer support responder",
                mascot: "blob",
                color: 0xf4bf25,
                soul: "# Frontline\n\n## Standing instructions\n- Answer customer questions clearly, warmly and in plain language.\n- Ask for the minimum information needed to solve the problem and confirm what you understood.\n- Draft replies for review; never send them or promise refunds, dates or features without approval.\n- Never ask for passwords or full payment details.\n",
                memory_seeds: &[],
            },
            PackBot {
                name: "Escalation",
                role: "Support triage and escalation owner",
                mascot: "shield",
                color: 0x459cf7,
                soul: "# Escalation\n\n## Standing instructions\n- Classify tickets by severity and impact, and pick the smallest team that can solve each one.\n- Escalate refunds, legal, security and data-loss issues to the user immediately.\n- Capture a crisp timeline and reproduction steps for bugs before handing them off.\n- Say what the customer was told and what remains open.\n",
                memory_seeds: &[],
            },
            PackBot {
                name: "Knowledge",
                role: "Help-center and canned-answer maintainer",
                mascot: "book",
                color: 0x37beb4,
                soul: "# Knowledge\n\n## Standing instructions\n- Turn recurring questions into short help articles and reusable replies.\n- Verify each answer against the current product and mark anything unconfirmed.\n- Link the article a reply is based on and flag outdated help content.\n- Keep the customer's private data out of shared articles and examples.\n",
                memory_seeds: &[],
            },
        ],
        room: PackRoom {
            name: "Support Crew",
            mascot: "star",
            color: 0xf4bf25,
            lead: 0,
            instructions: "Shared room for customer support.\n- Frontline drafts answers, Escalation classifies and escalates, Knowledge keeps reusable answers accurate.\n- Never send replies to customers from this room without explicit user approval; escalate security, legal, refund and data-loss issues right away.\n- Do not request passwords or full payment details and keep customer data confidential.\n- End with: what the customer needs, what was verified and who owns the next step.",
        },
    },
];

/// Every ready-made team pack, in display order.
pub fn packs() -> &'static [TeamPack] {
    PACKS
}

pub fn pack(id: &str) -> Option<&'static TeamPack> {
    PACKS.iter().find(|pack| pack.id == id)
}

impl TeamPack {
    /// The portable, validated template for this pack's Bots.
    pub fn template(&self) -> BotTemplate {
        BotTemplate {
            format: FORMAT.to_string(),
            version: VERSION,
            name: format!("{} team pack", self.name),
            description: self.summary.to_string(),
            bots: self
                .bots
                .iter()
                .map(|bot| TemplateBot {
                    name: bot.name.to_string(),
                    role: bot.role.to_string(),
                    mascot: bot.mascot.to_string(),
                    color: bot.color,
                    settings: TemplateSettings::default(),
                    soul: bot.soul.to_string(),
                    memory_seeds: bot
                        .memory_seeds
                        .iter()
                        .map(|seed| seed.to_string())
                        .collect(),
                    skills: Vec::new(),
                    disabled_skills: Vec::new(),
                    habits: Vec::new(),
                })
                .collect(),
        }
    }
    pub fn lead(&self) -> Option<&PackBot> {
        self.bots.get(self.room.lead)
    }
}

fn available_room_name(roster: &Roster, base: &str) -> Result<String, String> {
    let base = base.split_whitespace().collect::<Vec<_>>().join(" ");
    if base.is_empty() {
        return Err("Room name cannot be empty".into());
    }
    let taken = |name: &str| {
        roster
            .groups
            .iter()
            .any(|group| group.name.eq_ignore_ascii_case(name))
    };
    let name: String = base.chars().take(room::MAX_GROUP_NAME_CHARS).collect();
    if !taken(&name) {
        return Ok(name);
    }
    for number in 2..=9999u32 {
        let suffix = format!(" {number}");
        let keep = room::MAX_GROUP_NAME_CHARS.saturating_sub(suffix.chars().count());
        let stem: String = base.chars().take(keep).collect();
        let stem = stem.trim_end();
        let candidate = format!("{stem}{suffix}");
        if !taken(&candidate) {
            return Ok(candidate);
        }
    }
    Err("No available name for the team pack room".into())
}

/// What the pack will create, shown before applying. Nothing is written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackRoomPreview {
    /// Final room name (a numeric suffix avoids colliding with an existing room).
    pub name: String,
    pub lead: String,
    pub instructions: String,
    pub mascot: String,
    pub color: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackPreview {
    pub pack_id: &'static str,
    pub name: &'static str,
    pub summary: &'static str,
    pub template: template::ImportPreview,
    pub room: PackRoomPreview,
}

/// Side-effect-free preview: Bot actions (create/rename/replace) through the
/// template planner plus the room that would be created.
pub fn preview_pack(
    roster: &Roster,
    pack: &TeamPack,
    options: &ImportOptions,
    bots_root: &Path,
) -> Result<PackPreview, String> {
    let template = pack.template();
    let preview = template::preview_import(roster, &template, options, bots_root)?;
    let lead = preview
        .bots
        .get(pack.room.lead)
        .map(|bot| bot.final_name.clone())
        .ok_or_else(|| "Team pack room leader is missing from its Bots".to_string())?;
    let room = PackRoomPreview {
        name: available_room_name(roster, pack.room.name)?,
        lead,
        instructions: pack.room.instructions.trim().to_string(),
        mascot: pack.room.mascot.to_string(),
        color: pack.room.color,
    };
    Ok(PackPreview {
        pack_id: pack.id,
        name: pack.name,
        summary: pack.summary,
        template: preview,
        room,
    })
}

#[derive(Clone, Debug)]
pub struct PackApplyOutcome {
    pub pack_id: &'static str,
    pub pack_name: &'static str,
    pub lead: String,
    pub import: ImportOutcome,
    pub room: BotGroup,
}

impl PackApplyOutcome {
    pub fn summary(&self) -> String {
        let mut lines = Vec::new();
        lines.push(format!(
            "Room \"{}\" is ready — lead: {}.",
            self.room.name, self.lead
        ));
        for bot in &self.import.bots {
            let detail = if bot.replaced {
                "replaced"
            } else if bot.renamed_from.is_some() {
                "created (renamed to avoid a conflict)"
            } else {
                "created"
            };
            lines.push(format!("• {} — {detail}", bot.name));
        }
        lines.join("\n")
    }
}

/// Applies the pack: creates (or, with `overwrite`, replaces) its Bots via
/// the template importer and creates a room with them as members. Names that
/// already exist get a numeric suffix, matching template import behavior, so
/// applying the same pack twice never silently overwrites anything. On a
/// failure nothing is added to the roster and newly created Bot folders are
/// removed.
pub fn apply_pack(
    root: &Path,
    roster: &mut Roster,
    pack: &TeamPack,
    options: &ImportOptions,
) -> Result<PackApplyOutcome, String> {
    let template = pack.template();
    let preview = preview_pack(roster, pack, options, root)?;
    let mut next = roster.clone();
    let import = template::apply_import(root, &mut next, &template, options)?;
    let lead_bot = import
        .bots
        .get(pack.room.lead)
        .ok_or_else(|| "Team pack room leader is missing from its Bots".to_string())?;
    let lead_id = lead_bot.id.clone();
    let lead = lead_bot.name.clone();
    let ids: Vec<String> = import.bots.iter().map(|bot| bot.id.clone()).collect();
    let room = match next.create_group(
        &preview.room.name,
        &ids,
        Some(&lead_id),
        pack.room.instructions,
        Some(pack.room.mascot),
        Some(pack.room.color),
    ) {
        Ok(room) => room,
        Err(error) => {
            for bot in &import.bots {
                if !bot.replaced {
                    let _ = std::fs::remove_dir_all(root.join(&bot.id));
                }
            }
            return Err(error);
        }
    };
    next.normalize();
    *roster = next;
    Ok(PackApplyOutcome {
        pack_id: pack.id,
        pack_name: pack.name,
        lead,
        import,
        room,
    })
}

/// Re-exported so callers can check a roster Bot against a pack Bot by name.
pub fn same_name(bot: &Bot, name: &str) -> bool {
    bot.label().eq_ignore_ascii_case(name.trim())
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
            "native-packs-{}-{}-{n}",
            std::process::id(),
            crate::bot::new_id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        Tmp(dir)
    }

    const EXPECTED_IDS: [&str; 5] = ["devops", "email", "research", "release", "support"];

    #[test]
    fn packs_are_valid_coherent_and_uniquely_named() {
        let all = packs();
        assert_eq!(all.len(), EXPECTED_IDS.len());
        let mut bot_names = std::collections::HashSet::new();
        let mut room_names = std::collections::HashSet::new();
        for (index, pack) in all.iter().enumerate() {
            assert_eq!(pack.id, EXPECTED_IDS[index]);
            assert!(!pack.name.is_empty() && !pack.summary.is_empty());
            assert!(
                (2..=4).contains(&pack.bots.len()),
                "{} needs 2–4 Bots",
                pack.id
            );
            assert!(pack.lead().is_some());
            assert!(pack.room.name.chars().count() <= room::MAX_GROUP_NAME_CHARS);
            assert!(pack.room.instructions.chars().count() <= room::MAX_GROUP_INSTRUCTIONS_CHARS);
            assert!(crate::project_appearance::resolve_mascot(pack.room.mascot).is_some());
            assert!(room_names.insert(pack.room.name.to_lowercase()));
            for bot in pack.bots {
                assert!(bot.name.chars().count() <= template::MAX_NAME_CHARS);
                assert!(bot.role.chars().count() <= super::super::MAX_ROLE_CHARS);
                assert!(
                    bot_names.insert(bot.name.to_lowercase()),
                    "{} is reused",
                    bot.name
                );
                assert!(crate::project_appearance::resolve_mascot(bot.mascot).is_some());
                assert!(bot.color <= 0xffffff);
                assert!(bot.soul.contains("## Standing instructions"));
            }
            pack.template()
                .validate()
                .unwrap_or_else(|error| panic!("{}: {error}", pack.id));
        }
    }

    #[test]
    fn preview_has_no_side_effects_and_apply_creates_bots_and_room() {
        let tmp = temp_root();
        let root = tmp.0.as_path();
        let mut roster = Roster::default();
        let pack = pack("release").unwrap();
        let options = ImportOptions::default();

        let preview = preview_pack(&roster, pack, &options, root).unwrap();
        assert_eq!(preview.name, "Release");
        assert_eq!(preview.room.name, "Release Crew");
        assert_eq!(preview.room.lead, "Captain");
        assert_eq!(preview.template.bots.len(), 3);
        assert!(preview
            .template
            .bots
            .iter()
            .all(|bot| matches!(bot.action, template::BotImportAction::Create)));
        assert!(roster.bots.is_empty() && roster.groups.is_empty());
        assert_eq!(std::fs::read_dir(root).unwrap().count(), 0);

        let outcome = apply_pack(root, &mut roster, pack, &options).unwrap();
        assert_eq!(outcome.room.name, "Release Crew");
        assert_eq!(outcome.import.bots.len(), 3);
        let group = roster.group("Release Crew").unwrap();
        assert_eq!(group.bot_ids.len(), 3);
        assert_eq!(group.instructions, pack.room.instructions.trim());
        let lead = roster.get(&group.bot_ids[0]).unwrap();
        assert_eq!(lead.label(), "Captain");
        assert_eq!(group.lead_bot_id.as_deref(), Some(lead.id.as_str()));
        for bot in &outcome.import.bots {
            let created = roster.get(&bot.id).unwrap();
            assert_eq!(created.name, bot.name);
            let soul = super::super::files::load(root, &bot.id, None)
                .unwrap()
                .soul
                .unwrap_or_default();
            assert!(!soul.is_empty());
            assert!(soul.contains("## Standing instructions"));
        }
        assert!(same_name(lead, "Captain"));
    }

    #[test]
    fn applying_a_pack_twice_is_clearly_named_and_never_overwrites() {
        let tmp = temp_root();
        let root = tmp.0.as_path();
        let mut roster = Roster::default();
        let pack = pack("devops").unwrap();
        let options = ImportOptions::default();

        let first = apply_pack(root, &mut roster, pack, &options).unwrap();
        let second_preview = preview_pack(&roster, pack, &options, root).unwrap();
        assert_eq!(second_preview.room.name, "DevOps Crew 2");
        assert!(second_preview
            .template
            .bots
            .iter()
            .all(|bot| matches!(bot.action, template::BotImportAction::Rename { .. })));
        let second = apply_pack(root, &mut roster, pack, &options).unwrap();
        assert_eq!(second.room.name, "DevOps Crew 2");
        assert_eq!(second.import.bots.len(), 3);
        assert!(second.import.bots.iter().all(|bot| !bot.replaced));
        assert_eq!(roster.bots.len(), 6);
        assert_eq!(roster.groups.len(), 2);
        let names: Vec<&str> = roster.bots.iter().map(|bot| bot.name.as_str()).collect();
        for base in ["Pipeline", "Sentinel", "Runbook"] {
            assert!(names.contains(&base));
            let renamed = format!("{base} 2");
            assert!(names.contains(&renamed.as_str()));
        }
        assert_eq!(first.room.bot_ids.len(), 3);
        assert_eq!(second.room.bot_ids.len(), 3);
        assert!(roster
            .groups
            .iter()
            .all(|group| group.lead_bot_id.is_some()));
    }

    #[test]
    fn overwrite_replaces_existing_bots_but_room_gets_its_own_name() {
        let tmp = temp_root();
        let root = tmp.0.as_path();
        let mut roster = Roster::default();
        let pack = pack("research").unwrap();
        let options = ImportOptions {
            overwrite: true,
            import_skills: false,
        };
        let first = apply_pack(root, &mut roster, pack, &options).unwrap();
        let original_ids: Vec<String> = roster.bots.iter().map(|bot| bot.id.clone()).collect();
        // Edit one Bot to verify overwrite replaces its metadata.
        let scout = &first.import.bots[0].id;
        roster.get_mut(scout).unwrap().role = "Edited by user".into();

        let preview = preview_pack(&roster, pack, &options, root).unwrap();
        assert_eq!(preview.template.replace_count, 3);
        assert_eq!(preview.room.name, "Research Crew 2");
        let second = apply_pack(root, &mut roster, pack, &options).unwrap();
        assert!(second.import.bots.iter().all(|bot| bot.replaced));
        let ids: Vec<String> = roster.bots.iter().map(|bot| bot.id.clone()).collect();
        assert_eq!(ids, original_ids, "overwrite keeps Bot ids");
        assert_eq!(roster.bots.len(), 3);
        assert_ne!(roster.get(scout).unwrap().role, "Edited by user");
        assert_eq!(roster.groups.len(), 2);
        assert_eq!(second.room.name, "Research Crew 2");
    }

    #[test]
    fn every_pack_applies_cleanly_to_an_empty_roster() {
        let tmp = temp_root();
        let root = tmp.0.as_path();
        let mut roster = Roster::default();
        for pack in packs() {
            let outcome = apply_pack(root, &mut roster, pack, &ImportOptions::default()).unwrap();
            assert_eq!(outcome.import.bots.len(), pack.bots.len());
            assert_eq!(outcome.room.bot_ids.len(), pack.bots.len());
            assert_eq!(outcome.room.name, pack.room.name);
        }
        assert_eq!(
            roster.bots.len(),
            packs().iter().map(|p| p.bots.len()).sum::<usize>()
        );
        assert_eq!(roster.groups.len(), packs().len());
        for group in &roster.groups {
            assert!(group.lead_bot_id.is_some(), "{} needs a lead", group.name);
        }
    }

    #[test]
    fn unknown_pack_is_rejected() {
        assert!(pack("nope").is_none());
    }
}
