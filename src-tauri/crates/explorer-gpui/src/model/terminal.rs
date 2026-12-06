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
use alacritty_terminal::index::{Column, Line, Point};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::{Config, Term, TermMode};
use alacritty_terminal::vte::ansi::{Color, NamedColor, Processor};
use futures::channel::mpsc;

use crate::domain::terminal_keys::Modes;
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

    /// The visible screen as styled spans per line.
    pub fn lines(&self) -> Vec<Vec<Span>> {
        let rows = self.size.rows as usize;
        let cols = self.size.cols as usize;
        let content = self.term.renderable_content();
        let offset = content.display_offset;
        let show_cursor = offset == 0 && content.mode.contains(TermMode::SHOW_CURSOR);
        let cursor = content.cursor.point;
        let mut lines: Vec<Vec<Span>> = vec![Vec::new(); rows];
        for indexed in content.display_iter {
            let Ok(row) = usize::try_from(indexed.point.line.0 + offset as i32) else {
                continue;
            };
            if row >= rows || indexed.point.column.0 >= cols {
                continue;
            }
            let cell = indexed.cell;
            if cell
                .flags
                .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
            {
                continue;
            }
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
            text.push(if cell.flags.contains(Flags::HIDDEN) || cell.c == '\t' {
                ' '
            } else {
                cell.c
            });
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
            };
            let line = &mut lines[row];
            match line.last_mut() {
                Some(last) if !span.cursor && !last.cursor && same_look(last, &span) => {
                    last.text.push_str(&span.text)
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
    let wire = serde_json::to_value(&info).unwrap_or_default();
    Ok(ShellProfile::from_spawn_info(&wire))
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
