//! Search in Files (Ctrl+Shift+F, `ContentSearchDialog.svelte`): ripgrep
//! through `explorer-platform`'s content search, streamed by
//! `model::content_search`, shaped by `domain::content_search`.
//!
//! Typing searches after a 200 ms pause; Enter in the query field searches
//! at once when the query changed (or nothing is listed) and otherwise opens
//! the highlighted match at its line. Alt+C, Alt+R and Alt+F toggle match
//! case, regex and filenames-only. A file shows five matches and a "more"
//! row; the filter narrows the received results without searching again.

use futures::StreamExt as _;
use gpui_kit::assets::IconName;
use gpui_kit::base::TestTextExt as _;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Icon, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::ui::button::Unavailable as _;

use crate::domain::content_search::{self as shaping, Results, Row};
use crate::model::content_search::{self as stream, Options};
use crate::ui::field::{prompt_placeholder, Prompt, NORMAL_LINE};
use crate::ui::picker::kbd;
use crate::ui::settings::DialogEvent;
use crate::ui::theme::{hsla, Tokens};

/// Open a match: its file at its line (a filenames-only row opens at the
/// file's first listed match, as the WebView does).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenMatch {
    pub path: String,
    pub line: u64,
}

/// `ITEM_HEIGHT`, `FILE_HEADER_HEIGHT`, `FILES_ONLY_HEIGHT`.
pub const ROW_HEIGHT: f32 = 30.;
pub const HEADER_ROW_HEIGHT: f32 = 54.;
pub const FILE_ROW_HEIGHT: f32 = 32.;
/// The results list's vertical padding.
const LIST_PAD_Y: f32 = 4.;
/// `.search-status`: 12px padding around a 16px spinner, and its border.
const STATUS_HEIGHT: f32 = 12. + 16. + 12. + 1.;

pub struct ContentSearchView {
    root: String,
    pub input: Entity<InputState>,
    filter: Entity<InputState>,
    pub options: Options,
    pub files_only: bool,
    results: Results,
    rows: Vec<Row>,
    selected: usize,
    /// A search is running (`loading`).
    pub loading: bool,
    /// Why the last search could not start (an invalid regex).
    pub error: Option<String>,
    /// The query changed since the last search started.
    query_dirty: bool,
    /// The typing pause.
    debounce: Option<Task<()>>,
    /// The running search: dropping it cancels the backend search.
    search: Option<Task<()>>,
    list: ListState,
    _subs: Vec<Subscription>,
}

impl EventEmitter<DialogEvent> for ContentSearchView {}
impl EventEmitter<OpenMatch> for ContentSearchView {}

impl ContentSearchView {
    /// The field the user types the query in (tests read its placeholder).
    pub fn prompt_input(&self) -> &Entity<InputState> {
        &self.input
    }

    /// The result filter's field.
    pub fn filter_input(&self) -> &Entity<InputState> {
        &self.filter
    }

    /// A dialog searching under `root` (the active pane's folder).
    pub fn new(root: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Search in files..."));
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Filter results..."));
        input.update(cx, |st, cx| st.focus(window, cx));
        let subs = vec![
            cx.subscribe_in(&input, window, |this, _, ev: &InputEvent, _, cx| match ev {
                InputEvent::Change => this.typed(cx),
                InputEvent::PressEnter { .. } => {
                    if this.query_dirty || this.rows.is_empty() {
                        this.start_search(cx);
                    } else {
                        this.activate(cx);
                    }
                }
                _ => {}
            }),
            cx.subscribe_in(
                &filter,
                window,
                |this, _, ev: &InputEvent, _, cx| match ev {
                    InputEvent::Change => this.rebuild(cx),
                    InputEvent::PressEnter { .. } => this.activate(cx),
                    _ => {}
                },
            ),
        ];
        Self {
            root,
            input,
            filter,
            options: Options::default(),
            files_only: false,
            results: Results::default(),
            rows: Vec::new(),
            selected: 0,
            loading: false,
            error: None,
            query_dirty: false,
            debounce: None,
            search: None,
            list: ListState::new(0, ListAlignment::Top, px(200.)),
            _subs: subs,
        }
    }

    fn query(&self, cx: &App) -> String {
        self.input.read(cx).value().to_string()
    }

    /// The query changed: search after the pause.
    fn typed(&mut self, cx: &mut Context<Self>) {
        self.query_dirty = true;
        self.debounce = None;
        if self.query(cx).trim().is_empty() {
            cx.notify();
            return;
        }
        let executor = cx.background_executor().clone();
        self.debounce = Some(cx.spawn(async move |this, cx| {
            executor.timer(shaping::DEBOUNCE).await;
            this.update(cx, |this, cx| this.start_search(cx)).ok();
        }));
        cx.notify();
    }

    /// Starts a search for the query, superseding a running one. The old
    /// rows stay until the new search delivers, so a re-search never
    /// flashes an empty list.
    pub fn start_search(&mut self, cx: &mut Context<Self>) {
        self.debounce = None;
        let query = self.query(cx);
        if query.trim().is_empty() {
            return;
        }
        self.query_dirty = false;
        self.selected = 0;
        self.loading = true;
        self.error = None;
        let started = stream::start(query, self.root.clone(), self.options);
        // Replacing the task drops the previous stream, cancelling it.
        self.search = Some(cx.spawn(async move |this, cx| {
            let mut search = match started.await {
                Ok(search) => search,
                Err(error) => {
                    this.update(cx, |this, cx| {
                        this.results = Results::default();
                        this.error = Some(error);
                        this.loading = false;
                        this.rebuild(cx);
                    })
                    .ok();
                    return;
                }
            };
            let mut fresh = Some(Results::default());
            while let Some(batch) = search.events.next().await {
                let done = batch.done;
                let alive = this
                    .update(cx, |this, cx| {
                        if let Some(fresh) = fresh.take() {
                            this.results = fresh;
                        }
                        this.results
                            .ingest(batch.files, batch.files_searched, batch.total_matches);
                        if let Some(error) = batch.error {
                            this.error = Some(error);
                        }
                        if done {
                            this.loading = false;
                        }
                        this.rebuild(cx);
                    })
                    .is_ok();
                if done || !alive {
                    return;
                }
            }
            this.update(cx, |this, cx| {
                this.loading = false;
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    /// Recomputes the rows (filter, expansion, mode or new results).
    fn rebuild(&mut self, cx: &mut Context<Self>) {
        let filter = self.filter.read(cx).value().to_string();
        let old = self.rows.len();
        self.rows = self.results.rows(&filter, self.files_only);
        self.list.splice(0..old, self.rows.len());
        cx.notify();
    }

    /// Sets the filter text, as typing into the filter field does.
    pub fn set_filter(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.filter
            .update(cx, |st, cx| st.set_value(text.to_string(), window, cx));
        self.rebuild(cx);
    }

    /// The highlighted row, kept inside the live list (`sel`).
    pub fn selected(&self) -> usize {
        self.selected.min(self.rows.len().saturating_sub(1))
    }

    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    /// A row's text as shown (header path, line number and content).
    pub fn row_text(&self, ix: usize) -> Option<String> {
        let row = *self.rows.get(ix)?;
        let file = self.results.files.get(row.file())?;
        Some(match row {
            Row::Match { index, .. } => {
                let m = &file.matches[index];
                format!(
                    "{}:{}: {}",
                    file.relative_path, m.line_number, m.line_content
                )
            }
            Row::ShowMore { hidden, .. } => format!("{hidden} more matches..."),
            Row::File { total_in_file, .. } => format!("{} ({total_in_file})", file.relative_path),
        })
    }

    /// The footer's "N matches in M files".
    pub fn stats(&self) -> Option<String> {
        shaping::stats(self.results.total_matches, self.results.files.len())
    }

    pub fn toggle_case(&mut self, cx: &mut Context<Self>) {
        self.options.case_sensitive = !self.options.case_sensitive;
        self.rerun(cx);
    }

    pub fn toggle_regex(&mut self, cx: &mut Context<Self>) {
        self.options.regex = !self.options.regex;
        self.rerun(cx);
    }

    pub fn toggle_files_only(&mut self, cx: &mut Context<Self>) {
        self.files_only = !self.files_only;
        self.selected = 0;
        self.rebuild(cx);
    }

    fn rerun(&mut self, cx: &mut Context<Self>) {
        if !self.query(cx).trim().is_empty() {
            self.start_search(cx);
        }
        cx.notify();
    }

    fn move_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        let n = self.rows.len();
        if n == 0 {
            return;
        }
        self.selected = (self.selected() as isize + delta).rem_euclid(n as isize) as usize;
        self.list.scroll_to_reveal_item(self.selected);
        cx.notify();
    }

    /// Enter on a row: open its match, or expand behind "more".
    fn activate(&mut self, cx: &mut Context<Self>) {
        let ix = self.selected();
        let Some(row) = self.rows.get(ix).copied() else {
            return;
        };
        self.activate_row(row, cx);
    }

    fn activate_row(&mut self, row: Row, cx: &mut Context<Self>) {
        let Some(file) = self.results.files.get(row.file()) else {
            return;
        };
        match row {
            Row::ShowMore { .. } => {
                let path = file.path.clone();
                self.results.toggle_expanded(&path);
                self.rebuild(cx);
            }
            Row::Match { index, .. } => {
                let open = OpenMatch {
                    path: file.path.clone(),
                    line: file.matches[index].line_number,
                };
                self.close();
                cx.emit(open);
            }
            Row::File { first, .. } => {
                let open = OpenMatch {
                    path: file.path.clone(),
                    line: file.matches.get(first).map_or(0, |m| m.line_number),
                };
                self.close();
                cx.emit(open);
            }
        }
    }

    /// Stops all search work (the dialog is going away).
    fn close(&mut self) {
        self.debounce = None;
        self.search = None;
    }

    pub fn dismiss(&mut self, cx: &mut Context<Self>) {
        self.close();
        cx.emit(DialogEvent::Close);
    }

    fn key(&mut self, e: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let mods = e.keystroke.modifiers;
        let key = e.keystroke.key.as_str();
        match (mods.alt && !mods.control, key) {
            (true, "c") => self.toggle_case(cx),
            (true, "r") => self.toggle_regex(cx),
            (true, "f") => self.toggle_files_only(cx),
            (false, "escape") => self.dismiss(cx),
            (false, "down") => self.move_selection(1, cx),
            (false, "up") => self.move_selection(-1, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    fn render_row(&self, ix: usize, tk: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        let Some(row) = self.rows.get(ix).copied() else {
            return div().into_any_element();
        };
        let Some(file) = self.results.files.get(row.file()) else {
            return div().into_any_element();
        };
        let selected = ix == self.selected();
        let mono = crate::ui::theme::mono_stack(crate::ui::theme::MonoStack::SearchMatch, cx);
        let on_accent = hsla(tk.t.text_on_accent);
        let hover = tk.c(|t| t.hover.over(t.background));
        let height = row_height(&row);
        // `.result-item`: 8px side padding, `--radius-sm` (8px), the accent
        // fill when selected. The list has no side padding of its own, so a
        // row (and its selection) runs the dialog's full width.
        let item = div()
            .id(("content-search-row", ix))
            .test_support()
            .w_full()
            .h(tk.px(height))
            .px(tk.px(8.))
            .flex()
            .flex_col()
            .justify_center()
            .rounded(tk.px(8.))
            .overflow_hidden()
            .map(|d| {
                if selected {
                    d.bg(tk.c(|t| t.accent)).text_color(on_accent)
                } else {
                    d.hover(move |s| s.bg(hover))
                }
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                this.selected = ix;
                this.activate_row(row, cx);
            }));
        let expanded = self.results.expanded.contains(&file.path);
        let header =
            |with_chevron: bool, total: usize| {
                let path = file.path.clone();
                div()
                    .flex()
                    .items_center()
                    .gap(tk.px(6.))
                    .min_h(tk.px(20.))
                    .when(with_chevron, |d| {
                        d.child(
                            div()
                                .id(("content-search-chevron", ix))
                                .flex_none()
                                .size(tk.px(16.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(tk.px(3.))
                                .child(
                                    Icon::new(if expanded {
                                        IconName::ChevronDown
                                    } else {
                                        IconName::ChevronRight
                                    })
                                    .with_size(tk.px(10.))
                                    .text_color(if selected {
                                        on_accent
                                    } else {
                                        tk.c(|t| t.text_tertiary)
                                    }),
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.results.toggle_expanded(&path);
                                    this.rebuild(cx);
                                })),
                        )
                    })
                    .child(Icon::new(IconName::File).with_size(tk.px(14.)).text_color(
                        if selected {
                            on_accent
                        } else {
                            tk.c(|t| t.accent)
                        },
                    ))
                    .child(
                        div()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(tk.text_px(13.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(if selected {
                                on_accent
                            } else {
                                tk.c(|t| t.accent)
                            })
                            .child(file.relative_path.clone()),
                    )
                    .child(
                        // `.match-count`: an 18px pill.
                        div()
                            .flex_none()
                            .px(tk.px(6.))
                            .rounded(tk.px(8.))
                            .line_height(tk.px(18.))
                            .text_size(tk.text_px(11.))
                            .map(|d| {
                                if selected {
                                    d.bg(white().opacity(0.2)).text_color(on_accent)
                                } else {
                                    d.bg(tk.c(|t| t.hover.over(t.background)))
                                        .text_color(tk.c(|t| t.text_tertiary))
                                }
                            })
                            .child(total.to_string()),
                    )
            };
        match row {
            Row::File { total_in_file, .. } => {
                item.child(header(false, total_in_file)).into_any_element()
            }
            Row::ShowMore { hidden, .. } => item
                .pl(tk.px(48.))
                .child(
                    div()
                        .text_size(tk.text_px(12.))
                        .italic()
                        .text_color(if selected {
                            on_accent
                        } else {
                            tk.c(|t| t.accent)
                        })
                        .when(selected, |d| d.underline())
                        .child(format!("{hidden} more matches...")),
                )
                .into_any_element(),
            Row::Match {
                index,
                first_in_file,
                total_in_file,
                ..
            } => {
                let m = &file.matches[index];
                let (before, mark, after) =
                    shaping::display_parts(&m.line_content, m.match_start, m.match_end);
                let text = format!("{before}{mark}{after}");
                let range = before.len()..before.len() + mark.len();
                let mark_bg = if selected {
                    white().opacity(0.3)
                } else {
                    hsla(crate::domain::theme::Rgba(255, 200, 0, 102))
                };
                let line = StyledText::new(text).with_highlights(vec![(
                    range,
                    HighlightStyle {
                        background_color: Some(mark_bg),
                        ..Default::default()
                    },
                )]);
                item.when(first_in_file, |d| {
                    d.pt(tk.px(6.))
                        .pb(tk.px(4.))
                        .child(header(true, total_in_file).mb(tk.px(4.)))
                })
                .child(
                    // `.match-row`: monospace 12px, the number right-aligned
                    // in 40px.
                    div()
                        .flex()
                        .items_center()
                        .gap(tk.px(12.))
                        .min_h(tk.px(20.))
                        .font_family(mono)
                        .text_size(tk.text_px(12.))
                        .line_height(tk.px(20.))
                        .child(
                            div()
                                .flex_none()
                                .min_w(tk.px(40.))
                                .text_right()
                                .text_color(if selected {
                                    on_accent.opacity(0.7)
                                } else {
                                    tk.c(|t| t.text_tertiary)
                                })
                                .child(m.line_number.to_string()),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .text_color(if selected {
                                    on_accent
                                } else {
                                    tk.c(|t| t.text_secondary)
                                })
                                .child(line),
                        ),
                )
                .into_any_element()
            }
        }
    }
}

/// A row's fixed height (`getItemHeight`).
fn row_height(row: &Row) -> f32 {
    match row {
        Row::Match {
            first_in_file: true,
            ..
        } => HEADER_ROW_HEIGHT,
        Row::File { .. } => FILE_ROW_HEIGHT,
        _ => ROW_HEIGHT,
    }
}

/// `.results-container`'s height: its content (the virtual list's rows and
/// 4px vertical padding, the search status while one runs) between 200 and
/// 500px, as the WebView's content-sized `VirtualList` gives it.
fn results_height(rows: &[Row], status: bool) -> f32 {
    let list = if rows.is_empty() {
        0.0
    } else {
        rows.iter().map(row_height).sum::<f32>() + LIST_PAD_Y * 2.0
    };
    let status = if status { STATUS_HEIGHT } else { 0.0 };
    (list + status).clamp(200.0, 500.0)
}

/// `.option-btn`: monospace 12px on the subtle fill, the accent when active;
/// `--radius-sm`, and a `<button>`'s CSS `normal` line (`PX2-N14`).
fn option_button(
    id: &'static str,
    label: AnyElement,
    active: bool,
    mono: SharedString,
    tk: &Tokens,
) -> Stateful<Div> {
    let hover = tk.c(|t| t.pressed.over(t.background));
    div()
        .id(id)
        .flex()
        .items_center()
        .px(tk.px(8.))
        .py(tk.px(4.))
        .rounded(tk.px(crate::ui::modal::RADIUS_SM))
        .border_1()
        .line_height(tk.px(12. * NORMAL_LINE))
        .font_family(mono)
        .text_size(tk.text_px(12.))
        .letter_spacing(crate::ui::theme::FORM_CONTROL_TRACKING)
        .cursor_pointer()
        .map(|d| {
            if active {
                d.bg(tk.c(|t| t.accent))
                    .border_color(tk.c(|t| t.accent))
                    .text_color(tk.c(|t| t.text_on_accent))
            } else {
                d.bg(tk.c(|t| t.hover.over(t.background)))
                    .border_color(tk.c(|t| t.control_stroke.over(t.background)))
                    .text_color(tk.c(|t| t.text_secondary))
                    .hover(move |s| s.bg(hover))
            }
        })
        .child(label)
}

impl Render for ContentSearchView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tk = Tokens::get(cx);
        prompt_placeholder(&self.input, Prompt::ContentSearch, &tk, cx);
        prompt_placeholder(&self.filter, Prompt::ContentFilter, &tk, cx);
        let mono = crate::ui::theme::css_monospace(cx);
        let has_query = !self.query(cx).trim().is_empty();
        let file_count = self.results.files.len();
        // `Modal` `align="top"` with `topOffset="10vh"` and the card's
        // `max-width: 90vw; max-height: 80vh`, viewport units that the
        // WebView's zoom scales too (`domain::dialog::webkit_vh`,
        // `PX2-N14`: y140 of 1000 at 140%, not y100).
        let viewport = window.viewport_size();
        let vh = |share: f32| {
            px(crate::domain::dialog::webkit_vh(
                f32::from(viewport.height),
                share,
                0.,
                tk.scale,
                false,
            ))
        };
        let top = vh(10.);
        let max_w = px(crate::domain::dialog::webkit_vh(
            f32::from(viewport.width),
            90.,
            0.,
            tk.scale,
            false,
        ));
        let divider = tk.c(|t| t.divider.over(t.background));
        let card2 = tk.c(|t| t.card_secondary.over(t.background));
        let empty_text = if !self.rows.is_empty() || self.loading {
            None
        } else if let Some(error) = &self.error {
            Some(error.clone())
        } else if has_query && file_count == 0 && !self.query_dirty {
            Some("No matches found".to_string())
        } else if !has_query {
            Some("Start typing to search in files".to_string())
        } else {
            None
        };
        let hint = |keys: &[&str], label: &'static str| {
            div()
                .flex()
                .items_center()
                .gap(tk.px(4.))
                .text_size(tk.text_px(12.))
                .text_color(tk.c(|t| t.text_tertiary))
                .children(keys.iter().map(|k| kbd(k, false, &tk)))
                .child(label)
        };
        let row_tk = tk;
        div()
            .id("content-search-backdrop")
            .test_support()
            .size_full()
            .flex()
            .justify_center()
            .items_start()
            .pt(top)
            .bg(black().opacity(0.4))
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.dismiss(cx)),
            )
            .child(
                // `.content-search-dialog`: 700px, the solid background, a
                // surface stroke, the large radius, `0 25px 50px -12px`.
                div()
                    .id("content-search")
                    .test_support()
                    .w(tk.px(700.))
                    .max_w(max_w)
                    .max_h(vh(80.))
                    .flex()
                    .flex_col()
                    .map(|d| crate::ui::modal::paint(d, crate::ui::modal::Card::Settings, &tk))
                    .overflow_hidden()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .capture_key_down(cx.listener(Self::key))
                    .child(
                        div()
                            .border_b_1()
                            .border_color(divider)
                            .child(
                                // `.search-container`
                                div()
                                    .id("content-search-header")
                                    .test_support()
                                    .flex()
                                    .items_center()
                                    .gap(tk.px(12.))
                                    .p(tk.px(16.))
                                    .child(
                                        Icon::new(IconName::Search)
                                            .with_size(tk.px(16.))
                                            .text_color(tk.c(|t| t.text_tertiary)),
                                    )
                                    // `.search-input`: 16px on a CSS
                                    // `normal` line (19.4px), not the kit's
                                    // 32px box, which made the header 4px
                                    // taller at 140% (`PX2-N14`).
                                    .child(
                                        div().flex_1().min_w_0().child(Styled::h(
                                            Input::new(&self.input)
                                                .appearance(false)
                                                .cleanable(false)
                                                .px(px(0.))
                                                .py(px(0.))
                                                .text_size(tk.text_px(16.)),
                                            tk.px(16. * NORMAL_LINE),
                                        )),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_none()
                                            .gap(tk.px(4.))
                                            .child(
                                                option_button(
                                                    "content-search-case",
                                                    "Aa".into_any_element(),
                                                    self.options.case_sensitive,
                                                    mono.clone(),
                                                    &tk,
                                                )
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.toggle_case(cx)
                                                }))
                                                .test_support(),
                                            )
                                            .child(
                                                option_button(
                                                    "content-search-regex",
                                                    ".*".into_any_element(),
                                                    self.options.regex,
                                                    mono.clone(),
                                                    &tk,
                                                )
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.toggle_regex(cx)
                                                }))
                                                .test_support(),
                                            )
                                            .child(
                                                option_button(
                                                    "content-search-files-only",
                                                    Icon::new(IconName::File)
                                                        .with_size(tk.px(12.))
                                                        .into_any_element(),
                                                    self.files_only,
                                                    mono.clone(),
                                                    &tk,
                                                )
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.toggle_files_only(cx)
                                                }))
                                                .test_support(),
                                            )
                                            .child({
                                                // `.search-btn`: `--radius-sm`, and
                                                // a `<button>`'s `normal` line: the
                                                // header's tallest item (27.7px).
                                                let enabled = has_query && !self.loading;
                                                div()
                                                    .id("content-search-go")
                                                    .test_support()
                                                    .px(tk.px(12.))
                                                    .py(tk.px(6.))
                                                    .line_height(tk.px(13. * NORMAL_LINE))
                                                    .rounded(tk.px(crate::ui::modal::RADIUS_SM))
                                                    .bg(tk.c(|t| t.accent))
                                                    .text_color(tk.c(|t| t.text_on_accent))
                                                    .text_size(tk.text_px(13.))
                                                    .letter_spacing(
                                                        crate::ui::theme::FORM_CONTROL_TRACKING,
                                                    )
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .when(enabled, |d| d.cursor_pointer())
                                                    .unavailable(!enabled, 0.5)
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        if enabled {
                                                            this.start_search(cx)
                                                        }
                                                    }))
                                                    .child("Search")
                                            }),
                                    ),
                            )
                            .when(file_count > 0, |d| {
                                // `.filter-container`
                                d.child(
                                    div()
                                        .id("content-search-filter")
                                        .test_support()
                                        .flex()
                                        .items_center()
                                        .gap(tk.px(8.))
                                        .px(tk.px(16.))
                                        .py(tk.px(8.))
                                        .bg(card2)
                                        .border_t_1()
                                        .border_color(divider)
                                        .child(
                                            Icon::new(IconName::ListFilter)
                                                .with_size(tk.px(14.))
                                                .text_color(tk.c(|t| t.text_tertiary)),
                                        )
                                        .child(
                                            div().flex_1().min_w_0().child(Styled::h(
                                                Input::new(&self.filter)
                                                    .appearance(false)
                                                    .cleanable(false)
                                                    .px(px(0.))
                                                    .py(px(0.))
                                                    .text_size(tk.text_px(13.)),
                                                tk.px(13. * NORMAL_LINE),
                                            )),
                                        ),
                                )
                            }),
                    )
                    .child(
                        // `.results-container`: 200..500px.
                        div()
                            .id("content-search-results")
                            .test_support()
                            .flex()
                            .flex_col()
                            // `flex: 1` in the 80vh dialog: a short window
                            // shrinks it, down to the 200px minimum.
                            .min_h(tk.px(200.))
                            .h(tk.px(results_height(&self.rows, self.loading)))
                            .overflow_hidden()
                            .when(self.loading, |d| {
                                let text = shaping::progress(
                                    self.results.files_searched,
                                    self.results.total_matches,
                                );
                                d.child(
                                    div()
                                        .id("content-search-status")
                                        .test_support()
                                        .flex()
                                        .flex_none()
                                        .items_center()
                                        .gap(tk.px(12.))
                                        .px(tk.px(16.))
                                        .py(tk.px(12.))
                                        .bg(card2)
                                        .border_b_1()
                                        .border_color(divider)
                                        .text_size(tk.text_px(13.))
                                        .text_color(tk.c(|t| t.text_secondary))
                                        .child(crate::ui::spinner::spinner(
                                            "search-spinner",
                                            crate::ui::spinner::Size::Search,
                                            &tk,
                                        ))
                                        .child(text.clone().test_text(text)),
                                )
                            })
                            .when(!self.rows.is_empty(), |d| {
                                d.child(
                                    div()
                                        .relative()
                                        .flex_1()
                                        .min_h_0()
                                        .w_full()
                                        .flex()
                                        .flex_col()
                                        .child(
                                            list(
                                                self.list.clone(),
                                                cx.processor(move |this, ix: usize, _, cx| {
                                                    this.render_row(ix, &row_tk, cx)
                                                }),
                                            )
                                            .flex_1()
                                            .w_full()
                                            .py(tk.px(LIST_PAD_Y)),
                                        )
                                        .child(crate::ui::scrollbar::vertical(
                                            "content-search-vbar",
                                            &self.list,
                                            &tk,
                                        )),
                                )
                            })
                            .children(empty_text.map(|text| {
                                div()
                                    .id("content-search-empty")
                                    .test_support()
                                    .w_full()
                                    .p(tk.px(32.))
                                    .flex()
                                    .justify_center()
                                    .text_size(tk.text_px(14.))
                                    .text_color(if has_query {
                                        tk.c(|t| t.text_secondary)
                                    } else {
                                        tk.c(|t| t.text_tertiary)
                                    })
                                    .child(text.clone().test_text(text))
                            })),
                    )
                    .child(
                        // `.footer`: stats left, key hints right.
                        div()
                            .flex()
                            .justify_between()
                            .items_center()
                            .px(tk.px(16.))
                            .py(tk.px(10.))
                            .bg(card2)
                            // GPUI does not clip to the card's corners.
                            .rounded_b(tk.px(crate::ui::modal::RADIUS_LG - 1.))
                            .border_t_1()
                            .border_color(divider)
                            .child(
                                div()
                                    .text_size(tk.text_px(12.))
                                    .text_color(tk.c(|t| t.text_secondary))
                                    .children(self.stats().map(|s| s.clone().test_text(s))),
                            )
                            .child(
                                div()
                                    .flex()
                                    .gap(tk.px(16.))
                                    .child(hint(&["\u{2191}", "\u{2193}"], "Navigate"))
                                    .child(hint(&["Enter"], "Open"))
                                    .child(hint(&["Esc"], "Close")),
                            ),
                    ),
            )
    }
}
