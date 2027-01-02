//! The sections of a data file that its preview can close (#2676), found by
//! indentation: a line opens a section when the next line sits deeper, and
//! the section runs to the last line that does.

use std::ops::RangeInclusive;

/// The sections of `text`, as its opening line to the last line closing it
/// hides, in the order they open. Only data files have any.
pub fn sections(text: &str, language: &str) -> Vec<RangeInclusive<usize>> {
    if !matches!(language, "json" | "yaml" | "xml" | "ini") {
        return Vec::new();
    }
    let mut found = Vec::new();
    // The lines still open, with their depth and where they are in `found`.
    let mut open: Vec<(usize, usize)> = Vec::new();
    let mut last = 0;
    for (i, line) in text.split('\n').enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let depth = depth(line, language);
        while let Some((_, at)) = open.pop_if(|(opener, _)| *opener >= depth) {
            found[at] = *RangeInclusive::start(&found[at])..=last;
        }
        open.push((depth, found.len()));
        found.push(i..=i);
        last = i;
    }
    for (_, at) in open {
        found[at] = *RangeInclusive::start(&found[at])..=last;
    }
    found.retain(|section| section.start() < section.end());
    found
}

fn depth(line: &str, language: &str) -> usize {
    let indent = line.len() - line.trim_start().len();
    match language {
        // `[section]` holds the lines under it, which are not indented.
        "ini" => usize::from(!line.starts_with('[')),
        // A list may sit level with the key that holds it.
        "yaml" => indent * 2 + usize::from(line.trim_start().starts_with("- ")),
        _ => indent,
    }
}

#[cfg(test)]
mod tests {
    use super::sections;

    fn found(text: &str, language: &str) -> Vec<(usize, usize)> {
        sections(text, language)
            .into_iter()
            .map(|s| (*s.start(), *s.end()))
            .collect()
    }

    #[test]
    fn json_sections_nest_and_leave_their_closing_bracket() {
        let text = "{\n  \"a\": {\n    \"b\": [\n      1\n    ]\n  },\n  \"c\": 2\n}\n";
        assert_eq!(found(text, "json"), [(0, 6), (1, 4), (2, 3)]);
    }

    #[test]
    fn a_yaml_list_level_with_its_key_belongs_to_it() {
        let text = "on:\n- name: a\n  run: b\n- name: c\njobs: 1\n";
        assert_eq!(found(text, "yaml"), [(0, 3), (1, 2)]);
    }

    #[test]
    fn a_toml_table_runs_to_the_next_without_the_blank_line_between() {
        let text = "top = 1\n[a]\nx = 1\n\ny = 2\n\n[b]\nz = 3";
        assert_eq!(found(text, "ini"), [(1, 4), (6, 7)]);
    }

    #[test]
    fn other_languages_and_one_line_files_have_none() {
        assert!(found("fn a() {\n    1\n}", "rust").is_empty());
        assert!(found("{\"a\": {\"b\": 1}}", "json").is_empty());
        assert!(found("", "yaml").is_empty());
    }
}
