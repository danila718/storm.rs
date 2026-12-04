use gpui_kit::{
    App,
    component::{Theme, ThemeConfig, ThemeMode},
};
use std::rc::Rc;

pub fn apply(mode: ThemeMode, cx: &mut App) {
    Theme::change(mode, None, cx);
    if mode == ThemeMode::Dark {
        let config: ThemeConfig =
            serde_json::from_str(include_str!("../assets/themes/storm-dark.json"))
                .expect("bundled Storm Dark must be a valid theme");
        Theme::update(cx, |theme| theme.apply_config(&Rc::new(config)));
    }
    storm_editor::apply_color_scheme(cx);
}
