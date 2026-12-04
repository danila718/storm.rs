//! GPUI Kit owns the mutable buffer and undo history. Services receive snapshots.
use gpui_kit::{
    component::input::{CompletionProvider, Editor, EditorState, InputEvent},
    *,
};
use std::{
    path::PathBuf,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};
use storm_core::{DocumentId, DocumentSnapshot, DocumentVersion};

mod languages;
mod navigation;
mod theme;
use languages::language_for_path;
pub use languages::register_languages;
pub use navigation::{Navigate, NavigationSymbol, navigation_symbols, php_navigation_symbols};
pub use theme::apply_color_scheme;

static NEXT_ID: AtomicU64 = AtomicU64::new(1);
pub struct Changed;
pub struct Focused;
pub struct Document {
    pub buffer: Entity<EditorState>,
    pub id: DocumentId,
    pub path: PathBuf,
    pub version: Arc<AtomicU64>,
    saved: Arc<str>,
    cached_snapshot: std::cell::RefCell<(u64, Arc<str>)>,
    _subscription: Subscription,
    navigation: navigation::Navigation,
}
impl EventEmitter<Changed> for Document {}
impl EventEmitter<Focused> for Document {}
impl Document {
    pub fn new(path: PathBuf, text: Arc<str>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let language = language_for_path(&path);
        let buffer = cx.new(|cx| {
            EditorState::new(window, cx)
                .language(language)
                .line_number(true)
                .indent_guides(true)
                .soft_wrap(false)
                .default_value(text.to_string())
        });
        let subscription = cx.subscribe(&buffer, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.version.fetch_add(1, Ordering::SeqCst);
                this.refresh_navigation(cx);
                cx.emit(Changed);
                cx.notify();
            } else if matches!(event, InputEvent::Focus) {
                cx.emit(Focused);
            }
        });
        let navigation = navigation::Navigation::new(&buffer, cx);
        let mut document = Self {
            buffer,
            id: DocumentId(NEXT_ID.fetch_add(1, Ordering::Relaxed)),
            path,
            version: Arc::new(AtomicU64::new(1)),
            saved: text.clone(),
            cached_snapshot: std::cell::RefCell::new((1, text)),
            _subscription: subscription,
            navigation,
        };
        document.refresh_navigation(cx);
        document
    }
    pub fn snapshot(&self, cx: &App) -> DocumentSnapshot {
        let version = self.version.load(Ordering::SeqCst);
        let mut cached = self.cached_snapshot.borrow_mut();
        if cached.0 != version {
            *cached = (version, self.buffer.read(cx).value().to_string().into());
        }
        DocumentSnapshot {
            id: self.id,
            version: DocumentVersion(version),
            path: self.path.clone(),
            text: cached.1.clone(),
        }
    }
    pub fn baseline(&self) -> Arc<str> {
        self.saved.clone()
    }
    pub fn restore_baseline(&mut self, baseline: Arc<str>) {
        self.saved = baseline;
    }
    pub fn reload(&mut self, text: Arc<str>, window: &mut Window, cx: &mut Context<Self>) {
        self.saved = text.clone();
        self.buffer.update(cx, |state, cx| {
            let selection = state.selected_range();
            let reversed = state.is_selection_reversed();
            let scroll = state.scroll_offset();
            state.replace_all(text.to_string(), window, cx);
            state.set_selected_range_with_direction(selection, reversed, cx);
            state.set_scroll_offset(scroll, cx);
        });
        cx.emit(Changed);
        cx.notify();
    }
    pub fn accept_disk(&mut self, text: Arc<str>, cx: &mut Context<Self>) {
        self.saved = text;
        cx.emit(Changed);
        cx.notify();
    }
    pub fn rename(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.path = path;
        self.version.fetch_add(1, Ordering::SeqCst);
        // A new LSP identity closes the previous URI on the next completion request.
        self.id = DocumentId(NEXT_ID.fetch_add(1, Ordering::Relaxed));
        let language = language_for_path(&self.path);
        self.buffer.update(cx, |state, cx| {
            state.lsp_mut().completion_provider = None;
            state.lsp_mut().hover_provider = None;
            state.set_highlighter(language, cx);
        });
        self.refresh_navigation(cx);
        cx.emit(Changed);
        cx.notify();
    }
    pub fn cursor(&self, cx: &App) -> (u32, u32) {
        let pos = self.buffer.read(cx).cursor_position();
        (pos.line, pos.character)
    }
    pub fn jump(&self, position: (u32, u32), window: &mut Window, cx: &mut Context<Self>) {
        self.buffer.update(cx, |state, cx| {
            state.set_cursor_position(
                component::input::Position::new(position.0, position.1),
                window,
                cx,
            )
        });
    }
    pub fn dirty(&self, cx: &App) -> bool {
        self.buffer.read(cx).value().as_ref() != self.saved.as_ref()
    }
    pub fn saved(&mut self, snapshot: &DocumentSnapshot, cx: &mut Context<Self>) {
        if snapshot.id == self.id {
            self.saved = snapshot.text.clone();
            cx.emit(Changed);
            cx.notify();
        }
    }
    pub fn completions(&mut self, provider: Rc<dyn CompletionProvider>, cx: &mut Context<Self>) {
        self.buffer.update(cx, |state, _| {
            state.lsp_mut().completion_provider = Some(provider)
        });
    }
    pub fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.buffer.update(cx, |state, cx| state.focus(window, cx));
    }
}
impl Render for Document {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        use component::{ActiveTheme, input::GutterStyle};
        let style = &cx.theme().highlight_theme.style;
        let mut gutter = GutterStyle::default();
        if let Some(color) = style.editor_line_number {
            gutter = gutter.with_line_number_color(color);
        }
        if let Some(color) = style.editor_active_line_number {
            gutter = gutter.with_active_line_number_color(color);
        }
        let editor = Editor::new(&self.buffer)
            .bordered(false)
            .size_full()
            .font_family("Menlo")
            .text_color(style.editor_foreground.unwrap_or(cx.theme().foreground))
            .gutter_style(gutter);
        div()
            .id("document-navigation")
            .relative()
            .size_full()
            .capture_any_mouse_down(cx.listener(Self::navigation_click))
            .on_mouse_move(cx.listener(|doc, event: &MouseMoveEvent, _, cx| {
                if event.pressed_button.is_none() {
                    doc.navigation_hover(event.position, event.modifiers, cx);
                } else {
                    doc.clear_navigation_hover(cx);
                }
            }))
            .on_modifiers_changed(
                cx.listener(|doc, event: &ModifiersChangedEvent, window, cx| {
                    doc.navigation_hover(window.mouse_position(), event.modifiers, cx);
                }),
            )
            .on_hover(cx.listener(|doc, hovered, _, cx| {
                if !hovered {
                    doc.clear_navigation_hover(cx);
                }
            }))
            .on_scroll(cx.listener(|doc, _, _, cx| doc.clear_navigation_hover(cx)))
            .child(editor)
            .child(self.navigation_cursor())
    }
}

#[cfg(test)]
mod highlight_tests;

#[cfg(test)]
mod tests {
    #[test]
    fn blade_grammar_and_injections_parse() {
        super::register_languages();
        let mut highlighter = gpui_kit::component::highlighter::SyntaxHighlighter::new("blade");
        assert_eq!(highlighter.language().as_ref(), "blade");
        let text = gpui_kit::component::input::Rope::from(
            "<div>{{ $name }}</div>\n@foreach ($users as $user)\n<x-alert />\n@endforeach",
        );
        assert!(highlighter.update(None, &text, None));
        assert!(highlighter.tree().is_some());
    }
}
