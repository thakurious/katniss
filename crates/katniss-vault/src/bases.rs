//! Obsidian Bases (`.base` files, YAML): tables over the notes' frontmatter (PLAN §1.9). They hold no
//! data of their own, only a filter on `type` and the columns to show, so they stay correct as notes
//! change. Written whole (a `.base` has no regions), and only rewritten when the text differs.

use std::path::Path;

const KINDS: &[(&str, &str, &[&str])] = &[
    (
        "Features",
        "feature",
        &["file.name", "project", "status", "date", "tools"],
    ),
    (
        "Sessions",
        "session",
        &["file.name", "project", "feature", "date", "status", "tools"],
    ),
    ("PRs", "pr", &["file.name", "project", "status", "date"]),
    ("Meetings", "meeting", &["file.name", "date", "project"]),
    ("Todos", "todo", &["file.name", "project", "date", "status"]),
];

pub fn render(title: &str, kind: &str, columns: &[&str]) -> String {
    let mut out = format!("filters:\n  and:\n    - 'type == \"{kind}\"'\nviews:\n  - type: table\n    name: {title}\n    order:\n");
    for c in columns {
        out.push_str(&format!("      - {c}\n"));
    }
    out.push_str("    sort:\n      - property: date\n        direction: DESC\n");
    out
}

/// `(relative file name, contents)` for every base.
pub fn all() -> Vec<(String, String)> {
    KINDS
        .iter()
        .map(|(title, kind, cols)| (format!("{title}.base"), render(title, kind, cols)))
        .collect()
}

/// Writes the bases under `<vault>/<root>/Bases/`, leaving a file alone when it already reads the same.
/// Returns how many files changed.
pub fn write(vault_root: &Path, root: &str) -> std::io::Result<usize> {
    let dir = vault_root.join(root).join("Bases");
    std::fs::create_dir_all(&dir)?;
    let mut changed = 0;
    for (name, text) in all() {
        let p = dir.join(name);
        if std::fs::read_to_string(&p).ok().as_deref() != Some(text.as_str()) {
            std::fs::write(&p, text)?;
            changed += 1;
        }
    }
    Ok(changed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_base_filters_on_type_and_lists_its_columns() {
        let t = render("Features", "feature", &["file.name", "status"]);
        assert!(t.starts_with("filters:\n  and:\n    - 'type == \"feature\"'\n"));
        assert!(t.contains("      - file.name\n      - status\n"));
        assert_eq!(all().len(), 5);
    }
}
