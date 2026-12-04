use super::*;
use gpui_kit::{TestSupportExt, prelude::FluentBuilder};

fn project_label(root: &std::path::Path, roots: &[PathBuf]) -> String {
    let name = root
        .file_name()
        .unwrap_or(root.as_os_str())
        .to_string_lossy();
    let peers: Vec<_> = roots
        .iter()
        .filter(|p| p != &root && p.file_name() == root.file_name())
        .collect();
    if peers.is_empty() {
        return name.into_owned();
    }
    let components: Vec<_> = root.parent().unwrap_or(root).components().collect();
    for count in 1..=components.len() {
        let suffix: PathBuf = components[components.len() - count..].iter().collect();
        if peers
            .iter()
            .all(|p| !p.parent().unwrap_or(p).ends_with(&suffix))
        {
            return format!("{name} · {}", suffix.display());
        }
    }
    root.display().to_string()
}
impl AppShell {
    fn welcome(&self, cx: &mut Context<Self>) -> AnyElement {
        let roots = self.manifest.recent.clone();
        let mut recent = div()
            .id("recent-projects")
            .test_support()
            .role(Role::Group)
            .aria_label("Recent projects")
            .w(px(320.))
            .h_full()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .bg(cx.theme().sidebar)
            .border_r_1()
            .border_color(cx.theme().border)
            .child(
                div()
                    .p_4()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Recent projects"),
            );
        let mut list = div()
            .id("recent-project-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px_2();
        if roots.is_empty() {
            list = list.child(
                div()
                    .p_3()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child("Projects you open will appear here."),
            );
        }
        for (index, path) in roots.iter().enumerate() {
            let available = self.recent_available.get(path).copied();
            let open = path.clone();
            let remove = path.clone();
            list = list.child(
                div()
                    .flex()
                    .items_center()
                    .mb_1()
                    .rounded_md()
                    .hover(|s| s.bg(cx.theme().accent))
                    .child(
                        Button::new(("recent-open", index))
                            .ghost()
                            .h_auto()
                            .py_2()
                            .flex_1()
                            .min_w_0()
                            .justify_start()
                            .icon(IconName::FolderOpen)
                            .accessibility_label(format!("Open recent project {}", path.display()))
                            .tooltip(path.display().to_string())
                            .disabled(self.opening || self.loading || self.close.is_some())
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .min_w_0()
                                    .gap_1()
                                    .child(div().truncate().child(project_label(path, &roots)))
                                    .child(
                                        div()
                                            .truncate()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(path.display().to_string()),
                                    )
                                    .when(available == Some(false), |el| {
                                        el.child(
                                            div()
                                                .text_xs()
                                                .text_color(cx.theme().danger)
                                                .child("Folder unavailable"),
                                        )
                                    }),
                            )
                            .on_click(cx.listener(move |this, _, w, cx| {
                                this.open_path(open.clone(), w, cx)
                            })),
                    )
                    .child(
                        Button::new(("recent-remove", index))
                            .ghost()
                            .small()
                            .icon(IconName::X)
                            .accessibility_label(format!("Remove {} from recent", path.display()))
                            .tooltip("Remove from recent; keep files and drafts")
                            .disabled(self.loading || self.opening || self.close.is_some())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.manifest.recent.retain(|p| p != &remove);
                                this.persist_manifest(cx);
                                cx.notify();
                            })),
                    ),
            );
        }
        recent = recent.child(list);
        div()
            .size_full()
            .flex()
            .child(recent)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap_4()
                    .child(
                        Icon::new(IconName::FolderOpen)
                            .size_8()
                            .text_color(cx.theme().muted_foreground),
                    )
                    .child(
                        div()
                            .text_2xl()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Welcome to Storm"),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child(if self.loading {
                                "Restoring projects…"
                            } else {
                                "Open a folder with + above, or choose a recent project on the left."
                            }),
                    ),
            )
            .into_any_element()
    }
}
impl Render for AppShell {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let roots: Vec<_> = self.projects.iter().map(|p| p.root.clone()).collect();
        let blocked = self.modal || self.close.as_ref().is_some_and(|c| c.blocks_switch());
        let tabs: Vec<_> = self
            .projects
            .iter()
            .map(|tab| {
                let id = tab.id;
                let active = self.active == Some(id);
                let dirty = tab.workspace.read(cx).dirty(cx);
                let label = project_label(&tab.root, &roots);
                div()
                    .id(("project-tab", id.0))
                    .test_support()
                    .role(Role::Tab)
                    .aria_label(format!(
                        "Project {label}{}",
                        if dirty { " (unsaved)" } else { "" }
                    ))
                    .h_10()
                    .min_w(px(130.))
                    .max_w(px(290.))
                    .flex_shrink_0()
                    .px_3()
                    .flex()
                    .items_center()
                    .gap_2()
                    .cursor_pointer()
                    .border_b_2()
                    .border_color(if active {
                        cx.theme().primary
                    } else {
                        cx.theme().tab_bar
                    })
                    .bg(if active {
                        cx.theme().background
                    } else {
                        cx.theme().tab_bar
                    })
                    .hover(|s| s.bg(cx.theme().accent))
                    // A tab press belongs to navigation, not the title bar's drag gesture.
                    .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                    .child(Icon::new(IconName::Folder).size_4().text_color(if active {
                        cx.theme().primary
                    } else {
                        cx.theme().muted_foreground
                    }))
                    .child(div().truncate().text_sm().child(label))
                    .when(dirty, |el| {
                        el.child(div().text_color(cx.theme().primary).child("●"))
                    })
                    .child(
                        Button::new(("close-project", id.0))
                            .ghost()
                            .small()
                            .icon(IconName::X)
                            .accessibility_label(format!("Close project {}", tab.root.display()))
                            .tooltip("Close project · Cmd+Ctrl+W")
                            .disabled(blocked || self.close.is_some())
                            .on_click(cx.listener(move |this, _, w, cx| {
                                cx.stop_propagation();
                                this.request_close(vec![id], false, w, cx);
                            })),
                    )
                    .tooltip({
                        let path = tab.root.display().to_string();
                        move |w, cx| component::tooltip::Tooltip::new(path.clone()).build(w, cx)
                    })
                    .on_click(cx.listener(move |this, _, w, cx| {
                        cx.stop_propagation();
                        this.activate(id, w, cx);
                    }))
            })
            .collect();
        let content = self
            .projects
            .iter()
            .find(|p| Some(p.id) == self.active)
            .map(|p| p.workspace.clone().into_any_element())
            .unwrap_or_else(|| self.welcome(cx));
        div()
            .id("app-shell")
            .role(Role::Group)
            .aria_label("Storm projects")
            .track_focus(&self.focus)
            .key_context("AppShell")
            .size_full()
            .flex()
            .flex_col()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(
                component::TitleBar::new()
                    .h_10()
                    .bg(cx.theme().tab_bar)
                    .border_color(cx.theme().border)
                    .on_close_window(cx.listener(|this, _, w, cx| this.request_quit(w, cx)))
                    .child(
                        // A definite base width keeps TitleBar's internal flex container
                        // from using the combined intrinsic width of all project tabs.
                        div()
                            .w_0()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .flex()
                            .items_center()
                            .child(
                                div()
                                    .id("project-tabs")
                                    .role(Role::TabList)
                                    .flex_initial()
                                    .min_w_0()
                                    .flex()
                                    .items_center()
                                    .overflow_x_scroll()
                                    .track_scroll(&self.tab_scroll)
                                    .children(tabs),
                            )
                            .child(
                                Button::new("add-project")
                                    .ghost()
                                    .small()
                                    .flex_shrink_0()
                                    .icon(IconName::Plus)
                                    .accessibility_label("Open project")
                                    .tooltip(format!(
                                        "Open project · {}",
                                        self.settings.shortcut(CommandId::OpenProject)
                                    ))
                                    .disabled(
                                        self.opening
                                            || self.loading
                                            || self.close.is_some()
                                            || self.modal,
                                    )
                                    .on_click(
                                        cx.listener(|this, _, w, cx| this.open_project(w, cx)),
                                    ),
                            )
                            // Keep a drag target even when tabs fill the scrollable strip.
                            .child(div().flex_1().min_w(px(32.)).h_full()),
                    ),
            )
            .when(self.updates.visible, |el| el.child(self.updates_panel(cx)))
            .when(!self.status.is_empty(), |el| {
                el.child(
                    div()
                        .px_3()
                        .py_2()
                        .flex()
                        .gap_2()
                        .items_center()
                        .bg(cx.theme().muted)
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_sm()
                                .child(self.status.clone()),
                        )
                        .child(
                            Button::new("dismiss-workspace-status")
                                .ghost()
                                .small()
                                .icon(IconName::X)
                                .accessibility_label("Dismiss workspace message")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.status.clear();
                                    cx.notify();
                                })),
                        ),
                )
            })
            .when_some(
                self.close
                    .as_ref()
                    .map(|job| (job.message.clone(), job.cancellable())),
                |el, (message, cancel)| {
                    el.child(
                        div()
                            .px_3()
                            .py_2()
                            .flex()
                            .items_center()
                            .gap_3()
                            .bg(cx.theme().muted)
                            .child(div().flex_1().text_sm().child(message))
                            .child(
                                Button::new("cancel-project-close")
                                    .ghost()
                                    .small()
                                    .label("Cancel close")
                                    .disabled(!cancel)
                                    .on_click(cx.listener(|this, _, _, cx| this.cancel_close(cx))),
                            ),
                    )
                },
            )
            .child(div().flex_1().min_h_0().child(content))
    }
}
#[cfg(test)]
mod tests {
    use super::{project_label, roots_overlap};
    use std::path::PathBuf;
    #[test]
    fn duplicate_names_use_distinguishing_parent_suffixes() {
        let roots = vec![
            PathBuf::from("/work/team-a/api"),
            PathBuf::from("/work/team-b/api"),
            PathBuf::from("/other/team-a/api"),
        ];
        assert_eq!(project_label(&roots[0], &roots), "api · work/team-a");
        assert_eq!(project_label(&roots[1], &roots), "api · team-b");
        assert!(roots_overlap(
            std::path::Path::new("/work/a"),
            std::path::Path::new("/work/a/sub")
        ));
        assert!(!roots_overlap(
            std::path::Path::new("/work/a"),
            std::path::Path::new("/work/ab")
        ));
    }
}
