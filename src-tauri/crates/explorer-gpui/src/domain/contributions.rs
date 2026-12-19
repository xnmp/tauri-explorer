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
    Column {
        width: f32,
        /// Values the plugin states itself, for files with one extension
        /// (`registerDetailColumns`' `applies` + `resolve`). The column is
        /// offered only while such a file is listed.
        fixed: Option<FixedCells>,
    },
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
    /// File icons (`registerFileIcon`, #1523): artwork for some extensions
    /// that wins over every icon pack, and the Type column's text. It runs
    /// nothing.
    FileIcon(FileIcon),
}

/// A column's own cell text by file name, for files ending in `.extension`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FixedCells {
    pub extension: String,
    pub cells: Vec<(String, String)>,
    /// Playback length in seconds by file name (`lengthSeconds`), which the
    /// Length column shows for files the platform cannot probe.
    pub lengths: Vec<(String, u32)>,
}

impl FixedCells {
    pub fn applies(&self, name: &str) -> bool {
        name.rsplit_once('.')
            .is_some_and(|(_, e)| e.eq_ignore_ascii_case(&self.extension))
    }

    pub fn cell(&self, name: &str) -> Option<&str> {
        self.cells
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }

    pub fn length(&self, name: &str) -> Option<f64> {
        self.lengths
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, s)| f64::from(*s))
    }
}

/// A validated file-icon contribution (`normalizeFileIcon`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileIcon {
    /// Lower case, without the dot, each once.
    pub extensions: Vec<String>,
    /// One self-contained `<svg>`, with its namespace.
    pub svg: String,
    /// The Details Type column's text for these files.
    pub type_name: Option<String>,
}

/// A contribution's SVG may be at most 16 KiB (`MAX_ICON_SVG_BYTES`).
pub const MAX_ICON_SVG_BYTES: usize = 16 * 1024;

/// Control and bidirectional-override characters, which must not reorder
/// the text the host shows around plugin text (`CONTROL`).
fn is_control(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
}

/// The first `max` UTF-16 units of `text` (JavaScript's `slice(0, max)`),
/// never splitting a character.
fn utf16_prefix(text: &str, max: usize) -> &str {
    let mut units = 0;
    for (i, c) in text.char_indices() {
        units += c.len_utf16();
        if units > max {
            return &text[..i];
        }
    }
    text
}

impl FileIcon {
    /// Validates a contribution as `normalizeFileIcon` does: 1-32
    /// extensions matching `^[a-z0-9][a-z0-9_+-]{0,15}$` after trimming, a
    /// leading dot dropped and lower-casing; markup that is one `<svg>`
    /// element of at most 16 KiB (its namespace added when missing); the
    /// type name stripped of control characters, trimmed and capped at 64.
    /// The error names the first problem.
    pub fn new(
        id: &str,
        extensions: &[&str],
        svg: &str,
        type_name: Option<&str>,
    ) -> Result<Self, String> {
        if extensions.is_empty() || extensions.len() > 32 {
            return Err(format!("File icon {id} needs 1-32 extensions"));
        }
        let mut exts: Vec<String> = Vec::new();
        for raw in extensions {
            let ext = raw.trim();
            let ext = ext.strip_prefix('.').unwrap_or(ext).to_lowercase();
            if !exts.contains(&ext) {
                exts.push(ext);
            }
        }
        let valid = |e: &str| {
            let b = e.as_bytes();
            !b.is_empty()
                && b.len() <= 16
                && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit())
                && b[1..]
                    .iter()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || b"_+-".contains(c))
        };
        if let Some(bad) = exts.iter().find(|e| !valid(e)) {
            return Err(format!("File icon {id} has an invalid extension \"{bad}\""));
        }
        let svg = svg.trim();
        let lower = svg.to_ascii_lowercase();
        let opens = lower.starts_with("<svg")
            && lower[4..].starts_with(|c: char| c == '>' || c.is_whitespace());
        if !opens || !lower.ends_with("</svg>") {
            return Err(format!("File icon {id} must be <svg> markup"));
        }
        if svg.len() > MAX_ICON_SVG_BYTES {
            return Err(format!("File icon {id} exceeds {MAX_ICON_SVG_BYTES} bytes"));
        }
        let head = &svg[..svg.find('>').unwrap_or(svg.len())];
        let svg = if head.split_whitespace().any(|a| a.starts_with("xmlns=")) {
            svg.to_string()
        } else {
            format!(r#"<svg xmlns="http://www.w3.org/2000/svg"{}"#, &svg[4..])
        };
        let type_name = type_name
            .map(|t| t.chars().filter(|c| !is_control(*c)).collect::<String>())
            .map(|t| utf16_prefix(t.trim(), 64).to_string())
            .filter(|t| !t.is_empty());
        Ok(FileIcon {
            extensions: exts,
            svg,
            type_name,
        })
    }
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

    /// A plugin's own playback length for `name` (`lengthSeconds`), from the
    /// first column that states one.
    pub fn plugin_length(&self, name: &str) -> Option<f64> {
        self.columns().into_iter().find_map(|c| match &c.kind {
            Kind::Column { fixed: Some(f), .. } => f.length(name),
            _ => None,
        })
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

    /// The plugin file icon for an entry (`fileIconRegistry.forEntry`): the
    /// first registration in plugin order claiming its extension; never a
    /// folder's.
    pub fn file_icon(&self, name: &str, is_dir: bool) -> Option<&FileIcon> {
        if is_dir {
            return None;
        }
        let ext = crate::domain::file_types::extension(name);
        self.sorted(|k| matches!(k, Kind::FileIcon(icon) if icon.extensions.contains(&ext)))
            .into_iter()
            .find_map(|c| match &c.kind {
                Kind::FileIcon(icon) => Some(icon),
                _ => None,
            })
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

/// A plugin source's `const name = `…`;` template literal (the demo's
/// `DEMO_ICON` artwork), so the shell draws the plugin's own markup rather
/// than a copy. `None` when there is no such constant or the template
/// interpolates (`${`) or escapes (`\`).
pub fn manifest_template<'a>(source: &'a str, name: &str) -> Option<&'a str> {
    let start = source.find(&format!("const {name} = `"))? + name.len() + 10;
    let body = &source[start..];
    let end = body.find('`')?;
    let value = &body[..end];
    (!value.contains("${") && !value.contains('\\')).then_some(value)
}

#[cfg(test)]
mod tests {
    /// `PX3-N1`: the field's own literal, on its line or the next; the
    /// anchor picks a later field of the same name; anything that is not
    /// one plain literal is refused rather than shown half-read.
    #[test]
    fn a_manifest_template_is_its_plain_literal_or_nothing() {
        let src = "const A = `<svg>a</svg>`;\nconst B = `x${y}`;\nconst C = `a\\`b`;";
        assert_eq!(manifest_template(src, "A"), Some("<svg>a</svg>"));
        assert_eq!(manifest_template(src, "B"), None, "interpolates");
        assert_eq!(manifest_template(src, "C"), None, "escapes");
        assert_eq!(manifest_template(src, "D"), None);
        assert_eq!(manifest_template("const A = `open", "A"), None);
    }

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

    fn icon(key: &str, owner: &str, extensions: &[&str], svg: &str) -> Contribution<u8> {
        Contribution {
            kind: Kind::FileIcon(FileIcon::new(key, extensions, svg, None).unwrap()),
            ..command(key, owner)
        }
    }

    /// `fileIconRegistry`: the first plugin in plugin order owns an
    /// extension, whatever order they registered in; disposing it hands
    /// the extension to the next claimant, then back to the built-in icon.
    /// Folders and other extensions are never overridden; extensions match
    /// in any case.
    #[test]
    fn file_icons_belong_to_the_first_plugin_in_order_and_never_to_folders() {
        let mut r = Registry::default();
        r.add_owner(owner("late", 2));
        r.add_owner(owner("early", 1));
        r.register(icon(
            "late.rep",
            "late",
            &["rep", "replay"],
            "<svg>late</svg>",
        ))
        .unwrap();
        r.register(icon("early.rep", "early", &["rep"], "<svg>early</svg>"))
            .unwrap();
        let drawn = |r: &Registry<u8>, name: &str, is_dir: bool| {
            r.file_icon(name, is_dir).map(|i| i.svg.clone())
        };
        let svg = |body: &str| {
            Some(format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg">{body}</svg>"#
            ))
        };
        assert_eq!(drawn(&r, "game.rep", false), svg("early"));
        assert_eq!(drawn(&r, "GAME.REP", false), svg("early"));
        assert_eq!(drawn(&r, "game.replay", false), svg("late"));
        assert_eq!(drawn(&r, "game.rep", true), None, "a folder");
        assert_eq!(drawn(&r, "rep", false), None, "no extension");
        assert_eq!(drawn(&r, ".rep", false), None, "a dotfile");
        assert_eq!(drawn(&r, "game.txt", false), None);
        r.dispose("early");
        assert_eq!(drawn(&r, "game.rep", false), svg("late"));
        r.dispose("late");
        assert_eq!(drawn(&r, "game.rep", false), None);
    }

    /// `normalizeFileIcon`'s rules, each refusal naming its problem.
    #[test]
    fn file_icon_contributions_are_validated_as_the_webview_validates_them() {
        let ok = FileIcon::new(
            "p.x",
            &[" .REP ", "rep", "a_b+c-1"],
            "<svg viewBox='0 0 1 1'></svg>",
            Some("  Replay\u{202E}exe\u{0007}  "),
        )
        .unwrap();
        assert_eq!(ok.extensions, ["rep", "a_b+c-1"]);
        assert_eq!(
            ok.svg,
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox='0 0 1 1'></svg>"#
        );
        assert_eq!(ok.type_name.as_deref(), Some("Replayexe"));
        let own_ns = r#"<SVG xmlns="http://www.w3.org/2000/svg"></SVG>"#;
        assert_eq!(
            FileIcon::new("p.x", &["a"], own_ns, None).unwrap().svg,
            own_ns
        );
        // 64 UTF-16 units, an astral character counting two.
        let long = format!("{}😀😀", "a".repeat(62));
        assert_eq!(
            FileIcon::new("p.x", &["a"], "<svg></svg>", Some(&long))
                .unwrap()
                .type_name,
            Some(format!("{}😀", "a".repeat(62)))
        );
        assert_eq!(
            FileIcon::new("p.x", &["a"], "<svg></svg>", Some(" \u{200E} "))
                .unwrap()
                .type_name,
            None
        );
        let refused = |exts: &[&str], svg: &str| FileIcon::new("p.x", exts, svg, None).unwrap_err();
        assert!(refused(&[], "<svg></svg>").contains("1-32 extensions"));
        assert!(refused(&["a"; 33], "<svg></svg>").contains("1-32 extensions"));
        for bad in ["", "-a", "a.b", "a b", "ab/c", "abcdefghijklmnopq", "é"] {
            assert!(
                refused(&[bad], "<svg></svg>").contains("invalid extension"),
                "{bad:?}"
            );
        }
        for bad in ["", "<svgx></svgx>", "<div></div>", "<svg>", "x<svg></svg>"] {
            assert!(refused(&["a"], bad).contains("<svg> markup"), "{bad:?}");
        }
        let big = format!("<svg>{}</svg>", "x".repeat(MAX_ICON_SVG_BYTES));
        assert!(refused(&["a"], &big).contains("exceeds"));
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
