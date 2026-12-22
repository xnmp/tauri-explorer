//! Entry lineage grouping and prompt labels (#1431, #1448, #1449): a provider
//! supplies "file X was made from P, Q" (and optional prompt/title labels) for
//! a folder's files; the host owns the grouping, so it is identical for every
//! provider. Pure: no GPUI, no IO.
//!
//! Ported from `src/lib/domain/entry-lineage.ts`, `src/lib/domain/lineage-labels.ts`,
//! and the occurrence/toggle helpers in `src/lib/domain/folder-peek-flat.ts`.

use std::collections::{BTreeMap, HashMap, HashSet};

use serde::{Deserialize, Serialize};

/// NUL never occurs in a path or a lineage group id, so the final segment of an
/// occurrence key is always the occurrence's own path (or group id).
pub const OCCURRENCE_SEPARATOR: char = '\0';

/// Builds a lineage occurrence key beneath `parent_key`.
pub fn occurrence_key(parent_key: &str, id: &str) -> String {
    format!("{parent_key}{OCCURRENCE_SEPARATOR}{id}")
}

/// The path (or lineage group id) an occurrence key names.
pub fn occurrence_path(key: &str) -> &str {
    key.rsplit_once(OCCURRENCE_SEPARATOR)
        .map_or(key, |(_, tail)| tail)
}

/// Caret-less peek leaves a lineage parent (a file whose edits Show traces
/// groups under it, #1431) with no way to open by pointer: its row click stays
/// selection and preview, and the Open action is folder-only. Such a row gets a
/// trailing toggle (#1448).
pub fn row_shows_peek_toggle(carets_shown: bool, is_dir: bool, can_peek: bool) -> bool {
    !carets_shown && !is_dir && can_peek
}

/// A file's lineage parent, as a provider supplies it over the declarative
/// `entryLineage` JSON contract.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum LineageParent {
    Entry {
        path: String,
    },
    External {
        key: String,
        #[serde(default)]
        label: String,
        #[serde(
            rename = "thumbnailPath",
            default,
            skip_serializing_if = "Option::is_none"
        )]
        thumbnail_path: Option<String>,
    },
}

/// Optional per-file prompt text supplied by a provider (#1449).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RawLineageLabel {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

/// Wire payload returned by a plugin's declared `entryLineage` backend method.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EntryLineage {
    #[serde(default)]
    pub revision: String,
    #[serde(default)]
    pub parents: BTreeMap<String, Vec<LineageParent>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub labels: Option<BTreeMap<String, RawLineageLabel>>,
}

/// A listing item as seen by [`project_lineage`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListingItem {
    pub path: String,
    pub name: String,
    pub is_dir: bool,
}

/// A parent a group shares with the peeked file, after validation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LineageCoParent {
    Entry {
        path: String,
        name: String,
    },
    External {
        key: String,
        label: String,
        thumbnail_path: Option<String>,
    },
}

/// The children `parent` shares with other parents `S \ parent`: one group row
/// per distinct parent set `S`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LineageGroup {
    /// Expanded-state id: `group:<P>|<sorted S\P keys>`. Never contains NUL.
    pub id: String,
    /// The peeked file `P`.
    pub parent: String,
    /// `S \ P` in parent-set order.
    pub co_parents: Vec<LineageCoParent>,
    /// `"with B"`, `"with B, C"`, or `"with B, C +2"` past three names.
    pub label: String,
    /// The first co-parent's thumbnail source, if it has one.
    pub thumbnail_path: Option<String>,
    /// Member indices into the caller's `listing`, in the pane's sort order.
    pub members: Vec<usize>,
}

/// What the Preview pane shows for a clicked lineage group row
/// (`lineageGroupPreviewTarget`): the group's parents and its size, with the
/// first co-parent's thumbnail. A host-made target, not a file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LineagePreviewTarget {
    pub id: String,
    /// `"<peeked file> with B, C"`.
    pub title: String,
    pub type_label: &'static str,
    pub image_path: Option<String>,
    /// `Parents`, then `Files`.
    pub details: Vec<(&'static str, String)>,
}

/// The Preview target of the group row `key` (the occurrence key of its
/// peeked file, then the group id).
pub fn lineage_group_preview_target(
    id: &str,
    key: &str,
    label: &str,
    thumbnail_path: Option<&str>,
    co_parents: &[LineageCoParent],
    files: usize,
) -> LineagePreviewTarget {
    let peeked = key.rsplit_once(OCCURRENCE_SEPARATOR).map_or("", |(k, _)| k);
    let owner = crate::domain::paths::basename(occurrence_path(peeked)).to_string();
    let names = co_parents.iter().map(|p| match p {
        LineageCoParent::Entry { name, .. } => name.clone(),
        LineageCoParent::External { label, .. } => format!("{label} (outside this folder)"),
    });
    let parents: Vec<String> = std::iter::once(owner.clone()).chain(names).collect();
    LineagePreviewTarget {
        id: id.to_string(),
        title: format!("{owner} {label}"),
        type_label: "Lineage group",
        image_path: thumbnail_path.map(str::to_string),
        details: vec![
            ("Parents", parents.join(", ")),
            ("Files", files.to_string()),
        ],
    }
}

/// Direct and grouped lineage children of a listed file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LineageChildren {
    /// Sorted by label, then id.
    pub groups: Vec<LineageGroup>,
    /// Indices into the caller's `listing` for children made from `P` alone.
    pub direct: Vec<usize>,
}

/// Why [`project_lineage`] turned grouping off.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlatReason {
    Cycle,
    Empty,
}

/// Validated lineage grouping over a pane's visible depth-0 listing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LineageProjection {
    Grouped(Box<GroupedLineage>),
    Flat(FlatReason),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupedLineage {
    windows: bool,
    /// Depth-0 indices into `listing`: files without a present parent plus
    /// ordinary files/folders, in the pane's sort order.
    pub roots: Vec<usize>,
    children: HashMap<String, LineageChildren>,
    /// Child path key → present entry parents' path keys (in input order).
    edges: HashMap<String, Vec<String>>,
    /// Child path key → validated parent set `S`.
    sets: HashMap<String, Vec<LineageCoParent>>,
    /// Path key → canonical listing path.
    path_by_key: HashMap<String, String>,
    /// Path key → listing index.
    order: HashMap<String, usize>,
}

impl GroupedLineage {
    /// Lineage children of a listed file, by its path; absent for a file without any.
    pub fn children(&self, path: &str) -> Option<&LineageChildren> {
        let key = path_key(path, self.windows)?;
        self.children.get(&key)
    }

    /// Whether a file made from one of the `selected` paths is not selected.
    pub fn has_edits(&self, selected: impl Fn(&str) -> bool) -> bool {
        let selected = |key: &String| self.path_by_key.get(key).is_some_and(|p| selected(p));
        self.edges
            .iter()
            .any(|(child, parents)| parents.iter().any(selected) && !selected(child))
    }

    /// The rows to open so that every one of `edits`, the
    /// [`Self::descendants`] of `paths`, shows once, under one of `paths`,
    /// where that shows already: under the files `open`.
    pub fn edit_peeks(&self, paths: &[String], edits: &[String], open: &[String]) -> Vec<String> {
        let within: HashSet<String> = paths
            .iter()
            .chain(edits)
            .filter_map(|p| path_key(p, self.windows))
            .collect();
        let open: HashSet<String> = open
            .iter()
            .filter_map(|key| path_key(occurrence_path(key), self.windows))
            .collect();
        let prefer = [&within, &open];
        edits
            .iter()
            .flat_map(|edit| self.chain(edit, &prefer))
            .collect()
    }

    /// Every lineage descendant of `paths`, without `paths`, in listing
    /// order.
    pub fn descendants(&self, paths: &[String]) -> Vec<String> {
        let origin: HashSet<String> = paths
            .iter()
            .filter_map(|p| path_key(p, self.windows))
            .collect();
        let mut children: HashMap<&str, Vec<&str>> = HashMap::new();
        for (child, parents) in &self.edges {
            for parent in parents {
                children.entry(parent).or_default().push(child);
            }
        }
        let mut found: HashSet<&str> = HashSet::new();
        let mut stack: Vec<&str> = origin.iter().map(String::as_str).collect();
        while let Some(key) = stack.pop() {
            for &child in children.get(key).into_iter().flatten() {
                if !origin.contains(child) && found.insert(child) {
                    stack.push(child);
                }
            }
        }
        let mut found: Vec<&str> = found.into_iter().collect();
        found.sort_unstable_by_key(|k| self.order.get(*k));
        found
            .into_iter()
            .filter_map(|k| self.path_by_key.get(k).cloned())
            .collect()
    }

    /// The rows to open to show `path` once, root first: each ancestor file,
    /// and the group it sits in under that ancestor. Empty for a root.
    pub fn reveal_chain(&self, path: &str) -> Vec<String> {
        self.chain(path, &[])
    }

    /// [`Self::reveal_chain`] through a parent in the first of `preferred`
    /// that has one, else the first parent. The rows are named by occurrence, as a file is
    /// open per place it shows ([`occurrence_key`]).
    fn chain(&self, path: &str, preferred: &[&HashSet<String>]) -> Vec<String> {
        let mut ids = Vec::new();
        let mut visited = HashSet::new();
        let Some(mut key) = path_key(path, self.windows) else {
            return ids;
        };
        while let Some(parents) = self.edges.get(&key) {
            if !visited.insert(key.clone()) {
                break;
            }
            let mut wanted = preferred.iter();
            let parent = wanted.find_map(|set| parents.iter().find(|p| set.contains(*p)));
            let Some(parent_key) = parent.or(parents.first()) else {
                break;
            };
            let Some(parent_path) = self.path_by_key.get(parent_key) else {
                break;
            };
            if let Some(set) = self.sets.get(&key) {
                if set.len() > 1 {
                    let mut co_keys: Vec<String> = set
                        .iter()
                        .filter_map(|item| {
                            let k = co_parent_key(item, self.windows)?;
                            (k != *parent_key).then_some(k)
                        })
                        .collect();
                    co_keys.sort();
                    ids.push(safe(&format!("group:{parent_path}|{}", co_keys.join("|"))));
                }
            }
            ids.push(parent_path.clone());
            key = parent_key.clone();
        }
        ids.iter()
            .rev()
            .scan(None, |above: &mut Option<String>, id| {
                let key = match above {
                    Some(above) => occurrence_key(above, id),
                    None => id.clone(),
                };
                *above = Some(key.clone());
                Some(key)
            })
            .collect()
    }
}

const EXTERNAL_MARKER: &str = " ↗";

fn external_key(key: &str) -> String {
    format!("external:{key}")
}

fn safe(text: &str) -> String {
    text.replace('\0', "")
}

fn path_key(path: &str, windows: bool) -> Option<String> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return None;
    }
    let normalized = if windows {
        trimmed.replace('\\', "/").to_lowercase()
    } else {
        trimmed.to_owned()
    };
    let stripped = normalized.trim_end_matches('/');
    Some(if stripped.is_empty() {
        "/".to_owned()
    } else {
        stripped.to_owned()
    })
}

fn co_parent_key(parent: &LineageCoParent, windows: bool) -> Option<String> {
    match parent {
        LineageCoParent::Entry { path, .. } => path_key(path, windows),
        LineageCoParent::External { key, .. } => Some(external_key(key)),
    }
}

fn co_parent_name(parent: &LineageCoParent) -> String {
    match parent {
        LineageCoParent::Entry { name, .. } => name.clone(),
        LineageCoParent::External { label, .. } => format!("{label}{EXTERNAL_MARKER}"),
    }
}

/// `"with B"`, `"with B, C"`, or `"with B, C +2"` past three names.
pub fn lineage_group_label(names: &[String]) -> String {
    if names.len() <= 3 {
        format!("with {}", names.join(", "))
    } else {
        format!("with {} +{}", names[..2].join(", "), names.len() - 2)
    }
}

/// Validates a provider's graph against the visible depth-0 `listing` and
/// groups it. Returns `Flat(Cycle)` if the graph contains a cycle and
/// `Flat(Empty)` when no present edge exists.
pub fn project_lineage(
    listing: &[ListingItem],
    lineage: &EntryLineage,
    windows: bool,
) -> LineageProjection {
    let mut by_key: HashMap<String, usize> = HashMap::new();
    let mut path_by_key: HashMap<String, String> = HashMap::new();
    for (index, item) in listing.iter().enumerate() {
        if let Some(key) = path_key(&item.path, windows) {
            by_key.entry(key.clone()).or_insert_with(|| {
                path_by_key.insert(key, item.path.clone());
                index
            });
        }
    }

    let mut sets: HashMap<String, Vec<LineageCoParent>> = HashMap::new();
    let mut edges: HashMap<String, Vec<String>> = HashMap::new();
    for (child_path, parents) in &lineage.parents {
        let Some(child_key) = path_key(child_path, windows) else {
            continue;
        };
        if !by_key.contains_key(&child_key) {
            continue;
        }
        let mut seen = HashSet::new();
        let mut set = Vec::new();
        let mut entry_parents = Vec::new();
        for parent in parents {
            match parent {
                LineageParent::Entry { path } => {
                    let Some(key) = path_key(path, windows) else {
                        continue;
                    };
                    let Some(&idx) = by_key.get(&key) else {
                        continue;
                    };
                    let item = &listing[idx];
                    if item.is_dir || key == child_key || !seen.insert(key.clone()) {
                        continue;
                    }
                    entry_parents.push(key);
                    set.push(LineageCoParent::Entry {
                        path: item.path.clone(),
                        name: item.name.clone(),
                    });
                }
                LineageParent::External {
                    key,
                    label,
                    thumbnail_path,
                } => {
                    if key.is_empty() {
                        continue;
                    }
                    let ext_key = external_key(key);
                    if !seen.insert(ext_key) {
                        continue;
                    }
                    set.push(LineageCoParent::External {
                        key: key.clone(),
                        label: if label.is_empty() {
                            key.clone()
                        } else {
                            label.clone()
                        },
                        thumbnail_path: thumbnail_path.clone(),
                    });
                }
            }
        }
        if entry_parents.is_empty() {
            continue;
        }
        sets.insert(child_key.clone(), set);
        edges.insert(child_key, entry_parents);
    }

    if edges.is_empty() {
        return LineageProjection::Flat(FlatReason::Empty);
    }
    if has_cycle(&edges) {
        return LineageProjection::Flat(FlatReason::Cycle);
    }

    type GroupBucket = (Vec<LineageCoParent>, Vec<usize>);
    let mut direct: HashMap<String, Vec<usize>> = HashMap::new();
    let mut groups: HashMap<String, HashMap<String, GroupBucket>> = HashMap::new();
    for (child_key, set) in &sets {
        let child_idx = by_key[child_key];
        for parent_key in &edges[child_key] {
            if set.len() == 1 {
                direct
                    .entry(parent_key.clone())
                    .or_default()
                    .push(child_idx);
                continue;
            }
            let co_parents: Vec<LineageCoParent> = set
                .iter()
                .filter(|parent| co_parent_key(parent, windows).as_deref() != Some(parent_key))
                .cloned()
                .collect();
            let mut co_keys: Vec<String> = co_parents
                .iter()
                .filter_map(|parent| co_parent_key(parent, windows))
                .collect();
            co_keys.sort();
            let parent_path = &path_by_key[parent_key];
            let id = safe(&format!("group:{parent_path}|{}", co_keys.join("|")));
            let for_parent = groups.entry(parent_key.clone()).or_default();
            for_parent
                .entry(id)
                .or_insert_with(|| (co_parents, Vec::new()))
                .1
                .push(child_idx);
        }
    }

    let mut parent_keys: HashSet<String> = HashSet::new();
    parent_keys.extend(direct.keys().cloned());
    parent_keys.extend(groups.keys().cloned());

    let mut children = HashMap::new();
    for parent_key in parent_keys {
        let parent_path = path_by_key[&parent_key].clone();
        let mut parent_groups: Vec<LineageGroup> = groups
            .remove(&parent_key)
            .unwrap_or_default()
            .into_iter()
            .map(|(id, (co_parents, mut members))| {
                members.sort_unstable();
                let thumbnail_path = co_parents.first().and_then(|first| match first {
                    LineageCoParent::Entry { path, .. } => Some(path.clone()),
                    LineageCoParent::External { thumbnail_path, .. } => thumbnail_path.clone(),
                });
                let names: Vec<String> = co_parents.iter().map(co_parent_name).collect();
                LineageGroup {
                    id,
                    parent: parent_path.clone(),
                    co_parents,
                    label: lineage_group_label(&names),
                    thumbnail_path,
                    members,
                }
            })
            .collect();
        parent_groups.sort_by(|a, b| {
            a.label
                .to_lowercase()
                .cmp(&b.label.to_lowercase())
                .then_with(|| a.id.cmp(&b.id))
        });
        let mut direct_members = direct.remove(&parent_key).unwrap_or_default();
        direct_members.sort_unstable();
        children.insert(
            parent_key,
            LineageChildren {
                groups: parent_groups,
                direct: direct_members,
            },
        );
    }

    let roots = listing
        .iter()
        .enumerate()
        .filter(|(_, item)| {
            path_key(&item.path, windows).is_none_or(|key| !edges.contains_key(&key))
        })
        .map(|(idx, _)| idx)
        .collect();

    LineageProjection::Grouped(Box::new(GroupedLineage {
        windows,
        roots,
        children,
        edges,
        sets,
        path_by_key,
        order: by_key,
    }))
}

/// Kahn's algorithm over `child -> parents` edges.
fn has_cycle(edges: &HashMap<String, Vec<String>>) -> bool {
    let mut pending: HashMap<&str, usize> = HashMap::new();
    let mut dependents: HashMap<&str, Vec<&str>> = HashMap::new();
    for (child, parents) in edges {
        pending.insert(child.as_str(), parents.len());
        for parent in parents {
            pending
                .entry(parent.as_str())
                .or_insert_with(|| edges.get(parent).map_or(0, Vec::len));
            dependents
                .entry(parent.as_str())
                .or_default()
                .push(child.as_str());
        }
    }
    let mut ready: Vec<&str> = pending
        .iter()
        .filter_map(|(&key, &count)| (count == 0).then_some(key))
        .collect();
    let mut done = 0usize;
    while let Some(key) = ready.pop() {
        done += 1;
        if let Some(children) = dependents.get(key) {
            for &child in children {
                let left = pending.get_mut(child).expect("child");
                *left -= 1;
                if *left == 0 {
                    ready.push(child);
                }
            }
        }
    }
    done != pending.len()
}

// ---------------------------------------------------------------------------
// Lineage prompt labels (#1449)
// ---------------------------------------------------------------------------

pub const LINEAGE_PROMPT_MAX: usize = 2000;
pub const LINEAGE_TITLE_MAX: usize = 200;

/// One display line: collapsed whitespace, bounded, or `None` when empty.
pub fn lineage_text(value: &str, max_chars: usize) -> Option<String> {
    let collapsed: String = value.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() {
        return None;
    }
    let mut chars = collapsed.chars();
    let prefix: String = chars.by_ref().take(max_chars.saturating_sub(1)).collect();
    if chars.next().is_none() || chars.next().is_none() {
        return Some(collapsed);
    }
    Some(format!("{}…", prefix.trim_end()))
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct NormalizedLabel {
    prompt: Option<String>,
    title: Option<String>,
    lower: String,
}

/// Validated provider labels, keyed by the platform's path rules.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LineageLabels {
    windows: bool,
    by_key: HashMap<String, NormalizedLabel>,
}

impl LineageLabels {
    /// Normalizes a provider's optional `labels` map. Returns `None` when the
    /// provider sent no `labels` field (feature detection: no Prompt column).
    pub fn normalize(
        raw: Option<&BTreeMap<String, RawLineageLabel>>,
        windows: bool,
    ) -> Option<Self> {
        let raw = raw?;
        let mut by_key = HashMap::new();
        for (path, value) in raw {
            let Some(key) = path_key(path, windows) else {
                continue;
            };
            let prompt = value
                .prompt
                .as_deref()
                .and_then(|text| lineage_text(text, LINEAGE_PROMPT_MAX));
            let title = value
                .title
                .as_deref()
                .and_then(|text| lineage_text(text, LINEAGE_TITLE_MAX));
            if prompt.is_none() && title.is_none() {
                continue;
            }
            let lower = format!(
                "{}\n{}",
                prompt.as_deref().unwrap_or(""),
                title.as_deref().unwrap_or("")
            )
            .to_lowercase();
            by_key.insert(
                key,
                NormalizedLabel {
                    prompt,
                    title,
                    lower,
                },
            );
        }
        Some(Self { windows, by_key })
    }

    fn find(&self, path: &str) -> Option<&NormalizedLabel> {
        let key = path_key(path, self.windows)?;
        self.by_key.get(&key)
    }

    /// Prompt column text (the prompt, else the title), or `None` ("—").
    pub fn prompt(&self, path: &str) -> Option<&str> {
        let item = self.find(path)?;
        item.prompt.as_deref().or(item.title.as_deref())
    }

    /// Row label: `title -> prompt -> None` (keep filename).
    pub fn label(&self, path: &str) -> Option<&str> {
        let item = self.find(path)?;
        item.title.as_deref().or(item.prompt.as_deref())
    }

    /// Name-filter match on prompt or title (`query` already lowercased).
    pub fn matches(&self, path: &str, query: &str) -> bool {
        !query.is_empty()
            && self
                .find(path)
                .is_some_and(|item| item.lower.contains(query))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(name: &str) -> ListingItem {
        ListingItem {
            path: format!("/pics/{name}"),
            name: name.to_owned(),
            is_dir: false,
        }
    }

    fn dir(name: &str) -> ListingItem {
        ListingItem {
            path: format!("/pics/{name}"),
            name: name.to_owned(),
            is_dir: true,
        }
    }

    fn entry_parent(name: &str) -> LineageParent {
        LineageParent::Entry {
            path: format!("/pics/{name}"),
        }
    }

    #[test]
    fn groups_single_and_multi_parent_edits_and_builds_reveal_chain() {
        let listing = vec![file("a.png"), file("b.png"), file("c.png"), file("m.png")];
        let mut parents = BTreeMap::new();
        parents.insert("/pics/c.png".into(), vec![entry_parent("a.png")]);
        parents.insert(
            "/pics/m.png".into(),
            vec![entry_parent("a.png"), entry_parent("b.png")],
        );
        let lineage = EntryLineage {
            revision: "1".into(),
            parents,
            labels: None,
        };
        let LineageProjection::Grouped(grouped) = project_lineage(&listing, &lineage, false) else {
            panic!("expected grouped projection");
        };
        assert_eq!(grouped.roots, vec![0, 1]);
        let a_children = grouped.children("/pics/a.png").unwrap();
        assert_eq!(a_children.direct, vec![2]);
        assert_eq!(a_children.groups.len(), 1);
        assert_eq!(a_children.groups[0].label, "with b.png");
        assert_eq!(a_children.groups[0].members, vec![3]);
        assert_eq!(
            grouped.reveal_chain("/pics/m.png"),
            vec!["/pics/a.png", "/pics/a.png\0group:/pics/a.png|/pics/b.png"]
        );
    }

    /// #2287: a -> b -> c, and m made from a and b.
    #[test]
    fn edits_of_edits_are_found_and_opened_where_they_show() {
        let listing = vec![file("a.png"), file("b.png"), file("c.png"), file("m.png")];
        let lineage = EntryLineage {
            revision: "1".into(),
            parents: BTreeMap::from([
                ("/pics/b.png".into(), vec![entry_parent("a.png")]),
                ("/pics/c.png".into(), vec![entry_parent("b.png")]),
                (
                    "/pics/m.png".into(),
                    vec![entry_parent("a.png"), entry_parent("b.png")],
                ),
            ]),
            labels: None,
        };
        let LineageProjection::Grouped(grouped) = project_lineage(&listing, &lineage, false) else {
            panic!("expected grouped projection");
        };
        let paths = |names: &[&str]| -> Vec<String> {
            names.iter().map(|n| format!("/pics/{n}.png")).collect()
        };
        let has = |names: &[&str]| {
            let selected = paths(names);
            grouped.has_edits(|p| selected.iter().any(|s| s == p))
        };
        assert_eq!(grouped.descendants(&paths(&["a"])), paths(&["b", "c", "m"]));
        assert_eq!(grouped.descendants(&paths(&["b"])), paths(&["c", "m"]));
        assert!(has(&["a"]) && has(&["b"]));
        assert!(!has(&["c", "m"]) && !has(&["a", "b", "c", "m"]) && !has(&[]));

        // A nested row is open by where it shows, not by its path.
        assert_eq!(
            grouped.reveal_chain("/pics/c.png"),
            ["/pics/a.png", "/pics/a.png\0/pics/b.png"]
        );
        // From b, m opens under b, though a is its first parent.
        assert_eq!(
            grouped.edit_peeks(&paths(&["b"]), &paths(&["m"]), &[]),
            [
                "/pics/a.png",
                "/pics/a.png\0/pics/b.png",
                "/pics/a.png\0/pics/b.png\0group:/pics/b.png|/pics/a.png",
            ]
        );
        // Above the selection, through the parent that is open already.
        assert_eq!(
            grouped.edit_peeks(&paths(&["m"]), &paths(&["m"]), &paths(&["b"]))[1],
            "/pics/a.png\0/pics/b.png"
        );
    }

    #[test]
    fn cycles_fall_back_to_flat_and_directories_cannot_be_parents() {
        let listing = vec![file("a.png"), file("b.png"), dir("sub")];
        let mut parents = BTreeMap::new();
        parents.insert("/pics/a.png".into(), vec![entry_parent("b.png")]);
        parents.insert("/pics/b.png".into(), vec![entry_parent("a.png")]);
        let cycle = EntryLineage {
            revision: "1".into(),
            parents,
            labels: None,
        };
        assert_eq!(
            project_lineage(&listing, &cycle, false),
            LineageProjection::Flat(FlatReason::Cycle)
        );

        let mut dir_parents = BTreeMap::new();
        dir_parents.insert("/pics/a.png".into(), vec![entry_parent("sub")]);
        let ignored = EntryLineage {
            revision: "2".into(),
            parents: dir_parents,
            labels: None,
        };
        assert_eq!(
            project_lineage(&listing, &ignored, false),
            LineageProjection::Flat(FlatReason::Empty)
        );
    }

    #[test]
    fn a_lineage_group_previews_its_parents_and_size() {
        let co = [
            LineageCoParent::Entry {
                path: "/d/b.png".into(),
                name: "b.png".into(),
            },
            LineageCoParent::External {
                key: "ext".into(),
                label: "ref.png".into(),
                thumbnail_path: None,
            },
        ];
        let t = lineage_group_preview_target(
            "group:/d/a.png|b",
            "/d/a.png\0group:/d/a.png|b",
            "with b.png, ref.png",
            Some("/t/b.png"),
            &co,
            3,
        );
        assert_eq!(t.title, "a.png with b.png, ref.png");
        assert_eq!(t.type_label, "Lineage group");
        assert_eq!(t.image_path.as_deref(), Some("/t/b.png"));
        assert_eq!(
            t.details,
            [
                (
                    "Parents",
                    "a.png, b.png, ref.png (outside this folder)".to_string()
                ),
                ("Files", "3".to_string())
            ]
        );
        // Under an occurrence key the owner is still the file's own name.
        let nested = lineage_group_preview_target("g", "/d/x\0/d/a.png\0g", "with b", None, &co, 1);
        assert_eq!(nested.title, "a.png with b");
        assert_eq!(nested.image_path, None);
    }

    #[test]
    fn caretless_toggle_invariant_and_prompt_labels() {
        // Every peekable row in caret-less mode gets exactly one pointer affordance (#1448).
        assert!(!row_shows_peek_toggle(true, false, true));
        assert!(!row_shows_peek_toggle(false, true, true));
        assert!(!row_shows_peek_toggle(false, false, false));
        assert!(row_shows_peek_toggle(false, false, true));

        let mut raw = BTreeMap::new();
        raw.insert(
            "/pics/b.png".into(),
            RawLineageLabel {
                prompt: Some("make it\n  dramatic".into()),
                title: Some("Dramatic edit".into()),
            },
        );
        let labels = LineageLabels::normalize(Some(&raw), false).unwrap();
        assert_eq!(labels.prompt("/pics/b.png"), Some("make it dramatic"));
        assert_eq!(labels.label("/pics/b.png"), Some("Dramatic edit"));
        assert!(labels.matches("/pics/b.png", "dramatic"));
        assert!(!labels.matches("/pics/b.png", "missing"));
    }

    #[test]
    fn occurrence_key_round_trips_path() {
        let key = occurrence_key("/pics/a.png", "group:/pics/a.png|/pics/b.png");
        assert_eq!(occurrence_path(&key), "group:/pics/a.png|/pics/b.png");
        assert_eq!(occurrence_path("/pics/a.png"), "/pics/a.png");
    }
}
