//! Read-only Omarchy state: the current theme's `colors.toml` and the shell's disabled plugins.
//! On a desktop without Omarchy both read as absent, never as an error.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use crate::wayland_tools::parse_hex;

/// The theme's colours below `$HOME/.local/state/omarchy/current/theme`.
pub const COLORS: &str = ".local/state/omarchy/current/theme/colors.toml";
/// The shell's settings below `$HOME/.config/omarchy`.
pub const SHELL: &str = ".config/omarchy/shell.json";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Omarchy {
    /// Colour names, such as `accent`, `background` or `color4`, with `#RRGGBB` values. `None`
    /// without a readable `colors.toml`.
    pub colors: Option<BTreeMap<String, String>>,
    /// Plugin names in `shell.json`'s `disabledPlugins`; empty without the file.
    pub disabled_plugins: Vec<String>,
}

/// Omarchy's state for the user whose home is `home`.
pub fn read(home: &Path) -> Omarchy {
    Omarchy {
        colors: fs::read_to_string(home.join(COLORS))
            .ok()
            .map(|text| parse_colors(&text)),
        disabled_plugins: fs::read(home.join(SHELL))
            .ok()
            .map(|bytes| parse_disabled_plugins(&bytes))
            .unwrap_or_default(),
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
        let Some(value) = quote.and_then(|quote| value[1..].split(quote).next()) else {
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

/// `disabledPlugins` from `shell.json`; anything other than an array of strings reads as none.
pub fn parse_disabled_plugins(json: &[u8]) -> Vec<String> {
    serde_json::from_slice::<serde_json::Value>(json)
        .ok()
        .and_then(|value| {
            value
                .get("disabledPlugins")?
                .as_array()?
                .iter()
                .map(|name| name.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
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
    fn read_takes_colors_and_disabled_plugins() {
        let home = tempfile::tempdir().unwrap();
        let write = |file: &str, text: &str| {
            let path = home.path().join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        };
        write(COLORS, "accent = \"#7aa2f7\"\n");
        write(
            SHELL,
            r#"{"bar":{},"disabledPlugins":["launcher","clipboard"]}"#,
        );
        let state = read(home.path());
        assert_eq!(
            state.colors,
            Some(BTreeMap::from([("accent".into(), "#7AA2F7".into())]))
        );
        assert_eq!(state.disabled_plugins, ["launcher", "clipboard"]);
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
    fn parse_disabled_plugins_reads_malformed_json_as_none() {
        for json in [
            &b"not json"[..],
            br#"{"disabledPlugins":"launcher"}"#,
            br#"{"disabledPlugins":["a",1]}"#,
            br#"[]"#,
        ] {
            assert_eq!(parse_disabled_plugins(json), Vec::<String>::new());
        }
    }
}
