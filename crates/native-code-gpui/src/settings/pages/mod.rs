//! One file per Settings page, each a port of its SettingsView.tsx function.
mod account;
mod appearance;
mod archive;
mod backup;
mod bots;
mod chat;
mod computer;
mod connections;
mod desktops;
mod diagnostics;
mod email;
mod general;
mod images;
mod inbox;
mod instructions;
mod keybindings;
mod mcp;
mod mobile;
mod privacy;
mod proactivity;
mod providers;
mod sandbox;
mod skills;
mod telegram;
mod usage;
mod voice;
pub(crate) use mcp::McpState;
pub(super) use skills::SkillsLibraryState;
pub(crate) use usage::UsageBudgetState;
pub(crate) use voice::VoiceState;
mod vault;
mod web;
mod webhooks;
mod worktrees;

pub(crate) use account::AccountState;
pub(super) use appearance::parse_hex;
pub(crate) use appearance::{ACCENTS, swatch};
pub(crate) use backup::BackupState;
pub(crate) use computer::ComputerState;
pub(super) use connections::ConnectionsState;
pub(crate) use desktops::DesktopsState;
pub(crate) use images::ImagesState;
pub(crate) use keybindings::command_shortcut;
pub(super) use mobile::MobileState;
pub(crate) use proactivity::ProactivityState;
pub(crate) use providers::CustomEnginesState;
pub(crate) use sandbox::SandboxState;
pub(crate) use telegram::TelegramState;
pub(crate) use vault::VaultState;
pub(crate) use web::WebState;
pub(crate) use webhooks::WebhooksState;

use super::{Section, SettingsView};
use gpui::{AnyElement, Context, Window};

impl SettingsView {
    /// The page's main action, beside its name.
    pub(super) fn page_action(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        match self.section {
            Section::Mcp => Some(self.mcp_actions(cx)),
            Section::Web => Some(self.web_action(cx)),
            Section::Vault => self.vault_action(cx),
            Section::Skills => Some(self.skills_actions(cx)),
            Section::Webhooks => Some(self.webhooks_action(cx)),
            _ => None,
        }
    }

    pub(super) fn page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        match self.section {
            Section::General => self.general_page(cx),
            Section::Account => self.account_page(window, cx),
            Section::Connections => {
                // As on the earlier desktop and in the phone app's copy:
                // Settings → Connections holds both machines and phones.
                let mut page = self.connections_page(cx);
                page.extend(self.mobile_page(cx));
                page
            }
            Section::Appearance => self.appearance_page(window, cx),
            Section::Usage => self.usage_page(cx),
            Section::Keybindings => self.keybindings_page(cx),
            Section::Vault => self.vault_page(window, cx),
            Section::Diagnostics => self.diagnostics_page(cx),
            Section::Privacy => self.privacy_page(cx),
            Section::Backup => self.backup_page(window, cx),
            Section::Chat => self.chat_page(cx),
            Section::Voice => self.voice_page(cx),
            Section::Instructions => self.instructions_page(cx),
            Section::ComputerUse => self.computer_page(cx),
            Section::Desktops => self.desktops_page(cx),
            Section::Providers => self.providers_page(cx),
            Section::Images => self.images_page(cx),
            Section::Sandbox => self.sandbox_page(cx),
            Section::Mcp => self.mcp_page(cx),
            Section::Web => self.web_page(cx),
            Section::Skills => self.skills_page(cx),
            Section::Bots => self.bots_page(cx),
            Section::Proactivity => self.proactivity_page(cx),
            Section::Inbox => self.inbox_page(cx),
            Section::Email => self.email_page(cx),
            Section::Webhooks => self.webhooks_page(window, cx),
            Section::Telegram => self.telegram_page(window, cx),
            Section::Archive => self.archive_page(cx),
            Section::Worktrees => self.worktrees_page(cx),
        }
    }
}
