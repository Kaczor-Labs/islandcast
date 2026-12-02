//! Strips tracking parameters from a single web address. Pure and deterministic.

use percent_encoding::percent_decode_str;
use url::Url;

const GLOBAL: &[&str] = &[
    "fbclid",
    "gclid",
    "dclid",
    "gbraid",
    "wbraid",
    "msclkid",
    "yclid",
    "twclid",
    "ttclid",
    "igshid",
    "igsh",
    "mc_cid",
    "mc_eid",
    "_ga",
    "_gl",
    "_hsenc",
    "_hsmi",
    "mkt_tok",
    "vero_id",
    "ref_src",
    "ref_url",
    "spm",
    "li_fat_id",
    "mibextid",
    "oly_anon_id",
    "oly_enc_id",
    "rb_clickid",
    "s_cid",
    "wickedid",
];
// `si` names a share on these hosts only; elsewhere it can be a real parameter.
const SHARE_HOSTS: &[&str] = &["youtube.com", "youtu.be", "spotify.com"];
const YOUTUBE: &[&str] = &["feature", "pp"];
const AMAZON: &[&str] = &[
    "ref",
    "ref_",
    "qid",
    "sr",
    "crid",
    "sprefix",
    "tag",
    "linkcode",
    "linkid",
    "ascsubtag",
    "content-id",
    "_encoding",
    "dib",
    "dib_tag",
];

/// What cleaning made of the input.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The address with its tracking parts removed.
    Cleaned(String),
    /// A web address with nothing to remove.
    AlreadyClean,
    /// Not a single HTTP(S) address.
    NotUrl,
}

/// Removes tracking query keys, and Amazon's `/ref=` path segments, from one HTTP(S) address.
/// Surviving bytes, key order, the port and the fragment are kept as written.
pub fn clean(input: &str) -> Outcome {
    let input = input.trim();
    let Some(host) = web_host(input) else {
        return Outcome::NotUrl;
    };
    let (main, fragment) = input.split_at(input.find('#').unwrap_or(input.len()));
    let (before, query) = main
        .split_once('?')
        .map_or((main, None), |(b, q)| (b, Some(q)));
    let authority = before.find("://").map_or(0, |index| index + 3);
    let path_start = before[authority..]
        .find(['/', '\\'])
        .map_or(before.len(), |index| authority + index);
    let (origin, path) = before.split_at(path_start);
    let amazon = is_amazon(&host);
    let mut changed = false;
    let mut path = path.to_owned();
    if amazon && path.split('/').any(|segment| segment.starts_with("ref=")) {
        path = path
            .split('/')
            .filter(|segment| !segment.starts_with("ref="))
            .collect::<Vec<_>>()
            .join("/");
        if path.is_empty() {
            path.push('/');
        }
        changed = true;
    }
    let mut kept = Vec::new();
    if let Some(query) = query {
        let pairs = query.split('&').filter(|pair| !pair.is_empty());
        kept = pairs
            .clone()
            .filter(|pair| !tracker(&key(pair), &host, amazon))
            .collect();
        changed |= kept.len() != pairs.count();
    }
    if !changed {
        return Outcome::AlreadyClean;
    }
    let mut url = format!("{origin}{path}");
    if !kept.is_empty() {
        url.push('?');
        url.push_str(&kept.join("&"));
    }
    url.push_str(fragment);
    Outcome::Cleaned(url)
}

/// The cleaned address, or the input when there is nothing to clean.
pub fn cleaned(input: &str) -> String {
    match clean(input) {
        Outcome::Cleaned(url) => url,
        Outcome::AlreadyClean | Outcome::NotUrl => input.to_owned(),
    }
}

fn web_host(input: &str) -> Option<String> {
    if input.is_empty() || input.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return None;
    }
    let (scheme, address) = input.split_once("://")?;
    if !(scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http"))
        || address.starts_with(['/', '\\'])
    {
        return None;
    }
    Some(Url::parse(input).ok()?.host_str()?.to_ascii_lowercase())
}

fn key(pair: &str) -> String {
    let name = pair.split_once('=').map_or(pair, |(name, _)| name);
    percent_decode_str(name)
        .decode_utf8()
        .map_or_else(|_| name.to_lowercase(), |name| name.to_lowercase())
}

fn tracker(key: &str, host: &str, amazon: bool) -> bool {
    key.starts_with("utm_")
        || GLOBAL.contains(&key)
        || key == "si" && SHARE_HOSTS.iter().any(|base| is_domain(host, base))
        || YOUTUBE.contains(&key) && (is_domain(host, "youtube.com") || is_domain(host, "youtu.be"))
        || amazon
            && (AMAZON.contains(&key) || key.starts_with("pf_rd_") || key.starts_with("pd_rd_"))
}

fn is_domain(host: &str, base: &str) -> bool {
    host == base
        || host
            .strip_suffix(base)
            .is_some_and(|prefix| prefix.ends_with('.'))
}

/// `amazon` followed by a country ending of one or two short labels: amazon.com, amazon.co.uk.
fn is_amazon(host: &str) -> bool {
    let labels: Vec<&str> = host.split('.').collect();
    labels
        .iter()
        .position(|label| *label == "amazon")
        .is_some_and(|index| {
            let ending = &labels[index + 1..];
            (1..=2).contains(&ending.len())
                && ending.iter().all(|label| (2..=3).contains(&label.len()))
        })
}

#[cfg(test)]
mod tests;
