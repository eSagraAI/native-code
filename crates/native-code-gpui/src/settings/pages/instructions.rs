//! Settings → Agent instructions: the simple global instructions field,
//! project-instruction toggle and the deduplicated project preview. The
//! control layer injects this into every harness (Claude, Codex, ACP,
//! OpenCode, Pi and omp) independently of what each CLI reads on its own.
use crate::{
    input::Input,
    settings::{
        SettingsEvent, SettingsView,
        widgets::{loading, note, titled},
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
                "How should your agents work?",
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

    /// Reads the project's instruction files off the UI thread, once per
    /// project: long ones would otherwise be read again by every frame.
    fn load_instructions_preview(&mut self, cx: &mut Context<Self>) {
        let project = self.selected_project.clone();
        if self
            .instructions_preview
            .as_ref()
            .is_some_and(|(of, _)| *of == project)
        {
            return;
        }
        self.instructions_preview = Some((project.clone(), None));
        let work = cx.background_executor().spawn({
            let project = project.clone();
            async move { native_code_core::control::preview_project_instructions(&project) }
        });
        cx.spawn(async move |this, cx| {
            let text = work.await;
            let _ = this.update(cx, |this, cx| {
                if let Some((of, slot)) = &mut this.instructions_preview
                    && *of == project
                {
                    *slot = Some(text.into());
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn instructions_page(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let input = self.instructions_input(cx);
        self.load_instructions_preview(cx);
        let editor = div()
            .debug_selector(|| "settings-agent-instructions".into())
            .px_4()
            .py_3()
            .child(input)
            .into_any_element();
        let toggle = self.toggle(
            "project-instructions",
            "Project instructions",
            self.prefs.project_instructions,
            false,
            cx,
            |this, on, cx| this.update(cx, |prefs| prefs.project_instructions = on),
        );
        let mut project = vec![self.row(
            Some("project-instructions"),
            true,
            titled(
                "Use project files",
                "From the project root down to the current folder. Repeated content is added once, and files an agent already reads by itself are skipped.",
            ),
            Some("AGENTS.md, CLAUDE.md and .cursorrules".into()),
            vec![toggle],
        )];
        let preview = self
            .instructions_preview
            .as_ref()
            .and_then(|(_, text)| text.clone());
        project.push(match preview {
            None => loading("Reading project files…"),
            Some(text) if text.is_empty() => note("This project has none of these files."),
            Some(text) => self.disclosure_rows(
                "instructions-preview",
                "Preview",
                vec![
                    div()
                        .debug_selector(|| "settings-instructions-preview".into())
                        .px_4()
                        .pb_4()
                        .text_size(px(12.))
                        .line_height(px(18.))
                        .text_color(content(0.65))
                        .child(text)
                        .into_any_element(),
                ],
                cx,
            ),
        });
        vec![
            self.group(
                Some("agent-instructions"),
                true,
                "Your instructions",
                None,
                None,
                vec![editor],
            ),
            self.group(None, false, "Project", None, None, project),
        ]
    }
}
