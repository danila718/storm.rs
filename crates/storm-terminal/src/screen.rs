use crate::input::MouseMode;
use alacritty_terminal::{
    Term,
    event::EventListener,
    grid::Dimensions,
    term::{TermMode, cell::Flags},
    vte::ansi::{Color, CursorShape, NamedColor},
};

#[derive(Clone, Debug)]
pub struct Cell {
    pub row: usize,
    pub column: usize,
    pub width: usize,
    pub text: String,
    pub foreground: u32,
    pub background: u32,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub selected: bool,
}
#[derive(Clone, Debug, Default)]
pub struct Screen {
    pub cells: Vec<Cell>,
    pub cursor: Option<(usize, usize)>,
    pub cursor_shape: CursorShape,
    pub app_cursor: bool,
    pub bracketed_paste: bool,
    pub alternate: bool,
    pub alternate_scroll: bool,
    pub focus_reporting: bool,
    pub mouse: MouseMode,
    pub display_offset: usize,
    pub history: usize,
    pub rows: usize,
    pub columns: usize,
    pub has_selection: bool,
    pub title: String,
    pub exit_status: Option<String>,
    pub error: Option<String>,
    pub exited: bool,
}
impl Screen {
    pub fn text(&self) -> String {
        let mut lines = vec![String::new(); self.rows];
        for cell in &self.cells {
            if let Some(line) = lines.get_mut(cell.row) {
                line.push_str(&cell.text);
            }
        }
        lines
            .iter()
            .map(|line| line.trim_end())
            .collect::<Vec<_>>()
            .join("\n")
    }
}

pub(crate) fn snapshot<T: EventListener>(term: &Term<T>) -> Screen {
    let content = term.renderable_content();
    let cursor = (content.mode.contains(TermMode::SHOW_CURSOR) && content.display_offset == 0)
        .then_some((
            content.cursor.point.line.0.max(0) as usize,
            content.cursor.point.column.0,
        ));
    let resolve = |value| {
        let index = match value {
            Color::Named(name) => Some(name as usize),
            Color::Indexed(i) => Some(i as usize),
            _ => None,
        };
        index
            .and_then(|i| content.colors[i])
            .map_or_else(|| color(value), |rgb| color(Color::Spec(rgb)))
    };
    let cells = content
        .display_iter
        .filter_map(|cell| {
            let row = cell.point.line.0 + content.display_offset as i32;
            if row < 0 || cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                return None;
            }
            let mut text = cell.c.to_string();
            if let Some(extra) = cell.zerowidth() {
                text.extend(extra);
            }
            let mut foreground = resolve(cell.fg);
            let mut background = resolve(cell.bg);
            if cell.flags.contains(Flags::INVERSE) {
                std::mem::swap(&mut foreground, &mut background);
            }
            if cell.flags.contains(Flags::HIDDEN) {
                foreground = background;
            }
            Some(Cell {
                row: row as usize,
                column: cell.point.column.0,
                width: if cell.flags.contains(Flags::WIDE_CHAR) {
                    2
                } else {
                    1
                },
                text,
                foreground,
                background,
                bold: cell.flags.contains(Flags::BOLD),
                italic: cell.flags.contains(Flags::ITALIC),
                underline: cell.flags.intersects(Flags::ALL_UNDERLINES),
                strike: cell.flags.contains(Flags::STRIKEOUT),
                selected: content
                    .selection
                    .is_some_and(|range| range.contains(cell.point)),
            })
        })
        .collect();
    Screen {
        cells,
        cursor,
        cursor_shape: content.cursor.shape,
        app_cursor: content.mode.contains(TermMode::APP_CURSOR),
        bracketed_paste: content.mode.contains(TermMode::BRACKETED_PASTE),
        alternate: content.mode.contains(TermMode::ALT_SCREEN),
        alternate_scroll: content.mode.contains(TermMode::ALTERNATE_SCROLL),
        focus_reporting: content.mode.contains(TermMode::FOCUS_IN_OUT),
        mouse: MouseMode {
            click: content.mode.contains(TermMode::MOUSE_REPORT_CLICK),
            drag: content.mode.contains(TermMode::MOUSE_DRAG),
            motion: content.mode.contains(TermMode::MOUSE_MOTION),
            sgr: content.mode.contains(TermMode::SGR_MOUSE),
            utf8: content.mode.contains(TermMode::UTF8_MOUSE),
        },
        display_offset: content.display_offset,
        history: term.history_size(),
        rows: term.screen_lines(),
        columns: term.columns(),
        has_selection: content.selection.is_some(),
        ..Screen::default()
    }
}

fn color(value: Color) -> u32 {
    const PALETTE: [u32; 16] = [
        0x20232b, 0xe06c75, 0x98c379, 0xe5c07b, 0x61afef, 0xc678dd, 0x56b6c2, 0xd7dae0, 0x676e7b,
        0xff7a85, 0xb5e890, 0xffd68a, 0x85c7ff, 0xdf9aff, 0x80e0ef, 0xffffff,
    ];
    let index = match value {
        Color::Spec(rgb) => {
            return u32::from(rgb.r) << 16 | u32::from(rgb.g) << 8 | u32::from(rgb.b);
        }
        Color::Named(NamedColor::Background) => return 0x171a21,
        Color::Named(name) => name as usize,
        Color::Indexed(index) => usize::from(index),
    };
    if index < 16 {
        return PALETTE[index];
    }
    if index < 232 {
        let i = index - 16;
        let channel = |x: usize| if x == 0 { 0 } else { 55 + x * 40 };
        return ((channel(i / 36) << 16) | (channel(i / 6 % 6) << 8) | channel(i % 6)) as u32;
    }
    if index < 256 {
        return ((8 + (index - 232) * 10) * 0x010101) as u32;
    }
    0xd7dae0
}

pub(crate) fn color_index(index: usize) -> u32 {
    match index {
        0..=255 => color(Color::Indexed(index as u8)),
        257 => 0x171a21,
        _ => 0xd7dae0,
    }
}
