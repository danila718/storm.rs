use gpui_kit::*;
use std::{ops::Range, sync::Arc};
use storm_terminal::{CursorShape, Screen, SelectionType, Session, input};

const CELL_WIDTH: f32 = 8.;
const CELL_HEIGHT: f32 = 18.;
pub struct TerminalView {
    session: Session,
    visible: bool,
    frozen: bool,
    screen: Arc<Screen>,
    focus: FocusHandle,
    dimensions: (usize, usize),
    bounds: Bounds<Pixels>,
    selecting: bool,
    scroll_remainder: f32,
    composition: String,
    composition_selection: Range<usize>,
    error: Option<String>,
    _focus_subscriptions: Vec<Subscription>,
}
impl TerminalView {
    pub fn new(session: Session, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let updates = session.updates();
        cx.spawn(async move |owner, cx| {
            while updates.recv().await.is_ok() {
                if owner
                    .update(cx, |this, cx| {
                        this.screen = this.session.snapshot();
                        if this.visible {
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        let focus = cx.focus_handle();
        let focus_in = cx.on_focus(&focus, window, |this, _, cx| {
            if this.screen.focus_reporting {
                let _ = this.session.write_protocol(b"\x1b[I".to_vec());
            }
            cx.notify();
        });
        let focus_out = cx.on_blur(&focus, window, |this, _, cx| {
            if this.screen.focus_reporting {
                let _ = this.session.write_protocol(b"\x1b[O".to_vec());
            }
            this.selecting = false;
            cx.notify();
        });
        Self {
            screen: session.snapshot(),
            session,
            visible: true,
            frozen: false,
            focus,
            dimensions: (100, 24),
            bounds: Bounds::default(),
            selecting: false,
            scroll_remainder: 0.,
            composition: String::new(),
            composition_selection: 0..0,
            error: None,
            _focus_subscriptions: vec![focus_in, focus_out],
        }
    }
    pub fn set_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        self.visible = visible;
        if visible {
            self.screen = self.session.snapshot();
            cx.notify();
        }
    }
    pub fn set_frozen(&mut self, frozen: bool, cx: &mut Context<Self>) {
        self.frozen = frozen;
        if frozen {
            self.composition.clear();
            self.composition_selection = 0..0;
        }
        cx.notify();
    }
    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        self.focus.focus(window, cx);
    }
    pub fn exited(&self) -> bool {
        self.screen.exited
    }
    pub fn title(&self) -> &str {
        &self.screen.title
    }
    fn send(&mut self, bytes: Vec<u8>, cx: &mut Context<Self>) {
        if self.frozen {
            return;
        }
        self.error = self
            .session
            .write(bytes)
            .err()
            .map(|error| error.to_string());
        cx.notify();
    }
    fn paste_text(&mut self, text: &str, cx: &mut Context<Self>) {
        self.session.clear_selection();
        self.send(input::paste(text, self.screen.bracketed_paste), cx);
    }
    fn copy(&mut self, cx: &mut Context<Self>) {
        match self.session.copy_selection() {
            Ok(reply) => {
                cx.spawn(async move |owner, cx| {
                    if let Ok(Some(text)) = reply.recv().await {
                        let _ = owner.update(cx, |_, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(text))
                        });
                    }
                })
                .detach();
            }
            Err(error) => {
                self.error = Some(error.to_string());
                cx.notify();
            }
        }
    }
    fn key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let key = &event.keystroke;
        if key.modifiers.platform {
            match key.key.as_str() {
                "v" => {
                    if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                        self.paste_text(&text, cx);
                    }
                }
                "c" => self.copy(cx),
                _ => return,
            }
        } else if !self.composition.is_empty() {
            return;
        } else if key.modifiers.shift
            && matches!(key.key.as_str(), "pageup" | "pagedown" | "home" | "end")
        {
            match key.key.as_str() {
                "home" => self.session.scroll_top(),
                "end" => self.session.scroll_bottom(),
                "pageup" => self.session.scroll(self.dimensions.1 as i32),
                _ => self.session.scroll(-(self.dimensions.1 as i32)),
            }
        } else if let Some(bytes) =
            input::key(&key.key, modifiers(key.modifiers), self.screen.app_cursor)
        {
            self.session.clear_selection();
            self.send(bytes, cx);
        } else {
            return;
        }
        cx.stop_propagation();
    }
    fn cell_at(&self, position: Point<Pixels>) -> (usize, usize, bool) {
        let x = f32::from(position.x - self.bounds.origin.x).max(0.) / CELL_WIDTH;
        let y = f32::from(position.y - self.bounds.origin.y).max(0.) / CELL_HEIGHT;
        (
            y.floor().min(self.dimensions.1.saturating_sub(1) as f32) as usize,
            x.floor().min(self.dimensions.0.saturating_sub(1) as f32) as usize,
            x.fract() > 0.5,
        )
    }
    fn mouse_report(
        &mut self,
        position: Point<Pixels>,
        button: u8,
        release: bool,
        moving: bool,
        mods: Modifiers,
        cx: &mut Context<Self>,
    ) {
        if self.frozen {
            return;
        }
        let (row, column, _) = self.cell_at(position);
        if let Some(bytes) =
            self.screen
                .mouse
                .report(button, column, row, release, moving, modifiers(mods))
            && let Err(error) = self.session.write_protocol(bytes)
        {
            self.error = Some(error.to_string());
            cx.notify();
        }
    }
    fn mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.focus(window, cx);
        if self.screen.mouse.enabled() && !event.modifiers.shift {
            self.mouse_report(
                event.position,
                button_number(event.button),
                false,
                false,
                event.modifiers,
                cx,
            );
        } else if event.button == MouseButton::Left {
            let (row, column, right) = self.cell_at(event.position);
            let kind = if event.modifiers.alt {
                SelectionType::Block
            } else {
                match event.click_count {
                    2 => SelectionType::Semantic,
                    3.. => SelectionType::Lines,
                    _ => SelectionType::Simple,
                }
            };
            self.selecting = true;
            self.error = self
                .session
                .select(row, column, right, Some(kind))
                .err()
                .map(|e| e.to_string());
        }
        cx.stop_propagation();
    }
    fn mouse_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.selecting && event.dragging() {
            let (row, column, right) = self.cell_at(event.position);
            self.error = self
                .session
                .select(row, column, right, None)
                .err()
                .map(|e| e.to_string());
        } else if !event.modifiers.shift {
            self.mouse_report(
                event.position,
                event.pressed_button.map_or(3, button_number),
                false,
                true,
                event.modifiers,
                cx,
            );
        }
    }
    fn mouse_up(&mut self, event: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.selecting {
            let (row, column, right) = self.cell_at(event.position);
            let _ = self.session.select(row, column, right, None);
            self.selecting = false;
        } else if !event.modifiers.shift {
            self.mouse_report(
                event.position,
                button_number(event.button),
                true,
                false,
                event.modifiers,
                cx,
            );
        }
        cx.stop_propagation();
    }
    fn scroll(&mut self, event: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.scroll_remainder +=
            f32::from(event.delta.pixel_delta(px(CELL_HEIGHT)).y) / CELL_HEIGHT;
        let lines = self.scroll_remainder.trunc() as i32;
        self.scroll_remainder -= lines as f32;
        if lines != 0 {
            if self.screen.mouse.enabled() && !event.modifiers.shift {
                for _ in 0..lines.unsigned_abs().min(100) {
                    self.mouse_report(
                        event.position,
                        if lines > 0 { 64 } else { 65 },
                        false,
                        false,
                        event.modifiers,
                        cx,
                    );
                }
            } else if self.screen.alternate
                && self.screen.alternate_scroll
                && !event.modifiers.shift
            {
                let bytes = input::key(
                    if lines > 0 { "up" } else { "down" },
                    input::Modifiers::default(),
                    self.screen.app_cursor,
                )
                .unwrap();
                self.send(bytes.repeat(lines.unsigned_abs().min(100) as usize), cx);
            } else {
                self.session.scroll(lines);
            }
        }
        cx.stop_propagation();
    }
}
fn modifiers(value: Modifiers) -> input::Modifiers {
    input::Modifiers {
        shift: value.shift,
        alt: value.alt,
        control: value.control,
    }
}
fn button_number(button: MouseButton) -> u8 {
    match button {
        MouseButton::Left => 0,
        MouseButton::Middle => 1,
        MouseButton::Right => 2,
        _ => 3,
    }
}

impl Render for TerminalView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let owner = cx.entity().downgrade();
        let input_owner = cx.entity();
        let focus = self.focus.clone();
        let is_focused = self.focus.is_focused(window);
        let screen = self.screen.clone();
        let composition = self.composition.clone();
        let message = self.error.clone().or_else(|| self.screen.error.clone()).unwrap_or_else(|| {
            if let Some(status) = &self.screen.exit_status { format!("{status} · history remains available") }
            else if self.screen.display_offset > 0 { format!("History: {} / {} lines · Shift+End to return", self.screen.display_offset, self.screen.history) }
            else { "Drag to select · Cmd+C copy · Cmd+V paste · Ctrl+C interrupt · Shift overrides mouse tracking".into() }
        });
        let mut surface = div()
            .id("terminal-surface")
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_hidden()
            .on_mouse_move(cx.listener(Self::mouse_move))
            .on_scroll(cx.listener(Self::scroll));
        for button in [MouseButton::Left, MouseButton::Middle, MouseButton::Right] {
            surface = surface
                .on_mouse_down(button, cx.listener(Self::mouse_down))
                .on_mouse_up(button, cx.listener(Self::mouse_up))
                .on_mouse_up_out(button, cx.listener(|this, _, _, _| this.selecting = false));
        }
        surface = surface.child(
            canvas(
                move |bounds, _, cx| {
                    let dimensions = (
                        (f32::from(bounds.size.width) / CELL_WIDTH)
                            .floor()
                            .clamp(2., 500.) as usize,
                        (f32::from(bounds.size.height) / CELL_HEIGHT)
                            .floor()
                            .clamp(1., 200.) as usize,
                    );
                    cx.defer(move |cx| {
                        let _ = owner.update(cx, |this, _| {
                            this.bounds = bounds;
                            if this.dimensions != dimensions
                                && this.session.resize(dimensions.0, dimensions.1).is_ok()
                            {
                                this.dimensions = dimensions;
                            }
                        });
                    });
                },
                move |bounds, (), window, cx| {
                    window.handle_input(&focus, ElementInputHandler::new(bounds, input_owner), cx);
                    window.with_content_mask(Some(ContentMask { bounds }), |window| {
                        for cell in &screen.cells {
                            let origin = bounds.origin
                                + point(
                                    px(cell.column as f32 * CELL_WIDTH),
                                    px(cell.row as f32 * CELL_HEIGHT),
                                );
                            let width = CELL_WIDTH * cell.width as f32;
                            if cell.background != 0x171a21 || cell.selected {
                                window.paint_quad(fill(
                                    Bounds::new(origin, size(px(width), px(CELL_HEIGHT))),
                                    rgb(if cell.selected {
                                        0x365985
                                    } else {
                                        cell.background
                                    }),
                                ));
                            }
                            if cell.text != " " {
                                let mut font = font("Menlo");
                                if cell.bold {
                                    font.weight = FontWeight::BOLD;
                                }
                                if cell.italic {
                                    font.style = FontStyle::Italic;
                                }
                                let run = TextRun {
                                    len: cell.text.len(),
                                    font,
                                    color: rgb(cell.foreground).into(),
                                    background_color: None,
                                    underline: None,
                                    strikethrough: None,
                                };
                                let line = window.text_system().shape_line(
                                    cell.text.clone().into(),
                                    px(13.),
                                    &[run],
                                    None,
                                );
                                let _ = line.paint(
                                    origin,
                                    px(CELL_HEIGHT),
                                    TextAlign::Left,
                                    None,
                                    window,
                                    cx,
                                );
                            }
                            for y in [
                                cell.underline.then_some(CELL_HEIGHT - 2.),
                                cell.strike.then_some(CELL_HEIGHT / 2.),
                            ]
                            .into_iter()
                            .flatten()
                            {
                                window.paint_quad(fill(
                                    Bounds::new(
                                        origin + point(px(0.), px(y)),
                                        size(px(width), px(1.)),
                                    ),
                                    rgb(cell.foreground),
                                ));
                            }
                        }
                        if let Some((row, column)) = screen.cursor {
                            let origin = bounds.origin
                                + point(
                                    px(column as f32 * CELL_WIDTH),
                                    px(row as f32 * CELL_HEIGHT),
                                );
                            let (offset, extent) = match screen.cursor_shape {
                                CursorShape::Beam => {
                                    (point(px(0.), px(0.)), size(px(2.), px(CELL_HEIGHT)))
                                }
                                CursorShape::Underline => (
                                    point(px(0.), px(CELL_HEIGHT - 2.)),
                                    size(px(CELL_WIDTH), px(2.)),
                                ),
                                _ => (point(px(0.), px(0.)), size(px(CELL_WIDTH), px(CELL_HEIGHT))),
                            };
                            window.paint_quad(fill(
                                Bounds::new(origin + offset, extent),
                                rgba(if is_focused { 0xd7dae080 } else { 0xd7dae030 }),
                            ));
                            if !composition.is_empty() {
                                let run = TextRun {
                                    len: composition.len(),
                                    font: font("Menlo"),
                                    color: rgb(0xffffff).into(),
                                    background_color: Some(rgb(0x365985).into()),
                                    underline: None,
                                    strikethrough: None,
                                };
                                let line = window.text_system().shape_line(
                                    composition.clone().into(),
                                    px(13.),
                                    &[run],
                                    None,
                                );
                                let _ = line.paint(
                                    origin,
                                    px(CELL_HEIGHT),
                                    TextAlign::Left,
                                    None,
                                    window,
                                    cx,
                                );
                            }
                        }
                        if screen.history > 0 && !screen.alternate {
                            let height = f32::from(bounds.size.height);
                            let total = (screen.history + screen.rows) as f32;
                            let thumb = (height * screen.rows as f32 / total).max(12.).min(height);
                            let y = (height - thumb)
                                * (1. - screen.display_offset as f32 / screen.history as f32);
                            window.paint_quad(fill(
                                Bounds::new(
                                    point(bounds.right() - px(3.), bounds.top() + px(y)),
                                    size(px(3.), px(thumb)),
                                ),
                                rgb(0x676e7b),
                            ));
                        }
                    });
                },
            )
            .size_full(),
        );
        div()
            .id("terminal")
            .role(Role::Group)
            .aria_label("Terminal session")
            .track_focus(&self.focus)
            .key_context("Terminal")
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(0x171a21))
            .on_key_down(cx.listener(Self::key))
            .child(surface)
            .child(
                div()
                    .h_5()
                    .px_2()
                    .text_xs()
                    .text_color(rgb(0x9ca5b5))
                    .child(message),
            )
    }
}

// Composition is local until the OS commits it. The shell owns the editable line.
impl EntityInputHandler for TerminalView {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let units: Vec<_> = self.composition.encode_utf16().collect();
        let range = range.start.min(units.len())..range.end.min(units.len());
        *actual = Some(range.clone());
        Some(String::from_utf16_lossy(units.get(range)?))
    }
    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.composition_selection.clone(),
            reversed: false,
        })
    }
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        (!self.composition.is_empty()).then(|| 0..self.composition.encode_utf16().count())
    }
    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = std::mem::take(&mut self.composition);
        self.composition_selection = 0..0;
        if !text.is_empty() {
            self.send(text.into_bytes(), cx);
        }
        window.notify_text_input_changed(&self.focus);
        cx.notify();
    }
    fn paste(&mut self, item: ClipboardItem, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = item.text() {
            self.paste_text(&text, cx);
        }
    }
    fn replace_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.composition.clear();
        self.composition_selection = 0..0;
        self.session.clear_selection();
        self.send(text.as_bytes().to_vec(), cx);
        window.notify_text_input_changed(&self.focus);
    }
    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selection: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut units: Vec<_> = self.composition.encode_utf16().collect();
        let range = range.unwrap_or(0..units.len());
        let start = range.start.min(units.len());
        units.splice(
            start..range.end.max(start).min(units.len()),
            text.encode_utf16(),
        );
        self.composition = String::from_utf16_lossy(&units);
        let len = self.composition.encode_utf16().count();
        self.composition_selection = selection
            .map(|r| (start + r.start).min(len)..(start + r.end).min(len))
            .unwrap_or(len..len);
        window.notify_text_input_changed(&self.focus);
        cx.notify();
    }
    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let (row, column) = self.screen.cursor?;
        Some(Bounds::new(
            bounds.origin + point(px(column as f32 * CELL_WIDTH), px(row as f32 * CELL_HEIGHT)),
            size(px(CELL_WIDTH), px(CELL_HEIGHT)),
        ))
    }
    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.composition_selection.end)
    }
    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.composition.encode_utf16().count())
    }
}

#[cfg(test)]
impl TerminalView {
    pub(crate) fn test_send(&mut self, command: &str, cx: &mut Context<Self>) {
        self.send(command.as_bytes().to_vec(), cx);
    }
    pub(crate) fn test_text(&self) -> String {
        self.screen.text()
    }
}
