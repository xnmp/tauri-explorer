//! Open with… (`domain/open-with.ts`, `state/open-with.svelte.ts`, #822):
//! choosing an installed application for one regular file without changing
//! its default. Pure: `ui::open_with` asks the platform for the catalogue
//! and launches; this decides what the chooser shows and accepts.

/// One installed application offered for a file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Application {
    /// The installed desktop ID the platform launches by; never a command.
    pub id: String,
    pub name: String,
    /// What it says it is.
    pub description: Option<String>,
    /// Its icon, as a self-contained SVG.
    pub icon: Option<String>,
}

/// Why Open with… is disabled for this selection, or `None` when it is
/// offered (`openWithUnavailableReason`, #822, #2199). `selected` is
/// `(path, is_dir)`.
pub fn unavailable_reason(
    selected: &[(String, bool)],
    os: crate::domain::titlebar::WindowOs,
) -> Option<&'static str> {
    if os.is_mac() {
        return Some("Open with is not available on macOS yet");
    }
    match selected {
        [(_, false)] => None,
        _ => Some("Select one regular file to choose an application"),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// "Finding installed applications…"
    Loading,
    Ready,
    /// "Opening file…": the chooser keeps input until the launch settles.
    Launching,
}

/// Where the keyboard is: an application row, or Cancel (`data-autofocus`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    Application(usize),
    Cancel,
}

/// One chooser session for one file (`createOpenWithStore`). Its owner is
/// the dialog: closing it drops the session, so a catalogue or launch that
/// settles afterwards has nothing to reopen (L:822).
#[derive(Debug, Clone)]
pub struct Chooser {
    path: String,
    phase: Phase,
    applications: Vec<Application>,
    error: Option<String>,
    focus: Focus,
}

impl Chooser {
    pub fn new(path: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            phase: Phase::Loading,
            applications: Vec::new(),
            error: None,
            focus: Focus::Cancel,
        }
    }

    pub fn path(&self) -> &str {
        &self.path
    }

    pub fn phase(&self) -> Phase {
        self.phase
    }

    pub fn applications(&self) -> &[Application] {
        &self.applications
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub fn focus(&self) -> Focus {
        self.focus
    }

    /// The catalogue arrived. Only a loading chooser takes it: a second
    /// answer never replaces the list the user is choosing from.
    pub fn loaded(&mut self, result: Result<Vec<Application>, String>) {
        if self.phase != Phase::Loading {
            return;
        }
        self.phase = Phase::Ready;
        match result {
            Ok(applications) => self.applications = applications,
            Err(error) => self.error = Some(error),
        }
    }

    /// Starts launching `id`, returning the (path, application id) to hand
    /// the platform. Refused unless the list is showing and offers `id`, so
    /// a second activation during a launch dispatches nothing.
    pub fn choose(&mut self, id: &str) -> Option<(String, String)> {
        if self.phase != Phase::Ready || !self.applications.iter().any(|a| a.id == id) {
            return None;
        }
        self.phase = Phase::Launching;
        self.error = None;
        Some((self.path.clone(), id.to_string()))
    }

    /// The launch settled. `true` closes the chooser; a failure keeps it
    /// open with the error.
    pub fn launched(&mut self, result: Result<(), String>) -> bool {
        if self.phase != Phase::Launching {
            return false;
        }
        self.phase = Phase::Ready;
        match result {
            Ok(()) => true,
            Err(error) => {
                self.error = Some(error);
                false
            }
        }
    }

    /// Escape, Cancel or the backdrop may close it: not while launching.
    pub fn can_close(&self) -> bool {
        self.phase != Phase::Launching
    }

    /// Tab / Down (`by` = 1) and Shift+Tab / Up (`by` = -1) cycle through
    /// the application rows and Cancel, wrapping, as the dialog's focus
    /// trap does.
    pub fn step(&mut self, by: isize) {
        let rows = if self.phase == Phase::Loading {
            0
        } else {
            self.applications.len()
        };
        let stops = rows as isize + 1;
        let at = match self.focus {
            Focus::Application(i) if i < rows => i as isize,
            _ => rows as isize,
        };
        let next = (at + by).rem_euclid(stops) as usize;
        self.focus = if next == rows {
            Focus::Cancel
        } else {
            Focus::Application(next)
        };
    }

    /// The application Enter would launch, if one has the keyboard.
    pub fn focused_application(&self) -> Option<&Application> {
        match self.focus {
            Focus::Application(i) => self.applications.get(i),
            Focus::Cancel => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apps() -> Vec<Application> {
        ["Alternate Editor", "Text Editor"]
            .iter()
            .enumerate()
            .map(|(i, name)| Application {
                id: format!("app-{i}.desktop"),
                name: name.to_string(),
                ..Default::default()
            })
            .collect()
    }

    /// `e2e/open-with.spec.ts` & `tests/domain/open-with.test.ts` (#2199):
    /// one regular file is offered on Linux and Windows; macOS disables it.
    #[test]
    fn only_one_regular_file_on_linux_and_windows_is_offered() {
        use crate::domain::titlebar::WindowOs;
        let file = vec![("/a/x.txt".to_string(), false)];
        assert_eq!(unavailable_reason(&file, WindowOs::Linux), None);
        assert_eq!(unavailable_reason(&file, WindowOs::Windows), None);
        let folder = vec![("/a/d".to_string(), true)];
        let two = vec![("/a/x".to_string(), false), ("/a/y".to_string(), false)];
        for os in [WindowOs::Linux, WindowOs::Windows] {
            for selection in [&folder, &two, &Vec::new()] {
                assert_eq!(
                    unavailable_reason(selection, os),
                    Some("Select one regular file to choose an application")
                );
            }
        }
        assert_eq!(
            unavailable_reason(&file, WindowOs::Mac),
            Some("Open with is not available on macOS yet")
        );
    }

    /// L:822: a catalogue that answers after the list is showing (a late
    /// or duplicate answer) never replaces it.
    #[test]
    fn a_late_catalogue_never_replaces_the_shown_list() {
        let mut chooser = Chooser::new("/a/x.txt");
        assert_eq!(chooser.phase(), Phase::Loading);
        chooser.loaded(Ok(apps()));
        chooser.loaded(Err("late".into()));
        assert_eq!(chooser.applications(), apps().as_slice());
        assert_eq!(chooser.error(), None);
    }

    /// "accepted launch retains input ownership through Escape and a second
    /// activation": one launch at a time, and no closing until it settles.
    #[test]
    fn a_launch_holds_the_chooser_until_it_settles() {
        let mut chooser = Chooser::new("/a/x.txt");
        assert_eq!(chooser.choose("app-0.desktop"), None, "not while loading");
        chooser.loaded(Ok(apps()));
        assert_eq!(
            chooser.choose("sh -c touch injected"),
            None,
            "only listed IDs"
        );
        assert_eq!(
            chooser.choose("app-0.desktop"),
            Some(("/a/x.txt".into(), "app-0.desktop".into()))
        );
        assert!(!chooser.can_close());
        assert_eq!(chooser.choose("app-1.desktop"), None, "a second activation");
        assert!(!chooser.launched(Err("Could not open file".into())));
        assert_eq!(chooser.error(), Some("Could not open file"));
        assert!(chooser.can_close());
        assert!(
            chooser.choose("app-1.desktop").is_some(),
            "retry after a failure"
        );
        assert_eq!(chooser.error(), None, "a new attempt clears the error");
        assert!(chooser.launched(Ok(())));
        assert!(!chooser.launched(Ok(())), "settles once");
    }

    /// Cancel has the keyboard first; Shift+Tab reaches the last
    /// application, and focus wraps.
    #[test]
    fn the_keyboard_cycles_applications_and_cancel() {
        let mut chooser = Chooser::new("/a/x.txt");
        chooser.step(-1);
        assert_eq!(chooser.focus(), Focus::Cancel, "nothing else while loading");
        chooser.loaded(Ok(apps()));
        assert_eq!(chooser.focus(), Focus::Cancel);
        chooser.step(-1);
        assert_eq!(chooser.focused_application().unwrap().name, "Text Editor");
        chooser.step(-1);
        chooser.step(-1);
        assert_eq!(chooser.focus(), Focus::Cancel);
        chooser.step(1);
        assert_eq!(chooser.focus(), Focus::Application(0));
    }
}
