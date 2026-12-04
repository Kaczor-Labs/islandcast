//! Strips tracking parameters from a single web address. Pure and deterministic.
//! The one rule set behind `Clean URL`, Clean Copied Links and Shorten Link.
// Host-scoped keys ported from Vorssaint Utils 89d2626 (GPL-3.0-or-later).
// Sources/Vorssaint/Core/URLCleaning.swift.

use std::collections::{BTreeMap, BTreeSet};

use percent_encoding::percent_decode_str;
use url::Url;

use crate::clipboard::LinkRules;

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
    "__twitter_impression",
    "fb_action_ids",
    "fb_action_types",
    "fb_source",
];
// Keys such as `si`, `s` or `t` mark a share on these hosts only; elsewhere they can be real.
const SITES: &[(&[&str], &[&str])] = &[
    (&["youtube.com", "youtu.be"], &["feature", "kw", "pp", "si"]),
    (
        &["x.com", "twitter.com"],
        &["cn", "ref_src", "ref_url", "refsrc", "s", "src", "t"],
    ),
    (&["spotify.com"], &["si"]),
    (
        &["reddit.com"],
        &[
            "$3p",
            "$deep_link",
            "$original_url",
            "_branch_match_id",
            "correlation_id",
            "rdt",
            "ref_campaign",
            "ref_source",
            "share_id",
        ],
    ),
    (
        &["tiktok.com"],
        &[
            "_d",
            "_r",
            "_t",
            "preview_pb",
            "share_app_name",
            "share_iid",
            "timestamp",
            "u_code",
            "user_id",
        ],
    ),
    (
        &["bilibili.com"],
        &[
            "bbid",
            "broadcast_type",
            "buvid",
            "from_source",
            "from_spmid",
            "is_room_feed",
            "is_story_h5",
            "msource",
            "plat_id",
            "refer_from",
            "seid",
            "session_id",
            "share_from",
            "share_medium",
            "share_plat",
            "share_session_id",
            "share_source",
            "share_tag",
            "spm_id_from",
            "timestamp",
            "ts",
            "unique_k",
            "up_id",
            "vd_source",
            "visit_id",
        ],
    ),
    (
        &["xiaohongshu.com"],
        &[
            "app_platform",
            "app_version",
            "apptime",
            "appuid",
            "author_share",
            "exsource",
            "share_from_user_hidden",
            "share_id",
            "shareredid",
            "xhsshare",
            "xsec_source",
        ],
    ),
];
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
const AMAZON_STORES: &[&str] = &[
    "amazon.com",
    "amazon.ca",
    "amazon.co.uk",
    "amazon.de",
    "amazon.fr",
    "amazon.es",
    "amazon.it",
    "amazon.nl",
    "amazon.pl",
    "amazon.se",
    "amazon.ie",
    "amazon.co.jp",
    "amazon.com.au",
    "amazon.com.br",
    "amazon.com.mx",
    "amazon.com.tr",
    "amazon.com.be",
    "amazon.in",
    "amazon.sg",
    "amazon.ae",
    "amazon.sa",
    "amazon.eg",
    "amazon.cn",
];
const AMAZON_SUBDOMAINS: &[&str] = &["www", "m", "smile", "gp", "music"];

/// What cleaning made of the input.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The address with its tracking parts removed.
    Cleaned(String),
    /// A web address with nothing to remove.
    AlreadyClean,
    /// Not a single HTTP(S) address.
    NotUrl,
}

/// Removes the built-in tracking parts from one HTTP(S) address. See [`clean_with`].
pub fn clean(input: &str) -> Outcome {
    clean_with(input, &LinkRules::default())
}

/// Removes tracking query keys, and Amazon's `/ref=` path segments, from one HTTP(S) address,
/// honouring the user's kept, extra and per-site keys. Surrounding whitespace is ignored.
/// Surviving bytes, key order, the port and the fragment are kept as written.
pub fn clean_with(input: &str, rules: &LinkRules) -> Outcome {
    strip(input.trim(), rules)
}

/// [`clean_with`] without trimming: input with any whitespace is `NotUrl`.
pub(crate) fn strip(input: &str, rules: &LinkRules) -> Outcome {
    let Some(host) = web_host(input) else {
        return Outcome::NotUrl;
    };
    let remove = remover(rules, &host);
    let (main, fragment) = input.split_at(input.find('#').unwrap_or(input.len()));
    let (before, query) = main
        .split_once('?')
        .map_or((main, None), |(b, q)| (b, Some(q)));
    let authority = before.find("://").map_or(0, |index| index + 3);
    let path_start = before[authority..]
        .find(['/', '\\'])
        .map_or(before.len(), |index| authority + index);
    let (origin, path) = before.split_at(path_start);
    let mut changed = false;
    let mut path = path.to_owned();
    if is_amazon(&host)
        && remove("ref")
        && path.split('/').any(|segment| segment.starts_with("ref="))
    {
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
        kept = pairs.clone().filter(|pair| !remove(&key(pair))).collect();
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

/// Lowercase host of a single HTTP(S) address with no whitespace or control characters.
pub(crate) fn web_host(input: &str) -> Option<String> {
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

fn remover<'a>(rules: &LinkRules, host: &'a str) -> impl Fn(&str) -> bool + 'a {
    let extra = names(&rules.extra);
    let keep = names(&rules.keep);
    let mut sites = BTreeMap::<_, BTreeSet<_>>::new();
    for (domain, fields) in rules
        .sites
        .split([';', '\n', '\r'])
        .filter_map(|line| line.split_once('='))
    {
        let domain = domain.trim().to_ascii_lowercase();
        if !domain.is_empty() {
            sites.entry(domain).or_default().extend(names(fields));
        }
    }
    let amazon = is_amazon(host);
    move |name| {
        !(keep.contains(name) || name.starts_with("utm_") && keep.contains("utm_*"))
            && (tracker(name, host, amazon)
                || extra.contains(name)
                || sites
                    .iter()
                    .any(|(domain, keys)| is_domain(host, domain) && keys.contains(name)))
    }
}

fn names(fields: &str) -> BTreeSet<String> {
    fields
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|field| !field.is_empty())
        .map(str::to_lowercase)
        .collect()
}

fn tracker(key: &str, host: &str, amazon: bool) -> bool {
    key.starts_with("utm_")
        || GLOBAL.contains(&key)
        || SITES.iter().any(|(domains, keys)| {
            keys.contains(&key) && domains.iter().any(|base| is_domain(host, base))
        })
        || amazon
            && (AMAZON.contains(&key) || key.starts_with("pf_rd_") || key.starts_with("pd_rd_"))
}

fn is_domain(host: &str, base: &str) -> bool {
    host == base
        || host
            .strip_suffix(base)
            .is_some_and(|prefix| prefix.ends_with('.'))
}

/// An Amazon store, bare or behind a shopping subdomain; never AWS or developer sites.
fn is_amazon(host: &str) -> bool {
    let store = host
        .split_once('.')
        .filter(|(sub, _)| AMAZON_SUBDOMAINS.contains(sub))
        .map_or(host, |(_, store)| store);
    AMAZON_STORES.contains(&store)
}

#[cfg(test)]
mod tests;
