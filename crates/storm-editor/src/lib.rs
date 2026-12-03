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

static NEXT_ID: AtomicU64 = AtomicU64::new(1);
pub struct Changed;
pub struct Document {
    pub buffer: Entity<EditorState>,
    pub id: DocumentId,
    pub path: PathBuf,
    pub version: Arc<AtomicU64>,
    saved: Arc<str>,
    _subscription: Subscription,
}
impl EventEmitter<Changed> for Document {}
impl Document {
    pub fn new(path: PathBuf, text: Arc<str>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let language = match path.extension().and_then(|s| s.to_str()) {
            Some("php") => "php",
            Some("rs") => "rust",
            _ => "plain",
        };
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
                cx.emit(Changed);
                cx.notify();
            }
        });
        Self {
            buffer,
            id: DocumentId(NEXT_ID.fetch_add(1, Ordering::Relaxed)),
            path,
            version: Arc::new(AtomicU64::new(1)),
            saved: text,
            _subscription: subscription,
        }
    }
    pub fn snapshot(&self, cx: &App) -> DocumentSnapshot {
        DocumentSnapshot {
            id: self.id,
            version: DocumentVersion(self.version.load(Ordering::SeqCst)),
            path: self.path.clone(),
            text: self.buffer.read(cx).value().to_string().into(),
        }
    }
    pub fn baseline(&self) -> Arc<str> {
        self.saved.clone()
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
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Editor::new(&self.buffer)
            .bordered(false)
            .size_full()
            .font_family("Menlo")
    }
}
