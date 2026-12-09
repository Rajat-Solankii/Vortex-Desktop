// SPDX-License-Identifier: GPL-3.0-only
//! PenguPlay (pengu.uk), an optional extra stream source, as in the Vortex app. It is off until
//! the viewer pastes their own signed-in PenguPlay addon link: without one, PenguPlay answers
//! every request with a "You must sign in" placeholder. Streams come from its Stremio-style
//! addon API and play in the native player like any other direct stream.

use crate::{
    catalog::{self, Kind},
    extractor::{self, Media, Server, StreamKind, Target},
};
use reqwest::blocking::Client;
use serde::Deserialize;
use std::{collections::HashMap, time::Duration};

pub const NAME: &str = "PenguPlay";
pub const HOST: &str = "pengu.uk";
pub const WEBSITE_URL: &str = "https://pengu.uk/";

/// Words that mark PenguPlay's "support the project" entries rather than videos.
const PROMO_WORDS: [&str; 8] = [
    "support the project",
    "donate",
    "donating",
    "/donate",
    "ko-fi",
    "kofi",
    "patreon",
    "buy me a coffee",
];

/// One PenguPlay stream for the title.
#[derive(Clone, Debug)]
pub struct Stream {
    /// "1080p", "720p"… or the addon's own name for it.
    pub quality: String,
    /// The addon's description line: size, codec, provider.
    pub detail: String,
    pub media: Media,
    /// For sorting: higher is better.
    rank: u32,
}

/// Accepts `stremio://` links and links with or without `/manifest.json`; `None` for anything
/// that isn't a PenguPlay link.
pub fn normalize_link(raw: &str) -> Option<String> {
    let mut url = raw.trim().to_owned();
    if url.is_empty() {
        return None;
    }
    if url.len() >= 10 && url[..10].eq_ignore_ascii_case("stremio://") {
        url = format!("https://{}", &url[10..]);
    }
    let lower = url.to_ascii_lowercase();
    if !lower.starts_with("https://") && !lower.starts_with("http://") {
        url = format!("https://{url}");
    }
    let after_scheme = url.split_once("://").map_or("", |(_, rest)| rest);
    let host = after_scheme
        .split(['/', '?', '#'])
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    if host != HOST && !host.ends_with(&format!(".{HOST}")) {
        return None;
    }
    url = url.split('#').next().unwrap_or_default().to_owned();
    let (path, query) = match url.split_once('?') {
        Some((path, query)) => (path.to_owned(), Some(query.to_owned())),
        None => (url.clone(), None),
    };
    if path.ends_with("/manifest.json") {
        return Some(url);
    }
    let path = path.trim_end_matches('/');
    Some(match query.filter(|query| !query.is_empty()) {
        Some(query) => format!("{path}/manifest.json?{query}"),
        None => format!("{path}/manifest.json"),
    })
}

/// The addon resource URL for `stream/{type}/{id}.json`, keeping the link's query.
fn stream_url(manifest: &str, kind: &str, id: &str) -> String {
    let (path, query) = manifest.split_once('?').unwrap_or((manifest, ""));
    let base = path.trim_end_matches("/manifest.json");
    let id = url::form_urlencoded::byte_serialize(id.as_bytes()).collect::<String>();
    let mut url = format!("{base}/stream/{kind}/{id}.json");
    if !query.is_empty() {
        url.push('?');
        url.push_str(query);
    }
    url
}

#[derive(Deserialize)]
struct Response {
    #[serde(default)]
    streams: Vec<RawStream>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawStream {
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    behavior_hints: Option<BehaviorHints>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BehaviorHints {
    #[serde(default)]
    proxy_headers: Option<ProxyHeaders>,
}

#[derive(Deserialize)]
struct ProxyHeaders {
    #[serde(default)]
    request: HashMap<String, String>,
}

impl RawStream {
    fn text(&self) -> String {
        [&self.name, &self.title, &self.description]
            .into_iter()
            .flatten()
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// PenguPlay's "support the project" entry and its placeholder clips, such as the sign-in
    /// notice at https://pengu.uk/signin.mp4, aren't videos of the title.
    fn is_promo(&self) -> bool {
        let text = self.text().to_lowercase();
        if PROMO_WORDS.iter().any(|word| text.contains(word)) {
            return true;
        }
        let url = self.url.as_deref().unwrap_or_default().to_ascii_lowercase();
        let rest = url.split_once("://").map_or("", |(_, rest)| rest);
        let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
        let path = path.split('?').next().unwrap_or_default();
        host == HOST && !path.contains('/') && path.ends_with(".mp4")
    }
}

/// "2160p", "1080p"… from the stream's text, with a rank for sorting.
fn quality(text: &str) -> (String, u32) {
    let lower = text.to_lowercase();
    for (needles, label, rank) in [
        (&["2160p", "4k", "uhd"][..], "4K", 2160),
        (&["1440p"][..], "1440p", 1440),
        (&["1080p", "fhd"][..], "1080p", 1080),
        (&["720p"][..], "720p", 720),
        (&["576p"][..], "576p", 576),
        (&["480p"][..], "480p", 480),
        (&["360p"][..], "360p", 360),
    ] {
        if needles.iter().any(|needle| lower.contains(needle)) {
            return (label.to_owned(), rank);
        }
    }
    ("Auto".to_owned(), 0)
}

fn first_line(text: Option<&str>) -> String {
    text.and_then(|text| text.lines().map(str::trim).find(|line| !line.is_empty()))
        .unwrap_or_default()
        .to_owned()
}

/// PenguPlay's playable streams for `target`, best quality first. Its promo entries and
/// placeholders are left out.
pub fn streams(manifest: &str, target: Target) -> Result<Vec<Stream>, String> {
    let Target::Tmdb {
        id: tmdb_id,
        series,
        season,
        episode,
    } = target
    else {
        return Err(format!("{NAME} is only used for movies and TV shows."));
    };
    let kind = if series { Kind::Tv } else { Kind::Movie };
    // PenguPlay also takes `tmdb:` ids, for titles without an IMDb id.
    let imdb = catalog::imdb_id(kind, tmdb_id).unwrap_or_else(|_| format!("tmdb:{tmdb_id}"));
    let (kind, id) = if series {
        ("series", format!("{imdb}:{season}:{episode}"))
    } else {
        ("movie", imdb)
    };
    let client = Client::builder()
        .timeout(Duration::from_secs(20))
        .connect_timeout(Duration::from_secs(6))
        .user_agent(extractor::BROWSER_USER_AGENT)
        .build()
        .map_err(|error| error.to_string())?;
    let response: Response = client
        .get(stream_url(manifest, kind, &id))
        .send()
        .and_then(|response| response.error_for_status())
        .and_then(|response| response.json())
        .map_err(|error| match error.status() {
            Some(status) => format!("{NAME} returned HTTP {status}."),
            None => format!("Could not reach {NAME}."),
        })?;
    let mut streams: Vec<Stream> = response
        .streams
        .into_iter()
        .filter(|stream| !stream.is_promo())
        .filter_map(|stream| {
            let url = stream.url.clone().filter(|url| url.starts_with("http"))?;
            let (quality, rank) = quality(&stream.text());
            let headers = stream
                .behavior_hints
                .and_then(|hints| hints.proxy_headers)
                .map(|headers| headers.request.into_iter().collect())
                .unwrap_or_default();
            let detail = first_line(stream.title.as_deref().or(stream.description.as_deref()));
            Some(Stream {
                quality,
                detail,
                rank,
                media: Media {
                    kind: extractor::infer_kind(&url).unwrap_or(StreamKind::File),
                    url,
                    headers,
                    subtitles: Vec::new(),
                    server: Server::Pengu,
                    embed_url: WEBSITE_URL.to_owned(),
                },
            })
        })
        .collect();
    streams.sort_by_key(|stream| std::cmp::Reverse(stream.rank));
    if streams.is_empty() {
        return Err(format!("{NAME} has no stream for this title."));
    }
    Ok(streams)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_links() {
        assert_eq!(
            normalize_link("stremio://pengu.uk/abc/manifest.json").as_deref(),
            Some("https://pengu.uk/abc/manifest.json")
        );
        assert_eq!(
            normalize_link(" https://pengu.uk/abc/ ").as_deref(),
            Some("https://pengu.uk/abc/manifest.json")
        );
        assert_eq!(
            normalize_link("pengu.uk/abc?token=1").as_deref(),
            Some("https://pengu.uk/abc/manifest.json?token=1")
        );
        assert_eq!(normalize_link("https://evil.example/pengu.uk"), None);
        assert_eq!(normalize_link(""), None);
    }

    #[test]
    fn builds_stream_urls() {
        assert_eq!(
            stream_url(
                "https://pengu.uk/abc/manifest.json?t=1",
                "series",
                "tt1:1:2"
            ),
            "https://pengu.uk/abc/stream/series/tt1%3A1%3A2.json?t=1"
        );
    }

    #[test]
    fn drops_promo_entries() {
        let raw = |name: &str, url: &str| RawStream {
            url: Some(url.to_owned()),
            name: Some(name.to_owned()),
            title: None,
            description: None,
            behavior_hints: None,
        };
        assert!(raw("Support the project ❤", "https://cdn.example/a.m3u8").is_promo());
        assert!(raw("PenguPlay", "https://pengu.uk/signin.mp4").is_promo());
        assert!(!raw("PenguPlay 1080p", "https://cdn.example/a.m3u8").is_promo());
        assert_eq!(quality("PenguPlay 1080p WEB-DL").0, "1080p");
    }
}
