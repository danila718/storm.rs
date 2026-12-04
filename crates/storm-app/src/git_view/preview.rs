use gpui_kit::component::diff::{DiffFile, DiffParseError};
use std::path::Path;

pub(super) fn parse(text: &str) -> Result<Vec<DiffFile>, DiffParseError> {
    Ok(DiffFile::parse(text)?
        .into_iter()
        .map(|file| {
            // Share the editor's compound filename rules (Blade, .env, Dockerfile).
            // Keep Kit's built-in detection for other languages.
            let language = storm_editor::language_for_path(Path::new(file.path().as_str()));
            if language == "plain" {
                file
            } else {
                file.with_language(language)
            }
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::{
        component::{
            diff::DiffSide,
            highlighter::{HighlightTheme, SyntaxHighlighter},
            input::Rope,
        },
        rgb,
    };
    use std::{fs, process::Command};
    use storm_git::{Area, Repository};

    #[test]
    fn modified_php_retains_tags_and_multiline_context_for_highlighting() {
        storm_editor::register_languages();
        let dir = tempfile::tempdir().unwrap();
        let run = |args: &[&str]| {
            let result = Command::new("git")
                .args(args)
                .current_dir(dir.path())
                .output()
                .unwrap();
            assert!(
                result.status.success(),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
        };
        run(&["init", "-q", "-b", "master"]);
        let padding = " * unchanged comment line\n".repeat(15);
        let old = format!(
            "<?php\nclass Kernel {{\n/*\n{padding} * old comment\n{padding} */\n\
             public function schedule($schedule): void {{\n\
             $schedule->command('old');\n}}\n}}\n"
        );
        fs::write(dir.path().join("Kernel.php"), &old).unwrap();
        run(&["add", "."]);
        run(&[
            "-c",
            "user.name=Storm Test",
            "-c",
            "user.email=test@example.invalid",
            "commit",
            "-qm",
            "initial",
        ]);
        let new = old
            .replace("old comment", "return 'комментарий';")
            .replace("'old'", "'classified:recover'");
        fs::write(dir.path().join("Kernel.php"), &new).unwrap();
        let repository = Repository::discover(dir.path()).unwrap();
        let change = &repository.status().unwrap().changes[0];
        let compact = repository.patch(change, Area::Worktree).unwrap();
        assert_eq!(compact.hunks.len(), 2);
        assert!(!compact.text().contains("<?php"));
        let text = repository.preview_patch(change, Area::Worktree).unwrap();
        let files = parse(&text).unwrap();
        assert_eq!(files.len(), 1);
        let file = &files[0];
        assert_eq!(file.language().as_str(), "php");
        let source = file
            .source_lines()
            .filter(|(position, _)| position.side() == DiffSide::Modified)
            .map(|(_, line)| format!("{line}\n"))
            .collect::<String>();
        assert_eq!(source, new);
        let theme: HighlightTheme = serde_json::from_str(include_str!(
            "../../../storm-editor/assets/themes/darcula-contrast.json"
        ))
        .unwrap();
        let mut highlighter = SyntaxHighlighter::new(&file.language());
        assert!(highlighter.update(None, &Rope::from(source.as_str()), None));
        let styles = highlighter.styles(&(0..source.len()), &theme);
        for (token, expected) in [
            ("return 'комментарий';", 0x808080),
            ("public", 0xcc7832),
            ("$schedule", 0x9876aa),
            ("command", 0xffc66d),
            ("'classified:recover'", 0x6a8759),
        ] {
            let offset = source.find(token).unwrap();
            let actual = styles
                .iter()
                .find(|(range, _)| range.contains(&offset))
                .and_then(|(_, style)| style.color);
            assert_eq!(actual, Some(rgb(expected).into()), "{token}");
        }
    }

    #[test]
    fn diff_uses_editor_filename_rules_and_preserves_other_kit_languages() {
        for (path, language) in [
            ("view.blade.php", "blade"),
            ("Dockerfile.prod", "dockerfile"),
            (".env.local", "dotenv"),
            ("composer.json", "json"),
            ("compose.yml", "yaml"),
            ("main.rs", "rust"),
            ("app.js", "javascript"),
        ] {
            let text = format!("--- a/{path}\n+++ b/{path}\n@@ -1 +1 @@\n-old\n+new\n");
            assert_eq!(
                parse(&text).unwrap()[0].language().as_str(),
                language,
                "{path}"
            );
        }
    }
}
