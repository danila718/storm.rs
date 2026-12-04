use super::*;
use component::{
    ActiveTheme,
    input::{InputHitArea, TextDecoration, TextDecorationCollection},
};
use std::ops::Range;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NavigationSymbol {
    pub range: Range<usize>,
    pub declaration: bool,
}

/// Classify syntax only. The language server owns symbol identity and resolution.
pub fn php_navigation_symbols(source: &str) -> Vec<NavigationSymbol> {
    let mut parser = tree_sitter::Parser::new();
    if parser
        .set_language(&tree_sitter_php::LANGUAGE_PHP.into())
        .is_err()
    {
        return vec![];
    }
    let Some(tree) = parser.parse(source, None) else {
        return vec![];
    };
    let mut pending = vec![tree.root_node()];
    let mut symbols = Vec::new();
    while let Some(node) = pending.pop() {
        let variable = node.kind() == "variable_name";
        if variable || node.kind() == "name" {
            let declaration = node.parent().is_some_and(|parent| {
                matches!(
                    parent.kind(),
                    "method_declaration"
                        | "function_definition"
                        | "class_declaration"
                        | "interface_declaration"
                        | "trait_declaration"
                        | "enum_declaration"
                        | "enum_case"
                        | "simple_parameter"
                        | "variadic_parameter"
                        | "property_promotion_parameter"
                        | "property_element"
                ) && parent.child_by_field_name("name") == Some(node)
                    || parent.kind() == "const_element" && parent.named_child(0) == Some(node)
            });
            symbols.push(NavigationSymbol {
                range: node.byte_range(),
                declaration,
            });
            // A variable's child name would overlap the range including its '$'.
            if variable {
                continue;
            }
        }
        let mut cursor = node.walk();
        pending.extend(node.named_children(&mut cursor));
    }
    symbols.sort_by_key(|symbol| symbol.range.start);
    symbols
}

/// Syntax dispatch is independent of LSP transport and symbol resolution.
pub fn navigation_symbols(path: &std::path::Path, source: &str) -> Vec<NavigationSymbol> {
    match path.extension().and_then(|ext| ext.to_str()) {
        Some("php") => php_navigation_symbols(source),
        Some("rs") => rust_navigation_symbols(source),
        _ => vec![],
    }
}

fn rust_navigation_symbols(source: &str) -> Vec<NavigationSymbol> {
    let mut parser = tree_sitter::Parser::new();
    if parser
        .set_language(&tree_sitter_rust::LANGUAGE.into())
        .is_err()
    {
        return vec![];
    }
    let Some(tree) = parser.parse(source, None) else {
        return vec![];
    };
    let mut pending = vec![tree.root_node()];
    let mut symbols = Vec::new();
    while let Some(node) = pending.pop() {
        if matches!(
            node.kind(),
            "identifier" | "type_identifier" | "field_identifier" | "shorthand_field_identifier"
        ) {
            let declaration = node.parent().is_some_and(|parent| {
                matches!(
                    parent.kind(),
                    "function_item"
                        | "function_signature_item"
                        | "struct_item"
                        | "enum_item"
                        | "enum_variant"
                        | "trait_item"
                        | "type_item"
                        | "mod_item"
                        | "const_item"
                        | "static_item"
                        | "field_declaration"
                        | "macro_definition"
                ) && parent.child_by_field_name("name") == Some(node)
                    || matches!(parent.kind(), "let_declaration" | "parameter")
                        && parent.child_by_field_name("pattern") == Some(node)
            });
            symbols.push(NavigationSymbol {
                range: node.byte_range(),
                declaration,
            });
        }
        // Token trees in macros still contain identifiers, but literals/comments
        // must never become links merely because they contain an identifier.
        if matches!(
            node.kind(),
            "string_literal"
                | "raw_string_literal"
                | "char_literal"
                | "line_comment"
                | "block_comment"
        ) {
            continue;
        }
        let mut cursor = node.walk();
        pending.extend(node.named_children(&mut cursor));
    }
    symbols.sort_by_key(|symbol| symbol.range.start);
    symbols
}

fn supports_navigation(path: &std::path::Path) -> bool {
    matches!(
        path.extension().and_then(|ext| ext.to_str()),
        Some("php" | "rs")
    )
}

pub struct Navigate {
    pub offset: usize,
}
impl EventEmitter<Navigate> for Document {}

pub(super) struct Navigation {
    symbols: Vec<NavigationSymbol>,
    revision: u64,
    hovered: Option<Range<usize>>,
    decoration: TextDecorationCollection,
    task: Option<Task<()>>,
}
impl Navigation {
    pub fn new(buffer: &Entity<EditorState>, cx: &mut App) -> Self {
        Self {
            symbols: vec![],
            revision: 0,
            hovered: None,
            task: None,
            decoration: buffer.update(cx, |state, cx| {
                state.create_decorations_collection(vec![], cx)
            }),
        }
    }
}
impl Document {
    pub(super) fn refresh_navigation(&mut self, cx: &mut Context<Self>) {
        self.clear_navigation_hover(cx);
        self.navigation.symbols.clear();
        self.navigation.task = None;
        if !supports_navigation(&self.path) {
            return;
        }
        let snapshot = self.snapshot(cx);
        self.navigation.task = Some(cx.spawn(async move |owner, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(60))
                .await;
            let source = snapshot.text.clone();
            let path = snapshot.path.clone();
            let symbols = cx
                .background_spawn(async move { navigation_symbols(&path, &source) })
                .await;
            let _ = owner.update(cx, |doc, cx| {
                if doc.id == snapshot.id && doc.version.load(Ordering::SeqCst) == snapshot.version.0
                {
                    doc.navigation.symbols = symbols;
                    doc.navigation.revision = snapshot.version.0;
                    cx.notify();
                }
            });
        }));
    }

    pub(super) fn clear_navigation_hover(&mut self, cx: &mut Context<Self>) {
        if self.navigation.hovered.take().is_some() {
            self.navigation.decoration.clear(cx);
            cx.notify();
        }
    }

    fn symbol_under_mouse(&self, point: Point<Pixels>, cx: &App) -> Option<Range<usize>> {
        let state = self.buffer.read(cx);
        let hit = state.hit_test(point)?;
        let InputHitArea::Text { offset, .. } = hit.area else {
            return None;
        };
        if hit.spacer {
            return None;
        }
        let range = self
            .navigation
            .symbols
            .iter()
            .find(|symbol| {
                symbol.range.start <= offset
                    && offset <= symbol.range.end
                    && state
                        .range_to_bounds(&symbol.range)
                        .is_some_and(|bounds| bounds.contains(&point))
            })?
            .range
            .clone();
        Some(range)
    }

    pub(super) fn navigation_hover(
        &mut self,
        point: Point<Pixels>,
        modifiers: Modifiers,
        cx: &mut Context<Self>,
    ) {
        let range = (modifiers.secondary(cx)
            && !modifiers.alt
            && !modifiers.shift
            && self.navigation.revision == self.version.load(Ordering::SeqCst))
        .then(|| self.symbol_under_mouse(point, cx))
        .flatten();
        if range == self.navigation.hovered {
            return;
        }
        self.navigation.hovered = range.clone();
        let color = cx.theme().link;
        self.navigation.decoration.set(
            range
                .into_iter()
                .map(|range| {
                    TextDecoration::new(
                        range,
                        HighlightStyle {
                            color: Some(color),
                            underline: Some(UnderlineStyle {
                                thickness: px(1.),
                                color: Some(color),
                                wavy: false,
                            }),
                            ..Default::default()
                        },
                    )
                })
                .collect(),
            cx,
        );
        cx.notify();
    }

    pub(super) fn navigation_click(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.button != MouseButton::Left
            || event.click_count != 1
            || !event.modifiers.secondary(cx)
            || event.modifiers.alt
            || event.modifiers.shift
            || !supports_navigation(&self.path)
        {
            return;
        }
        let state = self.buffer.read(cx);
        let Some(hit) = state.hit_test(event.position) else {
            return;
        };
        let InputHitArea::Text { offset, .. } = hit.area else {
            return;
        };
        if hit.spacer {
            return;
        }
        // Clicks do not depend on a preceding hover or on the background parse finishing.
        let source = self.snapshot(cx);
        let Some(range) = identifier_range(&source.text, offset) else {
            return;
        };
        if !state
            .range_to_bounds(&range)
            .is_some_and(|bounds| bounds.contains(&event.position))
        {
            return;
        }
        window.prevent_default();
        cx.stop_propagation();
        cx.emit(Navigate {
            offset: range.start,
        });
    }

    pub(super) fn navigation_cursor(&self) -> impl IntoElement {
        let buffer = self.buffer.clone();
        let range = self.navigation.hovered.clone();
        // Paint after the editor so its I-beam cannot override the symbol cursor.
        // A normal hitbox does not obstruct selection or scroll handling underneath.
        canvas(
            move |_, window, cx| {
                range
                    .as_ref()
                    .and_then(|range| buffer.read(cx).range_to_bounds(range))
                    .map(|bounds| window.insert_hitbox(bounds, HitboxBehavior::Normal))
            },
            |_, hitbox, window, _| {
                if let Some(hitbox) = hitbox {
                    window.set_cursor_style(CursorStyle::PointingHand, &hitbox);
                }
            },
        )
        .absolute()
        .size_full()
    }
}

fn identifier_range(source: &str, offset: usize) -> Option<Range<usize>> {
    let valid = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
    let before = source.get(..offset)?;
    let start = offset
        - before
            .chars()
            .rev()
            .take_while(|c| valid(*c))
            .map(char::len_utf8)
            .sum::<usize>();
    let end = offset
        + source
            .get(offset..)?
            .chars()
            .take_while(|c| valid(*c))
            .map(char::len_utf8)
            .sum::<usize>();
    (start < end).then_some(start..end)
}

#[cfg(test)]
mod tests {
    use super::{identifier_range, php_navigation_symbols};
    #[test]
    fn rust_symbols_distinguish_declarations_calls_and_literals() {
        let source = r#"struct Mailer; impl Mailer { fn send(&self) {} } fn main() { let mail = Mailer; mail.send(); let s = "send"; /* send */ }"#;
        let symbols = super::navigation_symbols(std::path::Path::new("main.rs"), source);
        let sends: Vec<_> = symbols
            .iter()
            .filter(|s| &source[s.range.clone()] == "send")
            .collect();
        assert_eq!(sends.len(), 2);
        assert!(sends[0].declaration);
        assert!(!sends[1].declaration);
        let mail: Vec<_> = symbols
            .iter()
            .filter(|s| &source[s.range.clone()] == "mail")
            .collect();
        assert!(mail[0].declaration);
        assert!(!mail[1].declaration);
    }
    #[test]
    fn declarations_are_distinct_from_calls_comments_and_strings() {
        let text = "<?php\n// function send()\nclass Mailer { public function\n send() {} }\n$m->send(); $m?->send(); Mailer::send(); 'send'; /* send */";
        let symbols = php_navigation_symbols(text);
        let send: Vec<_> = symbols
            .iter()
            .filter(|s| &text[s.range.clone()] == "send")
            .collect();
        assert_eq!(send.len(), 4);
        assert!(send[0].declaration);
        assert!(send[1..].iter().all(|s| !s.declaration));
    }
    #[test]
    fn unicode_ranges_match_exact_identifier_bytes() {
        let text = "<?php /* 😀 */ $почта->отправить();";
        let offset = text.find("отправить").unwrap() + "от".len();
        let range = identifier_range(text, offset).unwrap();
        assert_eq!(&text[range.clone()], "отправить");
        assert!(
            php_navigation_symbols(text)
                .iter()
                .any(|s| s.range == range && !s.declaration)
        );
        assert!(identifier_range(text, offset + 1).is_none());
    }
}
