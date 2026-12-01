//! Public webpage validation, article extraction, and provider response normalization.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::net::IpAddr;
use std::sync::LazyLock;

use ego_tree::NodeRef;
use regex::Regex;
use scraper::{ElementRef, Html, Node, Selector};
use serde_json::Value;
use thiserror::Error;
use url::{Host, Url};

use super::media::sanitize;
use super::queue::http_url;

const MIN_READABLE: usize = 80;
pub const MAX_HTML: usize = 4 * 1024 * 1024;
pub const TOOL_OUTPUT_LIMIT: usize = 64 * 1024 * 1024;

/// Why a page could not be saved.
#[derive(Clone, Debug, Error, PartialEq, Eq)]
pub enum Error {
    #[error("enter a public HTTP or HTTPS webpage URL without credentials, using port 80 or 443")]
    Address,
    #[error("private and loopback addresses cannot be saved as webpages")]
    Private,
    #[error("the webpage host could not be resolved to a public address")]
    Unresolved,
    #[error("the webpage returned HTTP {0}")]
    Http(u16),
    #[error("the webpage requires sign-in or a browser check")]
    Challenge,
    #[error("the webpage has no readable article")]
    Unreadable,
    #[error("the social post has no readable content")]
    EmptyPost,
    #[error("the response is not a supported webpage or PDF")]
    Unsupported,
    #[error("the webpage exceeded its size limit")]
    Size,
    #[error("the webpage exceeded its load deadline")]
    Timeout,
    #[error("the webpage could not be rendered: {0}")]
    Rendering(String),
}

/// Returns whether a domain is a public-looking, qualified hostname.
pub fn public_domain(host: &str) -> bool {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    host.contains('.')
        && host.split('.').all(|label| {
            !label.is_empty()
                && label
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
        })
        && ![".localhost", ".local", ".internal", ".lan", ".home.arpa"]
            .iter()
            .any(|suffix| host.ends_with(suffix))
}

/// Rejects private, documentation, reserved and IPv4-embedding addresses.
pub fn public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            let value = u32::from(ip);
            const EXCLUDED: &[(u32, u32)] = &[
                (0x0000_0000, 8),
                (0x0a00_0000, 8),
                (0x6440_0000, 10),
                (0x7f00_0000, 8),
                (0xa9fe_0000, 16),
                (0xac10_0000, 12),
                (0xc000_0000, 24),
                (0xc000_0200, 24),
                (0xc058_6300, 24),
                (0xc0a8_0000, 16),
                (0xc612_0000, 15),
                (0xc633_6400, 24),
                (0xcb00_7100, 24),
                (0xe000_0000, 3),
            ];
            !EXCLUDED
                .iter()
                .any(|&(network, bits)| value >> (32 - bits) == network >> (32 - bits))
        }
        IpAddr::V6(ip) => {
            let [a, b, c, ..] = ip.segments();
            a & 0xe000 == 0x2000
                && a != 0x2002
                && !(a == 0x3fff && b & 0xf000 == 0)
                && !(a == 0x2001 && (b < 0x0200 || b == 0x0db8))
                && !(a == 0x2001 && b == 0 && c == 0)
        }
    }
}

/// Validates scheme, credentials, port and host for the public webpage renderer.
pub fn public_url(raw: &str) -> Result<Url, Error> {
    let url = http_url(raw).ok_or(Error::Address)?;
    if !matches!(url.port_or_known_default(), Some(80 | 443)) {
        return Err(Error::Address);
    }
    match url.host() {
        Some(Host::Domain(host)) if public_domain(host) => Ok(url),
        _ => Err(Error::Private),
    }
}

/// Rejects an empty or mixed public/private DNS answer before opening a connection.
pub fn validate_resolution(addresses: &[IpAddr]) -> Result<(), Error> {
    if addresses.is_empty() {
        return Err(Error::Unresolved);
    }
    if addresses.iter().copied().any(|ip| !public_ip(ip)) {
        return Err(Error::Private);
    }
    Ok(())
}

/// A normalized readable article for a staged Markdown save.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Article {
    pub title: String,
    pub author: String,
    pub published: Option<String>,
    pub body: String,
}

impl Article {
    /// Returns a sanitized name capped at 200 UTF-8 bytes.
    pub fn filename(&self) -> String {
        let name = sanitize(&format!("{} - {}", self.author, self.title), 200);
        if name.trim_matches([' ', '-']).is_empty() {
            "article".into()
        } else {
            name
        }
    }

    /// Writes quoted front matter, retaining the original copied URL.
    pub fn markdown(&self, source: &str, saved_day: &str) -> String {
        let mut output = format!(
            "---\ntitle: {}\nauthor: {}\nsource: {}\n",
            quote(&self.title),
            quote(&self.author),
            quote(source)
        );
        if let Some(day) = self.published.as_deref().and_then(publication_day) {
            let _ = writeln!(output, "published: {day}");
        }
        let _ = writeln!(
            output,
            "saved: {}\ntype: article\n---\n",
            publication_day(saved_day).unwrap_or("")
        );
        let heading = format!("# {}", escape_markdown(&self.title));
        let body = self.body.trim();
        if body.lines().next() != Some(heading.as_str()) {
            let _ = writeln!(output, "{heading}\n");
        }
        output.push_str(body);
        output.push('\n');
        output
    }
}

pub(super) fn quote(text: &str) -> String {
    serde_json::Value::String(text.to_owned()).to_string()
}

fn publication_day(text: &str) -> Option<&str> {
    let day = text.get(..10)?;
    let bytes = day.as_bytes();
    if bytes[4] != b'-'
        || bytes[7] != b'-'
        || !bytes
            .iter()
            .enumerate()
            .all(|(i, b)| matches!(i, 4 | 7) || b.is_ascii_digit())
    {
        return None;
    }
    let year: u32 = day[..4].parse().ok()?;
    let month: u32 = day[5..7].parse().ok()?;
    let date: u32 = day[8..].parse().ok()?;
    let max = match month {
        2 if year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400)) => {
            29
        }
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        1..=12 => 31,
        _ => return None,
    };
    (year > 0 && (1..=max).contains(&date)).then_some(day)
}

static METADATA: LazyLock<Selector> = LazyLock::new(|| selector("meta[content]"));
static HEADINGS: LazyLock<Selector> = LazyLock::new(|| selector("h1, title"));
static PRIMARY: LazyLock<Selector> = LazyLock::new(|| selector("article, main, [role=main]"));
static FALLBACK: LazyLock<Selector> = LazyLock::new(|| selector("section, div, body"));
static PASSWORD: LazyLock<Selector> = LazyLock::new(|| selector("input[type=password]"));

fn selector(value: &str) -> Selector {
    Selector::parse(value).expect("built-in article selector is valid")
}

/// Selects a readable article and converts it without requesting or executing page resources.
pub fn extract(html: &str, loaded: &Url) -> Result<Article, Error> {
    if html.chars().count() > MAX_HTML {
        return Err(Error::Size);
    }
    let document = Html::parse_document(html);
    let metadata: HashMap<_, _> = document
        .select(&METADATA)
        .filter_map(|element| {
            let key = element.attr("property").or_else(|| element.attr("name"))?;
            Some((key.to_ascii_lowercase(), element.attr("content")?.trim()))
        })
        .collect();
    let meta = |keys: &[&str]| {
        keys.iter()
            .find_map(|key| metadata.get(*key).filter(|v| !v.is_empty()))
            .copied()
    };
    let host = loaded.host_str().unwrap_or("");
    let fallback_title = document
        .select(&HEADINGS)
        .map(|el| el.text().collect::<String>())
        .find(|value| !value.trim().is_empty())
        .unwrap_or_else(|| host.into());
    let title = meta(&["og:title", "twitter:title"])
        .unwrap_or(&fallback_title)
        .trim();
    let lower = title.to_ascii_lowercase();
    if [
        "just a moment",
        "verify you are human",
        "access denied",
        "checking your browser",
        "sign in",
        "log in",
    ]
    .iter()
    .any(|value| lower == *value || lower.starts_with(&format!("{value} ")))
        || (document.select(&PASSWORD).next().is_some() && lower.contains("sign in"))
    {
        return Err(Error::Challenge);
    }
    let best = |selector| {
        document
            .select(selector)
            .map(|el| (el, score(*el, 0)))
            .filter(|(_, score)| *score >= MIN_READABLE)
            .max_by_key(|(_, score)| *score)
            .map(|(el, _)| el)
    };
    let article = best(&PRIMARY)
        .or_else(|| best(&FALLBACK))
        .ok_or(Error::Unreadable)?;
    let body = render(*article, loaded, 0).trim().to_owned();
    if body.chars().count() < MIN_READABLE {
        return Err(Error::Unreadable);
    }
    Ok(Article {
        title: title.into(),
        author: meta(&["author", "article:author", "og:site_name"])
            .unwrap_or(host)
            .into(),
        published: meta(&["article:published_time", "datepublished", "date"]).map(str::to_owned),
        body,
    })
}

/// Converts sanitized article markup from the platform renderer to Markdown.
pub fn markdown_body(html: &str, base: &Url) -> Result<String, Error> {
    if html.chars().count() > MAX_HTML {
        return Err(Error::Size);
    }
    let fragment = Html::parse_fragment(html);
    let body = render(*fragment.root_element(), base, 0).trim().to_owned();
    if body.is_empty() {
        Err(Error::Unreadable)
    } else {
        Ok(body)
    }
}

fn score(node: NodeRef<'_, Node>, depth: usize) -> usize {
    if depth > 128 {
        return 0;
    }
    if ElementRef::wrap(node).is_some_and(ignored) {
        return 0;
    }
    match node.value() {
        Node::Text(text) => text.trim().chars().count(),
        _ => node.children().map(|child| score(child, depth + 1)).sum(),
    }
}

fn ignored(el: ElementRef<'_>) -> bool {
    let name = el.value().name();
    if matches!(
        name,
        "script"
            | "noscript"
            | "style"
            | "nav"
            | "aside"
            | "footer"
            | "form"
            | "button"
            | "input"
            | "select"
            | "textarea"
            | "svg"
            | "iframe"
            | "template"
            | "object"
            | "embed"
    ) {
        return true;
    }
    el.attr("hidden").is_some()
        || el.attr("aria-hidden") == Some("true")
        || el.attr("style").is_some_and(|style| {
            let style: String = style.chars().filter(|c| !c.is_whitespace()).collect();
            style.contains("display:none") || style.contains("visibility:hidden")
        })
        || ["class", "id", "role"].iter().any(|key| {
            el.attr(key).is_some_and(|value| {
                value.split_ascii_whitespace().any(|token| {
                    matches!(
                        token.to_ascii_lowercase().as_str(),
                        "advertisement"
                            | "advert"
                            | "ad"
                            | "ads"
                            | "share"
                            | "social-share"
                            | "navigation"
                            | "cookie-banner"
                    )
                })
            })
        })
}

fn target(base: &Url, link: &str, image: bool) -> Option<String> {
    let url = base.join(link).ok()?;
    (matches!(url.scheme(), "http" | "https")
        || (!image && matches!(url.scheme(), "mailto" | "tel")))
    .then(|| url.as_str().replace('<', "%3C").replace('>', "%3E"))
}

fn escape_markdown(text: &str) -> String {
    let mut output = String::new();
    for char in text.chars() {
        match char {
            '<' => output.push_str("&lt;"),
            '>' => output.push_str("&gt;"),
            '&' => output.push_str("&amp;"),
            '[' | ']' | '*' | '_' | '`' | '\\' => {
                output.push('\\');
                output.push(char);
            }
            _ => output.push(char),
        }
    }
    output
}

fn render(node: NodeRef<'_, Node>, base: &Url, depth: usize) -> String {
    if depth > 128 {
        return String::new();
    }
    let Some(el) = ElementRef::wrap(node) else {
        return match node.value() {
            Node::Text(text) => {
                let mut value =
                    escape_markdown(&text.split_whitespace().collect::<Vec<_>>().join(" "));
                if text.starts_with(char::is_whitespace) {
                    value.insert(0, ' ');
                }
                if !value.ends_with(' ') && text.ends_with(char::is_whitespace) {
                    value.push(' ');
                }
                value
            }
            _ => node
                .children()
                .map(|child| render(child, base, depth + 1))
                .collect(),
        };
    };
    if ignored(el) {
        return String::new();
    }
    let name = el.value().name();
    let children = || {
        node.children()
            .map(|child| render(child, base, depth + 1))
            .collect::<String>()
    };
    match name {
        "img" => el
            .attr("src")
            .and_then(|src| target(base, src, true))
            .map_or_else(String::new, |url| {
                format!(
                    "![{}](<{url}>)",
                    escape_markdown(el.attr("alt").unwrap_or(""))
                )
            }),
        "a" => {
            let body = children();
            el.attr("href")
                .and_then(|src| target(base, src, false))
                .map_or_else(|| body.clone(), |url| format!("[{}](<{url}>)", body.trim()))
        }
        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
            let level = usize::from(name.as_bytes()[1] - b'0');
            format!("\n\n{} {}\n\n", "#".repeat(level), children().trim())
        }
        "em" | "i" => format!("*{}*", children().trim()),
        "strong" | "b" => format!("**{}**", children().trim()),
        "del" | "s" => format!("~~{}~~", children().trim()),
        "br" => "  \n".into(),
        "hr" => "\n\n---\n\n".into(),
        "p" | "div" | "section" | "article" | "main" => format!("\n\n{}\n\n", children().trim()),
        "blockquote" => format!("\n\n{}\n\n", quoted(&children(), 1)),
        "code" => {
            let code = el.text().collect::<String>();
            let fence = code_fence(&code, 1);
            format!("{fence} {code} {fence}")
        }
        "pre" => {
            let code = el.text().collect::<String>();
            let fence = code_fence(&code, 3);
            format!("\n\n{fence}\n{}\n{fence}\n\n", code.trim_end_matches('\n'))
        }
        "ul" | "ol" => {
            let mut rows = Vec::new();
            for (index, item) in el
                .child_elements()
                .filter(|child| child.value().name() == "li")
                .enumerate()
            {
                let body = render(*item, base, depth + 1);
                let label = if name == "ul" {
                    "-".into()
                } else {
                    format!("{}.", index + 1)
                };
                rows.push(format!("{label} {}", body.trim().replace('\n', "\n  ")));
            }
            format!("\n\n{}\n\n", rows.join("\n"))
        }
        "table" => table(el, base, depth),
        _ => children(),
    }
}

fn code_fence(code: &str, min: usize) -> String {
    let runs = code.split(|c| c != '`').map(str::len);
    "`".repeat(min.max(runs.max().unwrap_or(0) + 1))
}

fn table(table: ElementRef<'_>, base: &Url, depth: usize) -> String {
    static ROW: LazyLock<Selector> = LazyLock::new(|| selector("tr"));
    let mut rows: Vec<_> = table
        .select(&ROW)
        .map(|row| {
            row.child_elements()
                .filter(|cell| matches!(cell.value().name(), "th" | "td"))
                .map(|cell| {
                    render(*cell, base, depth + 1)
                        .trim()
                        .replace('|', "\\|")
                        .replace('\n', " ")
                })
                .collect::<Vec<_>>()
        })
        .filter(|row| !row.is_empty())
        .collect();
    let Some(columns) = rows.iter().map(Vec::len).max() else {
        return String::new();
    };
    rows.insert(1, vec!["---".into(); columns]);
    let rows = rows
        .into_iter()
        .map(|mut row| {
            row.resize(columns, String::new());
            format!("| {} |", row.join(" | "))
        })
        .collect::<Vec<_>>();
    format!("\n\n{}\n\n", rows.join("\n"))
}

fn quoted(text: &str, depth: usize) -> String {
    let prefix = "> ".repeat(depth.min(6));
    text.trim()
        .lines()
        .map(|line| format!("{prefix}{line}").trim_end().to_owned())
        .collect::<Vec<_>>()
        .join("\n")
}

/// The social API to try before a normal webpage load.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Site {
    X,
    Reddit,
    HackerNews,
    LinkedIn,
}

/// Returns rsrc arguments for matching public discussion URLs.
pub fn social(source: &Url) -> Option<(Site, Vec<String>)> {
    let host = source.host_str()?;
    let path = source.path();
    let subdomain = |domain| {
        host == domain
            || host
                .strip_suffix(domain)
                .is_some_and(|part| part.ends_with('.'))
    };
    let link = source.as_str();
    let (site, args): (_, &[&str]) = if x_host(host) && path.contains("/status/") {
        (Site::X, &["x", "thread", link])
    } else if subdomain("reddit.com") && path.contains("/comments/") {
        (
            Site::Reddit,
            &[
                "reddit",
                "read",
                link,
                "--comments",
                "50",
                "--backend",
                "arctic-shift",
            ],
        )
    } else if host == "news.ycombinator.com" && path == "/item" {
        (Site::HackerNews, &["hn", "read", link, "--comments", "50"])
    } else if subdomain("linkedin.com")
        && (path.starts_with("/posts/") || path.starts_with("/feed/update/"))
    {
        (Site::LinkedIn, &["linkedin", "read", link])
    } else {
        return None;
    };
    Some((site, args.iter().map(|arg| (*arg).into()).collect()))
}

fn x_host(host: &str) -> bool {
    let host = host
        .strip_prefix("www.")
        .or_else(|| host.strip_prefix("mobile."))
        .unwrap_or(host);
    matches!(host, "x.com" | "twitter.com")
}

/// Returns the public API endpoint for a handle-based X status or article.
pub fn x_endpoint(source: &Url) -> Option<String> {
    if !x_host(source.host_str()?) {
        return None;
    }
    let mut path = source
        .path_segments()?
        .filter(|segment| !segment.is_empty())
        .collect::<Vec<_>>();
    if path.starts_with(&["i", "web", "status"]) {
        path.remove(1);
    }
    let [username, kind, status, ..] = path.as_slice() else {
        return None;
    };
    if (username.eq_ignore_ascii_case("i") && *kind != "status")
        || username.len() > 15
        || !username
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'_')
        || !matches!(*kind, "status" | "statuses" | "article")
        || status.len() > 20
        || !status.bytes().all(|c| c.is_ascii_digit())
    {
        return None;
    }
    Some(format!(
        "https://api.fxtwitter.com/{username}/status/{status}"
    ))
}

/// Validates and converts an rsrc thread, returning None to fall through.
pub fn social_reply(bytes: &[u8], site: Site, source: &Url) -> Option<Article> {
    let root: Value = serde_json::from_slice(bytes).ok()?;
    if root["ok"].as_bool() != Some(true) {
        return None;
    }
    let items = root["items"].as_array()?;
    let first = items.first()?;
    let body = if site == Site::X {
        if items.len() < 2 {
            return None;
        }
        items
            .iter()
            .map(social_post)
            .filter(|item| !item.is_empty())
            .collect::<Vec<_>>()
            .join("\n\n")
    } else {
        discussion(first, &items[1..], site)
    };
    article_from_item(first, source, body)
}

fn article_from_item(item: &Value, source: &Url, body: String) -> Option<Article> {
    if body.trim().is_empty() {
        return None;
    }
    let host = source.host_str()?;
    let title = text(&item["title"])
        .map(str::to_owned)
        .or_else(|| headline(text(&item["text"])?))
        .unwrap_or_else(|| host.into());
    Some(Article {
        title,
        author: text(&item["author"]).unwrap_or(host).into(),
        published: text(&item["published_at"]).map(str::to_owned),
        body,
    })
}

fn headline(text: &str) -> Option<String> {
    let line = text.lines().map(str::trim).find(|line| !line.is_empty())?;
    if line.chars().count() <= 80 {
        return Some(line.into());
    }
    let cut: String = line.chars().take(80).collect();
    Some(format!(
        "{}…",
        cut.rsplit_once(' ')
            .map_or(cut.as_str(), |(prefix, _)| prefix)
    ))
}

fn text(value: &Value) -> Option<&str> {
    value
        .as_str()
        .map(str::trim)
        .filter(|text| !text.is_empty())
}

fn web_media(value: &Value) -> Option<String> {
    let url = http_url(text(value)?)?;
    (url.scheme() == "https")
        .then(|| format!("<{}>", url.as_str().replace('<', "%3C").replace('>', "%3E")))
}

fn markdown_safe(text: &str) -> String {
    static DEFINITIONS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?m)^( {0,3})\[([^\]\n]*\]:)").expect("markdown definition pattern is valid")
    });
    let text = text.replace('<', "&lt;");
    let text = DEFINITIONS.replace_all(&text, r"$1\[$2");
    let mut result = String::new();
    let mut pieces = text.split("](");
    result.push_str(pieces.next().unwrap_or(""));
    for piece in pieces {
        let target = piece
            .trim_start()
            .strip_prefix("&lt;")
            .unwrap_or(piece.trim_start());
        if ["https://", "http://", "mailto:", "#"]
            .iter()
            .any(|prefix| target.starts_with(prefix))
            || (target.starts_with('/') && !target.starts_with("//"))
        {
            result.push_str("](");
        } else {
            result.push_str("]\\(");
        }
        result.push_str(piece);
    }
    result
}

fn plain_lines(text: &str) -> String {
    let escaped = markdown_safe(text);
    let lines: Vec<_> = escaped.lines().map(str::trim).collect();
    lines
        .windows(2)
        .map(|pair| {
            if !pair[0].is_empty() && !pair[1].is_empty() {
                format!("{}  \n", pair[0])
            } else {
                format!("{}\n", pair[0])
            }
        })
        .chain(lines.last().map(|line| (*line).to_owned()))
        .collect()
}

fn social_post(item: &Value) -> String {
    let raw = &item["raw"];
    let mut parts = Vec::new();
    if let Some(body) = text(&item["text"]) {
        parts.push(plain_lines(body));
    }
    media(&raw["media"], &mut parts);
    let quote = &raw["quoted"];
    let mut quote_parts = Vec::new();
    if let Some(author) = text(&quote["author"]).filter(|author| {
        author.len() <= 15
            && author
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_')
    }) {
        let handle = text(&quote["id"])
            .filter(|id| id.len() <= 20 && id.bytes().all(|b| b.is_ascii_digit()))
            .map_or_else(
                || format!("@{author}"),
                |id| format!("[@{author}](https://x.com/{author}/status/{id})"),
            );
        quote_parts.push(handle);
    }
    if let Some(body) = text(&quote["text"]) {
        quote_parts.push(plain_lines(body));
    }
    media(&quote["media"], &mut quote_parts);
    if !quote_parts.is_empty() {
        parts.push(quoted(&quote_parts.join("\n\n"), 1));
    }
    parts.join("\n\n")
}

fn media(items: &Value, parts: &mut Vec<String>) {
    if let Some(items) = items.as_array() {
        for item in items {
            if let Some(url) = web_media(&item["url"]) {
                parts.push(if item["type"] == "photo" {
                    format!("![]({url})")
                } else {
                    url
                });
            }
        }
    }
}

fn identity(comment: &Value) -> (Option<String>, Option<String>) {
    let raw = &comment["raw"];
    if let Some(attrs) = raw["attrs"].as_object() {
        return (
            attrs.get("thingid").and_then(text).map(str::to_owned),
            attrs.get("parentid").and_then(text).map(str::to_owned),
        );
    }
    let item = &raw["item"];
    (
        item["id"].as_i64().map(|id| id.to_string()),
        item["parent_id"].as_i64().map(|id| id.to_string()),
    )
}

fn discussion(post: &Value, comments: &[Value], site: Site) -> String {
    let prose = |value: &Value| {
        text(value).map(|body| {
            if site == Site::LinkedIn {
                plain_lines(body)
            } else {
                markdown_safe(body)
            }
        })
    };
    let mut parts: Vec<_> = [web_media(&post["raw"]["item"]["url"]), prose(&post["text"])]
        .into_iter()
        .flatten()
        .collect();
    let keys: Vec<_> = comments.iter().map(identity).collect();
    let known: HashSet<_> = keys.iter().filter_map(|(id, _)| id.as_deref()).collect();
    let mut children = HashMap::<&str, Vec<usize>>::new();
    let mut roots = Vec::new();
    for (index, (id, parent)) in keys.iter().enumerate() {
        if let Some(parent) = parent
            .as_deref()
            .filter(|parent| Some(*parent) != id.as_deref() && known.contains(parent))
        {
            children.entry(parent).or_default().push(index);
        } else {
            roots.push(index);
        }
    }
    let mut ordered = Vec::new();
    let mut seen = HashSet::new();
    let mut pending: Vec<_> = roots.into_iter().rev().map(|index| (index, 0)).collect();
    while let Some((index, depth)) = pending.pop() {
        if !seen.insert(index) {
            continue;
        }
        ordered.push((index, depth));
        if let Some(ids) = keys[index].0.as_deref().and_then(|id| children.get(id)) {
            pending.extend(ids.iter().rev().map(|id| (*id, depth + 1)));
        }
    }
    ordered.extend(
        (0..comments.len())
            .filter(|index| !seen.contains(index))
            .map(|index| (index, 0)),
    );
    let replies: Vec<_> = ordered
        .into_iter()
        .filter_map(|(index, depth)| {
            let comment = &comments[index];
            let body = prose(&comment["text"])?;
            let author = text(&comment["author"])
                .map(markdown_safe)
                .unwrap_or_else(|| "[deleted]".into());
            let published = text(&comment["published_at"]).and_then(|text| text.get(..10));
            let date = published.map_or_else(String::new, |date| format!(" · {date}"));
            let entry = format!("**{author}**{date}\n\n{body}");
            Some(if depth == 0 {
                entry
            } else {
                quoted(&entry, depth)
            })
        })
        .collect();
    if !replies.is_empty() {
        parts.push("## Comments".into());
        parts.extend(replies);
    }
    parts.join("\n\n")
}

/// Validates a local firecrawl PDF result and distinguishes private-address refusals.
pub fn pdf_reply(bytes: &[u8], source: &Url, success: bool) -> Result<Article, Error> {
    let root: Value = serde_json::from_slice(bytes).map_err(|_| Error::Unsupported)?;
    if root["success"] != true {
        return Err(if root["code"] == "BLOCKED_TARGET" {
            Error::Private
        } else {
            Error::Unsupported
        });
    }
    let page = &root["data"];
    let meta = &page["metadata"];
    let body = text(&page["markdown"]).ok_or(Error::Unsupported)?;
    if !success
        || page["blocked"] == true
        || text(&page["warning"]).is_some()
        || !text(&meta["contentType"]).is_some_and(pdf_type)
        || !meta["statusCode"]
            .as_u64()
            .is_some_and(|status| (200..300).contains(&status))
        || body.chars().count() < MIN_READABLE
    {
        return Err(Error::Unsupported);
    }
    let host = source.host_str().ok_or(Error::Address)?;
    let headings: Vec<_> = body
        .lines()
        .filter_map(|line| {
            let level = line.bytes().take_while(|byte| *byte == b'#').count();
            let title = line
                .get(level..)?
                .strip_prefix(' ')?
                .trim_matches([' ', '#']);
            ((1..=6).contains(&level) && !title.is_empty()).then_some((level, title))
        })
        .collect();
    let title = text(&meta["title"])
        .or_else(|| {
            headings
                .iter()
                .find(|(level, _)| *level <= 2)
                .or_else(|| headings.first())
                .map(|(_, title)| *title)
        })
        .unwrap_or(host);
    Ok(Article {
        title: title.into(),
        author: text(&meta["author"]).unwrap_or(host).into(),
        published: text(&meta["publishedTime"])
            .or_else(|| text(&meta["article:published_time"]))
            .map(str::to_owned),
        body: markdown_safe(body),
    })
}

/// Checks a PDF content type with optional MIME parameters.
pub fn pdf_type(mime: &str) -> bool {
    mime.split(';')
        .next()
        .is_some_and(|mime| mime.trim().eq_ignore_ascii_case("application/pdf"))
}

/// Converts an FxTwitter article, post, media or quoted post into an article.
pub fn x_reply(bytes: &[u8], source: &Url) -> Result<Article, Error> {
    let root: Value = serde_json::from_slice(bytes).map_err(|_| Error::EmptyPost)?;
    if let Some(status) = root["code"].as_u64().filter(|status| *status != 200) {
        return Err(Error::Http(u16::try_from(status).unwrap_or(500)));
    }
    let tweet = &root["tweet"];
    let article = &tweet["article"];
    let author = text(&tweet["author"]["name"])
        .or_else(|| text(&tweet["author"]["screen_name"]))
        .unwrap_or("X");
    let title = headline(text(&tweet["text"]).unwrap_or(""))
        .unwrap_or_else(|| format!("Post {}", text(&tweet["id"]).unwrap_or("")));
    let published = tweet["created_timestamp"]
        .as_i64()
        .and_then(|seconds| chrono::DateTime::<chrono::Utc>::from_timestamp(seconds, 0))
        .map(|date| date.format("%Y-%m-%d").to_string());

    if let Some(body) = x_article(article, source) {
        return Ok(Article {
            title: text(&article["title"]).map_or(title, str::to_owned),
            author: author.into(),
            published,
            body,
        });
    }
    let mut parts = Vec::new();
    x_post(tweet, &mut parts);
    let quote = &tweet["quote"];
    let mut quoted_post = Vec::new();
    x_post(quote, &mut quoted_post);
    if !quoted_post.is_empty() {
        let author = text(&quote["author"]["name"]).or_else(|| text(&quote["url"]));
        if let Some(author) = author {
            let author = escape_markdown(author);
            let attribution =
                web_media(&quote["url"]).map_or(author.clone(), |url| format!("[{author}]({url})"));
            quoted_post.insert(0, attribution);
        }
        parts.push(quoted(&quoted_post.join("\n\n"), 1));
    }
    if parts.is_empty() {
        return Err(Error::EmptyPost);
    }
    Ok(Article {
        title,
        author: author.into(),
        published,
        body: parts.join("\n\n"),
    })
}

fn x_article(article: &Value, source: &Url) -> Option<String> {
    let content = &article["content"];
    let blocks = content["blocks"].as_array()?;
    let mut entities = HashMap::new();
    for entry in content["entity_map"].as_array().into_iter().flatten() {
        if let Some(key) = json_key(&entry["key"]) {
            entities.entry(key).or_insert(&entry["value"]);
        }
    }
    let images: HashMap<_, _> = article["media_entities"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            Some((
                json_key(&entry["media_id"])?,
                text(&entry["media_info"]["original_img_url"])?,
            ))
        })
        .collect();
    let mut html = String::new();
    let mut list = None;
    for block in blocks {
        let kind = block["type"].as_str().unwrap_or("");
        let next = match kind {
            "unordered-list-item" => Some("ul"),
            "ordered-list-item" => Some("ol"),
            _ => None,
        };
        if next != list {
            if let Some(list) = list {
                let _ = write!(html, "</{list}>");
            }
            if let Some(next) = next {
                let _ = write!(html, "<{next}>");
            }
            list = next;
        }
        let tag = match kind {
            "header-one" => "h2",
            "header-two" => "h3",
            "header-three" => "h4",
            "unordered-list-item" | "ordered-list-item" => "li",
            "blockquote" => "blockquote",
            "code-block" => {
                let _ = write!(
                    html,
                    "<pre><code>{}</code></pre>",
                    escape_html(block["text"].as_str().unwrap_or(""))
                );
                continue;
            }
            "atomic" => {
                html.push_str(&x_atomic(block, &entities, &images));
                continue;
            }
            _ => "p",
        };
        let _ = write!(html, "<{tag}>{}</{tag}>", x_inline(block, &entities));
        if html.len() > MAX_HTML * 4 {
            return None;
        }
    }
    if let Some(list) = list {
        let _ = write!(html, "</{list}>");
    }
    markdown_body(&html, source).ok()
}

fn json_key(value: &Value) -> Option<String> {
    value
        .as_str()
        .map(str::to_owned)
        .or_else(|| value.as_i64().map(|number| number.to_string()))
}

fn x_atomic(
    block: &Value,
    entities: &HashMap<String, &Value>,
    images: &HashMap<String, &str>,
) -> String {
    let entity =
        json_key(&block["entity_ranges"][0]["key"]).and_then(|key| entities.get(&key).copied());
    let Some(entity) = entity else {
        return x_paragraph(&block["text"]);
    };
    let data = &entity["data"];
    match entity["type"].as_str() {
        Some("MEDIA") => {
            let alt = escape_html(text(&data["caption"]).unwrap_or(""));
            data["media_items"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|item| {
                    let key = json_key(&item["media_id"])?;
                    let url = escape_html(images.get(&key)?);
                    Some(format!("<p><img alt=\"{alt}\" src=\"{url}\"></p>"))
                })
                .collect()
        }
        Some("DIVIDER") => "<hr>".into(),
        Some("TWEET") => json_key(&data["tweet_id"]).map_or_else(String::new, |id| {
            let link = format!("https://x.com/i/status/{}", escape_html(&id));
            format!("<p><a href=\"{link}\">{link}</a></p>")
        }),
        Some("MARKDOWN") => {
            let content = text(&data["markdown"]).unwrap_or("");
            if let Some((_, code)) = content
                .strip_prefix("```")
                .and_then(|value| value.split_once('\n'))
            {
                let code = code.strip_suffix("```").unwrap_or(code).trim_end();
                format!("<pre><code>{}</code></pre>", escape_html(code))
            } else {
                x_paragraph(&data["markdown"])
            }
        }
        _ => x_paragraph(&block["text"]),
    }
}

fn x_paragraph(value: &Value) -> String {
    text(value).map_or_else(String::new, |text| {
        format!("<p>{}</p>", escape_html(text).replace('\n', "<br>"))
    })
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Style<'a> {
    bold: bool,
    italic: bool,
    link: Option<&'a str>,
}

fn x_inline(block: &Value, entities: &HashMap<String, &Value>) -> String {
    let body = block["text"].as_str().unwrap_or("");
    let units: Vec<_> = body.encode_utf16().collect();
    let mut styles = vec![Style::default(); units.len()];
    let range = |value: &Value| {
        let offset = value["offset"].as_i64().unwrap_or(0);
        let len = value["length"].as_i64().unwrap_or(0);
        let max = i64::try_from(units.len()).unwrap_or(i64::MAX);
        let start = offset.clamp(0, max);
        start as usize..offset.saturating_add(len).clamp(start, max) as usize
    };
    for style in block["inline_style_ranges"]
        .as_array()
        .into_iter()
        .flatten()
    {
        for index in range(style) {
            styles[index].bold |= style["style"] == "Bold";
            styles[index].italic |= style["style"] == "Italic";
        }
    }
    for style in block["entity_ranges"].as_array().into_iter().flatten() {
        if let Some(entity) = json_key(&style["key"]).and_then(|key| entities.get(&key))
            && entity["type"] == "LINK"
        {
            for index in range(style) {
                styles[index].link = text(&entity["data"]["url"]);
            }
        }
    }
    let mut result = String::new();
    let mut start = 0;
    for group in styles.chunk_by(|a, b| a == b) {
        let end = start + group.len();
        let style = group[0];
        let run = String::from_utf16_lossy(&units[start..end]);
        let body = run.trim();
        if body.is_empty() {
            result.push_str(&escape_html(&run).replace('\n', "<br>"));
        } else {
            let leading = run.len() - run.trim_start().len();
            let trailing = leading + body.len();
            result.push_str(&escape_html(&run[..leading]).replace('\n', "<br>"));
            let mut styled = escape_html(body).replace('\n', "<br>");
            if style.italic {
                styled = format!("<em>{styled}</em>");
            }
            if style.bold {
                styled = format!("<strong>{styled}</strong>");
            }
            if let Some(link) = style.link {
                styled = format!("<a href=\"{}\">{styled}</a>", escape_html(link));
            }
            result.push_str(&styled);
            result.push_str(&escape_html(&run[trailing..]).replace('\n', "<br>"));
        }
        start = end;
    }
    result
}

fn escape_html(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn x_post(tweet: &Value, parts: &mut Vec<String>) {
    if let Some(body) = text(&tweet["text"]) {
        parts.push(plain_lines(body));
    }
    media(&tweet["media"]["all"], parts);
    for group in ["photos", "videos"] {
        if tweet["media"]["all"].is_array() {
            break;
        }
        if let Some(items) = tweet["media"][group].as_array() {
            for item in items {
                if let Some(url) = web_media(&item["url"]) {
                    parts.push(if group == "photos" {
                        format!("![]({url})")
                    } else {
                        url
                    });
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn public_reader_rejects_mixed_answers_and_non_web_addresses() {
        for url in [
            "https://127.0.0.1/x",
            "https://[::1]/x",
            "https://user@example.com/",
            "https://example.com:8080",
            "http://intranet/",
            "http://printer.local/",
            "http://2130706433/",
            "file:///tmp/no",
        ] {
            assert!(public_url(url).is_err(), "{url}");
        }
        let public = "8.8.8.8".parse().unwrap();
        assert_eq!(validate_resolution(&[public]), Ok(()));
        assert_eq!(validate_resolution(&[]), Err(Error::Unresolved));
        assert_eq!(
            validate_resolution(&[public, "192.168.1.1".parse().unwrap()]),
            Err(Error::Private)
        );
        assert!(!public_ip("2001:db8::1".parse().unwrap()));
        assert!(!public_ip("2002:7f00:1::1".parse().unwrap()));
    }

    #[test]
    fn extracts_article_and_resolves_links_without_chrome() {
        let base = public_url("https://example.com/blog/post").unwrap();
        let html = r#"<html><head><title>Article</title><meta name="author" content="Author">
            <meta property="article:published_time" content="2024-02-29T04:05:06Z"></head>
            <body><nav>Navigation words</nav><main><h1>Article</h1>
            <p>A paragraph with enough genuinely readable words to be used in a fixture for the article reader.
            Here are more words and a <a href="../page">link</a> plus an <a href="javascript:alert(1)">unsafe link</a>.</p>
            <button>Delete</button><p hidden>Hidden words</p>
            <table><tr><th>One</th><th>Two</th></tr><tr><td>A</td><td>B</td></tr></table>
            <img src="/image.png" alt="Example"></main></body></html>"#;
        let article = extract(html, &base).unwrap();
        let output = article.markdown("https://example.com/copied", "2026-01-03");
        for expected in [
            "source: \"https://example.com/copied\"",
            "published: 2024-02-29",
            "[link](<https://example.com/page>)",
            "![Example](<https://example.com/image.png>)",
            "| A | B |",
        ] {
            assert!(output.contains(expected), "{expected} in {output}");
        }
        assert_eq!(output.matches("# Article").count(), 1);
        assert!(!output.contains("javascript:"));
        assert!(!output.contains("Hidden words"));
        assert_eq!(
            extract("<title>Just a moment</title>", &base),
            Err(Error::Challenge)
        );
        assert_eq!(
            extract("<article>short</article>", &base),
            Err(Error::Unreadable)
        );
    }

    #[test]
    fn social_reply_keeps_child_order_and_flattens_cycles() {
        let source = public_url("https://news.ycombinator.com/item?id=1").unwrap();
        let thread = json!({"ok":true,"items":[
            {"title":"Story","text":"Article text"},
            {"author":"Child","text":"child","raw":{"item":{"id":3,"parent_id":2}}},
            {"author":"Parent","text":"parent","raw":{"item":{"id":2,"parent_id":1}}},
            {"author":"Cycle","text":"cycle","raw":{"item":{"id":4,"parent_id":5}}},
            {"author":"Cycle","text":"cycle","raw":{"item":{"id":5,"parent_id":4}}},
        ]});
        let article = social_reply(
            &serde_json::to_vec(&thread).unwrap(),
            Site::HackerNews,
            &source,
        )
        .unwrap();
        assert!(
            article.body.find("**Parent**").unwrap() < article.body.find("> **Child**").unwrap()
        );
        assert_eq!(
            article
                .body
                .lines()
                .filter(|line| *line == "**Cycle**")
                .count(),
            2
        );
        let x = public_url("https://x.com/person/status/1").unwrap();
        assert!(social_reply(br#"{"ok":true,"items":[{"text":"single"}]}"#, Site::X, &x).is_none());
    }

    #[test]
    fn x_article_takes_precedence_and_preserves_a_styled_range() {
        let source = public_url("https://x.com/i/web/status/12").unwrap();
        assert_eq!(
            x_endpoint(&source).as_deref(),
            Some("https://api.fxtwitter.com/i/status/12")
        );
        assert!(x_endpoint(&public_url("https://x.com/i/article/12").unwrap()).is_none());
        let reply = json!({"code":200,"tweet":{
            "id":"12","text":"Post body","created_timestamp":1709251200,
            "author":{"name":"Author"},"article":{"title":"Article title","content":{"blocks":[
                {"type":"header-one","text":"Heading"},
                {"type":"unstyled","text":"A linked word","inline_style_ranges":[{"offset":2,"length":6,"style":"Bold"}],
                 "entity_ranges":[{"key":0,"offset":2,"length":6}]}
            ],"entity_map":[{"key":"0","value":{"type":"LINK","data":{"url":"https://example.com/target"}}}]}}
        }});
        let article = x_reply(&serde_json::to_vec(&reply).unwrap(), &source).unwrap();
        assert_eq!(article.title, "Article title");
        assert_eq!(article.published.as_deref(), Some("2024-03-01"));
        assert!(
            article
                .body
                .contains("[**linked**](<https://example.com/target>)")
        );
        assert!(!article.body.contains("Post body"));
    }

    #[test]
    fn pdf_requires_successful_metadata_and_readable_markdown() {
        let source = public_url("https://example.com/a.pdf").unwrap();
        let response = json!({
            "success":true,"data":{"markdown":format!("### Header\n\n# Main\n\n{}", "words ".repeat(20)),
            "metadata":{"contentType":"application/pdf; charset=binary","statusCode":200}}
        });
        let bytes = serde_json::to_vec(&response).unwrap();
        assert_eq!(pdf_reply(&bytes, &source, true).unwrap().title, "Main");
        assert_eq!(pdf_reply(&bytes, &source, false), Err(Error::Unsupported));
        assert_eq!(
            pdf_reply(
                br#"{"success":false,"code":"BLOCKED_TARGET"}"#,
                &source,
                false
            ),
            Err(Error::Private)
        );
    }
}
