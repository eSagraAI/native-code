//! Settings → Agent instructions: the simple global instructions field,
//! project-instruction toggle and the deduplicated project preview. The
//! control layer injects this into every harness (Claude, Codex, ACP,
//! OpenCode, Pi and omp) independently of what each CLI reads on its own.
use crate::{
    input::Input,
    settings::{
        SettingsEvent, SettingsView,
        widgets::{note, page_header},
    },
    theme::*,
};
use gpui::{AnyElement, Context, div, prelude::*, px};

impl SettingsView {
    fn instructions_input(&mut self, cx: &mut Context<Self>) -> gpui::Entity<Input> {
        if let Some(input) = self.fields.get("agent-instructions") {
            return input.clone();
        }
        let input = cx.new(|cx| {
            let mut input = Input::multiline_field(
                "Global agent instructions",
                "Always-apply instructions injected into every agent harness…",
                cx,
            );
            input.set_font_size(12.);
            input.set_min_height(120.);
            input.set_text(self.prefs.agent_instructions.clone(), cx);
            input
        });
        self._subscriptions.push(cx.subscribe(
            &input,
            |this, input, _: &crate::input::Changed, cx| {
                let text = input.read(cx).content.to_string();
                if this.prefs.agent_instructions != text {
                    this.prefs.agent_instructions = text;
                    cx.emit(SettingsEvent::Changed(Box::new(this.prefs.clone())));
                    cx.notify();
                }
            },
        ));
        self.fields
            .insert("agent-instructions".into(), input.clone());
        input
    }

    pub(super) fn instructions_page(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let input = self.instructions_input(cx);
        let project_enabled = self.prefs.project_instructions;
        let preview =
            native_code_core::control::preview_project_instructions(&self.selected_project);
        let mut page =
            vec![page_header(
            "Agent instructions",
            "Applied by Native Code's control layer to every harness, for threads and Bots.",
        )
        .into_any_element()];
        page.push(
            div()
                .relative()
                .child(self.reveal_probe("agent-instructions"))
                .flex()
                .flex_col()
                .gap_2()
                .px_4()
                .py(px(12.))
                .rounded_xl()
                .border_1()
                .border_color(content(0.1))
                .bg(content(0.03))
                .child(
                    div()
                        .text_size(px(13.))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .child("Global instructions"),
                )
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(content(0.45))
                        .child("Passed as system/developer instructions on every turn (Claude, Codex, ACP, OpenCode, Pi, omp), before project instructions and the skills catalog."),
                )
                .child(div().debug_selector(|| "settings-agent-instructions".into()).child(input))
                .child(note("Changes apply to the next turn; saved instructions are never sent to the CLI's own config files."))
                .into_any_element(),
        );
        page.push(
            div()
                .mt_4()
                .rounded_xl()
                .border_1()
                .border_color(content(0.1))
                .bg(content(0.03))
                .child(
                    div()
                        .relative()
                        .child(self.reveal_probe("project-instructions"))
                        .child(self.row(
                            Some("project-instructions"),
                            true,
                            "Project instructions",
                            Some("Inject AGENTS.md, CLAUDE.md and .cursorrules from the project root to the current folder. Same-content files are deduplicated; a file the harness already reads natively is skipped for that harness.".into()),
                            vec![self.toggle(
                                "project-instructions",
                                "Project instructions",
                                project_enabled,
                                false,
                                cx,
                                |this, on, cx| {
                                    this.update(cx, |prefs| prefs.project_instructions = on);
                                },
                            )],
                        )),
                )
                .into_any_element(),
        );
        let preview_text = if preview.is_empty() {
            "No AGENTS.md, CLAUDE.md or .cursorrules found for this project.".to_owned()
        } else {
            preview
        };
        page.push(
            div()
                .mt_4()
                .rounded_xl()
                .border_1()
                .border_color(content(0.1))
                .bg(content(0.03))
                .child(
                    div()
                        .px_4()
                        .py(px(10.))
                        .text_size(px(12.))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child("Project preview"),
                )
                .child(
                    div()
                        .debug_selector(|| "settings-instructions-preview".into())
                        .px_4()
                        .pb_4()
                        .text_size(px(11.5))
                        .line_height(px(17.))
                        .text_color(content(0.65))
                        .child(preview_text),
                )
                .into_any_element(),
        );
        page
    }
}
