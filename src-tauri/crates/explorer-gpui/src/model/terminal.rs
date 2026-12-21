//! The integrated terminal's session (#139): the shell runs in
//! `explorer-platform`'s PTY (`terminal`: its window-owned registry, owner
//! checks, ordered input stream and `on_window_destroyed`); its output is
//! parsed into a grid by `alacritty_terminal`, the emulator Zed uses.
//!
//! GPUI-free. The PTY's callbacks run on its own threads and only send
//! [`PtyEvent`]s down a channel; the session applies them on whichever
//! thread owns it. Output and exit come from independent threads, so the
//! exit can arrive before the last output: the transcript is complete only
//! once the channel closes ([`TerminalSession::closed`]).

use std::sync::{Arc, Mutex};

use alacritty_terminal::event::{Event, EventListener};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::{Config, Term, TermMode};
use alacritty_terminal::vte::ansi::{Color, NamedColor, Processor};
use futures::channel::mpsc;

use crate::domain::terminal_keys::Modes;
use crate::domain::terminal_mouse::{MouseModes, Tracking};
use crate::domain::terminal_shell::ShellProfile;
use crate::domain::terminal_theme::TerminalPalette;
use crate::domain::theme::Rgba;

/// What the PTY's threads report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PtyEvent {
    Output(String),
    Exit(Option<u32>),
    /// The shell's new working directory (OSC 7).
    Cwd(String),
}

/// Replies the emulator owes the shell (cursor position and device
/// reports): a shell that asks and never hears back can hang its prompt.
#[derive(Clone, Default)]
struct Replies(Arc<Mutex<Vec<u8>>>);

impl EventListener for Replies {
    fn send_event(&self, event: Event) {
        if let Event::PtyWrite(text) = event {
            self.0
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .extend_from_slice(text.as_bytes());
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GridSize {
    pub cols: u16,
    pub rows: u16,
}

impl GridSize {
    /// The PTY's minimum, as the platform clamps it.
    pub fn clamped(cols: u16, rows: u16) -> Self {
        Self {
            cols: cols.max(2),
            rows: rows.max(2),
        }
    }
}

impl Dimensions for GridSize {
    fn total_lines(&self) -> usize {
        self.rows as usize
    }
    fn screen_lines(&self) -> usize {
        self.rows as usize
    }
    fn columns(&self) -> usize {
        self.cols as usize
    }
}

/// Lines of scrollback the grid keeps.
const SCROLLBACK: usize = 5000;

/// xterm.js's `wordSeparator`: what ends a double-click word selection.
const WORD_SEPARATORS: &str = " ()[]{}',\"`";

/// How a mouse selection grows (xterm.js: drag, double click, triple
/// click).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectionKind {
    /// Cell by cell.
    Cells,
    /// Whole words.
    Words,
    /// Whole lines.
    Lines,
}

/// A cell on the visible screen and which half of it the pointer is over
/// (a selection starting on a cell's right half leaves that cell out).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScreenCell {
    pub row: usize,
    pub col: usize,
    pub right_half: bool,
}

/// A terminal colour before the theme resolves it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CellColor {
    Foreground,
    Background,
    /// The 256-colour palette (0-15 are the theme's ANSI colours).
    Indexed(u8),
    Rgb(u8, u8, u8),
}

impl CellColor {
    fn from_alacritty(color: Color, bold: bool) -> Self {
        match color {
            Color::Spec(rgb) => CellColor::Rgb(rgb.r, rgb.g, rgb.b),
            Color::Indexed(i) => CellColor::Indexed(i),
            Color::Named(named) => {
                let n = named as usize;
                if n < 8 && bold {
                    // xterm.js draws bold text in the bright colours.
                    CellColor::Indexed(n as u8 + 8)
                } else if n < 16 {
                    CellColor::Indexed(n as u8)
                } else if matches!(named, NamedColor::Background) {
                    CellColor::Background
                } else if (NamedColor::DimBlack as usize..=NamedColor::DimWhite as usize)
                    .contains(&n)
                {
                    CellColor::Indexed((n - NamedColor::DimBlack as usize) as u8)
                } else {
                    CellColor::Foreground
                }
            }
        }
    }

    /// The colour under `palette`, with xterm's 6×6×6 cube and grey ramp
    /// for 16-255.
    pub fn resolve(self, palette: &TerminalPalette) -> Rgba {
        match self {
            CellColor::Foreground => palette.foreground,
            CellColor::Background => palette.background,
            CellColor::Rgb(r, g, b) => Rgba(r, g, b, 255),
            CellColor::Indexed(i) if i < 16 => palette.ansi[i as usize],
            CellColor::Indexed(i) if i < 232 => {
                let i = i - 16;
                let level = |v: u8| if v == 0 { 0 } else { 55 + v * 40 };
                Rgba(level(i / 36), level((i / 6) % 6), level(i % 6), 255)
            }
            CellColor::Indexed(i) => {
                let v = 8 + (i - 232) * 10;
                Rgba(v, v, v, 255)
            }
        }
    }
}

/// A run of cells on one line sharing their look.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Span {
    pub text: String,
    pub fg: CellColor,
    /// `None`: the terminal's background shows through.
    pub bg: Option<CellColor>,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strikeout: bool,
    /// The cursor's cell (block cursor).
    pub cursor: bool,
    /// Inside the mouse selection.
    pub selected: bool,
    /// The grid columns the span covers: the panel paints it that wide, so
    /// the next span starts on its own column whatever the font's glyphs.
    pub cols: u16,
    /// One double-width character (CJK, emoji) over two columns; never
    /// merged with its neighbours.
    pub wide: bool,
}

/// One terminal and its emulator state.
pub struct TerminalSession {
    term: Term<Replies>,
    parser: Processor,
    replies: Replies,
    size: GridSize,
    /// The platform's terminal id once reserved.
    pub id: Option<u64>,
    /// The next input sequence number (the platform orders writes by it,
    /// #709, #882).
    next_seq: u64,
    exit: Option<Option<u32>>,
    closed: bool,
    cwd: Option<String>,
    pub profile: ShellProfile,
}

impl TerminalSession {
    pub fn new(size: GridSize) -> Self {
        let replies = Replies::default();
        let config = Config {
            scrolling_history: SCROLLBACK,
            semantic_escape_chars: WORD_SEPARATORS.to_string(),
            ..Config::default()
        };
        Self {
            term: Term::new(config, &size, replies.clone()),
            parser: Processor::new(),
            replies,
            size,
            id: None,
            next_seq: 0,
            exit: None,
            closed: false,
            cwd: None,
            profile: ShellProfile::default(),
        }
    }

    /// Applies one PTY event. Returns bytes the emulator must write back to
    /// the shell (empty for most output).
    pub fn apply(&mut self, event: PtyEvent) -> Vec<u8> {
        match event {
            PtyEvent::Output(chunk) => {
                self.parser.advance(&mut self.term, chunk.as_bytes());
                std::mem::take(&mut *self.replies.0.lock().unwrap_or_else(|e| e.into_inner()))
            }
            PtyEvent::Exit(code) => {
                self.exit = Some(code);
                Vec::new()
            }
            PtyEvent::Cwd(path) => {
                self.cwd = Some(path);
                Vec::new()
            }
        }
    }

    /// Every sender is gone: no more output can arrive.
    pub fn close(&mut self) {
        self.closed = true;
    }

    pub fn closed(&self) -> bool {
        self.closed
    }

    /// The shell's exit code, once it exited (`Some(None)`: unknown code).
    pub fn exit(&self) -> Option<Option<u32>> {
        self.exit
    }

    /// The last directory the shell reported (OSC 7).
    pub fn cwd(&self) -> Option<&str> {
        self.cwd.as_deref()
    }

    /// The sequence number for the next write.
    pub fn next_seq(&mut self) -> u64 {
        let seq = self.next_seq;
        self.next_seq += 1;
        seq
    }

    pub fn size(&self) -> GridSize {
        self.size
    }

    /// Resizes the grid; false when the size is unchanged (no PTY resize
    /// is due).
    pub fn resize(&mut self, size: GridSize) -> bool {
        if size == self.size {
            return false;
        }
        self.size = size;
        self.term.resize(size);
        true
    }

    pub fn modes(&self) -> Modes {
        let mode = self.term.mode();
        Modes {
            app_cursor: mode.contains(TermMode::APP_CURSOR),
            bracketed_paste: mode.contains(TermMode::BRACKETED_PASTE),
        }
    }

    /// DECSET 1004: the application wants focus in/out reports.
    pub fn focus_reporting(&self) -> bool {
        self.term.mode().contains(TermMode::FOCUS_IN_OUT)
    }

    /// The modes that decide what the mouse sends (`domain::terminal_mouse`).
    pub fn mouse_modes(&self) -> MouseModes {
        let mode = self.term.mode();
        let tracking = if mode.contains(TermMode::MOUSE_MOTION) {
            Tracking::Motion
        } else if mode.contains(TermMode::MOUSE_DRAG) {
            Tracking::Drag
        } else if mode.contains(TermMode::MOUSE_REPORT_CLICK) {
            Tracking::Click
        } else {
            Tracking::Off
        };
        MouseModes {
            tracking,
            sgr: mode.contains(TermMode::SGR_MOUSE),
            alt_screen: mode.contains(TermMode::ALT_SCREEN),
            app_cursor: mode.contains(TermMode::APP_CURSOR),
        }
    }

    /// Scrolls the view through the scrollback (positive: up, into history).
    pub fn scroll(&mut self, lines: i32) {
        self.term.scroll_display(Scroll::Delta(lines));
    }

    /// Back to the live screen (typing does this).
    pub fn scroll_to_bottom(&mut self) {
        self.term.scroll_display(Scroll::Bottom);
    }

    pub fn display_offset(&self) -> usize {
        self.term.grid().display_offset()
    }

    // ── Selection (xterm.js `SelectionService`) ──────────────────────────

    /// The grid point of a visible cell, through the scrollback offset.
    fn grid_point(&self, cell: ScreenCell) -> (Point, Side) {
        let row = cell.row.min(self.size.rows.saturating_sub(1) as usize);
        let col = cell.col.min(self.size.cols.saturating_sub(1) as usize);
        let line = row as i32 - self.term.grid().display_offset() as i32;
        let side = if cell.right_half {
            Side::Right
        } else {
            Side::Left
        };
        (Point::new(Line(line), Column(col)), side)
    }

    /// A press starts a selection at `cell`; words and lines select the
    /// one under the pointer at once.
    pub fn start_selection(&mut self, cell: ScreenCell, kind: SelectionKind) {
        let (point, side) = self.grid_point(cell);
        let ty = match kind {
            SelectionKind::Cells => SelectionType::Simple,
            SelectionKind::Words => SelectionType::Semantic,
            SelectionKind::Lines => SelectionType::Lines,
        };
        self.term.selection = Some(Selection::new(ty, point, side));
    }

    /// The pointer moved to `cell` with the button held.
    pub fn extend_selection(&mut self, cell: ScreenCell) {
        let (point, side) = self.grid_point(cell);
        if let Some(selection) = self.term.selection.as_mut() {
            selection.update(point, side);
        }
    }

    pub fn clear_selection(&mut self) {
        self.term.selection = None;
    }

    /// The selected text, `None` when nothing is selected (a click without
    /// a drag selects nothing).
    pub fn selection_text(&self) -> Option<String> {
        self.term
            .selection_to_string()
            .filter(|text| !text.is_empty())
    }

    /// Whether a selection covers any cell (xterm.js `hasSelection`: a
    /// non-empty range), blank cells included; a click covers none.
    pub fn has_selection(&self) -> bool {
        self.term.selection.as_ref().is_some_and(|s| !s.is_empty())
    }

    /// The visible screen as styled spans per line.
    pub fn lines(&self) -> Vec<Vec<Span>> {
        let rows = self.size.rows as usize;
        let cols = self.size.cols as usize;
        let content = self.term.renderable_content();
        let offset = content.display_offset;
        let show_cursor = offset == 0 && content.mode.contains(TermMode::SHOW_CURSOR);
        let cursor = content.cursor.point;
        let selection = content.selection;
        let mut lines: Vec<Vec<Span>> = vec![Vec::new(); rows];
        for indexed in content.display_iter {
            let Ok(row) = usize::try_from(indexed.point.line.0 + offset as i32) else {
                continue;
            };
            if row >= rows || indexed.point.column.0 >= cols {
                continue;
            }
            let cell = indexed.cell;
            // A wide character's second column is painted by the character.
            if cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                continue;
            }
            let wide = cell.flags.contains(Flags::WIDE_CHAR);
            let bold = cell.flags.contains(Flags::BOLD);
            let mut fg = CellColor::from_alacritty(cell.fg, bold);
            let mut bg = match CellColor::from_alacritty(cell.bg, false) {
                CellColor::Background => None,
                other => Some(other),
            };
            if cell.flags.contains(Flags::INVERSE) {
                let old_fg = fg;
                fg = bg.unwrap_or(CellColor::Background);
                bg = Some(old_fg);
            }
            let is_cursor = show_cursor && indexed.point == cursor;
            let mut text = String::new();
            // The blank a wide character that did not fit leaves at a line's
            // end paints as a space.
            let blank = cell.flags.contains(Flags::HIDDEN)
                || cell.flags.contains(Flags::LEADING_WIDE_CHAR_SPACER)
                || cell.c == '\t';
            text.push(if blank { ' ' } else { cell.c });
            if let Some(zero) = cell.zerowidth() {
                text.extend(zero.iter());
            }
            let span = Span {
                text,
                fg,
                bg,
                bold,
                italic: cell.flags.contains(Flags::ITALIC),
                underline: cell.flags.intersects(Flags::ALL_UNDERLINES),
                strikeout: cell.flags.contains(Flags::STRIKEOUT),
                cursor: is_cursor,
                selected: selection.is_some_and(|range| range.contains(indexed.point)),
                cols: if wide { 2 } else { 1 },
                wide,
            };
            let line = &mut lines[row];
            match line.last_mut() {
                Some(last)
                    if !span.cursor
                        && !last.cursor
                        && !span.wide
                        && !last.wide
                        && same_look(last, &span) =>
                {
                    last.text.push_str(&span.text);
                    last.cols += 1;
                }
                _ => line.push(span),
            }
        }
        lines
    }

    /// The visible text, one `\n`-joined line per row with trailing blanks
    /// trimmed (tests and accessibility read this).
    pub fn text(&self) -> String {
        self.lines()
            .iter()
            .map(|spans| {
                let line: String = spans.iter().map(|s| s.text.as_str()).collect();
                line.trim_end().to_string()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// The cursor's viewport cell, when it shows.
    pub fn cursor(&self) -> Option<(usize, usize)> {
        let content = self.term.renderable_content();
        if content.display_offset != 0 || !content.mode.contains(TermMode::SHOW_CURSOR) {
            return None;
        }
        let Point { line, column } = content.cursor.point;
        let Line(l) = line;
        let Column(c) = column;
        usize::try_from(l).ok().map(|l| (l, c))
    }
}

fn same_look(a: &Span, b: &Span) -> bool {
    a.fg == b.fg
        && a.bg == b.bg
        && a.selected == b.selected
        && a.bold == b.bold
        && a.italic == b.italic
        && a.underline == b.underline
        && a.strikeout == b.strikeout
}

/// The sending half the PTY's callbacks hold. The channel closes when the
/// platform drops all three callbacks: after the reader thread's last
/// output and the exit notification.
pub type Events = mpsc::UnboundedReceiver<PtyEvent>;

/// Spawns the user's shell in `cwd` for the reserved terminal `id` owned by
/// `owner` (a window label). Events arrive on the returned channel.
pub async fn spawn(
    owner: String,
    id: u64,
    cwd: Option<String>,
    size: GridSize,
    events: mpsc::UnboundedSender<PtyEvent>,
) -> Result<ShellProfile, String> {
    let (out, exit, cwd_tx) = (events.clone(), events.clone(), events);
    let info = crate::model::platform::spawn(explorer_platform::terminal::terminal_spawn(
        owner,
        id,
        cwd,
        size.cols,
        size.rows,
        move |chunk| {
            let _ = out.unbounded_send(PtyEvent::Output(chunk));
        },
        move |code| {
            let _ = exit.unbounded_send(PtyEvent::Exit(code));
        },
        move |path| {
            let _ = cwd_tx.unbounded_send(PtyEvent::Cwd(path));
        },
    ))
    .await
    .map_err(|e| e.to_string())?;
    let kind = match info.shell_kind.as_str() {
        "cmd" => crate::domain::terminal_shell::ShellKind::Cmd,
        "powershell" => crate::domain::terminal_shell::ShellKind::PowerShell,
        _ => crate::domain::terminal_shell::ShellKind::Posix,
    };
    Ok(ShellProfile {
        kind,
        wsl_distro: info.wsl_distro,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed(s: &mut TerminalSession, text: &str) -> Vec<u8> {
        s.apply(PtyEvent::Output(text.into()))
    }

    fn session() -> TerminalSession {
        TerminalSession::new(GridSize::clamped(20, 4))
    }

    #[test]
    fn output_lands_in_the_grid_and_escape_sequences_move_the_cursor() {
        let mut s = session();
        feed(&mut s, "hello\r\nworld");
        assert_eq!(s.text(), "hello\nworld\n\n");
        assert_eq!(s.cursor(), Some((1, 5)));
        feed(&mut s, "\x1b[2J\x1b[H");
        assert_eq!(s.text(), "\n\n\n", "clear screen");
        // A chunk boundary inside an escape sequence is fine.
        feed(&mut s, "\x1b[3");
        feed(&mut s, "1mred\x1b[0m");
        let line = &s.lines()[0];
        assert_eq!(line[0].text, "red");
        assert_eq!(line[0].fg, CellColor::Indexed(1));
    }

    #[test]
    fn bold_named_colours_are_bright_and_inverse_swaps() {
        let mut s = session();
        feed(&mut s, "\x1b[1;34mB\x1b[0m\x1b[7mI\x1b[0m");
        let line = &s.lines()[0];
        assert_eq!(line[0].fg, CellColor::Indexed(12));
        assert!(line[0].bold);
        assert_eq!(line[1].fg, CellColor::Background);
        assert_eq!(line[1].bg, Some(CellColor::Foreground));
    }

    #[test]
    fn the_emulator_answers_cursor_position_requests() {
        let mut s = session();
        feed(&mut s, "ab");
        let reply = feed(&mut s, "\x1b[6n");
        assert_eq!(reply, b"\x1b[1;3R");
        assert!(feed(&mut s, "x").is_empty(), "replies are taken once");
    }

    #[test]
    fn modes_follow_the_application() {
        let mut s = session();
        assert_eq!(s.modes(), Modes::default());
        feed(&mut s, "\x1b[?1h\x1b[?2004h");
        assert!(s.modes().app_cursor);
        assert!(s.modes().bracketed_paste);
    }

    /// TM review M2: the mouse modes follow DECSET 1000/1002/1003, 1006,
    /// the alternate screen and application cursor keys.
    #[test]
    fn mouse_modes_follow_the_application() {
        use crate::domain::terminal_mouse::{MouseModes, Tracking};
        let mut s = session();
        assert_eq!(s.mouse_modes(), MouseModes::default());
        feed(&mut s, "\x1b[?1000h\x1b[?1006h");
        assert_eq!(s.mouse_modes().tracking, Tracking::Click);
        assert!(s.mouse_modes().sgr);
        feed(&mut s, "\x1b[?1002h");
        assert_eq!(s.mouse_modes().tracking, Tracking::Drag);
        feed(&mut s, "\x1b[?1003h");
        assert_eq!(s.mouse_modes().tracking, Tracking::Motion);
        feed(&mut s, "\x1b[?1003l\x1b[?1049h\x1b[?1h");
        let m = s.mouse_modes();
        assert_eq!(m.tracking, Tracking::Off);
        assert!(m.alt_screen && m.app_cursor);
        assert!(!s.focus_reporting());
        feed(&mut s, "\x1b[?1004h");
        assert!(s.focus_reporting());
    }

    #[test]
    fn resizing_rewraps_and_reports_only_real_changes() {
        let mut s = session();
        assert!(!s.resize(GridSize::clamped(20, 4)));
        assert!(s.resize(GridSize::clamped(10, 6)));
        feed(&mut s, "0123456789ab");
        assert_eq!(s.text().lines().next(), Some("0123456789"));
        assert_eq!(s.size(), GridSize { cols: 10, rows: 6 });
        assert_eq!(GridSize::clamped(0, 1), GridSize { cols: 2, rows: 2 });
    }

    #[test]
    fn scrollback_scrolls_and_typing_returns_to_the_bottom() {
        let mut s = session();
        for i in 0..10 {
            feed(&mut s, &format!("line{i}\r\n"));
        }
        assert!(s.text().contains("line9"));
        s.scroll(3);
        assert_eq!(s.display_offset(), 3);
        assert!(s.text().contains("line6"));
        assert_eq!(s.cursor(), None, "no cursor in history");
        s.scroll_to_bottom();
        assert_eq!(s.display_offset(), 0);
    }

    #[test]
    fn exit_cwd_and_sequence_numbers() {
        let mut s = session();
        assert_eq!(s.next_seq(), 0);
        assert_eq!(s.next_seq(), 1);
        s.apply(PtyEvent::Cwd("/tmp".into()));
        assert_eq!(s.cwd(), Some("/tmp"));
        assert_eq!(s.exit(), None);
        s.apply(PtyEvent::Exit(Some(0)));
        assert_eq!(s.exit(), Some(Some(0)));
        assert!(!s.closed(), "output may still be in flight");
        s.close();
        assert!(s.closed());
    }

    fn at(row: usize, col: usize) -> ScreenCell {
        ScreenCell {
            row,
            col,
            right_half: false,
        }
    }

    fn right(row: usize, col: usize) -> ScreenCell {
        ScreenCell {
            right_half: true,
            ..at(row, col)
        }
    }

    /// RM-1: a drag selects cell by cell (the press's right half leaves its
    /// cell out), a double click a word, a triple click the line; a click
    /// alone selects nothing, and the selected cells paint as selected.
    #[test]
    fn mouse_selections_select_cells_words_and_lines() {
        let mut s = TerminalSession::new(GridSize::clamped(30, 4));
        feed(&mut s, "echo hello-world (x)\r\nsecond line");
        s.start_selection(at(0, 5), SelectionKind::Cells);
        assert_eq!(s.selection_text(), None, "a click selects nothing");
        s.extend_selection(at(0, 9));
        assert_eq!(
            s.selection_text().as_deref(),
            Some("hell"),
            "the end cell's left half leaves it out"
        );
        s.extend_selection(right(0, 9));
        assert_eq!(s.selection_text().as_deref(), Some("hello"));
        let line = &s.lines()[0];
        let selected: String = line
            .iter()
            .filter(|span| span.selected)
            .map(|span| span.text.as_str())
            .collect();
        assert_eq!(selected, "hello");
        s.start_selection(
            ScreenCell {
                right_half: true,
                ..at(0, 4)
            },
            SelectionKind::Cells,
        );
        s.extend_selection(right(0, 9));
        assert_eq!(s.selection_text().as_deref(), Some("hello"));
        s.start_selection(at(0, 7), SelectionKind::Words);
        assert_eq!(
            s.selection_text().as_deref(),
            Some("hello-world"),
            "xterm's separators: '-' is part of a word, '(' is not"
        );
        s.start_selection(at(1, 2), SelectionKind::Lines);
        assert_eq!(s.selection_text().as_deref(), Some("second line\n"));
        // Across lines.
        s.start_selection(at(0, 17), SelectionKind::Cells);
        s.extend_selection(right(1, 5));
        assert_eq!(s.selection_text().as_deref(), Some("(x)\nsecond"));
        s.clear_selection();
        assert!(!s.has_selection());
        assert!(s.lines().iter().flatten().all(|span| !span.selected));
    }

    /// TM review L4: a drag over blank cells is a selection (xterm.js
    /// `hasSelection`: the range is not empty), though its text is empty;
    /// a click is not.
    #[test]
    fn a_drag_over_blank_cells_is_a_selection() {
        let mut s = TerminalSession::new(GridSize::clamped(20, 4));
        feed(&mut s, "ab");
        s.start_selection(at(2, 1), SelectionKind::Cells);
        assert!(!s.has_selection(), "a click");
        s.extend_selection(right(2, 6));
        assert!(s.has_selection());
        assert_eq!(s.selection_text().unwrap_or_default().trim(), "");
        s.clear_selection();
        assert!(!s.has_selection());
    }

    /// TM review L1: a wide character (CJK, emoji) takes two cells; a drag
    /// that reaches either of its cells selects all of it, and the columns
    /// after it keep their grid positions. The painted spans give each
    /// wide character its own two-cell span.
    #[test]
    fn wide_characters_take_two_cells_and_select_whole() {
        let mut s = TerminalSession::new(GridSize::clamped(20, 3));
        // a=0, 中=1-2, 文=3-4, b=5, 😀=6-7, c=8
        feed(&mut s, "a中文b😀c");
        s.start_selection(at(0, 1), SelectionKind::Cells);
        s.extend_selection(right(0, 5));
        assert_eq!(s.selection_text().as_deref(), Some("中文b"));
        // From the second half of 中 to the first half of 😀's spacer.
        s.start_selection(at(0, 2), SelectionKind::Cells);
        s.extend_selection(right(0, 7));
        assert_eq!(s.selection_text().as_deref(), Some("中文b😀"));
        s.start_selection(at(0, 8), SelectionKind::Cells);
        s.extend_selection(right(0, 8));
        assert_eq!(s.selection_text().as_deref(), Some("c"));
        // Painted: narrow runs and one span per wide character, with the
        // columns each covers.
        s.clear_selection();
        let line = &s.lines()[0];
        let cells: Vec<(&str, u16)> = line
            .iter()
            .take(5)
            .map(|span| (span.text.as_str(), span.cols))
            .collect();
        assert_eq!(cells, [("a", 1), ("中", 2), ("文", 2), ("b", 1), ("😀", 2)]);
        assert!(line[1].wide && !line[0].wide);
        let total: u16 = line.iter().map(|span| span.cols).sum();
        assert_eq!(total, 20, "the spans cover the row");
    }

    /// A selection made in the scrollback names the history's text, and
    /// stays on that text as output scrolls it.
    #[test]
    fn a_selection_follows_its_text_through_the_scrollback() {
        let mut s = session();
        for i in 0..10 {
            feed(&mut s, &format!("line{i}\r\n"));
        }
        s.scroll(3);
        let top = s.text().lines().next().unwrap().to_string();
        s.start_selection(at(0, 0), SelectionKind::Lines);
        assert_eq!(s.selection_text(), Some(format!("{top}\n")));
        s.scroll_to_bottom();
        feed(&mut s, "more\r\nand more\r\n");
        assert_eq!(s.selection_text(), Some(format!("{top}\n")));
    }

    #[test]
    fn the_256_colour_cube_and_grey_ramp_resolve() {
        let p =
            crate::domain::terminal_theme::palette(&crate::domain::theme::tokens(true), |_| None);
        assert_eq!(CellColor::Indexed(16).resolve(&p), Rgba(0, 0, 0, 255));
        assert_eq!(
            CellColor::Indexed(231).resolve(&p),
            Rgba(255, 255, 255, 255)
        );
        assert_eq!(CellColor::Indexed(196).resolve(&p), Rgba(255, 0, 0, 255));
        assert_eq!(CellColor::Indexed(232).resolve(&p), Rgba(8, 8, 8, 255));
        assert_eq!(CellColor::Indexed(1).resolve(&p), p.ansi[1]);
        assert_eq!(CellColor::Foreground.resolve(&p), p.foreground);
    }
}
