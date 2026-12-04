use super::project_tree::{file_icon, visible_entries};
use super::*;
use component::{
    Disableable, Icon, StyledExt,
    dialog::{DialogAction, DialogButtonProps, DialogClose, DialogFooter},
    input::{Input, InputState},
    tab::{Tab, TabBar},
    tooltip::Tooltip,
};
use gpui_kit::{assets::IconName, prelude::FluentBuilder};
use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

impl ProjectWorkspace {
    pub(super) fn quick_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(project) = &self.project else {
            self.status = "Open a project folder first.".into();
            cx.notify();
            return;
        };
        let root = project.root.clone();
        let paths: Arc<Vec<_>> = Arc::new(
            self.index
                .entries
                .iter()
                .filter(|e| !e.directory)
                .map(|e| e.path.clone())
                .collect(),
        );
        let state = cx.new(|cx| CommandState::new(window, cx));
        let owner = cx.entity().downgrade();
        let generation = self.generation;
        window.open_dialog(cx, move |dialog, _, _| {
            let paths = paths.clone();
            let state = state.clone();
            let owner = owner.clone();
            let root = root.clone();
            dialog
                .close_button(false)
                .p_0()
                .content(move |content, _, _| {
                    let selected = paths.clone();
                    let owner = owner.clone();
                    let root = root.clone();
                    content.child(
                        Command::new(&state)
                            .large()
                            .bordered(false)
                            .placeholder("Find file by path…")
                            .items(paths.iter().map(|path| {
                                CommandItem::new().label(path.to_string_lossy().into_owned())
                            }))
                            .on_confirm(move |index, window, cx| {
                                if let Some(path) = selected.get(index.row) {
                                    window.close_dialog(cx);
                                    let path = root.join(path);
                                    let _ = owner.update(cx, |this, cx| {
                                        if this.generation == generation {
                                            this.open_path(path, None, window, cx);
                                        }
                                    });
                                }
                            }),
                    )
                })
        });
    }
    pub(super) fn run_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search_cancel.store(true, Ordering::Relaxed);
        self.search_cancel = Arc::new(AtomicBool::new(false));
        let cancelled = self.search_cancel.clone();
        self.search_revision += 1;
        let revision = self.search_revision;
        let generation = self.generation;
        let Some(project) = &self.project else {
            return;
        };
        let root = project.root.clone();
        let index = self.index.clone();
        let query = self.search_input.read(cx).value().to_string();
        if query.is_empty() {
            self.search_results = Default::default();
            cx.notify();
            return;
        }
        let buffers: BTreeMap<_, _> = self
            .tabs
            .iter()
            .map(|t| {
                let s = t.document.read(cx).snapshot(cx);
                (s.path, s.text)
            })
            .collect();
        self.search_task = Some(cx.spawn_in(window, async move |owner, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(250))
                .await;
            let result = cx
                .background_spawn(async move {
                    storm_project::search(&root, &index, &query, &buffers, &cancelled)
                })
                .await;
            let _ = owner.update(cx, |this, cx| {
                if revision != this.search_revision || generation != this.generation {
                    return;
                }
                match result {
                    Ok(results) => this.search_results = results,
                    Err(error) => this.status = format!("Search failed: {error:#}").into(),
                }
                cx.notify();
            });
        }));
    }
    pub(super) fn path_dialog(
        &mut self,
        rename: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.project.is_none() || self.saving || self.recovery_error || self.git_mutating {
            return;
        }
        let document = if rename { self.document.clone() } else { None };
        if rename && document.is_none() {
            return;
        }
        let initial = document
            .as_ref()
            .map(|doc| {
                doc.read(cx)
                    .path
                    .strip_prefix(&self.project.as_ref().unwrap().root)
                    .unwrap()
                    .to_string_lossy()
                    .into_owned()
            })
            .unwrap_or_default();
        self.path_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Relative path; parent folder must exist")
                .default_value(initial)
        });
        let input = self.path_input.clone();
        let owner = cx.entity().downgrade();
        let generation = self.generation;
        window.open_dialog(cx, move |dialog, _, _| {
            let input = input.clone();
            let owner = owner.clone();
            let document = document.clone();
            dialog
                .title(if rename { "Rename file" } else { "New file" })
                .button_props(
                    DialogButtonProps::default()
                        .ok_text(if rename { "Rename" } else { "Create" })
                        .show_cancel(true),
                )
                .footer(
                    DialogFooter::new()
                        .child(DialogClose::new().trigger(|button| button.label("Cancel")))
                        .child(DialogAction::new().child(
                            Button::new("confirm-path").primary().label(if rename {
                                "Rename"
                            } else {
                                "Create"
                            }),
                        )),
                )
                .content(move |content, _, _| content.child(Input::new(&input)))
                .on_ok(move |_, window, cx| {
                    let _ = owner.update(cx, |this, cx| {
                        if generation == this.generation {
                            this.mutate_path(document.clone(), window, cx);
                        }
                    });
                    true
                })
        });
    }
    fn mutate_path(
        &mut self,
        document: Option<Entity<storm_editor::Document>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.saving || self.closing || self.git_mutating {
            return;
        }
        let Some(project) = &self.project else {
            return;
        };
        if document
            .as_ref()
            .is_some_and(|doc| !self.tabs.iter().any(|tab| &tab.document == doc))
        {
            return;
        }
        if document.is_none() && self.tabs.len() >= 256 {
            self.status = "Close a tab before creating another file (limit 256).".into();
            cx.notify();
            return;
        }
        let relative = PathBuf::from(self.path_input.read(cx).value().as_ref());
        let root = project.root.clone();
        let generation = self.generation;
        let source = document.as_ref().map(|doc| doc.read(cx).path.clone());
        self.saving = true;
        let work = cx.background_spawn(async move {
            match source {
                Some(source) => {
                    storm_project::rename_file(&root, &source, &relative).map(|path| (path, None))
                }
                None => storm_project::create_file(&root, &relative, "")
                    .map(|file| (file.path, Some(file.text))),
            }
        });
        cx.spawn_in(window, async move |owner, cx| {
            let result = work.await;
            let _ = cx.update(|window, cx| {
                owner.update(cx, |this, cx| {
                    this.saving = false;
                    if generation != this.generation {
                        return;
                    }
                    match result {
                        Ok((path, text)) => {
                            if let Some(doc) = document {
                                doc.update(cx, |doc, cx| doc.rename(path, cx));
                                this.attach_completion(cx);
                                this.activate(doc, None, window, cx);
                            } else {
                                let doc = this.add_document(
                                    path,
                                    text.unwrap(),
                                    this.active_group,
                                    window,
                                    cx,
                                );
                                this.activate(doc, None, window, cx);
                            }
                            this.status = "File updated".into();
                            this.checkpoint(cx);
                            this.scan_disk(window, cx);
                        }
                        Err(error) => {
                            this.status = format!("File operation failed: {error:#}").into()
                        }
                    }
                    cx.notify();
                })
            });
        })
        .detach();
    }
    pub(super) fn reveal_active_file(&mut self, cx: &mut Context<Self>) {
        let Some(project) = &self.project else {
            return;
        };
        let Some(document) = &self.document else {
            return;
        };
        let Ok(relative) = document.read(cx).path.strip_prefix(&project.root) else {
            return;
        };
        self.expanded.extend(
            relative
                .ancestors()
                .skip(1)
                .filter(|path| !path.as_os_str().is_empty())
                .map(PathBuf::from),
        );
        self.tree_reveal = Some(relative.to_path_buf());
        self.refresh_tree(cx);
    }

    pub(super) fn project_sidebar(&self, cx: &mut Context<Self>) -> AnyElement {
        let root = self
            .project
            .as_ref()
            .map(|p| p.root.clone())
            .unwrap_or_default();
        let name = root
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let owner = cx.entity().downgrade();
        let content = if self.settings.sidebar_changes {
            self.git_changes
                .clone()
                .map(IntoElement::into_any_element)
                .unwrap_or_else(|| {
                    div()
                        .p_3()
                        .child("Trust the project and start tools to view changes")
                        .into_any_element()
                })
        } else if self.search_mode {
            let results = self.search_results.hits.clone();
            let search_owner = owner.clone();
            div()
                .size_full()
                .flex()
                .flex_col()
                .gap_2()
                .child(div().px_2().child(Input::new(&self.search_input)))
                .child(div().px_2().text_xs().child(Label::new(format!(
                    "{} matches{} · {} skipped",
                    results.len(),
                    if self.search_results.truncated {
                        "+ (limit)"
                    } else {
                        ""
                    },
                    self.search_results.skipped
                ))))
                .child(
                    uniform_list("search-results", results.len(), move |range, _, cx| {
                        range
                            .map(|i| {
                                let hit = results[i].clone();
                                let path = hit.path.clone();
                                let owner = search_owner.clone();
                                let label = format!(
                                    "{}:{}:{}  {}",
                                    path.strip_prefix(&root).unwrap_or(&path).display(),
                                    hit.line + 1,
                                    hit.column + 1,
                                    hit.preview
                                );
                                div()
                                    .id(("hit", i))
                                    .h_8()
                                    .px_2()
                                    .overflow_hidden()
                                    .text_xs()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(cx.theme().accent))
                                    .child(Label::new(label))
                                    .on_click(move |_, window, cx| {
                                        let _ = owner.update(cx, |this, cx| {
                                            this.open_path(
                                                path.clone(),
                                                Some((hit.line, hit.column)),
                                                window,
                                                cx,
                                            )
                                        });
                                    })
                            })
                            .collect()
                    })
                    .flex_1()
                    .min_h_0(),
                )
                .into_any_element()
        } else {
            let entries = visible_entries(&self.tree.entries, &self.expanded);
            let ignored = self.tree_ignored.clone();
            let active_path = self.document.as_ref().map(|doc| doc.read(cx).path.clone());
            let expanded = self.expanded.clone();
            div()
                .size_full()
                .flex()
                .flex_col()
                .child(
                    div()
                        .h_9()
                        .px_3()
                        .flex()
                        .items_center()
                        .gap_2()
                        .border_b_1()
                        .border_color(cx.theme().sidebar_border)
                        .text_sm()
                        .font_semibold()
                        .child(
                            Icon::new(IconName::FolderOpen)
                                .size(px(16.))
                                .text_color(cx.theme().muted_foreground),
                        )
                        .child(div().flex_1().min_w_0().truncate().child(name)),
                )
                .child(
                    div()
                        .flex()
                        .px_1()
                        .child(Self::command_button("new-file", "New", CommandId::NewFile))
                        .child(Self::command_button(
                            "rename-file",
                            "Rename",
                            CommandId::RenameFile,
                        ))
                        .child(Self::command_button(
                            "folder-open",
                            "Folder…",
                            CommandId::OpenProject,
                        )),
                )
                .child(
                    div()
                        .id("project-tree-container")
                        .role(Role::Tree)
                        .aria_label("Project files")
                        .flex_1()
                        .min_h_0()
                        .child(
                            uniform_list("project-tree", entries.len(), move |range, _, cx| {
                                range
                                    .map(|i| {
                                        let entry = entries[i].clone();
                                        let owner = owner.clone();
                                        let root = root.clone();
                                        let depth =
                                            entry.path.components().count().saturating_sub(1);
                                        let is_expanded = expanded.contains(&entry.path);
                                        let selected = active_path
                                            .as_ref()
                                            .is_some_and(|path| *path == root.join(&entry.path));
                                        let label = entry
                                            .path
                                            .file_name()
                                            .unwrap_or_default()
                                            .to_string_lossy()
                                            .into_owned();
                                        let tooltip = entry.path.to_string_lossy().into_owned();
                                        let (icon, color) = if entry.directory {
                                            (
                                                if is_expanded {
                                                    IconName::FolderOpen
                                                } else {
                                                    IconName::FolderClosed
                                                },
                                                if cx.theme().is_dark() {
                                                    0x91b3da
                                                } else {
                                                    0x587ca5
                                                },
                                            )
                                        } else {
                                            file_icon(&entry.path, cx.theme().is_dark())
                                        };
                                        let selection = cx.theme().selection.opacity(0.45);
                                        let guide = cx.theme().sidebar_border;
                                        let hover = cx.theme().sidebar_accent;
                                        let row = div().id(SharedString::from(format!(
                                            "tree-entry:{}",
                                            entry.path.display()
                                        )));
                                        #[cfg(test)]
                                        let row = {
                                            use gpui_kit::test::TestSupportExt;
                                            row.test_support()
                                        };
                                        row.role(Role::TreeItem)
                                            .aria_label(label.clone())
                                            .aria_level(depth + 1)
                                            .aria_selected(selected)
                                            .when(entry.directory, |row| {
                                                row.aria_expanded(is_expanded)
                                            })
                                            .relative()
                                            .h_7()
                                            .w_full()
                                            .flex()
                                            .items_center()
                                            .pl(px(8. + depth as f32 * 18.))
                                            .pr_2()
                                            .border_l_2()
                                            .border_color(if selected {
                                                cx.theme().ring
                                            } else {
                                                transparent_black()
                                            })
                                            .text_size(px(13.))
                                            .text_color(if ignored.contains(&entry.path) {
                                                rgb(if cx.theme().is_dark() {
                                                    0xe9a15b
                                                } else {
                                                    0x9a560b
                                                })
                                                .into()
                                            } else {
                                                cx.theme().sidebar_foreground
                                            })
                                            .when(selected, |row| row.bg(selection).font_medium())
                                            .overflow_hidden()
                                            .cursor_pointer()
                                            .hover(move |style| {
                                                style.bg(if selected { selection } else { hover })
                                            })
                                            .tooltip(move |window, cx| {
                                                Tooltip::new(tooltip.clone()).build(window, cx)
                                            })
                                            .children((0..depth).map(|level| {
                                                div()
                                                    .absolute()
                                                    .left(px(15. + level as f32 * 18.))
                                                    .top_0()
                                                    .h_full()
                                                    .w_px()
                                                    .bg(guide)
                                            }))
                                            .child(
                                                div()
                                                    .w_4()
                                                    .h_4()
                                                    .mr_1()
                                                    .flex_shrink_0()
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .when(entry.directory, |slot| {
                                                        slot.child(
                                                    Icon::new(if is_expanded {
                                                        IconName::ChevronDown
                                                    } else {
                                                        IconName::ChevronRight
                                                    })
                                                    .size(px(12.))
                                                    .text_color(cx.theme().muted_foreground),
                                                )
                                                    }),
                                            )
                                            .child(
                                                Icon::new(icon)
                                                    .size(px(16.))
                                                    .flex_shrink_0()
                                                    .text_color(rgb(color))
                                                    .mr(px(6.)),
                                            )
                                            .child(div().flex_1().min_w_0().truncate().child(label))
                                            .on_click(move |_, window, cx| {
                                                let _ = owner.update(cx, |this, cx| {
                                                    if entry.directory {
                                                        this.toggle_directory(
                                                            entry.path.clone(),
                                                            cx,
                                                        );
                                                    } else {
                                                        this.open_path(
                                                            root.join(&entry.path),
                                                            None,
                                                            window,
                                                            cx,
                                                        );
                                                    }
                                                });
                                            })
                                    })
                                    .collect()
                            })
                            .track_scroll(&self.tree_scroll)
                            .size_full(),
                        ),
                )
                .child(
                    div()
                        .p_2()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(Label::new(format!(
                            "{} entries{} · {} warnings",
                            self.tree.entries.len(),
                            if self.tree.truncated { "+ (limit)" } else { "" },
                            self.tree.warnings
                        ))),
                )
                .into_any_element()
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(cx.theme().sidebar)
            .child(
                div()
                    .h_10()
                    .flex()
                    .items_center()
                    .px_2()
                    .gap_1()
                    .child(
                        Button::new("project-mode")
                            .ghost()
                            .small()
                            .label("Files")
                            .selected(!self.search_mode && !self.settings.sidebar_changes)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.search_mode = false;
                                this.settings.sidebar_changes = false;
                                this.persist(cx);
                                cx.notify();
                            })),
                    )
                    .child(Self::command_button(
                        "search-mode",
                        "Search",
                        CommandId::SearchProject,
                    ))
                    .child(
                        Self::command_button("changes-mode", "Changes", CommandId::ShowChanges)
                            .selected(self.settings.sidebar_changes),
                    ),
            )
            .child(div().flex_1().min_h_0().child(content))
            .into_any_element()
    }
    pub(super) fn editor_groups(&self, cx: &mut Context<Self>) -> AnyElement {
        let first = self.editor_group(0, cx);
        if !self.split {
            return first;
        }
        h_resizable("editor-groups")
            .on_resize(cx.listener(|this, state: &Entity<ResizableState>, _, cx| {
                let sizes = state.read(cx).sizes();
                if sizes.len() == 2 {
                    this.split_sizes = Some([
                        f32::from(sizes[0]).clamp(1., 10000.),
                        f32::from(sizes[1]).clamp(1., 10000.),
                    ]);
                    this.schedule_checkpoint(cx);
                }
            }))
            .child(
                resizable_panel()
                    .when_some(self.split_sizes, |panel, sizes| panel.size(px(sizes[0])))
                    .child(first),
            )
            .child(
                resizable_panel()
                    .when_some(self.split_sizes, |panel, sizes| panel.size(px(sizes[1])))
                    .child(self.editor_group(1, cx)),
            )
            .into_any_element()
    }
    fn group_button(
        &self,
        group: usize,
        label: &'static str,
        command: CommandId,
        cx: &mut Context<Self>,
    ) -> Button {
        Button::new((label, group))
            .ghost()
            .small()
            .label(label)
            .on_click(cx.listener(move |this, _, window, cx| {
                this.active_group = group;
                this.document = this.active[group].clone();
                if let Some(doc) = this.document.clone() {
                    this.activate(doc, None, window, cx);
                }
                this.dispatch(command, window, cx);
            }))
    }
    fn editor_group(&self, group: usize, cx: &mut Context<Self>) -> AnyElement {
        let preview_active = group == 0 && self.git_preview_active;
        let mut tabs: Vec<_> = self
            .tabs
            .iter()
            .filter(|t| t.group == group)
            .map(|tab| {
                let document = tab.document.clone();
                let doc = document.read(cx);
                let label = doc.path.file_name().unwrap_or_default().to_string_lossy();
                let dirty = doc.dirty(cx) || tab.missing;
                let accessible_label = format!("{label}{}", if dirty { " ●" } else { "" });
                let selected = !preview_active && self.active[group].as_ref() == Some(&document);
                let (icon, color) = file_icon(&doc.path, cx.theme().is_dark());
                let close_label = format!(
                    "Close {}",
                    doc.path.file_name().unwrap_or_default().to_string_lossy()
                );
                let close_document = document.clone();
                let path = doc.path.display().to_string();
                Tab::new()
                    .aria_label(accessible_label)
                    .selected(selected)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .min_w_0()
                            .child(
                                Icon::new(icon)
                                    .size_4()
                                    .flex_shrink_0()
                                    .text_color(rgb(color)),
                            )
                            .child(div().truncate().child(label.into_owned()))
                            .when(dirty, |row| row.child(div().flex_shrink_0().child("●"))),
                    )
                    .tooltip(move |window, cx| Tooltip::new(path.clone()).build(window, cx))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.activate(document.clone(), None, window, cx)
                    }))
                    .suffix(
                        Button::new(("close-tab", close_document.entity_id()))
                            .ghost()
                            .xsmall()
                            .mr_2()
                            .icon(IconName::X)
                            .text_color(cx.theme().muted_foreground)
                            .accessibility_label(close_label.clone())
                            .tooltip(close_label)
                            .disabled(self.saving || self.restoring || self.closing)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                // Closing a background tab must not activate it.
                                cx.stop_propagation();
                                this.close_document(close_document.clone(), window, cx);
                            })),
                    )
            })
            .collect();
        if group == 0
            && self.git_preview_open
            && let Some(git) = &self.git
        {
            let (title, icon, color) = git.read(cx).preview_tab(cx.theme().is_dark());
            let tooltip = title.clone();
            tabs.push(
                Tab::new()
                    .aria_label(title.clone())
                    .selected(preview_active)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .min_w_0()
                            .text_color(rgb(color))
                            .child(Icon::new(icon).size_4().flex_shrink_0())
                            .child(div().truncate().child(title)),
                    )
                    .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
                    .on_click(cx.listener(|this, _, window, cx| this.show_git_preview(window, cx)))
                    .suffix(
                        Button::new("close-git-preview")
                            .ghost()
                            .xsmall()
                            .mr_2()
                            .icon(IconName::X)
                            .text_color(cx.theme().muted_foreground)
                            .accessibility_label("Close Git diff")
                            .tooltip("Close Git diff")
                            .on_click(cx.listener(|this, _, window, cx| {
                                cx.stop_propagation();
                                this.close_git_preview(window, cx)
                            })),
                    ),
            );
        }
        let current = self.active[group].clone();
        let owner = cx.entity().downgrade();
        let body = if preview_active {
            div()
                .flex_1()
                .min_h_0()
                .children(self.git_preview.clone())
                .into_any_element()
        } else if let Some(document) = &current {
            div()
                .flex_1()
                .min_h_0()
                .child(document.clone())
                .into_any_element()
        } else {
            div()
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_3()
                .child(Label::new(if self.restoring {
                    "Restoring workspace…"
                } else {
                    "Open a file to start editing"
                }))
                .child(
                    Button::new(("group-open", group))
                        .label("Find file…")
                        .on_click(move |_, window, cx| {
                            let _ = owner.update(cx, |this, cx| {
                                this.active_group = group;
                                this.document = None;
                                this.quick_open(window, cx);
                            });
                        }),
                )
                .into_any_element()
        };
        let mut pane = div()
            .size_full()
            .min_w_0()
            .flex()
            .flex_col()
            .bg(cx.theme().background)
            .child(
                TabBar::new(("tabs", group))
                    .flex_none()
                    .max_width(px(280.))
                    .children(tabs),
            )
            .when(!preview_active, |pane| {
                pane.child(
                    div()
                        .h_8()
                        .flex()
                        .items_center()
                        .gap_1()
                        .px_2()
                        .child(self.group_button(
                            group,
                            if self.split {
                                "Move tab"
                            } else {
                                "Split editor"
                            },
                            CommandId::SplitEditor,
                            cx,
                        ))
                        .when(self.split, |toolbar| {
                            toolbar.child(Self::command_button(
                                if group == 0 {
                                    "merge-left"
                                } else {
                                    "merge-right"
                                },
                                "Merge editors",
                                CommandId::MergeEditors,
                            ))
                        })
                        .child(self.group_button(group, "Save", CommandId::SaveFile, cx))
                        .child(self.group_button(group, "Close", CommandId::CloseTab, cx))
                        .child(self.group_button(group, "Complete", CommandId::Complete, cx)),
                )
            });
        if !preview_active
            && let Some(document) = current
            && let Some(tab) = self.tabs.iter().find(|t| t.document == document)
            && let Some(external) = &tab.external
        {
            let message = match external {
                documents::External::Modified(_) => {
                    "File changed on disk. Choose a version.".to_string()
                }
                documents::External::Deleted => {
                    "File deleted on disk. Keep mine, then save to recreate.".into()
                }
                documents::External::Unreadable(error) => format!("Cannot read disk: {error}"),
            };
            let disk_doc = document.clone();
            let mine_doc = document.clone();
            let mut banner = div()
                .flex()
                .flex_col()
                .p_2()
                .gap_1()
                .bg(cx.theme().accent)
                .child(Label::new(message));
            if matches!(external, documents::External::Modified(_)) {
                banner = banner.child(
                    Button::new(("use-disk", group))
                        .small()
                        .label("Use disk (undoable)")
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.resolve_external(disk_doc.clone(), true, window, cx)
                        })),
                );
            }
            if !matches!(external, documents::External::Unreadable(_)) {
                banner = banner.child(
                    Button::new(("keep-mine", group))
                        .small()
                        .label("Keep mine")
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.resolve_external(mine_doc.clone(), false, window, cx)
                        })),
                );
            }
            pane = pane.child(banner);
        }
        pane.child(body).into_any_element()
    }
}
