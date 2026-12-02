// Ported from Vorssaint Utils 89d2626 (GPL-3.0-or-later).
// Sources/Vorssaint/Core/URLCleaning.swift. The rules live in `url_cleaner`.

use percent_encoding::percent_decode_str;
use serde::{Deserialize, Serialize};
use url::Url;

use crate::url_cleaner::{self, Outcome};

/// The three editable fields for copied-link cleanup.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LinkRules {
    pub extra: String,
    pub keep: String,
    pub sites: String,
}

impl LinkRules {
    /// Returns a replacement only when a valid web URL contains removable parameters.
    pub fn clean(&self, input: &str) -> Option<String> {
        match url_cleaner::strip(input, self) {
            Outcome::Cleaned(url) => Some(url),
            Outcome::AlreadyClean | Outcome::NotUrl => None,
        }
    }
}

/// Validates a single HTTP(S) URL and applies the built-in tracking rules.
pub fn clean_web_link(input: &str) -> Option<String> {
    match url_cleaner::strip(input, &LinkRules::default()) {
        Outcome::Cleaned(url) => Some(url),
        Outcome::AlreadyClean => Some(input.to_owned()),
        Outcome::NotUrl => None,
    }
}

/// Decodes absolute paths and local file URLs, rejecting remote file URLs.
pub fn local_path(input: &str) -> Option<String> {
    if input.starts_with('/') {
        return (!input.contains('\0')).then(|| input.to_owned());
    }
    let url = Url::parse(input).ok()?;
    if url.scheme() != "file" || url.host_str().is_some_and(|host| host != "localhost") {
        return None;
    }
    let path = percent_decode_str(url.path()).decode_utf8().ok()?;
    (path.starts_with('/') && !path.contains('\0')).then(|| path.into_owned())
}
