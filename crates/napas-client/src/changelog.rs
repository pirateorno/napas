//! "Что нового" on the home page: this version's section of the repository's CHANGELOG.md.

const CHANGELOG: &str = include_str!("../../../CHANGELOG.md");

/// Plain text of one version's notes, empty when the version has none.
fn notes(changelog: &str, version: &str) -> String {
    let heading = format!("## [{version}]");
    let lines: Vec<_> = changelog
        .lines()
        .skip_while(|line| !line.starts_with(&heading))
        .skip(1)
        .take_while(|line| !line.starts_with("## ["))
        .map(|line| match line.strip_prefix("- ") {
            Some(item) => format!("• {item}"),
            None => line.trim_start_matches("### ").to_owned(),
        })
        .collect();
    lines.join("\n").trim().to_owned()
}

pub(crate) fn current() -> String {
    notes(CHANGELOG, env!("CARGO_PKG_VERSION"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shows_only_the_asked_version() {
        let text = "# T\n\n## [Unreleased]\n\n- wip\n\n## [0.2.0] - 2026-01-02\n\n### Новое\n\n- a\n- b\n\n## [0.1.0] - 2026-01-01\n\n- old\n";
        assert_eq!(notes(text, "0.2.0"), "Новое\n\n• a\n• b");
        assert_eq!(notes(text, "0.1.0"), "• old");
        assert_eq!(notes(text, "9.9.9"), "");
        assert!(!current().is_empty(), "the built version has no section in CHANGELOG.md");
    }
}
