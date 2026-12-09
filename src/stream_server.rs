// SPDX-License-Identifier: GPL-3.0-only
//! Loopback HTTP proxy for the native player.
//!
//! Every playlist, segment and subtitle mpv plays is fetched from
//! `http://127.0.0.1:<port>/<secret>/…` and forwarded upstream with the `Referer` / `Origin`
//! headers the CDN expects. HLS playlists are rewritten so each entry comes back through the
//! proxy too. No third-party page is ever loaded, so there is nothing that can show an ad.
//! This mirrors the website's `/api/media/proxy` route.

use crate::extractor::{self, BROWSER_USER_AGENT, Media, StreamKind, infer_kind};
use reqwest::blocking::Client;
use std::{
    collections::{HashMap, HashSet},
    hash::{BuildHasher, Hasher},
    io::{BufRead, BufReader, Read, Write},
    net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream},
    process::Stdio,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
    thread,
    time::Duration,
};
use url::Url;

const MAX_SESSIONS: usize = 6;
const MAX_PLAYLIST_BYTES: u64 = 16 * 1024 * 1024;

struct Session {
    headers: Vec<(String, String)>,
    subtitles: Vec<String>,
}

pub struct StreamServer {
    port: u16,
    secret: String,
    sessions: Mutex<Vec<(u64, Arc<Session>)>>,
    next_id: AtomicU64,
    client: Client,
    curl_hosts: Mutex<HashSet<String>>,
}

static SERVER: OnceLock<Result<Arc<StreamServer>, String>> = OnceLock::new();

/// The shared stream server, started on first use.
pub fn server() -> Result<Arc<StreamServer>, String> {
    SERVER.get_or_init(start).clone()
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
        curl_hosts: Mutex::new(HashSet::new()),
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

impl StreamServer {
    fn base(&self) -> String {
        format!("/{}", self.secret)
    }

    /// Registers `media` and returns its proxied URL and its subtitles as
    /// (proxied URL, title, language).
    pub fn register(&self, media: &Media) -> (String, Vec<(String, String, String)>) {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let base = self.base();
        let origin = format!("http://127.0.0.1:{}", self.port);
        let session = Session {
            headers: media.headers.clone(),
            subtitles: media.subtitles.iter().map(|s| s.url.clone()).collect(),
        };
        let mut sessions = self.sessions.lock().unwrap_or_else(|p| p.into_inner());
        sessions.push((id, Arc::new(session)));
        let excess = sessions.len().saturating_sub(MAX_SESSIONS);
        sessions.drain(..excess);
        let subtitles = media
            .subtitles
            .iter()
            .enumerate()
            .map(|(index, subtitle)| {
                (
                    format!("{origin}{base}/s/{id}/{index}"),
                    subtitle.label.clone(),
                    subtitle.language.clone(),
                )
            })
            .collect();
        (
            format!("{origin}{}", proxy_href(&base, id, &media.url)),
            subtitles,
        )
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
        let host = target.host_str().map(str::to_ascii_lowercase);
        let prefer_curl = host.as_ref().is_some_and(|h| {
            self.curl_hosts
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .contains(h)
        });
        if prefer_curl {
            return self.proxy_via_curl(stream, request, id, session, &target, subtitle, limit);
        }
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
        if status == 403 {
            if let Some(host) = host {
                self.curl_hosts
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .insert(host);
            }
            return self.proxy_via_curl(stream, request, id, session, &target, subtitle, limit);
        }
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

    #[allow(clippy::too_many_arguments)]
    fn proxy_via_curl(
        &self,
        stream: &mut TcpStream,
        request: &Request,
        id: u64,
        session: &Session,
        target: &Url,
        subtitle: bool,
        limit: Duration,
    ) -> std::io::Result<()> {
        let mut cmd = extractor::curl_command();
        let max_secs = limit.as_secs().clamp(5, 1_200).to_string();
        cmd.args([
            "--silent",
            "--show-error",
            "--location",
            "--include",
            "--max-time",
            &max_secs,
        ]);
        let ua = session
            .headers
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case("user-agent"))
            .map_or(BROWSER_USER_AGENT, |(_, value)| value.as_str());
        cmd.args(["-A", ua]);
        cmd.args(["-H", "Accept: */*", "-H", "Accept-Language: en-US,en;q=0.9"]);
        for (name, value) in &session.headers {
            if !name.eq_ignore_ascii_case("user-agent") {
                cmd.args(["-H", &format!("{name}: {value}")]);
            }
        }
        if let Some(range) = request.header("range") {
            cmd.args(["-H", &format!("Range: {range}")]);
        }
        cmd.args(["--", target.as_str()]);
        cmd.stdout(Stdio::piped()).stderr(Stdio::null());
        let Ok(mut child) = cmd.spawn() else {
            return respond(stream, 502, "text/plain", &[], b"Upstream failed");
        };
        let Some(mut stdout) = child.stdout.take() else {
            let _ = child.kill();
            let _ = child.wait();
            return respond(stream, 502, "text/plain", &[], b"Upstream failed");
        };

        let Some((status, headers, final_url, tail)) = read_curl_head(&mut stdout, target.clone())
        else {
            let _ = child.kill();
            let _ = child.wait();
            return respond(stream, 502, "text/plain", &[], b"Upstream failed");
        };
        let header = |wanted: &str| -> Option<String> {
            headers
                .iter()
                .rev()
                .find(|(name, _)| name.eq_ignore_ascii_case(wanted))
                .map(|(_, value)| value.clone())
        };
        let content_type =
            header("content-type").unwrap_or_else(|| "application/octet-stream".to_owned());
        let lower_type = content_type.to_ascii_lowercase();
        let path = target.path().to_ascii_lowercase();
        let ok = (200..300).contains(&status);

        if subtitle {
            let bytes = read_curl_rest(&mut stdout, tail, MAX_PLAYLIST_BYTES);
            let _ = child.wait();
            let text = String::from_utf8_lossy(&bytes).into_owned();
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

        let looks_like_playlist = lower_type.contains("mpegurl")
            || path.contains(".m3u8")
            || path.ends_with(".txt")
            || tail.starts_with(b"#EXTM3U");
        if ok && looks_like_playlist {
            let bytes = read_curl_rest(&mut stdout, tail, MAX_PLAYLIST_BYTES);
            let _ = child.wait();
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
        for (out_name, key) in [
            ("Content-Length", "content-length"),
            ("Content-Range", "content-range"),
            ("Accept-Ranges", "accept-ranges"),
        ] {
            if let Some(value) = header(key) {
                extra.push((out_name, value));
            }
        }
        write_head(stream, status, &content_type, &extra)?;
        stream.write_all(&tail)?;
        std::io::copy(&mut stdout, stream)?;
        stream.flush()?;
        let _ = child.wait();
        Ok(())
    }
}

type CurlHead = (u16, Vec<(String, String)>, Url, Vec<u8>);

fn read_curl_head(reader: &mut impl Read, mut final_url: Url) -> Option<CurlHead> {
    let mut buf = Vec::new();
    let mut chunk = [0_u8; 4096];
    loop {
        while find_header_end(&buf).is_none() {
            let n = reader.read(&mut chunk).ok()?;
            if n == 0 || buf.len() > 128 * 1024 {
                return None;
            }
            buf.extend_from_slice(&chunk[..n]);
        }
        let (end, sep_len) = find_header_end(&buf)?;
        let header_text = String::from_utf8_lossy(&buf[..end]).into_owned();
        let tail = buf[end + sep_len..].to_vec();
        let mut lines = header_text.lines();
        let status_line = lines.next()?.trim();
        let status: u16 = status_line.split_whitespace().nth(1)?.parse().ok()?;
        let mut headers = Vec::new();
        for line in lines {
            if let Some((name, value)) = line.split_once(':') {
                let name = name.trim().to_owned();
                let value = value.trim().to_owned();
                if name.eq_ignore_ascii_case("location")
                    && let Ok(next) = final_url.join(&value)
                {
                    final_url = next;
                }
                headers.push((name, value));
            }
        }
        if matches!(status / 100, 1 | 3) {
            buf = tail;
            continue;
        }
        return Some((status, headers, final_url, tail));
    }
}

fn find_header_end(buf: &[u8]) -> Option<(usize, usize)> {
    if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
        Some((pos, 4))
    } else {
        buf.windows(2)
            .position(|w| w == b"\n\n")
            .map(|pos| (pos, 2))
    }
}

fn read_curl_rest(reader: &mut impl Read, mut buf: Vec<u8>, max_bytes: u64) -> Vec<u8> {
    let remaining = max_bytes.saturating_sub(buf.len() as u64);
    let _ = reader.take(remaining).read_to_end(&mut buf);
    buf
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
    fn parses_curl_redirect_and_body_tail() {
        let raw = b"HTTP/1.1 302 Found\r\nLocation: /cdn/master.m3u8\r\n\r\n\
                    HTTP/1.1 200 OK\r\nContent-Type: application/vnd.apple.mpegurl\r\n\r\n#EXTM3U\n";
        let mut cursor = std::io::Cursor::new(&raw[..]);
        let start = Url::parse("https://media.example/start").unwrap();
        let (status, headers, final_url, tail) = read_curl_head(&mut cursor, start).unwrap();
        assert_eq!(status, 200);
        assert_eq!(final_url.as_str(), "https://media.example/cdn/master.m3u8");
        assert_eq!(headers[0].0, "Content-Type");
        assert_eq!(tail, b"#EXTM3U\n");
    }
}
