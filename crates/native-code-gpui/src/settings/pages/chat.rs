//! ChatPage: transcript, composer, editor and review controls, with the less
//! common rendering extras behind one collapsed Advanced disclosure.
use crate::settings::SettingsView;
use gpui::{AnyElement, Context};

impl SettingsView {
    pub(super) fn chat_page(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = self.prefs.clone();
        let transcript = vec![
            self.row(
                Some("transcript-layout"),
                true,
                "Transcript layout",
                None,
                vec![self.segmented(
                    "transcript-layout",
                    "Transcript layout",
                    &p.transcript_layout,
                    &[("full", "Full width"), ("chat", "Chat")],
                    cx,
                    |this, v, cx| this.update(cx, |p| p.transcript_layout = v.into()),
                )],
            ),
            self.toggle_row(
                "anchor-prompts",
                false,
                "Anchor prompts to top",
                None,
                p.anchor_prompts,
                cx,
                |p, on| p.anchor_prompts = on,
            ),
        ];
        let composer = vec![
            self.row(
                Some("follow-up"),
                true,
                "Follow-up behavior",
                Some("What a message does while an agent works.".into()),
                vec![self.segmented(
                    "follow-up",
                    "Follow-up behavior",
                    &p.follow_up,
                    &[("queue", "Queue"), ("steer", "Steer")],
                    cx,
                    |this, v, cx| this.update(cx, |p| p.follow_up = v.into()),
                )],
            ),
            self.row(
                Some("model-controls"),
                false,
                "Model controls",
                None,
                vec![self.segmented(
                    "model-controls",
                    "Model controls",
                    &p.model_controls,
                    &[("menu", "Menu"), ("beside", "Beside")],
                    cx,
                    |this, v, cx| this.update(cx, |p| p.model_controls = v.into()),
                )],
            ),
            self.toggle_row(
                "composer-autocorrect",
                false,
                "Autocorrect",
                None,
                p.autocorrect,
                cx,
                |p, on| p.autocorrect = on,
            ),
        ];
        let code = vec![
            self.toggle_row(
                "format-on-save",
                true,
                "Format on save",
                Some("Runs Prettier."),
                p.format_on_save,
                cx,
                |p, on| p.format_on_save = on,
            ),
            self.row(
                Some("diff-view"),
                false,
                "Diff view",
                None,
                vec![self.segmented(
                    "diff-view",
                    "Diff view",
                    &p.diff_view,
                    &[("editor", "Editor"), ("unified", "Unified")],
                    cx,
                    |this, v, cx| this.update(cx, |p| p.diff_view = v.into()),
                )],
            ),
        ];
        let advanced = vec![
            self.toggle_row(
                "paced-reveal",
                true,
                "Smooth text reveal",
                None,
                p.paced_reveal,
                cx,
                |p, on| p.paced_reveal = on,
            ),
            self.toggle_row(
                "show-live-steps",
                false,
                "Show steps while working",
                Some("Lists each step as it runs instead of a summary."),
                p.show_live_steps,
                cx,
                |p, on| p.show_live_steps = on,
            ),
            self.toggle_row(
                "fold-finished-work",
                false,
                "Fold finished work",
                Some("Under \"worked for\"."),
                p.fold_finished_work,
                cx,
                |p, on| p.fold_finished_work = on,
            ),
            self.toggle_row(
                "bot-activity",
                false,
                "Show Bot activity",
                Some("Bot steps, inline in the chat."),
                p.show_bot_activity,
                cx,
                |p, on| p.show_bot_activity = on,
            ),
            self.toggle_row(
                "composer-mascot",
                false,
                "Composer avatar",
                Some("The project avatar while an agent works."),
                p.composer_mascot,
                cx,
                |p, on| p.composer_mascot = on,
            ),
            self.row(
                Some("empty-session"),
                false,
                "Empty session",
                None,
                vec![self.segmented(
                    "empty-session",
                    "Empty session",
                    &p.empty_session,
                    &[("ink", "Ink"), ("games", "Games"), ("none", "Off")],
                    cx,
                    |this, v, cx| this.update(cx, |p| p.empty_session = v.into()),
                )],
            ),
        ];
        vec![
            self.group(None, true, "Transcript", None, None, transcript),
            self.group(None, false, "Composer", None, None, composer),
            self.group(None, false, "Code", None, None, code),
            self.disclosure("chat-advanced", "Advanced", None, advanced, cx),
        ]
    }
}
