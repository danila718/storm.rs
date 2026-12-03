pub fn register_languages() {
    use gpui_kit::component::highlighter::{GrammarConfig, LanguageRegistry};
    let registry = LanguageRegistry::singleton();
    let php_highlights = include_str!("../assets/queries/php.scm");

    registry.register(
        "php",
        &GrammarConfig::new(
            "php",
            tree_sitter_php::LANGUAGE_PHP.into(),
            vec!["html".into()],
            php_highlights,
            "((text) @injection.content (#set! injection.language \"html\") (#set! injection.combined))",
            "",
        ),
    );

    registry.register(
        "php_only",
        &GrammarConfig::new(
            "php_only",
            tree_sitter_php::LANGUAGE_PHP_ONLY.into(),
            vec![],
            php_highlights,
            "",
            "",
        ),
    );
    let highlights = "(directive) @keyword (directive_start) @keyword (directive_end) @keyword (comment) @comment";
    // Blade embeds PHP expressions without an opening PHP tag.
    let injections = r#"
        ((text) @injection.content (#set! injection.language "html") (#set! injection.combined))
        ((php_only) @injection.content (#set! injection.language "php_only"))
        ((parameter) @injection.content (#set! injection.language "php_only") (#set! injection.include-children))
    "#;
    registry.register(
        "blade",
        &GrammarConfig::new(
            "blade",
            tree_sitter_blade::LANGUAGE.into(),
            vec!["php_only".into(), "html".into()],
            highlights,
            injections,
            "",
        ),
    );

    registry.register(
        "dockerfile",
        &GrammarConfig::new(
            "dockerfile",
            tree_sitter_containerfile::LANGUAGE.into(),
            vec!["bash".into(), "json".into(), "yaml".into()],
            tree_sitter_containerfile::HIGHLIGHTS_QUERY,
            tree_sitter_containerfile::INJECTIONS_QUERY,
            "",
        ),
    );
    registry.register(
        "dotenv",
        &GrammarConfig::new(
            "dotenv",
            tree_sitter_dotenv::LANGUAGE.into(),
            vec![],
            &tree_sitter_dotenv::HIGHLIGHTS_QUERY
                .replace("(boolean) @constant", "(boolean) @boolean"),
            "",
            "",
        ),
    );
}
pub(super) fn language_for_path(path: &std::path::Path) -> &'static str {
    let name = path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase();
    if name.ends_with(".blade.php") {
        return "blade";
    }
    if name == "dockerfile"
        || name.starts_with("dockerfile.")
        || name.ends_with(".dockerfile")
        || name == "containerfile"
        || name.starts_with("containerfile.")
        || name.ends_with(".containerfile")
    {
        return "dockerfile";
    }
    if name == ".env" || name.starts_with(".env.") || name.ends_with(".env") {
        return "dotenv";
    }
    match name.rsplit_once('.').map(|(_, ext)| ext) {
        Some("php") => "php",
        Some("rs") => "rust",
        Some("yaml" | "yml") => "yaml",
        Some("json" | "jsonc") => "json",
        _ => "plain",
    }
}
