// Ported from Tinycast (https://github.com/abue-ammar/tinycast), commit
// ea30b309809b1337a7716c4239a28a119d831fc5,
// Tinycast/Platform/BundleLocalization.swift and Tinycast/Platform/AppDisplayName.swift, with
// the tests from Tests/AppNameTests.swift. AGPL-3.0-or-later.
//
// Changed in the port: reading a bundle's files stays in the `mac` crate, which hands the
// translated names in through a closure. Foundation's `Locale.Language` has no Rust
// counterpart, so the script forms are worked out for Chinese only, the one language whose
// folders Apple keys by region; a development region is reduced to its language by hand.

//! The names an application answers to: its own and the ones its translations give it.

use std::collections::HashSet;

use crate::fuzzy;

/// A name from a bundle's keys; blank counts as absent.
pub fn named(value: Option<&str>) -> Option<String> {
    let trimmed = value?.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

/// The name an Info dictionary gives a bundle, by the order LaunchServices reads the keys.
pub fn in_info(info: impl Fn(&str) -> Option<String>) -> Option<String> {
    [
        "CFBundleDisplayName-macos",
        "CFBundleDisplayName",
        "CFBundleName-macos",
        "CFBundleName",
    ]
    .into_iter()
    .find_map(|key| named(info(key).as_deref()))
}

/// The folder and table codes to read for the user's languages, English last.
pub fn indexed_languages(preferred: &[String]) -> Vec<String> {
    let mut codes = Vec::new();
    let mut seen = HashSet::new();
    for tag in preferred.iter().map(String::as_str).chain(["en"]) {
        let bare = tag.split('-').next().unwrap_or(tag);
        let mut forms = vec![tag.to_owned()];
        forms.extend(script_forms(tag));
        forms.push(bare.to_owned());
        forms.extend(resource_alias(bare).map(str::to_owned));
        for form in forms {
            let underscored = form.replace('-', "_");
            for code in [form, underscored] {
                if !code.is_empty() && seen.insert(code.clone()) {
                    codes.push(code);
                }
            }
        }
    }
    codes
}

/// Apple files Bokmål under the code for Norwegian.
fn resource_alias(language: &str) -> Option<&'static str> {
    (language == "nb").then_some("no")
}

/// A tag that names a script also reads that script's folder and the regions written in it.
fn script_forms(tag: &str) -> Vec<String> {
    let mut subtags = tag.split('-');
    let Some(code) = subtags.next() else {
        return Vec::new();
    };
    let rest: Vec<&str> = subtags.collect();
    let is_script = |subtag: &str| subtag.len() == 4 && subtag.chars().all(char::is_alphabetic);
    let Some(&script) = rest.iter().find(|subtag| is_script(subtag)) else {
        return Vec::new();
    };
    let script_form = format!("{code}-{script}");
    let region = rest.iter().copied().find(|subtag| !is_script(subtag));
    let regions = [region, likely_region(code, script)]
        .into_iter()
        .flatten()
        .filter(|region| likely_script(code, region) == Some(script))
        .map(|region| format!("{code}-{region}"));
    std::iter::once(script_form).chain(regions).collect()
}

fn likely_region(code: &str, script: &str) -> Option<&'static str> {
    match (code, script) {
        ("zh", "Hans") => Some("CN"),
        ("zh", "Hant") => Some("TW"),
        _ => None,
    }
}

fn likely_script(code: &str, region: &str) -> Option<&'static str> {
    match (code, region) {
        ("zh", "TW" | "HK" | "MO") => Some("Hant"),
        ("zh", _) => Some("Hans"),
        _ => None,
    }
}

/// The language of a bundle's development region, which older bundles spell out.
fn language_code(region: &str) -> Option<String> {
    let legacy = match region {
        "English" => "en",
        "French" => "fr",
        "German" => "de",
        "Italian" => "it",
        "Japanese" => "ja",
        "Spanish" => "es",
        "Dutch" => "nl",
        _ => "",
    };
    if !legacy.is_empty() {
        return Some(legacy.to_owned());
    }
    let code = region.split(['-', '_']).next()?.to_lowercase();
    (!code.is_empty()).then_some(code)
}

/// A bundle's names, the most preferred language first. `base` is the file name without
/// `.app`; `translated` returns what one language code calls the bundle, the string table's
/// name before the folder's.
pub fn names(
    base: &str,
    development_region: Option<&str>,
    languages: &[String],
    translated: impl Fn(&str) -> Vec<String>,
) -> Vec<String> {
    let development = development_region.and_then(language_code);
    let development_alias = development.as_deref().and_then(resource_alias);
    let is_development = |code: &str| {
        development
            .as_deref()
            .is_some_and(|development| code.eq_ignore_ascii_case(development))
            || Some(code) == development_alias
    };
    let development_fallback = languages.iter().rev().find(|code| is_development(code));
    let mut result: Vec<String> = Vec::new();
    let mut seen = HashSet::new();
    let mut is_base_renamed = false;
    let mut append = |name: &str, result: &mut Vec<String>| {
        if seen.insert(fuzzy::normalized(name)) {
            result.push(name.to_owned());
        }
    };
    for code in languages {
        let found = translated(code);
        for name in &found {
            append(name, &mut result);
        }
        if is_development(code) {
            if !found.is_empty() {
                is_base_renamed = true;
            }
            if Some(code) == development_fallback && !is_base_renamed {
                append(base, &mut result);
            }
        }
    }
    if !is_base_renamed {
        append(base, &mut result);
    }
    result
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    fn codes(preferred: &[&str]) -> Vec<String> {
        let preferred: Vec<String> = preferred.iter().map(|&tag| tag.to_owned()).collect();
        indexed_languages(&preferred)
    }

    #[test]
    fn a_display_name_wins_and_blank_counts_as_absent() {
        let info = |pairs: &'static [(&'static str, &'static str)]| {
            in_info(move |key| {
                pairs
                    .iter()
                    .find(|pair| pair.0 == key)
                    .map(|pair| pair.1.to_owned())
            })
        };
        assert_eq!(
            info(&[
                ("CFBundleDisplayName-macos", ""),
                ("CFBundleDisplayName", "Playground")
            ]),
            Some("Playground".to_owned())
        );
        assert_eq!(
            info(&[
                ("CFBundleDisplayName", "Shown"),
                ("CFBundleName-macos", "Internal")
            ]),
            Some("Shown".to_owned())
        );
        assert_eq!(
            info(&[("CFBundleDisplayName", ""), ("CFBundleName", "RapidAPI")]),
            Some("RapidAPI".to_owned())
        );
        assert_eq!(
            info(&[("CFBundleDisplayName", "  "), ("CFBundleName", "")]),
            None
        );
    }

    #[test]
    fn languages_expand_to_the_codes_apple_keys_by() {
        assert!(codes(&["zh-Hans-CN"]).contains(&"zh_CN".to_owned()));
        assert_eq!(
            codes(&["zh-Hans-US"]),
            [
                "zh-Hans-US",
                "zh_Hans_US",
                "zh-Hans",
                "zh_Hans",
                "zh-US",
                "zh_US",
                "zh-CN",
                "zh_CN",
                "zh",
                "en"
            ]
        );
        assert_eq!(
            codes(&["zh-Hant-HK"]),
            [
                "zh-Hant-HK",
                "zh_Hant_HK",
                "zh-Hant",
                "zh_Hant",
                "zh-HK",
                "zh_HK",
                "zh-TW",
                "zh_TW",
                "zh",
                "en"
            ]
        );
        let has = |preferred: &[&str], code: &str| codes(preferred).contains(&code.to_owned());
        assert!(!has(&["zh-Hans-HK"], "zh_HK") && has(&["zh-Hans-HK"], "zh_CN"));
        assert!(!has(&["zh-Hant-CN"], "zh_CN") && has(&["zh-Hant-CN"], "zh_TW"));
        assert!(has(&["zh-Hans"], "zh_CN"));
        assert!(has(&["zh-Hant-TW"], "zh_TW") && !has(&["zh-Hant-TW"], "zh_CN"));
        assert_eq!(
            codes(&["zh-Hans-CN"]).last().map(String::as_str),
            Some("en")
        );
        assert_eq!(codes(&["pt-BR"]), ["pt-BR", "pt_BR", "pt", "en"]);
        assert_eq!(codes(&["nb-NO"]), ["nb-NO", "nb_NO", "nb", "no", "en"]);
        assert_eq!(codes(&["nb"]), ["nb", "no", "en"]);
        assert_eq!(
            codes(&["nb-NO", "nb", "no"]),
            ["nb-NO", "nb_NO", "nb", "no", "en"]
        );
        assert_eq!(codes(&["nn-NO"]), ["nn-NO", "nn_NO", "nn", "en"]);
    }

    fn bundle_names(
        base: &str,
        table: &[(&str, &str)],
        preferred: &[&str],
        region: &str,
    ) -> Vec<String> {
        let table: HashMap<&str, &str> = table.iter().copied().collect();
        names(base, Some(region), &codes(preferred), |code| {
            table
                .get(code)
                .map(|&name| name.to_owned())
                .into_iter()
                .collect()
        })
    }

    #[test]
    fn translations_lead_and_the_base_name_stays_searchable() {
        let calculator = [("no", "Kalkulator"), ("de", "Rechner")];
        let named =
            |preferred: &[&str], region| bundle_names("Calculator", &calculator, preferred, region);
        assert_eq!(named(&["nb-NO"], "en"), ["Kalkulator", "Calculator"]);
        assert_eq!(
            named(&["de-DE", "nb-NO"], "en"),
            ["Rechner", "Kalkulator", "Calculator"]
        );
        assert_eq!(named(&["en-US"], "en"), ["Calculator"]);
        assert_eq!(named(&["nb-NO"], "no"), ["Kalkulator"]);
        assert_eq!(named(&["nb-NO"], "nb"), ["Kalkulator"]);
        assert_eq!(named(&["no"], "no"), ["Kalkulator"]);

        let notes = [("de", "Notizen")];
        assert_eq!(
            bundle_names("Notater", &notes, &["nb-NO", "de-DE"], "no"),
            ["Notater", "Notizen"]
        );
        assert_eq!(
            bundle_names("Notater", &notes, &["de-DE", "nb-NO"], "nb"),
            ["Notizen", "Notater"]
        );

        let both = [("nb", "Bokmål-kalkulator"), ("no", "Kalkulator")];
        let named =
            |preferred: &[&str], region| bundle_names("Calculator", &both, preferred, region);
        assert_eq!(
            named(&["nb-NO"], "en"),
            ["Bokmål-kalkulator", "Kalkulator", "Calculator"]
        );
        assert_eq!(named(&["nb-NO"], "no"), ["Bokmål-kalkulator", "Kalkulator"]);
        assert_eq!(
            named(&["no", "nb"], "nb"),
            ["Kalkulator", "Bokmål-kalkulator"]
        );
    }
}
