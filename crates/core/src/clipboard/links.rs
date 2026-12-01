// Ported from Vorssaint Utils 89d2626 (GPL-3.0-or-later).
// Sources/Vorssaint/Core/URLCleaning.swift.

use std::collections::{BTreeMap, BTreeSet};

use percent_encoding::percent_decode_str;
use serde::{Deserialize, Serialize};
use url::Url;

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
        let host = web_host(input)?;
        let extra = names(&self.extra);
        let keep = names(&self.keep);
        let mut sites = BTreeMap::<_, BTreeSet<_>>::new();
        for (domain, fields) in self
            .sites
            .split([';', '\n', '\r'])
            .filter_map(|line| line.split_once('='))
        {
            let domain = domain.trim().to_ascii_lowercase();
            if !domain.is_empty() {
                sites.entry(domain).or_default().extend(names(fields));
            }
        }
        strip_query(input, |name| {
            let utm = name.starts_with("utm_");
            !(keep.contains(name) || utm && keep.contains("utm_*"))
                && (tracker(name, &host)
                    || extra.contains(name)
                    || sites
                        .iter()
                        .any(|(domain, keys)| is_domain(&host, domain) && keys.contains(name)))
        })
    }
}

/// Validates a single HTTP(S) URL and applies the built-in tracking rules.
pub fn clean_web_link(input: &str) -> Option<String> {
    let host = web_host(input)?;
    Some(strip_query(input, |name| tracker(name, &host)).unwrap_or_else(|| input.to_owned()))
}

pub(super) fn web_host(input: &str) -> Option<String> {
    if input.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return None;
    }
    let (scheme, address) = input.split_once("://")?;
    if !(scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http"))
        || address.starts_with('/')
    {
        return None;
    }
    Some(Url::parse(input).ok()?.host_str()?.to_ascii_lowercase())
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

fn strip_query(input: &str, remove: impl Fn(&str) -> bool) -> Option<String> {
    let (main, fragment) = input
        .find('#')
        .map_or((input, ""), |index| input.split_at(index));
    let (base, query) = main.split_once('?')?;
    let mut kept = Vec::new();
    let mut removed = false;
    for pair in query.split('&') {
        let name = pair.split_once('=').map_or(pair, |(key, _)| key);
        let key = percent_decode_str(name)
            .decode_utf8()
            .unwrap_or(name.into())
            .to_lowercase();
        if remove(&key) {
            removed = true;
        } else {
            kept.push(pair);
        }
    }
    if !removed {
        return None;
    }
    Some(if kept.is_empty() {
        format!("{base}{fragment}")
    } else {
        format!("{base}?{}{fragment}", kept.join("&"))
    })
}

fn names(fields: &str) -> BTreeSet<String> {
    fields
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|field| !field.is_empty())
        .map(str::to_lowercase)
        .collect()
}

fn is_domain(host: &str, base: &str) -> bool {
    host == base
        || host
            .strip_suffix(base)
            .is_some_and(|prefix| prefix.ends_with('.'))
}

fn tracker(name: &str, host: &str) -> bool {
    const GLOBAL: &str = "_ga _gl _hsenc _hsmi __twitter_impression dclid fb_action_ids fb_action_types fb_source fbclid gbraid gclid igshid li_fat_id mc_cid mc_eid mibextid mkt_tok msclkid ref_src ttclid twclid vero_id wbraid yclid";
    let site_keys = if is_domain(host, "youtube.com") || is_domain(host, "youtu.be") {
        "feature kw pp si"
    } else if is_domain(host, "x.com") || is_domain(host, "twitter.com") {
        "cn ref_src ref_url refsrc s src t"
    } else if is_domain(host, "instagram.com") {
        "igsh"
    } else if is_domain(host, "spotify.com") {
        "si"
    } else if is_domain(host, "reddit.com") {
        "$3p $deep_link $original_url _branch_match_id correlation_id rdt ref_campaign ref_source share_id"
    } else if is_domain(host, "tiktok.com") {
        "_d _r _t preview_pb share_app_name share_iid timestamp u_code user_id"
    } else if is_domain(host, "bilibili.com") {
        "bbid broadcast_type buvid from_source from_spmid is_room_feed is_story_h5 msource plat_id refer_from seid session_id share_from share_medium share_plat share_session_id share_source share_tag spm_id_from timestamp ts unique_k up_id vd_source visit_id"
    } else if is_domain(host, "xiaohongshu.com") {
        "app_platform app_version apptime appuid author_share exsource share_from_user_hidden share_id shareredid xhsshare xsec_source"
    } else {
        ""
    };
    name.starts_with("utm_")
        || GLOBAL
            .split_ascii_whitespace()
            .chain(site_keys.split_ascii_whitespace())
            .any(|key| key == name)
}
