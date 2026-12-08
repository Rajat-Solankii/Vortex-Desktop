// SPDX-License-Identifier: GPL-3.0-only
//! Loopback HTTP server for the ad-free player.
//!
//! The player page, hls.js, and every playlist, segment and subtitle are served from
//! `http://127.0.0.1:<port>/<secret>/…`. Media requests are forwarded upstream with the
//! `Referer` / `Origin` headers the CDN expects, which a web page cannot set itself, and HLS
//! playlists are rewritten so each entry comes back through the proxy. No third-party page is
//! ever loaded, so there is nothing that can show an ad. This mirrors the website's
//! `/api/media/proxy` route.

use crate::extractor::{BROWSER_USER_AGENT, Media, StreamKind, infer_kind};
use reqwest::blocking::Client;
use serde::Serialize;
use std::{
    collections::HashMap,
    hash::{BuildHasher, Hasher},
    io::{BufRead, BufReader, Read, Write},
    net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream},
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
    thread,
    time::Duration,
};
use url::Url;

const PLAYER_PAGE: &str = include_str!("../assets/player.html");
const HLS_JS: &[u8] = include_bytes!("../assets/hls.min.js");
const MAX_SESSIONS: usize = 6;
const MAX_PLAYLIST_BYTES: u64 = 16 * 1024 * 1024;

/// What the player page needs besides the stream itself.
pub struct PlayerOptions {
    pub title: String,
    pub resume: f64,
    pub has_next: bool,
    pub autoplay_next: bool,
}

struct Session {
    headers: Vec<(String, String)>,
    page: String,
    subtitles: Vec<String>,
}

pub struct StreamServer {
    port: u16,
    secret: String,
    sessions: Mutex<Vec<(u64, Arc<Session>)>>,
    next_id: AtomicU64,
    client: Client,
}

static SERVER: OnceLock<Result<Arc<StreamServer>, String>> = OnceLock::new();

/// The shared stream server, started on first use.
pub fn server() -> Result<Arc<StreamServer>, String> {
    SERVER.get_or_init(start).clone()
}

/// `http://127.0.0.1:<port>`, once the server is running.
pub fn origin() -> Option<String> {
    SERVER
        .get()
        .and_then(|server| server.as_ref().ok())
        .map(|server| format!("http://127.0.0.1:{}", server.port))
}

fn start() -> Result<Arc<StreamServer>, String> {
    let listener = TcpListener::bind(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
        .map_err(|error| format!("Could not start the Vortex player. {error}"))?;
    let port = listener
        .local_addr()
        .map_err(|error| error.to_string())?
        .port();
    let client = Client::builder()
        .connect_timeout(Duration::from_secs(8))
        .timeout(None)
        .user_agent(BROWSER_USER_AGENT)
        .pool_max_idle_per_host(8)
        .build()
        .map_err(|error| error.to_string())?;
    let server = Arc::new(StreamServer {
        port,
        secret: random_hex(),
        sessions: Mutex::new(Vec::new()),
        next_id: AtomicU64::new(1),
        client,
    });
    let shared = Arc::clone(&server);
    thread::Builder::new()
        .name("vortex-stream-server".to_owned())
        .spawn(move || {
            for stream in listener.incoming().flatten() {
                let server = Arc::clone(&shared);
                let _ = thread::Builder::new()
                    .name("vortex-stream".to_owned())
                    .spawn(move || server.handle(stream));
            }
        })
        .map_err(|error| error.to_string())?;
    Ok(server)
}

fn random_hex() -> String {
    let state = std::collections::hash_map::RandomState::new();
    let mut out = String::new();
    for salt in 0..4u64 {
        let mut hasher = state.build_hasher();
        hasher.write_u64(salt);
        hasher.write_u128(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos(),
        );
        hasher.write_usize(&out as *const String as usize);
        out.push_str(&format!("{:016x}", hasher.finish()));
    }
    out
}

#[derive(Serialize)]
struct PageConfig<'a> {
    src: String,
    kind: StreamKind,
    title: &'a str,
    resume: f64,
    #[serde(rename = "hasNext")]
    has_next: bool,
    #[serde(rename = "autoNext")]
    autoplay_next: bool,
    subtitles: Vec<PageSubtitle<'a>>,
    hls: String,
}

#[derive(Serialize)]
struct PageSubtitle<'a> {
    src: String,
    label: &'a str,
    lang: &'a str,
}

impl StreamServer {
    fn base(&self) -> String {
        format!("/{}", self.secret)
    }

    /// Registers `media` and returns the URL of its player page.
    pub fn open(&self, media: &Media, options: &PlayerOptions) -> String {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let base = self.base();
        let config = PageConfig {
            src: proxy_href(&base, id, &media.url),
            kind: media.kind,
            title: &options.title,
            resume: options.resume,
            has_next: options.has_next,
            autoplay_next: options.autoplay_next,
            subtitles: media
                .subtitles
                .iter()
                .enumerate()
                .map(|(index, subtitle)| PageSubtitle {
                    src: format!("{base}/s/{id}/{index}"),
                    label: &subtitle.label,
                    lang: &subtitle.language,
                })
                .collect(),
            hls: format!("{base}/hls.js"),
        };
        // Escaping `<` keeps the JSON from ever closing the script element.
        let json = serde_json::to_string(&config)
            .unwrap_or_else(|_| "{}".to_owned())
            .replace('<', "\\u003c");
        let session = Session {
            headers: media.headers.clone(),
            page: PLAYER_PAGE.replace("/*VORTEX_CONFIG*/null", &json),
            subtitles: media.subtitles.iter().map(|s| s.url.clone()).collect(),
        };
        let mut sessions = self.sessions.lock().unwrap_or_else(|p| p.into_inner());
        sessions.push((id, Arc::new(session)));
        let excess = sessions.len().saturating_sub(MAX_SESSIONS);
        sessions.drain(..excess);
        format!("http://127.0.0.1:{}{base}/play/{id}", self.port)
    }

    fn session(&self, id: u64) -> Option<Arc<Session>> {
        self.sessions
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .iter()
            .find(|(known, _)| *known == id)
            .map(|(_, session)| Arc::clone(session))
    }

    fn handle(&self, mut stream: TcpStream) {
        let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
        let Some(request) = read_request(&stream) else {
            return;
        };
        // Only answer requests addressed to this server by IP, which defeats DNS rebinding.
        let host_ok = request
            .header("host")
            .is_some_and(|host| host == format!("127.0.0.1:{}", self.port));
        let Some(rest) = request
            .path
            .strip_prefix(&self.base())
            .filter(|_| host_ok && request.method == "GET")
        else {
            let _ = respond(&mut stream, 404, "text/plain", &[], b"Not found");
            return;
        };
        let (route, query) = rest.split_once('?').unwrap_or((rest, ""));
        let parts: Vec<&str> = route.trim_start_matches('/').split('/').collect();
        let result = match parts.as_slice() {
            ["hls.js"] => respond(
                &mut stream,
                200,
                "application/javascript; charset=utf-8",
                &[("Cache-Control", "max-age=86400".to_owned())],
                HLS_JS,
            ),
            ["play", id] => match id.parse().ok().and_then(|id| self.session(id)) {
                Some(session) => respond(
                    &mut stream,
                    200,
                    "text/html; charset=utf-8",
                    &[(
                        "Content-Security-Policy",
                        "default-src 'self' blob:; script-src 'self' 'unsafe-inline' blob:; \
                         style-src 'unsafe-inline'; img-src 'self' data:; \
                         media-src 'self' blob:; worker-src 'self' blob:; \
                         connect-src 'self'; frame-src 'none'"
                            .to_owned(),
                    )],
                    session.page.as_bytes(),
                ),
                None => respond(&mut stream, 410, "text/plain", &[], b"Expired"),
            },
            ["m", id] => match id
                .parse()
                .ok()
                .and_then(|id| self.session(id).map(|s| (id, s)))
            {
                Some((id, session)) => {
                    let target = url::form_urlencoded::parse(query.as_bytes())
                        .find(|(key, _)| key == "u")
                        .map(|(_, value)| value.into_owned());
                    match target.as_deref().and_then(allowed_upstream) {
                        Some(target) => {
                            self.proxy(&mut stream, &request, id, &session, target, false)
                        }
                        None => respond(&mut stream, 400, "text/plain", &[], b"Bad URL"),
                    }
                }
                None => respond(&mut stream, 410, "text/plain", &[], b"Expired"),
            },
            ["s", id, index] => {
                let found = id.parse().ok().and_then(|id| {
                    let session = self.session(id)?;
                    let url = session.subtitles.get(index.parse::<usize>().ok()?)?.clone();
                    Some((id, session, url))
                });
                match found.and_then(|(id, s, url)| allowed_upstream(&url).map(|u| (id, s, u))) {
                    Some((id, session, target)) => {
                        self.proxy(&mut stream, &request, id, &session, target, true)
                    }
                    None => respond(&mut stream, 404, "text/plain", &[], b"Not found"),
                }
            }
            _ => respond(&mut stream, 404, "text/plain", &[], b"Not found"),
        };
        let _ = result;
    }

    fn proxy(
        &self,
        stream: &mut TcpStream,
        request: &Request,
        id: u64,
        session: &Session,
        target: Url,
        subtitle: bool,
    ) -> std::io::Result<()> {
        // The blocking client has no per-read timeout, so every request gets an overall limit
        // that frees a stalled connection. A whole-file MP4 response gets longer; when it is cut
        // off, the video element simply asks for the rest with a new range request.
        let open_ended_file = !subtitle
            && request
                .header("range")
                .is_none_or(|range| range.trim_end().ends_with('-'))
            && infer_kind(target.as_str()) == Some(StreamKind::File);
        let limit = if open_ended_file {
            Duration::from_secs(20 * 60)
        } else {
            Duration::from_secs(90)
        };
        let mut upstream = self
            .client
            .get(target.as_str())
            .timeout(limit)
            .header("Accept", "*/*")
            .header("Accept-Language", "en-US,en;q=0.9");
        for (name, value) in &session.headers {
            upstream = upstream.header(name.as_str(), value.as_str());
        }
        if let Some(range) = request.header("range") {
            upstream = upstream.header("Range", range);
        }
        let Ok(response) = upstream.send() else {
            return respond(stream, 502, "text/plain", &[], b"Upstream failed");
        };
        let status = response.status().as_u16();
        let final_url = response.url().clone();
        let header = |name: reqwest::header::HeaderName| {
            response
                .headers()
                .get(name)
                .and_then(|value| value.to_str().ok())
                .map(str::to_owned)
        };
        let content_type = header(reqwest::header::CONTENT_TYPE)
            .unwrap_or_else(|| "application/octet-stream".to_owned());
        let lower_type = content_type.to_ascii_lowercase();
        let path = target.path().to_ascii_lowercase();
        let ok = (200..300).contains(&status);

        if subtitle {
            let mut text = String::new();
            response
                .take(MAX_PLAYLIST_BYTES)
                .read_to_string(&mut text)
                .ok();
            let body = if path.ends_with(".vtt") || text.trim_start().starts_with("WEBVTT") {
                text
            } else {
                srt_to_vtt(&text)
            };
            return respond(
                stream,
                if ok { 200 } else { status },
                "text/vtt; charset=utf-8",
                &[],
                body.as_bytes(),
            );
        }

        let looks_like_playlist =
            lower_type.contains("mpegurl") || path.contains(".m3u8") || path.ends_with(".txt");
        if ok && looks_like_playlist {
            let mut bytes = Vec::new();
            response
                .take(MAX_PLAYLIST_BYTES)
                .read_to_end(&mut bytes)
                .ok();
            let text = String::from_utf8_lossy(&bytes);
            if text.trim_start().starts_with("#EXTM3U") {
                let body = rewrite_playlist(&text, &final_url, &self.base(), id);
                return respond(
                    stream,
                    200,
                    "application/vnd.apple.mpegurl; charset=utf-8",
                    &[("Cache-Control", "no-store".to_owned())],
                    body.as_bytes(),
                );
            }
            return respond(stream, status, &content_type, &[], &bytes);
        }

        let mut extra = vec![("Cache-Control", "no-store".to_owned())];
        for (name, key) in [
            ("Content-Length", reqwest::header::CONTENT_LENGTH),
            ("Content-Range", reqwest::header::CONTENT_RANGE),
            ("Accept-Ranges", reqwest::header::ACCEPT_RANGES),
        ] {
            if let Some(value) = header(key) {
                extra.push((name, value));
            }
        }
        write_head(stream, status, &content_type, &extra)?;
        let mut response = response;
        std::io::copy(&mut response, stream)?;
        stream.flush()
    }
}

#[cfg(test)]
static ALLOW_LOOPBACK_FOR_TESTS: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// Upstream media must be a public http(s) host, never this machine or the local network.
fn allowed_upstream(raw: &str) -> Option<Url> {
    let url = Url::parse(raw).ok()?;
    #[cfg(test)]
    if ALLOW_LOOPBACK_FOR_TESTS.load(Ordering::Relaxed) && url.host_str() == Some("127.0.0.1") {
        return Some(url);
    }
    if !matches!(url.scheme(), "http" | "https") || !url.username().is_empty() {
        return None;
    }
    let private = match url.host()? {
        url::Host::Domain(domain) => {
            let domain = domain.to_ascii_lowercase();
            domain == "localhost" || domain.ends_with(".localhost") || domain.ends_with(".local")
        }
        url::Host::Ipv4(ip) => {
            ip.is_loopback()
                || ip.is_private()
                || ip.is_link_local()
                || ip.is_unspecified()
                || ip.is_broadcast()
                || ip.octets()[0] == 0
                || (ip.octets()[0] == 100 && (64..128).contains(&ip.octets()[1]))
        }
        url::Host::Ipv6(ip) => {
            ip.is_loopback()
                || ip.is_unspecified()
                || (ip.segments()[0] & 0xfe00) == 0xfc00
                || (ip.segments()[0] & 0xffc0) == 0xfe80
                || ip.to_ipv4_mapped().is_some()
        }
    };
    (!private).then_some(url)
}

fn proxy_href(base: &str, id: u64, target: &str) -> String {
    let encoded: String = url::form_urlencoded::byte_serialize(target.as_bytes()).collect();
    format!("{base}/m/{id}?u={encoded}")
}

/// Points every URI in an HLS playlist back through the proxy.
fn rewrite_playlist(body: &str, base: &Url, proxy_base: &str, id: u64) -> String {
    let absolute = |uri: &str| base.join(uri.trim()).ok().map(|url| url.to_string());
    let mut out = String::with_capacity(body.len() * 2);
    for line in body.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            out.push_str(line);
        } else if trimmed.starts_with('#') {
            out.push_str(&rewrite_uri_attributes(line, |uri| {
                absolute(uri).map(|url| proxy_href(proxy_base, id, &url))
            }));
        } else if let Some(url) = absolute(trimmed) {
            out.push_str(&proxy_href(proxy_base, id, &url));
        } else {
            out.push_str(line);
        }
        out.push('\n');
    }
    out
}

fn rewrite_uri_attributes(line: &str, mut map: impl FnMut(&str) -> Option<String>) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(index) = rest.find("URI=") {
        let (before, after) = rest.split_at(index + 4);
        out.push_str(before);
        let Some(quote) = after.chars().next().filter(|c| *c == '"' || *c == '\'') else {
            rest = after;
            continue;
        };
        let inner = &after[1..];
        let Some(end) = inner.find(quote) else {
            rest = after;
            break;
        };
        let uri = &inner[..end];
        out.push(quote);
        out.push_str(&map(uri).unwrap_or_else(|| uri.to_owned()));
        out.push(quote);
        rest = &inner[end + 1..];
    }
    out.push_str(rest);
    out
}

fn srt_to_vtt(srt: &str) -> String {
    let normalized = srt.replace("\r\n", "\n").replace('\r', "\n");
    let mut out = String::from("WEBVTT\n\n");
    for line in normalized.trim().lines() {
        if line.contains("-->") {
            out.push_str(&line.replace(',', "."));
        } else {
            out.push_str(line);
        }
        out.push('\n');
    }
    out
}

struct Request {
    method: String,
    path: String,
    headers: HashMap<String, String>,
}

impl Request {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).map(String::as_str)
    }
}

fn read_request(stream: &TcpStream) -> Option<Request> {
    let mut reader = BufReader::new(stream.take(32 * 1024));
    let mut line = String::new();
    reader.read_line(&mut line).ok()?;
    let mut parts = line.split_whitespace();
    let method = parts.next()?.to_owned();
    let path = parts.next()?.to_owned();
    let mut headers = HashMap::new();
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header).ok()? == 0 {
            break;
        }
        let header = header.trim_end();
        if header.is_empty() {
            break;
        }
        if let Some((name, value)) = header.split_once(':') {
            headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_owned());
        }
    }
    Some(Request {
        method,
        path,
        headers,
    })
}

fn write_head(
    stream: &mut TcpStream,
    status: u16,
    content_type: &str,
    extra: &[(&str, String)],
) -> std::io::Result<()> {
    let reason = match status {
        200 => "OK",
        206 => "Partial Content",
        400 => "Bad Request",
        404 => "Not Found",
        410 => "Gone",
        416 => "Range Not Satisfiable",
        502 => "Bad Gateway",
        _ => "Status",
    };
    let mut head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\n\
         X-Content-Type-Options: nosniff\r\nConnection: close\r\n"
    );
    for (name, value) in extra {
        if !value.contains(['\r', '\n']) {
            head.push_str(&format!("{name}: {value}\r\n"));
        }
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes())
}

fn respond(
    stream: &mut TcpStream,
    status: u16,
    content_type: &str,
    extra: &[(&str, String)],
    body: &[u8],
) -> std::io::Result<()> {
    let mut extra = extra.to_vec();
    extra.push(("Content-Length", body.len().to_string()));
    write_head(stream, status, content_type, &extra)?;
    stream.write_all(body)?;
    stream.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rewrites_playlist_entries_and_key_uris() {
        let base = Url::parse("https://cdn.example/hls/master.m3u8?t=1").unwrap();
        let playlist = "#EXTM3U\n#EXT-X-KEY:METHOD=AES-128,URI=\"key.bin\",IV=0x1\n\
                        #EXTINF:4,\nseg-1.ts\n#EXTINF:4,\nhttps://other.example/seg-2.ts\n";
        let out = rewrite_playlist(playlist, &base, "/secret", 7);
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(lines[0], "#EXTM3U");
        assert_eq!(
            lines[1],
            "#EXT-X-KEY:METHOD=AES-128,URI=\"/secret/m/7?u=https%3A%2F%2Fcdn.example%2Fhls%2Fkey.bin\",IV=0x1"
        );
        assert_eq!(
            lines[3],
            "/secret/m/7?u=https%3A%2F%2Fcdn.example%2Fhls%2Fseg-1.ts"
        );
        assert_eq!(
            lines[5],
            "/secret/m/7?u=https%3A%2F%2Fother.example%2Fseg-2.ts"
        );
    }

    #[test]
    fn refuses_local_and_private_upstreams() {
        assert!(allowed_upstream("https://cdn.example/a.m3u8").is_some());
        for blocked in [
            "http://127.0.0.1:8080/x",
            "http://localhost/x",
            "http://192.168.1.4/x",
            "http://10.0.0.1/x",
            "http://[::1]/x",
            "http://169.254.169.254/latest",
            "file:///etc/passwd",
            "https://user@cdn.example/x",
        ] {
            assert!(allowed_upstream(blocked).is_none(), "{blocked}");
        }
    }

    #[test]
    fn converts_srt_timestamps_to_vtt() {
        let vtt = srt_to_vtt("1\r\n00:00:01,000 --> 00:00:02,500\r\nHello, world\r\n");
        assert_eq!(
            vtt,
            "WEBVTT\n\n1\n00:00:01.000 --> 00:00:02.500\nHello, world\n"
        );
    }

    #[test]
    fn serves_player_page_and_rejects_foreign_hosts() {
        let server = server().expect("stream server");
        let media = Media {
            url: "https://cdn.example/a.m3u8".to_owned(),
            kind: StreamKind::Hls,
            headers: Vec::new(),
            subtitles: Vec::new(),
            server: crate::extractor::Server::Rozgarlelo,
            embed_url: "https://rozgarlelo.modiplay.xyz/embed/tmdb/movie?id=1".to_owned(),
        };
        let page = server.open(
            &media,
            &PlayerOptions {
                title: "</script><b>".to_owned(),
                resume: 12.0,
                has_next: false,
                autoplay_next: true,
            },
        );
        let fetch = |host: &str| {
            let url = Url::parse(&page).unwrap();
            let mut stream = TcpStream::connect(("127.0.0.1", url.port().unwrap())).unwrap();
            write!(
                stream,
                "GET {} HTTP/1.1\r\nHost: {host}\r\n\r\n",
                url.path()
            )
            .unwrap();
            let mut body = String::new();
            stream.read_to_string(&mut body).unwrap();
            body
        };
        let ok = fetch(&format!("127.0.0.1:{}", server.port));
        assert!(ok.starts_with("HTTP/1.1 200"), "{ok}");
        assert!(ok.contains("\"resume\":12.0"));
        assert!(!ok.contains("</script><b>"));
        assert!(fetch("evil.example").starts_with("HTTP/1.1 404"));
    }

    /// Manual end-to-end check: serves a player page for a local HLS stream and prints its URL.
    /// Run with `VORTEX_E2E_MEDIA=<playlist url> cargo test e2e -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn e2e_serve_local_stream() {
        let Ok(media_url) = std::env::var("VORTEX_E2E_MEDIA") else {
            return;
        };
        ALLOW_LOOPBACK_FOR_TESTS.store(true, Ordering::Relaxed);
        let subtitle = std::env::var("VORTEX_E2E_SUBTITLE").ok();
        let media = Media {
            url: media_url,
            kind: StreamKind::Hls,
            headers: vec![("Referer".to_owned(), "https://cdn.test/".to_owned())],
            subtitles: subtitle
                .into_iter()
                .map(|url| crate::extractor::Subtitle {
                    url,
                    language: "en".to_owned(),
                    label: "English".to_owned(),
                })
                .collect(),
            server: crate::extractor::Server::Rozgarlelo,
            embed_url: "https://rozgarlelo.modiplay.xyz/embed/tmdb/movie?id=1".to_owned(),
        };
        let page = server().unwrap().open(
            &media,
            &PlayerOptions {
                title: "End-to-end · S1 E1".to_owned(),
                resume: 6.0,
                has_next: true,
                autoplay_next: true,
            },
        );
        println!("PLAYER_URL={page}");
        thread::sleep(Duration::from_secs(
            std::env::var("VORTEX_E2E_SECONDS")
                .ok()
                .and_then(|s| s.parse().ok())
                .unwrap_or(90),
        ));
    }
}
