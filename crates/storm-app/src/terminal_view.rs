use gpui_kit::*;
use std::time::Duration;
use storm_terminal::{Screen, Session};

const CELL_WIDTH: f32 = 8.;
const CELL_HEIGHT: f32 = 18.;
pub struct TerminalView {
    session: Session,
    screen: std::sync::Arc<Screen>,
    focus: FocusHandle,
    dimensions: (usize, usize),
    error: Option<String>,
}
impl TerminalView {
    pub fn new(session: Session, cx: &mut Context<Self>) -> Self {
        let updates = session.updates();
        cx.spawn(async move |owner, cx| {
            while updates.recv().await.is_ok() {
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
                if owner
                    .update(cx, |this, cx| {
                        this.screen = this.session.snapshot();
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        Self {
            screen: session.snapshot(),
            session,
            focus: cx.focus_handle(),
            dimensions: (100, 24),
            error: None,
        }
    }
    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        self.focus.focus(window, cx);
    }
    fn send(&mut self, bytes: Vec<u8>, cx: &mut Context<Self>) {
        if let Err(error) = self.session.write(bytes) {
            self.error = Some(error.to_string());
            cx.notify();
        }
    }
    fn key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let key = &event.keystroke;
        if key.modifiers.platform {
            match key.key.as_str() {
                "v" => {
                    if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                        let text = text.replace("\r\n", "\n");
                        let text = if self.screen.bracketed_paste {
                            format!("\x1b[200~{text}\x1b[201~")
                        } else {
                            text
                        };
                        self.send(text.into_bytes(), cx);
                    }
                }
                "c" => cx.write_to_clipboard(ClipboardItem::new_string(self.screen.text())),
                _ => return,
            }
        } else if let Some(bytes) = encode_key(key, self.screen.app_cursor) {
            self.send(bytes, cx);
        } else {
            return;
        }
        cx.stop_propagation();
    }
}
fn encode_key(key: &Keystroke, app_cursor: bool) -> Option<Vec<u8>> {
    let normal = match key.key.as_str() {
        "enter" => "\r",
        "backspace" => "\x7f",
        "tab" if key.modifiers.shift => "\x1b[Z",
        "tab" => "\t",
        "escape" => "\x1b",
        "up" if app_cursor => "\x1bOA",
        "down" if app_cursor => "\x1bOB",
        "right" if app_cursor => "\x1bOC",
        "left" if app_cursor => "\x1bOD",
        "up" => "\x1b[A",
        "down" => "\x1b[B",
        "right" => "\x1b[C",
        "left" => "\x1b[D",
        "home" => "\x1b[H",
        "end" => "\x1b[F",
        "delete" => "\x1b[3~",
        "pageup" => "\x1b[5~",
        "pagedown" => "\x1b[6~",
        _ if key.modifiers.control && key.key.len() == 1 => {
            let byte = key.key.as_bytes()[0].to_ascii_uppercase();
            return (b'@'..=b'_').contains(&byte).then(|| vec![byte & 0x1f]);
        }
        _ => key.key_char.as_deref()?,
    };
    Some(normal.as_bytes().to_vec())
}
impl Render for TerminalView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let owner = cx.entity().downgrade();
        let screen = self.screen.clone();
        let focused = self.focus.clone();
        let message = self.error.clone().unwrap_or_else(|| {
            if self.screen.exited {
                "Shell exited · use Restart terminal".into()
            } else {
                "Cmd+V paste · Cmd+C copy screen · Ctrl+C interrupt".into()
            }
        });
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
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                focused.focus(window, cx)
            })
            .on_key_down(cx.listener(Self::key))
            .on_scroll(cx.listener(|this, event: &ScrollEvent, _, cx| {
                let lines = f32::from(event.delta.pixel_delta(px(CELL_HEIGHT)).y) / CELL_HEIGHT;
                this.session.scroll(lines.round() as i32);
                cx.stop_propagation();
            }))
            .child(
                canvas(
                    move |bounds, _, cx| {
                        let dimensions = (
                            (f32::from(bounds.size.width) / CELL_WIDTH).floor().max(2.) as usize,
                            (f32::from(bounds.size.height) / CELL_HEIGHT)
                                .floor()
                                .max(1.) as usize,
                        );
                        cx.defer(move |cx| {
                            let _ = owner.update(cx, |this, _| {
                                if this.dimensions != dimensions
                                    && this.session.resize(dimensions.0, dimensions.1).is_ok()
                                {
                                    this.dimensions = dimensions;
                                }
                            });
                        });
                    },
                    move |bounds, (), window, cx| {
                        window.with_content_mask(Some(ContentMask { bounds }), |window| {
                            for cell in &screen.cells {
                                let origin = bounds.origin
                                    + point(
                                        px(cell.column as f32 * CELL_WIDTH),
                                        px(cell.row as f32 * CELL_HEIGHT),
                                    );
                                if cell.background != 0x171a21 {
                                    window.paint_quad(fill(
                                        Bounds::new(origin, size(px(CELL_WIDTH), px(CELL_HEIGHT))),
                                        rgb(cell.background),
                                    ));
                                }
                                if cell.text == " " {
                                    continue;
                                }
                                let mut font = font("Menlo");
                                if cell.bold {
                                    font.weight = FontWeight::BOLD;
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
                            if let Some((row, column)) = screen.cursor {
                                let origin = bounds.origin
                                    + point(
                                        px(column as f32 * CELL_WIDTH),
                                        px(row as f32 * CELL_HEIGHT + CELL_HEIGHT - 2.),
                                    );
                                window.paint_quad(fill(
                                    Bounds::new(origin, size(px(CELL_WIDTH), px(2.))),
                                    rgb(0xd7dae0),
                                ));
                            }
                        });
                    },
                )
                .w_full()
                .flex_1(),
            )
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
