use gpui_kit::{
    App,
    component::{Theme, ThemeMode, highlighter::HighlightTheme},
    rgb,
};
use std::sync::{Arc, LazyLock};

static DARCULA_CONTRAST: LazyLock<Arc<HighlightTheme>> = LazyLock::new(|| {
    Arc::new(
        serde_json::from_str(include_str!("../assets/themes/darcula-contrast.json"))
            .expect("bundled Darcula Contrast must be a valid highlight theme"),
    )
});

/// Apply the user's editor palette after changing the application's theme mode.
/// Light mode keeps the Kit palette; changing back restores Darcula Contrast.
pub fn apply_color_scheme(cx: &mut App) {
    if Theme::global(cx).mode == ThemeMode::Dark {
        Theme::update(cx, |theme| {
            theme.highlight_theme = DARCULA_CONTRAST.clone();
            // Inherited from the parent Darcula scheme; absent in the .icls export.
            theme.colors.caret = rgb(0xbbbbbb).into();
            theme.colors.selection = rgb(0x214283).into();
        });
    }
}

#[cfg(test)]
pub(crate) fn darcula_contrast() -> &'static HighlightTheme {
    &DARCULA_CONTRAST
}
