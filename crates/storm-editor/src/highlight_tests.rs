use super::{languages::language_for_path, register_languages, theme::darcula_contrast};
use gpui_kit::{
    component::{highlighter::SyntaxHighlighter, input::Rope},
    rgb,
};
use std::path::Path;

fn assert_colors(language: &str, source: &str, expected: &[(&str, u32)]) {
    register_languages();
    let mut highlighter = SyntaxHighlighter::new(language);
    let text = Rope::from(source);
    assert!(highlighter.update(None, &text, None));
    let root = highlighter
        .tree()
        .expect("grammar must be registered")
        .root_node();
    assert!(!root.has_error(), "{language}: {}", root.to_sexp());
    let styles = highlighter.styles(&(0..source.len()), darcula_contrast());
    for (token, color) in expected {
        let offset = source.find(token).expect("test token must exist");
        let actual = styles
            .iter()
            .find(|(range, _)| range.contains(&offset))
            .and_then(|(_, style)| style.color);
        assert_eq!(actual, Some(rgb(*color).into()), "{language}: {token}");
    }
}

#[test]
fn php_and_blade_use_darcula_token_categories() {
    assert_colors(
        "php",
        include_str!("../../../fixtures/highlighting/example.php"),
        &[
            ("<?php", 0xcc7832),
            ("final", 0xcc7832),
            ("greet(", 0xffc66d),
            ("$count", 0x9876aa),
            ("42", 0x6897bb),
            ("'Storm'", 0x6a8759),
            ("/** A", 0x629755),
            ("// Variables", 0x808080),
            ("true", 0xcc7832),
            ("$message", 0x9876aa),
        ],
    );
    assert_colors(
        "php",
        "<?php echo \"Hello $interpolated\";",
        &[("$interpolated", 0x9876aa)],
    );
    assert_colors(
        "php",
        "<?php strtolower($user->greeting());",
        &[
            ("strtolower", 0xa9b7c6),
            ("greeting", 0xffc66d),
            ("$user", 0x9876aa),
        ],
    );
    assert_colors(
        "blade",
        "<div>{{ $name }}</div>\n@foreach ($users as $user)\n{{ 'Hello' }}\n@endforeach",
        &[
            ("div", 0xe8bf6a),
            ("$name", 0x9876aa),
            ("@foreach", 0xcc7832),
            ("'Hello'", 0x6a8759),
        ],
    );
}

#[test]
fn laravel_facade_and_chained_methods_use_the_method_color() {
    assert_colors(
        "php",
        include_str!("../../../fixtures/laravel/routes/web.php"),
        &[("get(", 0xffc66d), ("name(", 0xffc66d), ("view(", 0xa9b7c6)],
    );
    assert_colors(
        "php",
        "<?php $user?->profile()->save();",
        &[
            ("profile", 0xffc66d),
            ("save", 0xffc66d),
            ("$user", 0x9876aa),
        ],
    );
    assert_colors(
        "blade",
        "{{ Route::get('/welcome')->name('welcome') }}",
        &[("get(", 0xffc66d), ("name(", 0xffc66d)],
    );
}

#[test]
fn configuration_files_have_real_grammars_and_colored_tokens() {
    assert_colors(
        "dockerfile",
        include_str!("../../../fixtures/highlighting/Dockerfile"),
        &[
            ("FROM", 0xcc7832),
            ("# Syntax", 0x808080),
            ("8000", 0x6897bb),
            ("\"Storm IDE\"", 0x6a8759),
        ],
    );
    assert_colors(
        "yaml",
        include_str!("../../../fixtures/highlighting/compose.yaml"),
        &[
            ("# Syntax", 0x808080),
            ("\"Storm IDE\"", 0x6a8759),
            ("true", 0xcc7832),
            ("2", 0x6897bb),
        ],
    );
    assert_colors(
        "json",
        include_str!("../../../fixtures/highlighting/config.json"),
        &[
            ("\"name\"", 0x9876aa),
            ("\"Storm IDE\"", 0x6a8759),
            ("true", 0xcc7832),
            ("8000", 0x6897bb),
        ],
    );
    assert_colors(
        "dotenv",
        include_str!("../../../fixtures/highlighting/.env.example"),
        &[
            ("# Public", 0x808080),
            ("APP_NAME", 0x9876aa),
            ("\"Storm IDE\"", 0x6a8759),
            ("true", 0xcc7832),
            ("8000", 0x6897bb),
            ("export", 0xcc7832),
        ],
    );
}

#[test]
fn file_names_select_a_grammar_without_false_matches() {
    for (path, expected) in [
        ("welcome.blade.php", "blade"),
        ("src/User.php", "php"),
        ("Dockerfile", "dockerfile"),
        ("docker/Dockerfile.prod", "dockerfile"),
        ("build.dev.dockerfile", "dockerfile"),
        ("Containerfile", "dockerfile"),
        ("compose.yml", "yaml"),
        ("CONFIG.YAML", "yaml"),
        ("composer.json", "json"),
        ("settings.jsonc", "json"),
        (".env", "dotenv"),
        (".env.local", "dotenv"),
        (".env.example", "dotenv"),
        ("dev.env", "dotenv"),
        (".env.local/notes.txt", "plain"),
        ("Dockerfile.md", "dockerfile"),
        ("DockerfileBackup", "plain"),
        ("environment.txt", "plain"),
        ("lib.rs", "rust"),
    ] {
        assert_eq!(language_for_path(Path::new(path)), expected, "{path}");
    }
}
