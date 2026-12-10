//! The theme picker's list (`ThemePicker.svelte`, #251, #164): a filter by
//! name or id, arrows that wrap, Page Up/Down that move five rows and clamp,
//! a selection that previews live, Enter to commit and Escape to revert.

/// One row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    pub id: String,
    pub name: String,
    pub description: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThemeList {
    all: Vec<Choice>,
    query: String,
    selected: usize,
    /// The theme active when the picker opened (Escape restores it; its row
    /// is tagged "current").
    original: String,
}

/// Page Up/Down step.
const PAGE: usize = 5;

impl ThemeList {
    /// Opens on the active theme's row (relative arrowing).
    pub fn new(all: Vec<Choice>, active: &str) -> Self {
        let selected = all.iter().position(|c| c.id == active).unwrap_or(0);
        Self {
            all,
            query: String::new(),
            selected,
            original: active.to_string(),
        }
    }

    /// Themes whose name or id contains the query (case-insensitive).
    pub fn visible(&self) -> Vec<&Choice> {
        let q = self.query.trim().to_lowercase();
        self.all
            .iter()
            .filter(|c| {
                q.is_empty()
                    || c.name.to_lowercase().contains(&q)
                    || c.id.to_lowercase().contains(&q)
            })
            .collect()
    }

    /// Typing resets the selection to the first match.
    pub fn set_query(&mut self, query: &str) {
        if self.query != query {
            self.query = query.to_string();
            self.selected = 0;
        }
    }

    pub fn selected_index(&self) -> Option<usize> {
        (self.selected < self.visible().len()).then_some(self.selected)
    }

    /// The highlighted theme: what previews, and what Enter commits.
    pub fn selected(&self) -> Option<&Choice> {
        self.visible().get(self.selected).copied()
    }

    pub fn original(&self) -> &str {
        &self.original
    }

    /// Arrow keys: one row, wrapping at both ends.
    pub fn step(&mut self, down: bool) {
        let n = self.visible().len();
        if n == 0 {
            return;
        }
        self.selected = if down {
            (self.selected + 1) % n
        } else {
            (self.selected + n - 1) % n
        };
    }

    /// Page Up/Down: five rows, clamped to the ends.
    pub fn page(&mut self, down: bool) {
        let n = self.visible().len();
        if n == 0 {
            return;
        }
        self.selected = if down {
            (self.selected + PAGE).min(n - 1)
        } else {
            self.selected.saturating_sub(PAGE)
        };
    }

    /// A row under the pointer.
    pub fn hover(&mut self, index: usize) {
        if index < self.visible().len() {
            self.selected = index;
        }
    }
}

/// A `.theme-item`'s height in design px (`ThemePicker.svelte:285-315`):
/// 10px padding round the name's 21px line (14px at the page's 1.5),
/// `.theme-info`'s 2px gap and the description's `lines` 18px lines (12px
/// at 1.5). The description's span is there even when empty, so the gap
/// stays: a theme without one is 43px, one line 61, two 79.
pub fn row_height(description_lines: usize) -> f32 {
    10. + 14. * 1.5 + 2. + 12. * 1.5 * description_lines as f32 + 10.
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_row_grows_with_its_descriptions_lines() {
        assert_eq!(super::row_height(0), 43.);
        assert_eq!(super::row_height(1), 61.);
        assert_eq!(super::row_height(2), 79.);
    }

    use super::*;

    fn list(n: usize) -> ThemeList {
        let all = (0..n)
            .map(|i| Choice {
                id: format!("t{i}"),
                name: if i == 3 {
                    "Solarized Light".into()
                } else {
                    format!("Theme {i}")
                },
                description: String::new(),
            })
            .collect();
        ThemeList::new(all, "t2")
    }

    fn sel(l: &ThemeList) -> Option<usize> {
        l.selected_index()
    }

    #[test]
    fn opens_on_the_active_theme_and_arrows_wrap() {
        let mut l = list(4);
        assert_eq!(sel(&l), Some(2));
        l.step(true);
        l.step(true);
        assert_eq!(sel(&l), Some(0), "wrapped");
        l.step(false);
        assert_eq!(sel(&l), Some(3));
        assert_eq!(
            ThemeList::new(list(2).all, "gone").selected_index(),
            Some(0)
        );
    }

    #[test]
    fn page_keys_move_five_and_clamp() {
        let mut l = list(12);
        l.page(false);
        assert_eq!(sel(&l), Some(0));
        l.page(true);
        assert_eq!(sel(&l), Some(5));
        l.page(true);
        assert_eq!(sel(&l), Some(10));
        l.page(true);
        assert_eq!(sel(&l), Some(11), "clamped");
        l.page(false);
        assert_eq!(sel(&l), Some(6));
    }

    #[test]
    fn filtering_matches_name_or_id_and_an_empty_result_stays_usable() {
        let mut l = list(12);
        l.set_query("LIGHT");
        assert_eq!(l.visible().len(), 1);
        assert_eq!(l.selected().unwrap().id, "t3");
        l.set_query("t1");
        assert_eq!(
            l.visible()
                .iter()
                .map(|c| c.id.as_str())
                .collect::<Vec<_>>(),
            ["t1", "t10", "t11"]
        );
        l.page(true);
        assert_eq!(sel(&l), Some(2));
        l.set_query("nothing-matches");
        l.page(true);
        l.step(true);
        assert_eq!(l.selected(), None);
        l.set_query("");
        l.page(true);
        assert_eq!(sel(&l), Some(5));
        assert_eq!(l.original(), "t2");
    }
}
