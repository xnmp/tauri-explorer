//! The native contribution registry (ADR 0033): what plugins add to the
//! shell, as data. Palette commands, file-menu actions, Details columns and
//! Preview-info sections, each owned by one plugin. Surfaces read the registry whenever they draw,
//! so a registration made while the palette or a menu is open shows at once
//! (#1270). Disposing a plugin removes everything it registered, and a
//! failure is reported against the plugin that caused it (#782, #890).
//!
//! Generic over the handler `H` a registration runs, so it holds no GPUI
//! types; `ui::plugins` stores closures here.

/// A plugin that owns contributions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Owner {
    /// Stable id, e.g. `ai-rename`.
    pub id: String,
    /// Shown in failure toasts and the Plugins dialog.
    pub name: String,
    /// The plugin's place in the plugin list. Menus and settings sort by it,
    /// so registration completion order never reorders them (#782).
    pub position: u32,
}

/// Which part of the file menu an action belongs to. AI actions share the
/// `AI ›` submenu (R:comp-18, #625); the rest list in the plugin section.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MenuGroup {
    Ai,
    Plugin,
}

/// Which selections a file-menu action applies to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Applies {
    /// Exactly one regular file.
    OneFile,
    /// One or more entries, files or folders.
    AnySelection,
    /// One or more regular files and no folders.
    FilesOnly,
    /// Exactly one raster image (`isImageFile`), not a virtual entry.
    OneImage,
    /// Exactly one image SeedVR2 accepts: JPG, PNG or WebP.
    OneUpscalableImage,
}

/// The file name of a selected wire path, unless it is a virtual entry
/// (`trash://…`, a plugin view): those are not real files (#152).
fn real_name(path: &str) -> Option<&str> {
    (!path.contains("://")).then(|| path.rsplit(['/', '\\']).next().unwrap_or(path))
}

impl Applies {
    /// Whether a selection of `(path, is_dir)` entries qualifies.
    pub fn matches(self, selection: &[(String, bool)]) -> bool {
        match self {
            Applies::OneFile => matches!(selection, [(_, false)]),
            Applies::AnySelection => !selection.is_empty(),
            Applies::FilesOnly => {
                !selection.is_empty() && selection.iter().all(|(_, is_dir)| !is_dir)
            }
            Applies::OneImage => match selection {
                [(path, false)] => {
                    real_name(path).is_some_and(crate::domain::file_types::is_image_name)
                }
                _ => false,
            },
            Applies::OneUpscalableImage => match selection {
                [(path, false)] => real_name(path).is_some_and(|name| {
                    matches!(
                        crate::domain::file_types::extension(name).as_str(),
                        "jpg" | "jpeg" | "png" | "webp"
                    )
                }),
                _ => false,
            },
        }
    }
}

/// Which Preview subjects a Preview-info section describes: the data form of
/// SDK 2's `PreviewInfoContribution.when` (`plugins/preview-registry.svelte.ts`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreviewFor {
    Files,
    Folders,
    Anything,
}

impl PreviewFor {
    pub fn matches(self, is_dir: bool) -> bool {
        match self {
            PreviewFor::Files => !is_dir,
            PreviewFor::Folders => is_dir,
            PreviewFor::Anything => true,
        }
    }
}

/// A plugin's Preview-info section as data (SDK 2 `registerPreviewInfo`):
/// a heading, wrapping paragraphs and labelled rows, which the host draws
/// below its own info rows at its own inset. The WebView hands the plugin a
/// Svelte component instead; this is the shape its sections draw (the demo's
/// mirrors a provenance section). `{name}` in a paragraph or a row value
/// stands for the subject's name.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct InfoSection {
    pub heading: String,
    pub paragraphs: Vec<String>,
    pub rows: Vec<(String, String)>,
}

impl InfoSection {
    /// The section for a subject named `name`. The name is inserted as
    /// text: a `{name}` inside it is not expanded again.
    pub fn for_subject(&self, name: &str) -> InfoSection {
        let fill = |text: &String| text.replace("{name}", name);
        InfoSection {
            heading: self.heading.clone(),
            paragraphs: self.paragraphs.iter().map(fill).collect(),
            rows: self
                .rows
                .iter()
                .map(|(label, value)| (label.clone(), fill(value)))
                .collect(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    /// A palette command, listed under `category`.
    Command {
        category: String,
        keywords: Vec<String>,
    },
    /// A file-menu action.
    MenuAction { group: MenuGroup, applies: Applies },
    /// A Details column (`registerDetailColumns`): its key is the column's
    /// id (settings and width key), its label the header.
    Column { width: f32 },
    /// An action in the Details header's column menu
    /// (`registerDetailColumnMenuItem`, #1884), after the column toggles.
    /// With `needs_column` it is disabled until its plugin has a column.
    ColumnMenuItem { needs_column: bool },
    /// A Preview-info section (`registerPreviewInfo`). It runs nothing: the
    /// host never calls its handler.
    PreviewInfo {
        applies: PreviewFor,
        section: InfoSection,
    },
}

/// One registration.
#[derive(Debug, Clone)]
pub struct Contribution<H> {
    /// Unique across the registry, e.g. `ai-rename.suggest`.
    pub key: String,
    pub owner: String,
    pub label: String,
    pub kind: Kind,
    pub handler: H,
}

/// Why a registration was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refused {
    /// No such owner is registered (it was disposed, or never was).
    UnknownOwner,
    /// Another registration already uses this key.
    DuplicateKey,
    /// Empty key or label.
    Invalid,
}

#[derive(Debug, Clone)]
pub struct Registry<H> {
    owners: Vec<Owner>,
    items: Vec<Contribution<H>>,
    revision: u64,
}

impl<H> Default for Registry<H> {
    fn default() -> Self {
        Self {
            owners: Vec::new(),
            items: Vec::new(),
            revision: 0,
        }
    }
}

impl<H: Clone> Registry<H> {
    /// Bumped by every change; views that cache a projection compare it.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Adds `owner`, or updates its name and position.
    pub fn add_owner(&mut self, owner: Owner) {
        match self.owners.iter_mut().find(|o| o.id == owner.id) {
            Some(existing) => *existing = owner,
            None => self.owners.push(owner),
        }
        self.revision += 1;
    }

    pub fn owner(&self, id: &str) -> Option<&Owner> {
        self.owners.iter().find(|o| o.id == id)
    }

    pub fn owners(&self) -> &[Owner] {
        &self.owners
    }

    pub fn register(&mut self, item: Contribution<H>) -> Result<(), Refused> {
        if item.key.trim().is_empty() || item.label.trim().is_empty() {
            return Err(Refused::Invalid);
        }
        if self.owner(&item.owner).is_none() {
            return Err(Refused::UnknownOwner);
        }
        if self.items.iter().any(|i| i.key == item.key) {
            return Err(Refused::DuplicateKey);
        }
        self.items.push(item);
        self.revision += 1;
        Ok(())
    }

    /// Removes one registration; whether it existed.
    pub fn unregister(&mut self, key: &str) -> bool {
        let before = self.items.len();
        self.items.retain(|i| i.key != key);
        let removed = self.items.len() != before;
        if removed {
            self.revision += 1;
        }
        removed
    }

    /// Removes `owner` and everything it registered.
    pub fn dispose(&mut self, owner: &str) {
        let before = (self.owners.len(), self.items.len());
        self.owners.retain(|o| o.id != owner);
        self.items.retain(|i| i.owner != owner);
        if before != (self.owners.len(), self.items.len()) {
            self.revision += 1;
        }
    }

    pub fn get(&self, key: &str) -> Option<&Contribution<H>> {
        self.items.iter().find(|i| i.key == key)
    }

    fn position(&self, owner: &str) -> u32 {
        self.owner(owner).map_or(u32::MAX, |o| o.position)
    }

    /// Registrations of one kind, by their owner's list position and, within
    /// one owner, in registration order.
    fn sorted(&self, keep: impl Fn(&Kind) -> bool) -> Vec<&Contribution<H>> {
        let mut out: Vec<(u32, usize, &Contribution<H>)> = self
            .items
            .iter()
            .enumerate()
            .filter(|(_, i)| keep(&i.kind))
            .map(|(n, i)| (self.position(&i.owner), n, i))
            .collect();
        out.sort_by_key(|(position, n, _)| (*position, *n));
        out.into_iter().map(|(_, _, i)| i).collect()
    }

    pub fn commands(&self) -> Vec<&Contribution<H>> {
        self.sorted(|k| matches!(k, Kind::Command { .. }))
    }

    /// The file-menu actions of `group` that apply to `selection`.
    pub fn menu_actions(
        &self,
        group: MenuGroup,
        selection: &[(String, bool)],
    ) -> Vec<&Contribution<H>> {
        self.sorted(|k| {
            matches!(k, Kind::MenuAction { group: g, applies } if *g == group && applies.matches(selection))
        })
    }

    pub fn columns(&self) -> Vec<&Contribution<H>> {
        self.sorted(|k| matches!(k, Kind::Column { .. }))
    }

    /// The column menu's plugin actions, each with whether it is enabled.
    pub fn column_menu_items(&self) -> Vec<(&Contribution<H>, bool)> {
        self.sorted(|k| matches!(k, Kind::ColumnMenuItem { .. }))
            .into_iter()
            .map(|c| {
                let enabled = match c.kind {
                    Kind::ColumnMenuItem { needs_column: true } => self
                        .items
                        .iter()
                        .any(|i| i.owner == c.owner && matches!(i.kind, Kind::Column { .. })),
                    _ => true,
                };
                (c, enabled)
            })
            .collect()
    }

    /// The Preview-info sections for a subject (`itemsFor`), by plugin
    /// position, each filled in for the subject's `name`.
    pub fn preview_sections(&self, name: &str, is_dir: bool) -> Vec<(String, InfoSection)> {
        self.sorted(|k| matches!(k, Kind::PreviewInfo { applies, .. } if applies.matches(is_dir)))
            .into_iter()
            .filter_map(|c| match &c.kind {
                Kind::PreviewInfo { section, .. } => {
                    Some((c.key.clone(), section.for_subject(name)))
                }
                _ => None,
            })
            .collect()
    }
}

/// The toast a failed handler raises (`<Plugin name>: <message>`,
/// `e2e/plugin-failure-isolation.spec.ts`): it names the plugin, so a
/// failure is never attributed to the shell or to another plugin (#782,
/// #890).
pub fn failure_message(plugin_name: &str, error: &str) -> String {
    let error = error.trim();
    if error.is_empty() {
        format!("{plugin_name}: failed")
    } else {
        format!("{plugin_name}: {error}")
    }
}

/// A plugin manifest's string field, read from its TypeScript source
/// (`src/lib/plugins/<id>/index.ts`) so the shell shows the plugin's own
/// words (`PX3-N1`): the first `key:` at or after the first `anchor` (the
/// whole source when `anchor` is empty), whose value is one double-quoted
/// literal, on the same line or the next. `None` when there is no such
/// field, the value is not a plain literal (a template, a concatenation,
/// an escape), or the literal is unterminated.
pub fn manifest_field<'a>(source: &'a str, anchor: &str, key: &str) -> Option<&'a str> {
    let from = if anchor.is_empty() {
        0
    } else {
        source.find(anchor)?
    };
    let rest = &source[from..];
    let needle = format!("{key}:");
    let mut search = 0;
    let start = loop {
        let at = search + rest[search..].find(&needle)?;
        // A field name, not the tail of a longer one (`subdescription:`).
        let whole = rest[..at]
            .chars()
            .next_back()
            .is_none_or(|c| !(c.is_alphanumeric() || c == '_'));
        if whole {
            break at + needle.len();
        }
        search = at + needle.len();
    };
    let value = rest[start..].trim_start();
    let body = value.strip_prefix('"')?;
    let end = body.find(['"', '\\', '\n'])?;
    if body.as_bytes()[end] != b'"' {
        return None;
    }
    // The literal is the whole value: a `+` after it would add more text.
    let after = body[end + 1..].trim_start_matches([' ', '\t']);
    (after.is_empty() || after.starts_with([',', '\n', '\r', '}', ';'])).then(|| &body[..end])
}

#[cfg(test)]
mod tests {
    /// `PX3-N1`: the field's own literal, on its line or the next; the
    /// anchor picks a later field of the same name; anything that is not
    /// one plain literal is refused rather than shown half-read.
    #[test]
    fn a_manifest_field_is_its_literal_or_nothing() {
        let src = "export default definePlugin({\n  id: \"demo\",\n  name: \"Demo\",\n  description: \"Shows \u{2014} a demo:// folder.\",\n  settings: [{\n    label: \"Count\",\n    description:\n      \"How many.\",\n  }],\n});\n";
        assert_eq!(
            manifest_field(src, "", "description"),
            Some("Shows \u{2014} a demo:// folder.")
        );
        assert_eq!(manifest_field(src, "", "name"), Some("Demo"));
        assert_eq!(
            manifest_field(src, "label: \"Count\"", "description"),
            Some("How many.")
        );
        assert_eq!(manifest_field(src, "", "missing"), None);
        assert_eq!(manifest_field(src, "no such anchor", "name"), None);
        assert_eq!(manifest_field("", "", "name"), None);
        assert_eq!(
            manifest_field("subname: \"x\"\nname: \"y\"", "", "name"),
            Some("y")
        );
        assert_eq!(manifest_field("name: `tpl`", "", "name"), None);
        assert_eq!(manifest_field("name: \"a\\\"b\"", "", "name"), None);
        assert_eq!(manifest_field("name: \"open", "", "name"), None);
        assert_eq!(manifest_field("name: \"two\nlines\"", "", "name"), None);
        assert_eq!(manifest_field("name: \"a\" + \"b\"", "", "name"), None);
    }

    use super::*;

    fn owner(id: &str, position: u32) -> Owner {
        Owner {
            id: id.into(),
            name: id.to_uppercase(),
            position,
        }
    }

    fn command(key: &str, owner: &str) -> Contribution<u8> {
        Contribution {
            key: key.into(),
            owner: owner.into(),
            label: key.into(),
            kind: Kind::Command {
                category: "AI".into(),
                keywords: vec![],
            },
            handler: 0,
        }
    }

    fn action(key: &str, owner: &str, applies: Applies) -> Contribution<u8> {
        Contribution {
            kind: Kind::MenuAction {
                group: MenuGroup::Ai,
                applies,
            },
            ..command(key, owner)
        }
    }

    #[test]
    fn contributions_list_by_plugin_position_not_by_completion_order() {
        let mut r = Registry::default();
        r.add_owner(owner("late", 2));
        r.add_owner(owner("early", 1));
        r.register(command("late.a", "late")).unwrap();
        r.register(command("early.b", "early")).unwrap();
        r.register(command("early.a", "early")).unwrap();
        let keys: Vec<&str> = r.commands().iter().map(|c| c.key.as_str()).collect();
        assert_eq!(keys, ["early.b", "early.a", "late.a"]);
    }

    #[test]
    fn disposing_a_plugin_removes_only_its_contributions() {
        let mut r = Registry::default();
        r.add_owner(owner("a", 0));
        r.add_owner(owner("b", 1));
        r.register(command("a.x", "a")).unwrap();
        r.register(command("b.x", "b")).unwrap();
        let before = r.revision();
        r.dispose("a");
        assert!(r.revision() > before);
        assert_eq!(r.commands().len(), 1);
        assert_eq!(r.commands()[0].key, "b.x");
        assert_eq!(
            r.register(command("a.y", "a")),
            Err(Refused::UnknownOwner),
            "a disposed plugin cannot register again until re-added"
        );
    }

    #[test]
    fn a_duplicate_or_empty_registration_is_refused_and_changes_nothing() {
        let mut r = Registry::default();
        r.add_owner(owner("a", 0));
        r.register(command("a.x", "a")).unwrap();
        let revision = r.revision();
        assert_eq!(r.register(command("a.x", "a")), Err(Refused::DuplicateKey));
        assert_eq!(r.register(command(" ", "a")), Err(Refused::Invalid));
        assert_eq!(r.revision(), revision);
    }

    #[test]
    fn every_registration_moves_the_revision_so_open_surfaces_requery() {
        let mut r = Registry::default();
        r.add_owner(owner("a", 0));
        let open = r.revision();
        r.register(command("a.late", "a")).unwrap();
        assert_ne!(r.revision(), open);
        assert!(r.unregister("a.late"));
        assert!(!r.unregister("a.late"));
    }

    #[test]
    fn menu_actions_follow_their_selection_rule() {
        let mut r = Registry::default();
        r.add_owner(owner("a", 0));
        r.register(action("one", "a", Applies::OneFile)).unwrap();
        r.register(action("files", "a", Applies::FilesOnly))
            .unwrap();
        r.register(action("any", "a", Applies::AnySelection))
            .unwrap();
        let keys = |sel: &[(String, bool)]| -> Vec<String> {
            r.menu_actions(MenuGroup::Ai, sel)
                .iter()
                .map(|c| c.key.clone())
                .collect()
        };
        let file = ("/a.txt".to_string(), false);
        let dir = ("/d".to_string(), true);
        assert_eq!(keys(std::slice::from_ref(&file)), ["one", "files", "any"]);
        assert_eq!(keys(&[file.clone(), file.clone()]), ["files", "any"]);
        assert_eq!(keys(std::slice::from_ref(&dir)), ["any"]);
        assert_eq!(keys(&[file, dir]), ["any"]);
        assert!(keys(&[]).is_empty());
        assert!(r
            .menu_actions(MenuGroup::Plugin, &[("/a".into(), false)])
            .is_empty());
    }

    fn section(key: &str, owner: &str, applies: PreviewFor, text: &str) -> Contribution<u8> {
        Contribution {
            kind: Kind::PreviewInfo {
                applies,
                section: InfoSection {
                    heading: "H".into(),
                    paragraphs: vec![text.into()],
                    rows: vec![("Of".into(), "{name}!".into())],
                },
            },
            ..command(key, owner)
        }
    }

    #[test]
    fn preview_sections_follow_their_subject_rule_and_plugin_order() {
        let mut r = Registry::default();
        r.add_owner(owner("late", 2));
        r.add_owner(owner("early", 1));
        r.register(section("late.files", "late", PreviewFor::Files, "f"))
            .unwrap();
        r.register(section("early.any", "early", PreviewFor::Anything, "a"))
            .unwrap();
        r.register(section("early.dirs", "early", PreviewFor::Folders, "d"))
            .unwrap();
        r.register(command("early.cmd", "early")).unwrap();
        let keys = |r: &Registry<u8>, is_dir| -> Vec<String> {
            r.preview_sections("x", is_dir)
                .into_iter()
                .map(|(k, _)| k)
                .collect()
        };
        assert_eq!(keys(&r, false), ["early.any", "late.files"]);
        assert_eq!(keys(&r, true), ["early.any", "early.dirs"]);
        assert!(r.commands().iter().all(|c| c.key == "early.cmd"));
        r.dispose("early");
        assert_eq!(keys(&r, false), ["late.files"]);
        assert!(keys(&r, true).is_empty());
    }

    #[test]
    fn a_section_names_its_subject_without_expanding_the_name() {
        let mut r = Registry::default();
        r.add_owner(owner("a", 0));
        r.register(section(
            "a.s",
            "a",
            PreviewFor::Files,
            "Info: {name} ({name})",
        ))
        .unwrap();
        let shown = |name: &str| r.preview_sections(name, false).remove(0).1;
        let s = shown("photo1.jpg");
        assert_eq!(s.paragraphs, ["Info: photo1.jpg (photo1.jpg)"]);
        assert_eq!(s.rows, [("Of".to_string(), "photo1.jpg!".to_string())]);
        assert_eq!(s.heading, "H");
        assert_eq!(
            shown("{name}.txt").paragraphs,
            ["Info: {name}.txt ({name}.txt)"],
            "a name that looks like a placeholder is text"
        );
    }

    #[test]
    fn a_failure_names_its_plugin() {
        assert_eq!(
            failure_message("Theme from Image", " palette service unavailable "),
            "Theme from Image: palette service unavailable"
        );
        assert_eq!(failure_message("AI Rename", ""), "AI Rename: failed");
    }

    #[test]
    fn image_actions_apply_to_one_real_image_only() {
        let one = |p: &str| vec![(p.to_string(), false)];
        assert!(Applies::OneImage.matches(&one("/p/a.GIF")));
        assert!(!Applies::OneImage.matches(&one("/p/a.svg")));
        assert!(
            !Applies::OneImage.matches(&one("trash://x/a.png")),
            "virtual"
        );
        assert!(
            !Applies::OneImage.matches(&[("/p/d.png".into(), true)]),
            "a folder"
        );
        assert!(!Applies::OneImage.matches(&[("/a.png".into(), false), ("/b.png".into(), false)]));
        assert!(Applies::OneUpscalableImage.matches(&one("/p/a.webp")));
        assert!(
            !Applies::OneUpscalableImage.matches(&one("/p/a.gif")),
            "fal rejects it"
        );
    }
}
