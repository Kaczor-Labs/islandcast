// Ported from Tinycast, Tinycast/Features/Quicklinks/Model/QuicklinkDestination.swift,
// ea30b309809b1337a7716c4239a28a119d831fc5, AGPL-3.0-or-later.

use std::path::{Path, PathBuf};

use url::Url;

/// A recognized destination after template expansion.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Destination {
    /// An HTTP or HTTPS address.
    Web(String),
    /// A mountable share or file-transfer URL.
    Network(String),
    /// An operating-system application URL.
    DeepLink(String),
    /// An absolute file or directory path.
    Path(PathBuf),
}

impl Destination {
    /// Detect a destination without consulting the filesystem or launching its handler.
    pub fn resolve(value: &str, home: &Path) -> Option<Self> {
        let value = value.trim();
        if value.contains('\0') {
            return None;
        }
        if value.starts_with('/') {
            return Some(Self::Path(PathBuf::from(value)));
        }
        if value == "~" {
            return Some(Self::Path(home.to_owned()));
        }
        if let Some(relative) = value.strip_prefix("~/") {
            return Some(Self::Path(home.join(relative.trim_start_matches('/'))));
        }
        if let Some(scheme) = scheme(value) {
            if value.chars().any(char::is_control) {
                return None;
            }
            let url = Url::parse(value).ok()?;
            return match scheme.to_ascii_lowercase().as_str() {
                "file" => url.to_file_path().ok().map(Self::Path),
                "https" | "http" => Some(Self::Web(url.into())),
                "smb" | "afp" | "nfs" | "ftp" | "sftp" | "ftps" if url.host().is_some() => {
                    Some(Self::Network(url.into()))
                }
                "smb" | "afp" | "nfs" | "ftp" | "sftp" | "ftps" => None,
                _ => Some(Self::DeepLink(url.into())),
            };
        }
        if !bare_host(value) {
            return None;
        }
        Url::parse(&format!("https://{value}"))
            .ok()
            .map(|url| Self::Web(url.into()))
    }

    /// Suggest a system icon based on the resolved destination kind.
    pub fn icon(&self) -> &'static str {
        match self {
            Self::Web(_) => "globe",
            Self::Network(_) => "externaldrive.connected.to.line.below",
            Self::DeepLink(_) => "arrow.up.forward.app",
            Self::Path(_) => "folder",
        }
    }
}

fn scheme(value: &str) -> Option<&str> {
    let (prefix, rest) = value.split_once(':')?;
    let mut chars = prefix.chars();
    if prefix.len() < 2
        || !chars.next()?.is_ascii_alphabetic()
        || !chars.all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '+' | '-'))
        || rest.is_empty()
        || rest.chars().all(|ch| ch.is_ascii_digit())
    {
        return None;
    }
    Some(prefix)
}

fn bare_host(value: &str) -> bool {
    if value.contains(char::is_whitespace) {
        return false;
    }
    let authority = value.split(['/', '?', '#']).next().unwrap_or_default();
    let host = match authority.split_once(':') {
        Some((host, port))
            if !port.is_empty() && port.bytes().all(|byte| byte.is_ascii_digit()) =>
        {
            host
        }
        Some(_) => return false,
        None => authority,
    };
    let Some((_, suffix)) = host.rsplit_once('.') else {
        return false;
    };
    suffix.chars().count() >= 2
        && suffix.chars().all(char::is_alphabetic)
        && host.split('.').all(|label| {
            !label.is_empty() && label.chars().all(|ch| ch.is_alphanumeric() || ch == '-')
        })
}

pub(super) fn has_braces(value: &str) -> bool {
    value
        .split_once('{')
        .is_some_and(|(_, rest)| rest.contains('}'))
}
