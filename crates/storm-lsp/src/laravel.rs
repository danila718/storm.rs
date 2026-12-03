//! Narrow static supplement for named local scopes, without generated PHP helpers.
//! Supports Model::scope() and Model::query()->scope(), including imported aliases.
use anyhow::{Context, Result};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};
use storm_core::DocumentSnapshot;
use tree_sitter::{Node, Parser};
fn text<'a>(node: Node<'_>, source: &'a str) -> &'a str {
    source.get(node.byte_range()).unwrap_or_default()
}
fn walk(node: Node<'_>, visit: &mut impl FnMut(Node<'_>)) {
    visit(node);
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        walk(child, visit);
    }
}
fn parser() -> Result<Parser> {
    let mut parser = Parser::new();
    parser.set_language(&tree_sitter_php::LANGUAGE_PHP.into())?;
    Ok(parser)
}
fn namespace(root: Node<'_>, source: &str) -> String {
    let mut result = String::new();
    walk(root, &mut |node| {
        if node.kind() == "namespace_definition"
            && let Some(name) = node.child_by_field_name("name")
        {
            result = text(name, source).into();
        }
    });
    result
}
fn resolve_class(root: Node<'_>, source: &str, name: &str) -> String {
    if name.starts_with('\\') {
        return name.trim_start_matches('\\').into();
    }
    let mut imports = BTreeMap::new();
    walk(root, &mut |node| {
        if node.kind() == "namespace_use_clause" && node.child_by_field_name("type").is_none() {
            let mut cursor = node.walk();
            if let Some(target) = node
                .named_children(&mut cursor)
                .find(|n| matches!(n.kind(), "qualified_name" | "name"))
            {
                let target = text(target, source).trim_start_matches('\\');
                let alias = node
                    .child_by_field_name("alias")
                    .map(|n| text(n, source))
                    .unwrap_or_else(|| target.rsplit('\\').next().unwrap());
                imports.insert(alias.to_string(), target.to_string());
            }
        }
    });
    let (first, rest) = name.split_once('\\').unwrap_or((name, ""));
    if let Some(target) = imports.get(first) {
        return if rest.is_empty() {
            target.clone()
        } else {
            format!("{target}\\{rest}")
        };
    }
    let ns = namespace(root, source);
    if ns.is_empty() {
        name.into()
    } else {
        format!("{ns}\\{name}")
    }
}
fn target(source: &str, offset: usize, completion: bool) -> Result<Option<(String, String)>> {
    let mut source = source.to_string();
    if completion {
        source.insert_str(offset, "()");
    }
    let tree = parser()?.parse(&source, None).context("Cannot parse PHP")?;
    let root = tree.root_node();
    let mut node = root
        .descendant_for_byte_range(offset.saturating_sub(1), offset)
        .unwrap_or(root);
    loop {
        if matches!(
            node.kind(),
            "member_call_expression" | "scoped_call_expression"
        ) && let Some(name) = node.child_by_field_name("name")
            && name.start_byte() <= offset
            && offset <= name.end_byte()
        {
            let origin = if node.kind() == "scoped_call_expression" {
                node.child_by_field_name("scope")
            } else {
                node.child_by_field_name("object")
                    .filter(|o| {
                        o.kind() == "scoped_call_expression"
                            && o.child_by_field_name("name")
                                .is_some_and(|n| text(n, &source) == "query")
                    })
                    .and_then(|n| n.child_by_field_name("scope"))
            };
            if let Some(origin) = origin.filter(|n| matches!(n.kind(), "name" | "qualified_name")) {
                return Ok(Some((
                    resolve_class(root, &source, text(origin, &source)),
                    text(name, &source).into(),
                )));
            }
        }
        let Some(parent) = node.parent() else {
            return Ok(None);
        };
        node = parent;
    }
}
fn files(root: &Path, output: &mut Vec<PathBuf>) -> Result<()> {
    if output.len() >= 1024 {
        return Ok(());
    }
    for entry in std::fs::read_dir(root)?.flatten() {
        if output.len() >= 1024 {
            break;
        }
        let kind = entry.file_type()?;
        if kind.is_dir() {
            files(&entry.path(), output)?;
        } else if kind.is_file() && entry.path().extension().is_some_and(|s| s == "php") {
            output.push(entry.path());
        }
    }
    Ok(())
}
pub(super) fn supplement(
    root: &Path,
    document: &DocumentSnapshot,
    method: &str,
    params: &Value,
    open: &[DocumentSnapshot],
) -> Result<Option<Value>> {
    if !matches!(
        method,
        "textDocument/completion" | "textDocument/definition" | "textDocument/hover"
    ) {
        return Ok(None);
    }
    let offset = crate::byte_offset(
        &document.text,
        params["position"]["line"].as_u64().unwrap_or(0) as u32,
        params["position"]["character"].as_u64().unwrap_or(0) as u32,
    )?;
    let completion = method == "textDocument/completion";
    let Some((class, prefix)) = target(&document.text, offset, completion)? else {
        return Ok(None);
    };
    let models = root.join("app/Models");
    if !models.is_dir() {
        return Ok(None);
    }
    let mut paths = Vec::new();
    files(&models, &mut paths)?;
    let mut results = Vec::new();
    for path in paths {
        if std::fs::metadata(&path)?.len() > 512 * 1024 {
            continue;
        }
        let source = open
            .iter()
            .find(|d| d.path == path)
            .map(|d| d.text.to_string())
            .unwrap_or(std::fs::read_to_string(&path)?);
        let tree = parser()?
            .parse(&source, None)
            .context("Cannot parse model")?;
        let root_node = tree.root_node();
        let ns = namespace(root_node, &source);
        walk(root_node, &mut |node| {
            if node.kind() != "class_declaration" {
                return;
            }
            let Some(name) = node.child_by_field_name("name") else {
                return;
            };
            if format!("{ns}\\{}", text(name, &source)) != class {
                return;
            }
            let mut inheritance_cursor = node.walk();
            let base = node
                .named_children(&mut inheritance_cursor)
                .find(|n| n.kind() == "base_clause")
                .and_then(|n| n.named_child(0));
            if !base.is_some_and(|base| {
                matches!(
                    resolve_class(root_node, &source, text(base, &source)).as_str(),
                    "Illuminate\\Database\\Eloquent\\Model" | "Illuminate\\Foundation\\Auth\\User"
                )
            }) {
                return;
            }
            let Some(body) = node.child_by_field_name("body") else {
                return;
            };
            let mut cursor = body.walk();
            for method_node in body
                .named_children(&mut cursor)
                .filter(|n| n.kind() == "method_declaration")
            {
                let Some(name_node) = method_node.child_by_field_name("name") else {
                    continue;
                };
                let name = text(name_node, &source);
                let scope = if let Some(name) = name.strip_prefix("scope").filter(|s| !s.is_empty())
                {
                    let mut chars = name.chars();
                    format!("{}{}", chars.next().unwrap().to_lowercase(), chars.as_str())
                } else if method_node
                    .child_by_field_name("attributes")
                    .is_some_and(|a| {
                        let mut found = false;
                        walk(a, &mut |node| {
                            if node.kind() == "attribute"
                                && let Some(name) = node.named_child(0)
                            {
                                found |= resolve_class(root_node, &source, text(name, &source))
                                    == "Illuminate\\Database\\Eloquent\\Attributes\\Scope";
                            }
                        });
                        found
                    })
                {
                    name.to_string()
                } else {
                    continue;
                };
                if !(if completion {
                    scope.starts_with(&prefix)
                } else {
                    scope == prefix
                }) {
                    continue;
                }
                let Ok((line, character)) = crate::utf16_position(&source, name_node.start_byte())
                else {
                    continue;
                };
                let Ok(uri) = crate::file_uri(&path) else {
                    continue;
                };
                results.push(if completion{json!({"label":scope,"kind":2,"insertText":scope,"detail":format!("local scope · {class}")})}
                    else if method=="textDocument/hover"{json!({"contents":{"kind":"markdown","value":format!("`{class}::{scope}()` — local Eloquent scope (`{name}`)")}})}
                    else{json!({"uri":uri,"range":{"start":{"line":line,"character":character},"end":{"line":line,"character":character+name.encode_utf16().count() as u32}}})});
            }
        });
    }
    if results.is_empty() {
        Ok(None)
    } else if method == "textDocument/hover" {
        Ok(results.into_iter().next())
    } else {
        Ok(Some(json!(results)))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn attribute_scope_requires_a_model_and_the_real_scope_attribute() -> Result<()> {
        let root = tempfile::tempdir()?;
        std::fs::create_dir_all(root.path().join("app/Models"))?;
        let path = root.path().join("app/Models/User.php");
        let model = "<?php namespace App\\Models; use Illuminate\\Database\\Eloquent\\Model; use Illuminate\\Database\\Eloquent\\Attributes\\Scope as LocalScope; class User extends Model { #[LocalScope] protected function recent($query) {} }";
        std::fs::write(&path, model)?;
        let source = "<?php use App\\Models\\User; User::query()->rec";
        let document = DocumentSnapshot {
            id: storm_core::DocumentId(1),
            version: storm_core::DocumentVersion(1),
            path: root.path().join("example.php"),
            text: source.into(),
        };
        let params = json!({"position":{"line":0,"character":source.len()}});
        let result = supplement(
            root.path(),
            &document,
            "textDocument/completion",
            &params,
            &[],
        )?;
        assert_eq!(result.unwrap()[0]["label"], "recent");
        std::fs::write(&path, model.replace("extends Model", ""))?;
        assert!(
            supplement(
                root.path(),
                &document,
                "textDocument/completion",
                &params,
                &[]
            )?
            .is_none()
        );
        std::fs::write(&path, model.replace("#[LocalScope]", "#[OtherScope]"))?;
        assert!(
            supplement(
                root.path(),
                &document,
                "textDocument/completion",
                &params,
                &[]
            )?
            .is_none()
        );
        Ok(())
    }
    #[test]
    fn scopes_resolve_imports_but_not_untyped_objects() -> Result<()> {
        let source = "<?php use App\\Models\\User as Member; Member::query()->act";
        assert_eq!(
            target(source, source.len(), true)?,
            Some(("App\\Models\\User".into(), "act".into()))
        );
        let source = "<?php $unknown->act";
        assert!(target(source, source.len(), true)?.is_none());
        Ok(())
    }
}
