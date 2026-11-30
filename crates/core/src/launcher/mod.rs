//! Stable application identity and fuzzy launcher ranking.

use crate::Rect;

/// Launcher panel width in AppKit points.
pub const LAUNCHER_WIDTH: f64 = 440.0;
/// Launcher panel height in AppKit points.
pub const LAUNCHER_HEIGHT: f64 = 340.0;

/// A launchable app, identified by its absolute bundle path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Application {
    id: String,
    name: String,
}

impl Application {
    /// Records a bundle path and its display name.
    pub fn new(id: String, name: String) -> Self {
        Self { id, name }
    }

    /// The bundle path used for selection and launching.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// The app's display name, independent of its path.
    pub fn name(&self) -> &str {
        &self.name
    }
}

/// Expand around the resting pill's centre and keep its top edge fixed.
pub fn launcher_frame(pill: Rect) -> Rect {
    Rect {
        x: (pill.x + (pill.width - LAUNCHER_WIDTH) / 2.0).floor(),
        y: pill.y + pill.height - LAUNCHER_HEIGHT,
        width: LAUNCHER_WIDTH,
        height: LAUNCHER_HEIGHT,
    }
}

/// Returns matching input indexes, best first. Names and paths break ties.
pub fn rank_apps<'a>(apps: impl Iterator<Item = &'a Application>, query: &str) -> Vec<usize> {
    let query = query.trim().to_lowercase();
    let mut ranked: Vec<_> = apps
        .enumerate()
        .filter_map(|(index, app)| {
            let name = app.name.to_lowercase();
            Some((match_score(&name, &query)?, name, app.id(), index))
        })
        .collect();
    ranked.sort_unstable();
    ranked.into_iter().map(|(_, _, _, index)| index).collect()
}

fn match_score(name: &str, query: &str) -> Option<(u8, usize)> {
    if query.is_empty() || name == query {
        return Some((0, 0));
    }
    if name.starts_with(query) {
        return Some((1, 0));
    }
    if name.contains(query) {
        return Some((2, 0));
    }

    let mut letters = name.chars().enumerate();
    let mut start = None;
    let mut span = 0;
    for wanted in query.chars() {
        let (position, _) = letters.find(|&(_, letter)| letter == wanted)?;
        span = position - *start.get_or_insert(position);
    }
    Some((3, span))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(id: &str, name: &str) -> Application {
        Application::new(id.into(), name.into())
    }

    #[test]
    fn ranks_exact_prefix_substring_and_fuzzy_matches_in_that_order() {
        let apps = [
            app("editor", "Text Editor"),
            app("viewer", "Plain Text Viewer"),
            app("game", "The Example Game"),
            app("text", "Text"),
            app("gaps", "T e x t"),
        ];
        assert_eq!(rank_apps(apps.iter(), " tEXT "), [3, 0, 1, 4]);
        assert_eq!(rank_apps(apps.iter(), "tev"), [1]);
        assert!(rank_apps(apps.iter(), "terminal").is_empty());
    }

    #[test]
    fn empty_query_sorts_names_and_duplicate_names_keep_their_ids() {
        let mut apps = [app("2", "Mail"), app("0", "Calendar"), app("1", "Mail")];
        let first = rank_apps(apps.iter(), "");
        assert_eq!(first, [1, 2, 0]);
        apps.reverse();
        let ids: Vec<_> = rank_apps(apps.iter(), "MAIL")
            .into_iter()
            .map(|index| apps[index].id())
            .collect();
        assert_eq!(ids, ["1", "2"]);
    }

    #[test]
    fn expanding_keeps_the_pills_centre_and_top_edge() {
        let pill = Rect {
            x: -940.,
            y: 845.,
            width: 96.,
            height: 24.,
        };
        let expanded = launcher_frame(pill);
        assert_eq!(expanded.x + expanded.width / 2., pill.x + pill.width / 2.);
        assert_eq!(expanded.y + expanded.height, pill.y + pill.height);
    }
}
