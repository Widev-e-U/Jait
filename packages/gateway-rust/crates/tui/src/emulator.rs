//! Swappable terminal emulation abstraction backed by pure-Rust `vt100`.
//!
//! Keeping VT parsing behind [`TerminalEmulator`] keeps `jait-tui` pure Rust
//! (zero Zig/C build dependency) while allowing another emulator backend later.

use ratatui::style::{Color, Modifier, Style};
use std::num::NonZeroU16;

/// Single rendered cell extracted from a terminal emulator screen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TermCell {
    pub text: String,
    pub style: Style,
}

/// Abstract terminal emulator for embedded live Jait Terminal panes.
pub trait TerminalEmulator: Send {
    fn process(&mut self, bytes: &[u8]);
    fn resize(&mut self, cols: u16, rows: u16);
    fn size(&self) -> (u16, u16);
    fn cursor(&self) -> (u16, u16);
    fn plain_lines(&self) -> Vec<String>;
    fn styled_rows(&self) -> Vec<Vec<TermCell>>;
}

/// Pure-Rust VT100/xterm terminal emulator using `vt100::Parser`.
pub struct Vt100Emulator {
    parser: vt100::Parser,
    cols: u16,
    rows: u16,
}

impl Vt100Emulator {
    pub fn new(cols: u16, rows: u16, scrollback: usize) -> Self {
        let cols = cols.max(1);
        let rows = rows.max(1);
        let nz_rows = NonZeroU16::new(rows).unwrap_or(NonZeroU16::MIN);
        let nz_cols = NonZeroU16::new(cols).unwrap_or(NonZeroU16::MIN);
        Self {
            parser: vt100::Parser::new(nz_rows, nz_cols, scrollback),
            cols,
            rows,
        }
    }
}

fn map_color(color: vt100::Color) -> Color {
    match color {
        vt100::Color::Default => Color::Reset,
        vt100::Color::Idx(idx) => Color::Indexed(idx),
        vt100::Color::Rgb(r, g, b) => Color::Rgb(r, g, b),
    }
}

impl TerminalEmulator for Vt100Emulator {
    fn process(&mut self, bytes: &[u8]) {
        self.parser.process(bytes);
    }

    fn resize(&mut self, cols: u16, rows: u16) {
        let cols = cols.max(1);
        let rows = rows.max(1);
        self.cols = cols;
        self.rows = rows;
        let nz_rows = NonZeroU16::new(rows).unwrap_or(NonZeroU16::MIN);
        let nz_cols = NonZeroU16::new(cols).unwrap_or(NonZeroU16::MIN);
        self.parser.screen_mut().set_size(nz_rows, nz_cols);
    }

    fn size(&self) -> (u16, u16) {
        (self.cols, self.rows)
    }

    fn cursor(&self) -> (u16, u16) {
        let (row, col) = self.parser.screen().cursor_position();
        (col, row)
    }

    fn plain_lines(&self) -> Vec<String> {
        let screen = self.parser.screen();
        let (rows, _) = screen.size();
        let rows = rows.get();
        (0..rows)
            .map(|r| {
                let mut line = String::new();
                for c in 0..self.cols {
                    if let Some(cell) = screen.cell(r, c) {
                        if !cell.is_wide_continuation() {
                            let contents = cell.contents();
                            if contents.is_empty() {
                                line.push(' ');
                            } else {
                                line.push_str(contents);
                            }
                        }
                    } else {
                        line.push(' ');
                    }
                }
                line.trim_end().to_owned()
            })
            .collect()
    }

    fn styled_rows(&self) -> Vec<Vec<TermCell>> {
        let screen = self.parser.screen();
        let (rows, cols) = screen.size();
        let rows = rows.get();
        let cols = cols.get();
        let mut out = Vec::with_capacity(usize::from(rows));
        for r in 0..rows {
            let mut row = Vec::with_capacity(usize::from(cols));
            for c in 0..cols {
                if let Some(cell) = screen.cell(r, c) {
                    if cell.is_wide_continuation() {
                        continue;
                    }
                    let mut style = Style::default()
                        .fg(map_color(cell.fgcolor()))
                        .bg(map_color(cell.bgcolor()));
                    let mut mods = Modifier::empty();
                    if cell.bold() {
                        mods |= Modifier::BOLD;
                    }
                    if cell.italic() {
                        mods |= Modifier::ITALIC;
                    }
                    if cell.underline() {
                        mods |= Modifier::UNDERLINED;
                    }
                    if cell.inverse() {
                        mods |= Modifier::REVERSED;
                    }
                    style = style.add_modifier(mods);
                    let contents = cell.contents();
                    row.push(TermCell {
                        text: if contents.is_empty() {
                            " ".to_owned()
                        } else {
                            contents.to_owned()
                        },
                        style,
                    });
                } else {
                    row.push(TermCell {
                        text: " ".to_owned(),
                        style: Style::default(),
                    });
                }
            }
            out.push(row);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ansi_colors_cursor_and_resize() {
        let mut emu = Vt100Emulator::new(40, 10, 100);
        emu.process(b"\x1b[32mhello\x1b[0m world\r\nline 2");
        let lines = emu.plain_lines();
        assert_eq!(lines[0], "hello world");
        assert_eq!(lines[1], "line 2");
        let rows = emu.styled_rows();
        assert_eq!(rows[0][0].text, "h");
        assert_eq!(rows[0][0].style.fg, Some(Color::Indexed(2)));
        emu.resize(80, 24);
        assert_eq!(emu.size(), (80, 24));
    }
}
