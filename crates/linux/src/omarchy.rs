//! Read-only Omarchy state: the current theme's `colors.toml`, which shell plugins and bar
//! widgets run, and the software-rendering marker. On a desktop without Omarchy everything
//! reads as absent, never as an error.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use crate::wayland_tools::parse_hex;

/// The theme's colours below `$HOME/.local/state/omarchy/current/theme`.
pub const COLORS: &str = ".local/state/omarchy/current/theme/colors.toml";
/// The shell's settings below `$HOME/.config/omarchy`.
pub const SHELL: &str = ".config/omarchy/shell.json";
/// The file Omarchy leaves in Hyprland's instance folder when it fell back to software
/// rendering.
pub const SOFTWARE_RENDERING: &str = "omarchy-software-rendering";
/// Shell plugins that `disabledPlugins` turns off.
pub const PLUGINS: [&str; 4] = [
    "omarchy.clipboard",
    "omarchy.emojis",
    "omarchy.osd",
    "omarchy.reminders",
];
/// Bar widgets, which run only while `bar.layout` lists them; `disabledPlugins` does not
/// reach them.
pub const BAR_WIDGETS: [&str; 7] = [
    "omarchy.agents",
    "omarchy.bluetooth",
    "omarchy.audio",
    "omarchy.monitor",
    "omarchy.power",
    "omarchy.clock",
    "omarchy.weather",
];
const BAR_SECTIONS: [&str; 6] = [
    "left",
    "centerBegin",
    "center",
    "centerEnd",
    "tray",
    "right",
];

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Omarchy {
    /// Colour names, such as `accent`, `background` or `color4`, with `#RRGGBB` values. `None`
    /// without a readable `colors.toml`.
    pub colors: Option<BTreeMap<String, String>>,
    /// `None` without a readable `shell.json`.
    pub shell: Option<Shell>,
}

/// What `shell.json` says about plugins and the bar.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Shell {
    /// `disabledPlugins`, empty when it is missing or not a list of names.
    pub disabled_plugins: Vec<String>,
    /// Widget IDs in `bar.layout`'s sections, left to right. `None` without `bar.layout`, when
    /// Omarchy's own default layout applies.
    pub bar_widgets: Option<Vec<String>>,
}

/// Omarchy's state for the user whose home is `home`.
pub fn read(home: &Path) -> Omarchy {
    Omarchy {
        colors: fs::read_to_string(home.join(COLORS))
            .ok()
            .map(|text| parse_colors(&text)),
        shell: fs::read(home.join(SHELL))
            .ok()
            .and_then(|bytes| parse_shell(&bytes)),
    }
}

/// Whether Omarchy fell back to software rendering in the Hyprland instance at
/// `instance_dir` (see `hyprland::instance_dir`).
pub fn software_rendering(instance_dir: &Path) -> bool {
    fs::symlink_metadata(instance_dir.join(SOFTWARE_RENDERING)).is_ok()
}

impl Omarchy {
    /// Whether Omarchy runs the plugin or bar widget `id`, such as `omarchy.clipboard` or
    /// `omarchy.agents`. `None` when that cannot be told: no `shell.json`, a bar widget
    /// without `bar.layout`, or an ID this build does not know.
    pub fn runs(&self, id: &str) -> Option<bool> {
        let shell = self.shell.as_ref()?;
        if BAR_WIDGETS.contains(&id) {
            return shell
                .bar_widgets
                .as_ref()
                .map(|widgets| widgets.iter().any(|widget| widget == id));
        }
        PLUGINS
            .contains(&id)
            .then(|| !shell.disabled_plugins.iter().any(|plugin| plugin == id))
    }
}

/// The top-level `name = "#rrggbb"` lines of a `colors.toml`. Tables, other values and
/// malformed lines are skipped.
pub fn parse_colors(text: &str) -> BTreeMap<String, String> {
    let mut colors = BTreeMap::new();
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            break;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim().trim_matches('"');
        let value = value.trim();
        let quote = value
            .chars()
            .next()
            .filter(|quote| matches!(quote, '"' | '\''));
        let Some((value, _)) = quote.and_then(|quote| value[1..].split_once(quote)) else {
            continue;
        };
        if let Some(hex) = parse_hex(value)
            && !key.is_empty()
            && !key.starts_with('#')
        {
            colors.entry(key.to_owned()).or_insert(hex);
        }
    }
    colors
}

/// `shell.json`'s plugin and bar settings; `None` when it is not a JSON object.
pub fn parse_shell(json: &[u8]) -> Option<Shell> {
    let value = serde_json::from_slice::<serde_json::Value>(json).ok()?;
    value.as_object()?;
    let disabled_plugins = value
        .get("disabledPlugins")
        .and_then(serde_json::Value::as_array)
        .and_then(|names| {
            names
                .iter()
                .map(|name| name.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    let bar_widgets = value
        .pointer("/bar/layout")
        .and_then(serde_json::Value::as_object)
        .map(|layout| {
            BAR_SECTIONS
                .iter()
                .filter_map(|section| layout.get(*section)?.as_array())
                .flatten()
                .filter_map(|item| item.as_str().or_else(|| item.get("id")?.as_str()))
                .map(str::to_owned)
                .collect()
        });
    Some(Shell {
        disabled_plugins,
        bar_widgets,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_is_empty_without_omarchy() {
        let home = tempfile::tempdir().unwrap();
        assert_eq!(read(home.path()), Omarchy::default());
    }

    #[test]
    fn read_takes_colors_plugins_and_bar_widgets() {
        let home = tempfile::tempdir().unwrap();
        let write = |file: &str, text: &str| {
            let path = home.path().join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        };
        write(COLORS, "accent = \"#7aa2f7\"\n");
        write(
            SHELL,
            r#"{"bar":{"position":"top","layout":{"left":[{"id":"omarchy.clock"}],
"right":[{"id":"omarchy.agents"},"omarchy.bluetooth",{"other":1},7]}},
"disabledPlugins":["omarchy.clipboard"]}"#,
        );
        let state = read(home.path());
        assert_eq!(
            state.colors,
            Some(BTreeMap::from([("accent".into(), "#7AA2F7".into())]))
        );
        let shell = state.shell.as_ref().unwrap();
        assert_eq!(shell.disabled_plugins, ["omarchy.clipboard"]);
        assert_eq!(
            shell.bar_widgets.as_deref(),
            Some(
                &[
                    "omarchy.clock".to_owned(),
                    "omarchy.agents".into(),
                    "omarchy.bluetooth".into()
                ][..]
            )
        );
        assert_eq!(state.runs("omarchy.clipboard"), Some(false));
        assert_eq!(state.runs("omarchy.emojis"), Some(true));
        assert_eq!(state.runs("omarchy.agents"), Some(true));
        assert_eq!(state.runs("omarchy.weather"), Some(false));
        assert_eq!(state.runs("omarchy.unknown"), None);
    }

    #[test]
    fn runs_is_unknown_without_shell_json_or_bar_layout() {
        assert_eq!(Omarchy::default().runs("omarchy.clipboard"), None);
        let state = Omarchy {
            colors: None,
            shell: parse_shell(br#"{"disabledPlugins":["omarchy.agents"]}"#),
        };
        assert_eq!(
            state.runs("omarchy.agents"),
            None,
            "disabledPlugins does not reach the bar"
        );
        assert_eq!(state.runs("omarchy.osd"), Some(true));
    }

    #[test]
    fn software_rendering_reads_the_marker() {
        let instance = tempfile::tempdir().unwrap();
        assert!(!software_rendering(instance.path()));
        fs::write(instance.path().join(SOFTWARE_RENDERING), "").unwrap();
        assert!(software_rendering(instance.path()));
    }

    #[test]
    fn parse_colors_skips_malformed_lines_tables_and_non_colors() {
        let text = "# theme\naccent = \"#7aa2f7\" # blue\nbackground='#1A1B26'\n\
cursor = \"#c0caf5\"\nname = \"Tokyo Night\"\nbroken = \"#12345\"\nunquoted = #ffffff\n\
accent = \"#000000\"\nnoequals\n[extra]\ncolor0 = \"#000000\"\n";
        assert_eq!(
            parse_colors(text),
            BTreeMap::from([
                ("accent".into(), "#7AA2F7".into()),
                ("background".into(), "#1A1B26".into()),
                ("cursor".into(), "#C0CAF5".into()),
            ])
        );
    }

    #[test]
    fn parse_colors_skips_an_unclosed_quote() {
        assert_eq!(parse_colors("accent = \"#7aa2f7\n"), BTreeMap::new());
    }

    #[test]
    fn parse_shell_reads_malformed_values_as_none() {
        assert_eq!(parse_shell(b"not json"), None);
        assert_eq!(parse_shell(b"[]"), None);
        for json in [
            &br#"{"disabledPlugins":"omarchy.osd"}"#[..],
            br#"{"disabledPlugins":["omarchy.osd",1]}"#,
            br#"{"bar":{"layout":[]}}"#,
        ] {
            assert_eq!(parse_shell(json), Some(Shell::default()), "{json:?}");
        }
    }
}
