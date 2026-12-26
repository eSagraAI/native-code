use crate::{
    settings::{
        SettingsView,
        data::Tree,
        management::Target,
        widgets::{
            Choice, Tone, card, empty, group_title, loading, notice, primary_button, status_badge,
            titled,
        },
    },
    theme::*,
};
use gpui::{AnyElement, Context, SharedString, div, prelude::*, px};
impl SettingsView {
    pub(super) fn worktrees_page(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let project = self.project_picker(cx);
        let ready = !self.discovery_loading
            && self.discovery.worktrees.error.is_none()
            && !self.discovery.worktrees.main.is_empty();
        let toolbar = div()
            .relative()
            .child(self.reveal_probe("project-worktrees"))
            .pb_5()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(project)
            .child(div().flex_1())
            .child(self.refresh_button("refresh-settings-worktrees", "Refresh", cx))
            .child(
                primary_button("create-settings-worktree", "Create worktree", !ready).on_click(
                    cx.listener(move |this, _, window, cx| {
                        if ready {
                            this.open_management(Target::Worktree, window, cx);
                        }
                    }),
                ),
            )
            .into_any_element();
        let mut page = vec![toolbar];
        if let Some(error) = &self.discovery.worktrees.error {
            if error.contains("not a git repository") {
                page.push(self.lead(vec![
                    empty(
                        "folder-tree",
                        "This project isn't a Git repository",
                        Some("Worktrees need one.".into()),
                        None,
                    )
                    .into_any_element(),
                ]));
                return page;
            }
            page.push(notice(
                "settings-page-error",
                Tone::Bad,
                error.clone(),
                None,
            ));
            return page;
        }
        let list = if self.selected_project.is_empty() {
            vec![empty("folder-tree", "Add a project first", None, None).into_any_element()]
        } else if self.discovery_loading {
            vec![loading("Loading worktrees…")]
        } else if self.discovery.worktrees.trees.is_empty() {
            vec![
                empty(
                    "folder-tree",
                    "No extra worktrees",
                    Some("Work on another branch in its own folder.".into()),
                    None,
                )
                .into_any_element(),
            ]
        } else {
            let trees = self.discovery.worktrees.trees.clone();
            trees
                .into_iter()
                .enumerate()
                .map(|(ix, tree)| self.worktree_row(ix, tree, cx))
                .collect()
        };
        if ready {
            page.push(
                group_title(
                    titled(
                        "Worktrees",
                        format!(
                            "New ones go in {}. Deleting one keeps its sessions and branch, and discards uncommitted changes.",
                            self.discovery.worktrees.default_root.display()
                        ),
                    ),
                    None,
                    None,
                )
                .into_any_element(),
            );
        }
        page.push(card().children(list).into_any_element());
        page
    }

    fn worktree_row(&self, ix: usize, tree: Tree, cx: &mut Context<Self>) -> AnyElement {
        let t = &tree.tree;
        let path = std::path::PathBuf::from(&t.path);
        let count = self
            .ctx
            .sessions
            .iter()
            .filter(|(_, p, _)| native_code_core::files::is_equal_or_inside(p, &t.path))
            .count();
        let state = if t.missing {
            Some(("Missing folder", status_fail()))
        } else {
            match tree.dirty {
                Some(true) => Some(("Uncommitted changes", status_warn())),
                Some(false) => None,
                None => Some(("Status unavailable", content(0.5))),
            }
        };
        let name = t.branch.clone().unwrap_or_else(|| {
            format!("Detached at {}", t.head.chars().take(7).collect::<String>())
        });
        let mut facts = vec![
            path.file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            format!(
                "{count} {}",
                if count == 1 { "session" } else { "sessions" }
            ),
        ];
        if tree.unpushed > 0 {
            facts.push(format!("{} unpublished commits", tree.unpushed));
        }
        if tree.locked {
            facts.push("Locked".into());
        }
        let blocked = tree.locked || t.branch.is_none();
        let missing = t.missing;
        let mut controls = Vec::new();
        if let Some((label, tint)) = state {
            controls.push(status_badge(label, tint, false));
        }
        controls.push(self.more_menu(
            SharedString::from(format!("worktree-more-{ix}")),
            format!("More for {name}"),
            false,
            vec![
                Choice::new("reveal-tree", "Show in folder", "folder-open", move |_, _, cx| {
                    cx.reveal_path(&path)
                })
                .disabled(missing),
                Choice::new("delete-tree", "Delete…", "trash", {
                    let tree = tree.clone();
                    move |this, window, cx| {
                        this.open_management(Target::DeleteTree(tree.clone()), window, cx)
                    }
                })
                .danger()
                .disabled(blocked),
            ],
            cx,
        ));
        self.row(
            None,
            ix == 0,
            div()
                .flex()
                .items_center()
                .gap(px(7.))
                .child(icon("git-branch", 14.).text_color(content(0.5)))
                .child(div().min_w_0().truncate().child(name)),
            Some(facts.join(" · ").into()),
            controls,
        )
    }
}
