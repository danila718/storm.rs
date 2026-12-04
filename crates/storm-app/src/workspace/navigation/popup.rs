use super::*;
use std::sync::Arc;
#[cfg(test)]
mod tests;

#[derive(Clone)]
pub(super) struct Popup {
    title: String,
    rows: Arc<Vec<Row>>,
    origin: Location,
    snapshots: Vec<DocumentSnapshot>,
    revision: u64,
    generation: u64,
    anchor: Bounds<Pixels>,
    viewport: Size<Pixels>,
    state: Entity<CommandState>,
}

impl ProjectWorkspace {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn navigation_popup(
        &mut self,
        title: String,
        rows: Vec<Row>,
        origin: Location,
        snapshots: Vec<DocumentSnapshot>,
        revision: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(document) = &self.document else {
            return;
        };
        let document = document.read(cx);
        let snapshot = document.snapshot(cx);
        let Ok(offset) =
            storm_lsp::byte_offset(&snapshot.text, origin.position.0, origin.position.1)
        else {
            return;
        };
        let Some(anchor) = document.buffer.read(cx).range_to_bounds(&(offset..offset)) else {
            self.status = "Symbol is outside the visible editor; repeat navigation".into();
            return;
        };
        let state = cx.new(|cx| CommandState::new(window, cx));
        state.update(cx, |state, cx| state.focus(window, cx));
        self.navigation.popup = Some(Popup {
            title,
            rows: Arc::new(rows),
            origin,
            snapshots,
            revision,
            generation: self.generation,
            anchor,
            viewport: window.viewport_size(),
            state,
        });
        cx.notify();
    }

    fn dismiss_navigation_popup(
        &mut self,
        restore_focus: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.navigation.popup.take().is_none() {
            return;
        }
        if restore_focus && let Some(document) = &self.document {
            document.update(cx, |document, cx| document.focus(window, cx));
        }
        cx.notify();
    }

    pub(crate) fn render_navigation_popup(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(popup) = self.navigation.popup.clone() else {
            return div().into_any_element();
        };
        if popup.viewport != window.viewport_size() {
            self.dismiss_navigation_popup(true, window, cx);
            return div().into_any_element();
        }
        let (position, width, list_height) =
            placement(popup.anchor, popup.viewport, popup.rows.len());
        let rows = popup.rows.clone();
        let owner = cx.entity().downgrade();
        let cancel_owner = owner.clone();
        let confirm_owner = owner.clone();
        let command = Command::new(&popup.state)
            .small()
            .bordered(false)
            .highlight_matches(false)
            .placeholder("Filter by file or code…")
            .max_h(list_height)
            .items(rows.iter().map(|row| {
                let row = row.clone();
                CommandItem::new()
                    .label(row.label.clone())
                    .child(move |_, cx| render_row(&row, width, cx))
            }))
            .on_cancel(move |window, cx| {
                let _ = cancel_owner.update(cx, |this, cx| {
                    this.dismiss_navigation_popup(true, window, cx)
                });
            })
            .on_confirm(move |index, window, cx| {
                let Some(row) = rows.get(index.row).cloned() else {
                    return;
                };
                let _ = confirm_owner.update(cx, |this, cx| {
                    this.dismiss_navigation_popup(true, window, cx);
                    if this.generation != popup.generation
                        || this.navigation.revision != popup.revision
                        || !this.navigation_snapshots_current(&popup.snapshots, cx)
                    {
                        return;
                    }
                    this.open_navigation(
                        row.location,
                        Movement::Jump(popup.origin.clone()),
                        window,
                        cx,
                    );
                });
            });
        let panel = div()
            .id("navigation-popup")
            .role(Role::Group)
            .aria_label("Code locations")
            .relative()
            .occlude()
            .w(width)
            .rounded_md()
            .border_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().popover)
            .text_color(cx.theme().popover_foreground)
            .shadow_lg()
            .overflow_hidden()
            .capture_action(
                cx.listener(|this, _: &gpui_kit::base::actions::Cancel, window, cx| {
                    this.dismiss_navigation_popup(true, window, cx);
                    cx.stop_propagation();
                }),
            )
            .on_mouse_down_out(
                cx.listener(|this, _, window, cx| this.dismiss_navigation_popup(false, window, cx)),
            )
            .child(
                div()
                    .h_8()
                    .px_2()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(format!("{} ({})", popup.title, popup.rows.len())),
                    )
                    .child(
                        Button::new("navigation-close")
                            .ghost()
                            .small()
                            .icon(IconName::X)
                            .accessibility_label("Close code locations")
                            .tooltip("Close · Esc")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.dismiss_navigation_popup(true, window, cx)
                            })),
                    ),
            )
            .child(command)
            // Listen in capture phase, before the editor consumes its scroll.
            // Scrolling inside the list stays local; scrolling outside dismisses it.
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, _| {
                        let owner = owner.clone();
                        window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
                            if phase == DispatchPhase::Capture && !bounds.contains(&event.position)
                            {
                                let _ = owner.update(cx, |this, cx| {
                                    this.dismiss_navigation_popup(true, window, cx)
                                });
                            }
                        });
                    },
                )
                .absolute()
                .size_full(),
            );
        deferred(
            anchored()
                .position(position)
                .snap_to_window_with_margin(px(8.))
                .child(panel),
        )
        .with_priority(2)
        .into_any_element()
    }
}

fn render_row(row: &Row, width: Pixels, cx: &App) -> AnyElement {
    let (icon, color) = file_icon(&row.location.path, cx.theme().is_dark());
    div()
        .id("location-row")
        .w_full()
        .min_w_0()
        .flex()
        .items_center()
        .gap_2()
        .h(px(16.))
        .text_size(px(12.))
        .tooltip({
            let label = row.label.clone();
            move |window, cx| component::tooltip::Tooltip::new(label.clone()).build(window, cx)
        })
        .child(
            div()
                .w((width * 0.32).min(px(250.)))
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap_1()
                .child(Icon::new(icon).size_4().text_color(rgb(color)))
                .child(
                    div().flex_1().min_w_0().truncate().child(
                        row.location
                            .path
                            .file_name()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .into_owned(),
                    ),
                ),
        )
        .child(
            div()
                .w(px(40.))
                .flex_shrink_0()
                .text_right()
                .text_color(cx.theme().muted_foreground)
                .child((row.location.position.0 + 1).to_string()),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .font_family("Menlo")
                .text_color(
                    cx.theme()
                        .highlight_theme
                        .style
                        .editor_foreground
                        .unwrap_or(cx.theme().foreground),
                )
                .child(
                    StyledText::new(row.snippet.clone()).with_highlights(row.highlights.clone()),
                ),
        )
        .into_any_element()
}

fn placement(
    anchor: Bounds<Pixels>,
    viewport: Size<Pixels>,
    count: usize,
) -> (Point<Pixels>, Pixels, Pixels) {
    let margin = px(8.);
    let gap = px(4.);
    let chrome = px(70.); // Title, search field and borders.
    let below = (viewport.height - anchor.bottom() - gap - margin).max(px(0.));
    let above = (anchor.top() - gap - margin).max(px(0.));
    let desired = px((count.min(10) as f32 * 28. + 8.).max(40.)) + chrome;
    let open_below = below >= desired || below >= above;
    let height = desired
        .min(if open_below { below } else { above })
        .max(chrome + px(24.));
    let width = px(880.).min((viewport.width - margin * 2.).max(px(0.)));
    let x = anchor
        .left()
        .max(margin)
        .min((viewport.width - width - margin).max(margin));
    let y = if open_below {
        anchor.bottom() + gap
    } else {
        anchor.top() - gap - height
    };
    (point(x, y.max(margin)), width, height - chrome)
}
