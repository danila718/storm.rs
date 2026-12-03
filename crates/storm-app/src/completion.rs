use gpui_kit::{
    App, AppContext, Task, WeakEntity, Window,
    component::input::{CompletionProvider, EditorState, Rope},
};
use lsp_types::{
    CompletionContext, CompletionResponse, CompletionTextEdit, InsertTextFormat, Position, Range,
    TextEdit,
};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};
use storm_core::{DocumentId, DocumentSnapshot, DocumentVersion};

pub struct PhpCompletion {
    pub buffer: WeakEntity<EditorState>,
    pub client: storm_lsp::Client,
    pub id: DocumentId,
    pub path: PathBuf,
    pub version: Arc<AtomicU64>,
}
impl CompletionProvider for PhpCompletion {
    fn completions(
        &self,
        text: &Rope,
        offset: usize,
        _: CompletionContext,
        _: &mut Window,
        cx: &mut App,
    ) -> Task<anyhow::Result<CompletionResponse>> {
        let version = self.version.clone();
        let text: Arc<str> = text.to_string().into();
        let buffer = self.buffer.clone();
        let id = self.id;
        let path = self.path.clone();
        let (sender, receiver) = async_channel::bounded(1);
        // Kit asks the provider inside the edit, before Change subscribers run.
        // Wait for that event to assign the version belonging to this exact text.
        cx.defer(move |cx| {
            let snapshot = buffer
                .upgrade()
                .filter(|buffer| buffer.read(cx).value().as_ref() == text.as_ref())
                .map(|_| DocumentSnapshot {
                    id,
                    version: DocumentVersion(version.load(Ordering::SeqCst)),
                    path,
                    text,
                });
            let _ = sender.try_send(snapshot);
        });
        let client = self.client.clone();
        let version = self.version.clone();
        cx.background_spawn(async move {
            let Some(snapshot) = receiver.recv().await? else {
                return Ok(CompletionResponse::Array(vec![]));
            };
            let revision = snapshot.version.0;
            if version.load(Ordering::SeqCst) != revision {
                return Ok(CompletionResponse::Array(vec![]));
            }
            let source = snapshot.text.clone();
            let response = client
                .completion(snapshot, offset)
                .inspect_err(|error| tracing::warn!(%error, "PHP completion failed"))?;
            if version.load(Ordering::SeqCst) != revision {
                return Ok(CompletionResponse::Array(vec![]));
            }
            let mut response: CompletionResponse = serde_json::from_value(response)?;
            normalize_edits(&mut response, &source, offset)?;
            Ok(response)
        })
    }

    fn is_completion_trigger(&self, _: usize, text: &str, _: &mut App) -> bool {
        text.chars()
            .last()
            .is_some_and(|c| c.is_alphanumeric() || matches!(c, '$' | '_' | '>' | ':'))
    }
}

// Kit inserts insertText literally at the caret. Supply the identifier range
// explicitly; the component already implements textEdit + undo as one edit.
fn normalize_edits(
    response: &mut CompletionResponse,
    text: &str,
    offset: usize,
) -> anyhow::Result<()> {
    let before = text
        .get(..offset)
        .ok_or_else(|| anyhow::anyhow!("Invalid completion offset"))?;
    let prefix_len: usize = before
        .chars()
        .rev()
        .take_while(|c| c.is_alphanumeric() || matches!(c, '_' | '$'))
        .map(char::len_utf8)
        .sum();
    let (line, character) = storm_lsp::utf16_position(text, offset - prefix_len)?;
    let start = Position::new(line, character);
    let (line, character) = storm_lsp::utf16_position(text, offset)?;
    let range = Range::new(start, Position::new(line, character));
    let items = match response {
        CompletionResponse::Array(items) => items,
        CompletionResponse::List(list) => &mut list.items,
    };
    // Multi-edit import completions and snippets need the stage-5 edit adapter.
    items.retain(|item| {
        item.insert_text_format != Some(InsertTextFormat::SNIPPET)
            && item
                .additional_text_edits
                .as_ref()
                .is_none_or(Vec::is_empty)
    });
    for item in items {
        if item.text_edit.is_none() {
            item.text_edit = Some(CompletionTextEdit::Edit(TextEdit {
                range,
                new_text: item
                    .insert_text
                    .clone()
                    .unwrap_or_else(|| item.label.clone()),
            }));
        }
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn completion_replaces_prefix_with_utf16_range() {
        let text = "<?php\n/* 😀 */ $greeting->say";
        let mut response = CompletionResponse::Array(vec![lsp_types::CompletionItem {
            label: "sayHello".into(),
            insert_text: Some("sayHello()".into()),
            ..Default::default()
        }]);
        normalize_edits(&mut response, text, text.len()).unwrap();
        let CompletionResponse::Array(items) = response else {
            panic!()
        };
        let Some(CompletionTextEdit::Edit(edit)) = &items[0].text_edit else {
            panic!()
        };
        assert_eq!(
            edit.range,
            Range::new(Position::new(1, 20), Position::new(1, 23))
        );
        assert_eq!(edit.new_text, "sayHello()");
    }
}
