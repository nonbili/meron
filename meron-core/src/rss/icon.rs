//! A feed's picture: the icon it declares, else its site's favicon, else its
//! logo, which is often a wide banner. The site is asked itself, never an icon
//! service, which would learn what the user follows.

use serde_json::{Value, json};
use url::Url;

use super::fetch::http_get_page;
use super::media::cache_feed_icon;

/// How long a site without an icon is left alone.
const RETRY_SECS: i64 = 7 * 24 * 3600;
/// How many of the icons a page names are tried.
const MAX_CANDIDATES: usize = 3;

/// The pictures a feed declares, empty where it has none.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Declared {
    pub(super) icon: String,
    pub(super) logo: String,
}

impl Declared {
    pub(super) fn of(feed: &feed_rs::model::Feed) -> Self {
        let uri = |image: &Option<feed_rs::model::Image>| {
            let image = image.as_ref();
            image.map_or_else(String::new, |image| image.uri.trim().to_string())
        };
        Declared {
            icon: uri(&feed.icon),
            logo: uri(&feed.logo),
        }
    }

    /// As kept in a subscription's `json`.
    pub(super) fn of_metadata(metadata: &Value) -> Self {
        let text = |key: &str| metadata[key].as_str().unwrap_or_default().to_string();
        Declared {
            icon: text("icon_url"),
            logo: text("logo_url"),
        }
    }
}

/// The website a feed belongs to. An Atom feed often links to itself first.
pub(super) fn site_link(feed: &feed_rs::model::Feed) -> String {
    let is_site = |link: &&feed_rs::model::Link| {
        link.rel.as_deref().is_none_or(|rel| rel == "alternate")
            && link
                .media_type
                .as_deref()
                .is_none_or(|kind| kind.contains("html"))
    };
    feed.links
        .iter()
        .find(is_site)
        .or(feed.links.first())
        .map(|link| link.href.clone())
        .unwrap_or_default()
}

/// Whether a feed without a picture is due another look for one.
pub(super) fn is_due(metadata: &Value, now: i64) -> bool {
    metadata["site_icon"]["checked_at"]
        .as_i64()
        .is_none_or(|at| now - at >= RETRY_SECS)
}

/// Find and cache a feed's picture. Returns its media key, empty when there is
/// none, and what to keep as `site_icon` in the subscription's `json`. Network
/// only, never holds the DB lock.
pub(super) fn find(
    account: &str,
    sub_id: &str,
    declared: &Declared,
    (feed_url, site_url): (&str, &str),
    metadata: &Value,
    now: i64,
) -> (String, Value) {
    let cache = |url: &str| cache_feed_icon(account, sub_id, url);
    let known = &metadata["site_icon"];
    if let Some(key) = cache(&declared.icon) {
        return (key, known.clone());
    }
    let mut site_icon = known.clone();
    let mut found = None;
    if known["site"] == site_url {
        found = known["url"].as_str().and_then(cache);
    }
    if found.is_none() && (known["site"] != site_url || is_due(metadata, now)) {
        let hit = site_page(feed_url, site_url).and_then(|site| {
            candidates(&site)
                .into_iter()
                .find_map(|url| cache(&url).map(|key| (key, url)))
        });
        let (key, url) = hit.unzip();
        site_icon = json!({
            "site": site_url,
            "url": url.unwrap_or_default(),
            "checked_at": now,
        });
        found = key;
    }
    let key = found.or_else(|| cache(&declared.logo)).unwrap_or_default();
    (key, site_icon)
}

/// The site's address, which a feed may give relative to its own.
fn site_page(feed_url: &str, site_url: &str) -> Option<Url> {
    let site_url = site_url.trim();
    if site_url.is_empty() {
        return None;
    }
    let site = Url::parse(feed_url).ok()?.join(site_url).ok()?;
    // Tests' feeds name real sites, which they are not to ask.
    if cfg!(test) && site.host_str() != Some("127.0.0.1") {
        return None;
    }
    matches!(site.scheme(), "http" | "https").then_some(site)
}

/// Where a site's icon may be, best first: what its page names, then the
/// address every browser tries.
fn candidates(site: &Url) -> Vec<String> {
    let page = http_get_page(site.as_str()).ok();
    let (html, base) = match &page {
        Some((html, found_at)) => (
            html.as_str(),
            Url::parse(found_at).unwrap_or_else(|_| site.clone()),
        ),
        None => ("", site.clone()),
    };
    let mut urls = page_icons(html, &base);
    urls.truncate(MAX_CANDIDATES);
    if let Ok(usual) = base.join("/favicon.ico").map(String::from)
        && !urls.contains(&usual)
    {
        urls.push(usual);
    }
    urls
}

/// The icons a page names, best first: one made for a phone's home screen,
/// which is large and fills its square, then the largest. SVGs, which not
/// every client can show, come last.
pub(super) fn page_icons(html: &str, page: &Url) -> Vec<String> {
    let doc = scraper::Html::parse_document(html);
    let first = |selector: &str| {
        let selector = scraper::Selector::parse(selector).unwrap();
        doc.select(&selector).next()
    };
    let base = first("base[href]")
        .and_then(|el| page.join(el.value().attr("href")?.trim()).ok())
        .unwrap_or_else(|| page.clone());
    let links = scraper::Selector::parse("link[rel][href]").unwrap();
    let mut icons: Vec<((u8, u32), String)> = Vec::new();
    for el in doc.select(&links) {
        let attr = |name: &str| el.value().attr(name).unwrap_or_default().trim();
        let rel = attr("rel").to_lowercase();
        let has = |name: &str| rel.split_whitespace().any(|token| token == name);
        let touch = has("apple-touch-icon") || has("apple-touch-icon-precomposed");
        if attr("href").is_empty() || !(touch || has("icon")) {
            continue;
        }
        let Ok(url) = base.join(attr("href")) else {
            continue;
        };
        if !matches!(url.scheme(), "http" | "https") {
            continue;
        }
        let svg = attr("type").contains("svg") || url.path().ends_with(".svg");
        let rank = match (svg, touch) {
            (true, _) => 0,
            (_, false) => 1,
            (_, true) => 2,
        };
        let size = attr("sizes")
            .to_lowercase()
            .split_whitespace()
            .filter_map(|size| size.split_once('x')?.0.parse().ok())
            .max()
            .unwrap_or(0);
        icons.push(((rank, size), url.to_string()));
    }
    // Stable, so the page's own order settles the rest.
    icons.sort_by_key(|(rank, _)| std::cmp::Reverse(*rank));
    let mut urls: Vec<String> = Vec::new();
    for (_, url) in icons {
        if !urls.contains(&url) {
            urls.push(url);
        }
    }
    urls
}
