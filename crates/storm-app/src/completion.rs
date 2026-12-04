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

pub struct LanguageCompletion {
    pub buffer: WeakEntity<EditorState>,
    pub client: storm_lsp::Hub,
    pub id: DocumentId,
    pub path: PathBuf,
    pub version: Arc<AtomicU64>,
}
impl CompletionProvider for LanguageCompletion {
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
                .inspect_err(|error| tracing::warn!(%error, "Language completion failed"))?;
            if version.load(Ordering::SeqCst) != revision {
                return Ok(CompletionResponse::Array(vec![]));
            }
            let mut response: CompletionResponse = serde_json::from_value(response)?;
            normalize_edits(&mut response, &source, offset)?;
            Ok(response)
        })
    }

    fn is_completion_trigger(&self, _: usize, text: &str, _: &mut App) -> bool {
        text.chars().last().is_some_and(|c| {
            c.is_alphanumeric()
                || matches!(c, '$' | '_' | '>' | ':')
                || (self.path.extension().is_some_and(|ext| ext == "rs") && c == '.')
                || (self.path.to_string_lossy().ends_with(".blade.php") && c == '-')
        })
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
    items.retain(|item| item.insert_text_format != Some(InsertTextFormat::SNIPPET));
    for item in items.iter_mut() {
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
    items.retain_mut(|item| merge_import_edits(item, text).is_ok());
    Ok(())
}
// Kit accepts one replacement per completion. Coalesce imports before the main
// edit into that replacement so insertion and undo remain one transaction.
fn merge_import_edits(item: &mut lsp_types::CompletionItem, source: &str) -> anyhow::Result<()> {
    let Some(additional) = item.additional_text_edits.take().filter(|v| !v.is_empty()) else {
        return Ok(());
    };
    let main = match item
        .text_edit
        .clone()
        .ok_or_else(|| anyhow::anyhow!("Missing completion edit"))?
    {
        CompletionTextEdit::Edit(edit) => edit,
        CompletionTextEdit::InsertAndReplace(edit) => TextEdit {
            range: edit.replace,
            new_text: edit.new_text,
        },
    };
    let offset =
        |position: Position| storm_lsp::byte_offset(source, position.line, position.character);
    let main_start = offset(main.range.start)?;
    let end = offset(main.range.end)?;
    anyhow::ensure!(main_start <= end, "Inverted completion range");
    let mut edits = vec![(main_start, end, main.new_text)];
    let mut start_position = main.range.start;
    for edit in additional {
        let start = offset(edit.range.start)?;
        let end = offset(edit.range.end)?;
        anyhow::ensure!(
            start <= end && end <= main_start,
            "Import edit overlaps or follows completion"
        );
        start_position = start_position.min(edit.range.start);
        edits.push((start, end, edit.new_text));
    }
    edits.sort_by_key(|(start, end, _)| (*start, *end));
    for pair in edits.windows(2) {
        anyhow::ensure!(pair[0].1 <= pair[1].0, "Overlapping completion edits");
    }
    let start = edits[0].0;
    let mut replacement = source[start..end].to_string();
    for (a, b, text) in edits.into_iter().rev() {
        replacement.replace_range(a - start..b - start, &text);
    }
    item.text_edit = Some(CompletionTextEdit::Edit(TextEdit {
        range: Range::new(start_position, main.range.end),
        new_text: replacement,
    }));
    Ok(())
}

impl gpui_kit::component::input::HoverProvider for LanguageCompletion {
    fn hover(
        &self,
        text: &Rope,
        offset: usize,
        _: &mut Window,
        cx: &mut App,
    ) -> Task<anyhow::Result<Option<lsp_types::Hover>>> {
        let snapshot = DocumentSnapshot {
            id: self.id,
            path: self.path.clone(),
            version: DocumentVersion(self.version.load(Ordering::SeqCst)),
            text: text.to_string().into(),
        };
        let hub = self.client.clone();
        let version = self.version.clone();
        cx.background_spawn(async move {
            let (line, character) = storm_lsp::utf16_position(&snapshot.text, offset)?;
            let responses = hub.request(
                &snapshot,
                "textDocument/hover",
                serde_json::json!({"position":{"line":line,"character":character}}),
            );
            if version.load(Ordering::SeqCst) != snapshot.version.0 {
                return Ok(None);
            }
            let mut sections = Vec::new();
            for response in responses {
                if let Ok(Some(hover)) =
                    serde_json::from_value::<Option<lsp_types::Hover>>(response.value)
                {
                    let text = match hover.contents {
                        lsp_types::HoverContents::Markup(m) => m.value,
                        lsp_types::HoverContents::Scalar(s) => marked_text(s),
                        lsp_types::HoverContents::Array(values) => values
                            .into_iter()
                            .map(marked_text)
                            .collect::<Vec<_>>()
                            .join("\n\n"),
                    };
                    sections.push(format!("**{}**\n\n{text}", response.server));
                }
            }
            Ok((!sections.is_empty()).then(|| lsp_types::Hover {
                contents: lsp_types::HoverContents::Markup(lsp_types::MarkupContent {
                    kind: lsp_types::MarkupKind::Markdown,
                    value: sections.join("\n\n---\n\n"),
                }),
                range: None,
            }))
        })
    }
}
fn marked_text(value: lsp_types::MarkedString) -> String {
    match value {
        lsp_types::MarkedString::String(s) => s,
        lsp_types::MarkedString::LanguageString(s) => {
            format!("```{}\n{}\n```", s.language, s.value)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn import_completion_is_one_validated_unicode_edit() {
        let source = "<?php\n// 😀\nnew Us";
        let mut response = CompletionResponse::Array(vec![lsp_types::CompletionItem {
            label: "User".into(),
            additional_text_edits: Some(vec![TextEdit {
                range: Range::new(Position::new(1, 0), Position::new(1, 0)),
                new_text: "use App\\Models\\User;\n".into(),
            }]),
            ..Default::default()
        }]);
        normalize_edits(&mut response, source, source.len()).unwrap();
        let CompletionResponse::Array(items) = response else {
            panic!()
        };
        let Some(CompletionTextEdit::Edit(edit)) = &items[0].text_edit else {
            panic!()
        };
        assert_eq!(edit.new_text, "use App\\Models\\User;\n// 😀\nnew User");
        assert_eq!(
            edit.range,
            Range::new(Position::new(1, 0), Position::new(2, 6))
        );
        assert!(items[0].additional_text_edits.is_none());
    }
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
