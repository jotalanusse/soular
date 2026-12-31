use gpui_kit::component::text::TextView;
use gpui_kit::{App, Div, InteractiveElement as _, ParentElement as _, Styled as _, div};

use crate::theme::space;

const NOTES: &str = include_str!("../../CHANGELOG.md");

pub(super) fn notes(cx: &App) -> Div {
    div()
        .debug_selector(|| "changelog".into())
        .flex()
        .flex_col()
        .gap(space::SECTION_GAP)
        .children(releases(NOTES).map(|(version, changes)| {
            super::panel(version, format!("Version {version}"), cx)
                .min_w_0()
                .flex_none()
                .child(TextView::markdown("changes", changes))
        }))
}

fn releases(notes: &str) -> impl Iterator<Item = (&str, &str)> {
    notes
        .trim_start_matches("## ")
        .split("\n## ")
        .filter_map(|section| {
            let (version, changes) = section.split_once('\n')?;
            Some((version.trim(), changes.trim()))
        })
}

#[cfg(test)]
mod tests {
    use super::{NOTES, releases};

    #[test]
    fn patch_notes_keep_their_own_heading_and_the_original_release() {
        let notes = "## 0.1.1\n\n- Fix playback.\n\n## 0.1.0\n\n- Open replays.\n";
        assert_eq!(
            releases(notes).collect::<Vec<_>>(),
            [("0.1.1", "- Fix playback."), ("0.1.0", "- Open replays.")]
        );
    }

    #[test]
    fn recorded_releases_have_one_list_per_version_newest_first() {
        let entries: Vec<_> = releases(NOTES).collect();
        assert!(NOTES.starts_with("## "));
        let headings = NOTES.lines().filter_map(|line| line.strip_prefix("## "));
        assert!(entries.iter().map(|entry| entry.0).eq(headings));
        assert!(
            entries
                .iter()
                .any(|entry| entry.0 == env!("CARGO_PKG_VERSION")),
            "missing release notes for the workspace version"
        );
        let mut previous = None;
        for (version, changes) in entries {
            let release = soular_release::stable_version(version).expect("stable version");
            assert!(previous.as_ref().is_none_or(|newer| newer > &release));
            assert!(changes.starts_with("- "), "{version} has no changes");
            previous = Some(release);
        }
    }
}
