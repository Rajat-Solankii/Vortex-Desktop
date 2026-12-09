// SPDX-License-Identifier: GPL-3.0-only
//! Direct stream extraction, ported from the Vortex app's `VortexMediaExtractor`.
//!
//! Each Vortex server renders a third-party web player for a TMDB id. Instead of showing that
//! page (and its ads), the extractor reads the page over plain HTTP and pulls out the playable
//! `.m3u8` / `.mp4` URL, the `Referer` / `Origin` headers its CDN expects, and any subtitle
//! tracks. Vortex then plays the stream in its own player through the local stream proxy.

use regex::Regex;
use reqwest::blocking::Client;
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    io::Read,
    sync::{Arc, LazyLock, Mutex, mpsc},
    thread,
    time::{Duration, Instant},
};

pub const BROWSER_USER_AGENT: &str = "Mozilla/5.0 (Linux; Android 13; Pixel 7) AppleWebKit/537.36 \
     (KHTML, like Gecko) Chrome/120.0.0.0 Mobile Safari/537.36";

const CACHE_TTL: Duration = Duration::from_secs(5 * 60);
const MISS_TTL: Duration = Duration::from_secs(45);
const HTTP_TIMEOUT: Duration = Duration::from_millis(3_200);
const PROXY_FETCH_TIMEOUT: Duration = Duration::from_millis(2_600);
const PROXY_BACKUP_GRACE: Duration = Duration::from_millis(300);
/// Head start the first server in the race gets before the next one starts.
const LEAD_HEAD_START: Duration = Duration::from_millis(1_200);
/// Gap between later servers joining the race.
const STAGGER: Duration = Duration::from_millis(450);
/// Long enough for Server 2, whose page has to load and start playing first.
const RACE_BUDGET: Duration = Duration::from_secs(25);
const MAX_CACHE_ENTRIES: usize = 24;

/// The Vortex servers, numbered as in the Vortex app and website.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Server {
    Rozgarlelo,
    Nxsha,
    Primesrc,
    Ythd,
    Vixsrc,
    Vidcore,
    Vidrock,
    AnimeVortex2,
    AnimeAniPmSub,
    AnimeAniPmDub,
    AnimeAniChanSub,
    AnimeAniChanDub,
    AnimeHeaven,
    /// PenguPlay, the optional addon source; never raced, only tried after the servers.
    Pengu,
    /// A download on this computer, played offline.
    Downloaded,
}

impl Server {
    /// The servers offered, as in the app: Server 1 and Server 2. (PenguPlay joins them once
    /// its addon is added.) The others stay only so saved choices still load.
    pub const ALL: [Server; 2] = [Server::Rozgarlelo, Server::Nxsha];

    /// Anime servers offered when playing an AniList anime title, in player list order.
    pub const ANIME_ALL: [Server; 6] = [
        Server::AnimeVortex2,
        Server::AnimeAniPmSub,
        Server::AnimeAniPmDub,
        Server::AnimeAniChanSub,
        Server::AnimeAniChanDub,
        Server::AnimeHeaven,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Rozgarlelo => "Server 1 · Multi-audio",
            Self::Nxsha => "Server 2 · Multi-language",
            Self::Primesrc => "Server 3",
            Self::Ythd => "Server 4",
            Self::Vixsrc => "Server 5",
            Self::Vidcore => "Server 6",
            Self::Vidrock => "Server 7",
            Self::AnimeVortex2 => "Anime Server 1 · Multi-Language",
            Self::AnimeAniPmSub => "Anime Server 2 · Sub",
            Self::AnimeAniPmDub => "Anime Server 3 · Dub",
            Self::AnimeAniChanSub => "Anime Server 4 · Sub",
            Self::AnimeAniChanDub => "Anime Server 5 · Dub",
            Self::AnimeHeaven => "Anime Server 6",
            Self::Pengu => "PenguPlay",
            Self::Downloaded => "Downloaded",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::Rozgarlelo => "Server 1",
            Self::Nxsha => "Server 2",
            Self::Primesrc => "Server 3",
            Self::Ythd => "Server 4",
            Self::Vixsrc => "Server 5",
            Self::Vidcore => "Server 6",
            Self::Vidrock => "Server 7",
            Self::AnimeVortex2 => "Anime Server 1",
            Self::AnimeAniPmSub => "Anime Server 2",
            Self::AnimeAniPmDub => "Anime Server 3",
            Self::AnimeAniChanSub => "Anime Server 4",
            Self::AnimeAniChanDub => "Anime Server 5",
            Self::AnimeHeaven => "Anime Server 6",
            Self::Pengu => "PenguPlay",
            Self::Downloaded => "Downloaded",
        }
    }

    /// Plain HTTP never returns the stream for this server (bot challenge or JS-only player).
    fn tries_http(self) -> bool {
        !matches!(self, Self::Ythd | Self::Pengu | Self::Downloaded)
    }

    /// Expected resolve time before this session has measured the server.
    fn default_score(self) -> f64 {
        match self {
            Self::Rozgarlelo => 600.0,
            Self::Vixsrc => 1_100.0,
            Self::Primesrc => 1_400.0,
            Self::Vidcore => 1_500.0,
            Self::Nxsha => 1_700.0,
            Self::Vidrock => 2_100.0,
            Self::Ythd => 4_500.0,
            Self::AnimeAniPmSub | Self::AnimeAniPmDub => 800.0,
            Self::AnimeAniChanSub | Self::AnimeAniChanDub => 1_200.0,
            Self::AnimeHeaven => 1_500.0,
            Self::AnimeVortex2 => 1_700.0,
            Self::Pengu => 9_000.0,
            Self::Downloaded => 0.0,
        }
    }

    pub fn embed_url(self, target: &Target) -> String {
        let Target::Tmdb {
            id,
            season: s,
            episode: e,
            series,
        } = *target
        else {
            if let Target::Anime {
                anilist_id,
                episode,
                ..
            } = *target
            {
                return crate::anime::descriptor_url(self, anilist_id, episode);
            }
            return String::new();
        };
        match (self, series) {
            (Self::Nxsha, true) => format!("https://nxsha.space/embed/tv/{id}/{s}/{e}"),
            (Self::Nxsha, false) => format!("https://nxsha.space/embed/movie/{id}"),
            (Self::Rozgarlelo, true) => {
                format!("https://rozgarlelo.modiplay.xyz/embed/tmdb/tv?id={id}&s={s}&e={e}")
            }
            (Self::Rozgarlelo, false) => {
                format!("https://rozgarlelo.modiplay.xyz/embed/tmdb/movie?id={id}")
            }
            (Self::Primesrc, true) => {
                format!("https://primesrc.me/embed/tv?tmdb={id}&season={s}&episode={e}")
            }
            (Self::Primesrc, false) => format!("https://primesrc.me/embed/movie?tmdb={id}"),
            (Self::Ythd, true) => format!("https://ythd.org/embed/{id}/{s}-{e}"),
            (Self::Ythd, false) => format!("https://ythd.org/embed/{id}"),
            (Self::Vixsrc, true) => format!("https://vixsrc.to/embed/tv/{id}/{s}/{e}"),
            (Self::Vixsrc, false) => format!("https://vixsrc.to/embed/movie/{id}"),
            (Self::Vidcore, true) => format!("https://vidcore.io/embed/tv/{id}/{s}/{e}"),
            (Self::Vidcore, false) => format!("https://vidcore.io/embed/movie/{id}"),
            (Self::Vidrock, true) => format!("https://vidrock.net/embed/tv/{id}/{s}/{e}"),
            (Self::Vidrock, false) => format!("https://vidrock.net/embed/movie/{id}"),
            (
                Self::AnimeVortex2
                | Self::AnimeAniPmSub
                | Self::AnimeAniPmDub
                | Self::AnimeAniChanSub
                | Self::AnimeAniChanDub
                | Self::AnimeHeaven,
                _,
            ) => String::new(),
            (Self::Pengu, _) => crate::pengu::WEBSITE_URL.to_owned(),
            (Self::Downloaded, _) => String::new(),
        }
    }
}

/// A movie, series episode, or AniList anime target.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Target {
    Tmdb {
        id: u32,
        series: bool,
        season: u32,
        episode: u32,
    },
    Anime {
        anilist_id: u32,
        episode: u32,
        english_title: Option<String>,
        romaji_title: Option<String>,
        preferred_title: String,
    },
}

impl Target {
    pub fn is_anime(&self) -> bool {
        matches!(self, Self::Anime { .. })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum StreamKind {
    Hls,
    Dash,
    File,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Subtitle {
    pub url: String,
    pub language: String,
    pub label: String,
}

/// A direct stream, with the request headers its CDN needs.
#[derive(Clone, Debug)]
pub struct Media {
    pub url: String,
    /// mpv detects the format itself; kept so the resolver's guess can be tested.
    #[cfg_attr(not(test), allow(dead_code))]
    pub kind: StreamKind,
    pub headers: Vec<(String, String)>,
    pub subtitles: Vec<Subtitle>,
    pub server: Server,
    pub embed_url: String,
}

#[derive(Clone, Copy)]
struct SpeedStats {
    resolve_ms: f64,
    success_rate: f64,
}

#[derive(Default)]
struct State {
    cache: HashMap<String, (Media, Instant)>,
    misses: HashMap<String, Instant>,
    alternates: HashMap<String, Vec<Media>>,
    failed_origins: HashMap<String, HashSet<String>>,
    stats: HashMap<Server, SpeedStats>,
    sticky: HashMap<u32, Server>,
}

pub struct Extractor {
    client: Result<Client, String>,
    state: Mutex<State>,
}

struct Page {
    status: u16,
    content_type: String,
    body: String,
}

impl Default for Extractor {
    fn default() -> Self {
        let client = Client::builder()
            .timeout(HTTP_TIMEOUT)
            .connect_timeout(Duration::from_secs(3))
            .user_agent(BROWSER_USER_AGENT)
            .build()
            .map_err(|error| error.to_string());
        Self {
            client,
            state: Mutex::new(State::default()),
        }
    }
}

impl Extractor {
    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    fn get(&self, url: &str, headers: &[(&str, String)], max_bytes: u64) -> Option<Page> {
        fetch(self.client.as_ref().ok()?, url, headers, max_bytes)
    }

    fn record(&self, server: Server, succeeded: bool, elapsed: Duration) {
        let mut state = self.state();
        let previous = state.stats.get(&server).copied().unwrap_or(SpeedStats {
            resolve_ms: server.default_score(),
            success_rate: if server == Server::Rozgarlelo {
                0.9
            } else {
                0.7
            },
        });
        let alpha = 0.35;
        let ms = elapsed.as_secs_f64() * 1000.0;
        state.stats.insert(
            server,
            SpeedStats {
                resolve_ms: if succeeded && ms >= 25.0 {
                    previous.resolve_ms + alpha * (ms - previous.resolve_ms)
                } else {
                    previous.resolve_ms
                },
                success_rate: previous.success_rate
                    + alpha * (f64::from(u8::from(succeeded)) - previous.success_rate),
            },
        );
    }

    fn score(&self, server: Server) -> f64 {
        self.state().stats.get(&server).map_or_else(
            || server.default_score(),
            |stats| stats.resolve_ms + (1.0 - stats.success_rate) * 3_500.0,
        )
    }

    fn cached(&self, embed_url: &str) -> Option<Media> {
        let mut state = self.state();
        match state.cache.get(embed_url) {
            Some((media, stored)) if stored.elapsed() < CACHE_TTL => Some(media.clone()),
            Some(_) => {
                state.cache.remove(embed_url);
                None
            }
            None => None,
        }
    }

    fn remember(&self, embed_url: &str, media: Option<&Media>) {
        let mut state = self.state();
        match media {
            Some(media) => {
                if state.cache.len() >= MAX_CACHE_ENTRIES {
                    let oldest = state
                        .cache
                        .iter()
                        .min_by_key(|(_, (_, stored))| *stored)
                        .map(|(key, _)| key.clone());
                    if let Some(oldest) = oldest {
                        state.cache.remove(&oldest);
                    }
                }
                state.misses.remove(embed_url);
                state
                    .cache
                    .insert(embed_url.to_owned(), (media.clone(), Instant::now()));
            }
            None => {
                state.misses.insert(embed_url.to_owned(), Instant::now());
            }
        }
    }

    fn recently_failed(&self, embed_url: &str) -> bool {
        self.state()
            .misses
            .get(embed_url)
            .is_some_and(|at| at.elapsed() < MISS_TTL)
    }

    /// Extracts the stream behind one embed page, using the five-minute cache.
    pub fn extract(&self, server: Server, embed_url: &str) -> Option<Media> {
        if let Some(media) = self.cached(embed_url) {
            return Some(media);
        }
        if !server.tries_http() || self.recently_failed(embed_url) {
            return None;
        }
        let started = Instant::now();
        let media = if server == Server::Nxsha {
            // Server 2 builds its player in JavaScript: plain HTTP never sees the stream.
            sniff(server, embed_url)
        } else {
            self.extract_via_http(server, embed_url)
        };
        self.record(server, media.is_some(), started.elapsed());
        self.remember(embed_url, media.as_ref());
        media
    }

    /// Finds a direct stream for `target`.
    ///
    /// With a `preferred` server only that server is tried. Otherwise the servers race in
    /// priority order: the series' last working server (or the fastest one this session) starts
    /// first, and the others join one at a time, sooner when everything running has failed.
    pub fn resolve(
        self: &Arc<Self>,
        target: Target,
        preferred: Option<Server>,
        excluded: &[Server],
    ) -> Result<Media, String> {
        if target.is_anime() {
            return crate::anime::resolve(self, &target, preferred, excluded);
        }
        let candidates = match preferred {
            Some(server) => vec![server],
            None => self.race_order(&target, excluded),
        };
        if candidates.is_empty() {
            return Err(
                "No other server has an ad-free stream right now. Try again later or use the web player."
                    .to_owned(),
            );
        }
        for server in &candidates {
            if let Some(media) = self.cached(&server.embed_url(&target)) {
                return Ok(media);
            }
        }
        let winner = self.race(&target, &candidates);
        if let Some(media) = &winner
            && let Target::Tmdb {
                id, series: true, ..
            } = &target
        {
            self.state().sticky.insert(*id, media.server);
        }
        winner.ok_or_else(|| match preferred {
            Some(server) => format!(
                "{} has no ad-free stream for this title right now. Try Auto or another server.",
                server.short_label()
            ),
            None => "No server has an ad-free stream for this title right now.".to_owned(),
        })
    }

    /// Resolves in the background so pressing Play later starts at once.
    pub fn prewarm(self: &Arc<Self>, target: Target) {
        let extractor = Arc::clone(self);
        thread::spawn(move || {
            let _ = extractor.resolve(target, None, &[]);
        });
    }

    fn race_order(&self, target: &Target, excluded: &[Server]) -> Vec<Server> {
        let sticky = match target {
            Target::Tmdb {
                id, series: true, ..
            } => self.state().sticky.get(id).copied(),
            _ => None,
        };
        let mut servers: Vec<Server> = Server::ALL
            .into_iter()
            .filter(|server| server.tries_http() && !excluded.contains(server))
            .collect();
        servers.sort_by(|a, b| {
            let rank = |server: &Server| {
                if Some(*server) == sticky {
                    -1.0
                } else {
                    self.score(*server)
                }
            };
            rank(a).total_cmp(&rank(b))
        });
        servers
    }

    fn race(self: &Arc<Self>, target: &Target, candidates: &[Server]) -> Option<Media> {
        let (sender, results) = mpsc::channel::<Option<Media>>();
        let deadline = Instant::now() + RACE_BUDGET;
        let mut started = 0;
        let mut running = 0;
        let mut next_start = Instant::now();
        loop {
            let now = Instant::now();
            if started < candidates.len() && (running == 0 || now >= next_start) {
                let server = candidates[started];
                let (extractor, sender) = (Arc::clone(self), sender.clone());
                let embed_url = server.embed_url(target);
                thread::spawn(move || {
                    let _ = sender.send(extractor.extract(server, &embed_url));
                });
                next_start = now
                    + if started == 0 {
                        LEAD_HEAD_START
                    } else {
                        STAGGER
                    };
                started += 1;
                running += 1;
                continue;
            }
            if now >= deadline {
                return None;
            }
            let wait_until = if started < candidates.len() {
                next_start.min(deadline)
            } else {
                deadline
            };
            match results.recv_timeout(wait_until.saturating_duration_since(now)) {
                Ok(Some(media)) => return Some(media),
                Ok(None) => {
                    running -= 1;
                    if running == 0 && started == candidates.len() {
                        return None;
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => return None,
            }
        }
    }

    /// Another CDN for the same title after `failed_url` would not play, if one was found.
    pub fn alternate(&self, embed_url: &str, failed_url: &str) -> Option<Media> {
        let mut state = self.state();
        state.cache.remove(embed_url);
        let failed = state
            .failed_origins
            .entry(embed_url.to_owned())
            .or_default();
        if let Some(origin) = origin_of(failed_url) {
            failed.insert(origin.to_ascii_lowercase());
        }
        let failed = failed.clone();
        let queue = state.alternates.get_mut(embed_url)?;
        while !queue.is_empty() {
            let next = queue.remove(0);
            if origin_of(&next.url).is_none_or(|origin| !failed.contains(&origin.to_lowercase())) {
                state
                    .cache
                    .insert(embed_url.to_owned(), (next.clone(), Instant::now()));
                return Some(next);
            }
        }
        state.alternates.remove(embed_url);
        None
    }

    /// Forgets a stream that resolved but would not play, so the next try starts fresh.
    pub fn invalidate(&self, media: &Media) {
        self.record(media.server, false, Duration::ZERO);
        if media.embed_url.starts_with("anilumos://") {
            crate::anime::invalidate_cached(&media.embed_url);
        }
        let mut state = self.state();
        state.cache.remove(&media.embed_url);
        state.misses.remove(&media.embed_url);
    }

    fn extract_via_http(&self, server: Server, embed_url: &str) -> Option<Media> {
        let origin = origin_of(embed_url);
        let mut headers = vec![
            (
                "Accept",
                "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8".to_owned(),
            ),
            ("Accept-Language", "en-US,en;q=0.9".to_owned()),
        ];
        if let Some(origin) = &origin {
            headers.push(("Referer", format!("{origin}/")));
        }
        let page = self.get(embed_url, &headers, 3 * 1024 * 1024)?;
        if !(200..300).contains(&page.status)
            || page.body.trim().is_empty()
            || looks_like_bot_challenge(&page.body)
        {
            return None;
        }
        if let Some(media) = parse_direct_media(server, embed_url, &page.body) {
            return Some(media);
        }
        if embed_url.to_ascii_lowercase().contains("modiplay.xyz")
            || page.body.to_ascii_lowercase().contains("/proxy.php")
        {
            return self.extract_proxy_frames(server, embed_url, &page.body);
        }
        None
    }

    /// Rozgarlelo-style servers: the page lists CDN mirrors as `proxy.php` frames. All mirrors
    /// are fetched at once; a primary CDN wins straight away, a backup gets a short grace period
    /// for a primary to answer. The rest are kept as alternates.
    fn extract_proxy_frames(
        &self,
        server: Server,
        embed_url: &str,
        outer_html: &str,
    ) -> Option<Media> {
        let candidates = proxy_candidates(embed_url, outer_html);
        if candidates.is_empty() {
            return None;
        }
        let failed_origins = self
            .state()
            .failed_origins
            .get(embed_url)
            .cloned()
            .unwrap_or_default();
        let client = self.client.as_ref().ok()?.clone();
        let (sender, results) = mpsc::channel::<Option<(u8, Media)>>();
        for candidate in &candidates {
            let (client, sender) = (client.clone(), sender.clone());
            let (frame_url, priority) = (candidate.frame_url.clone(), candidate.priority);
            let embed_url = embed_url.to_owned();
            // Detached, so a slow mirror never holds up one that already answered.
            thread::spawn(move || {
                let headers = [
                    ("Referer", embed_url.clone()),
                    ("Accept", "text/html,application/xhtml+xml,*/*".to_owned()),
                ];
                let found = fetch(&client, &frame_url, &headers, 2 * 1024 * 1024)
                    .filter(|page| {
                        (200..300).contains(&page.status)
                            && !page.body.trim().is_empty()
                            && !looks_like_bot_challenge(&page.body)
                    })
                    .and_then(|page| {
                        parse_proxy_player(
                            &client, server, &embed_url, &frame_url, &page.body, true,
                        )
                    })
                    .map(|media| (priority, media));
                let _ = sender.send(found);
            });
        }
        {
            drop(sender);
            let started = Instant::now();
            let mut found: Vec<(u8, Media)> = Vec::new();
            let mut grace_until: Option<Instant> = None;
            let mut pending = candidates.len();
            while pending > 0 {
                let limit = grace_until.unwrap_or(started + PROXY_FETCH_TIMEOUT);
                let Ok(result) =
                    results.recv_timeout(limit.saturating_duration_since(Instant::now()))
                else {
                    break;
                };
                pending -= 1;
                let Some((priority, media)) = result else {
                    continue;
                };
                let usable = origin_of(&media.url)
                    .is_none_or(|origin| !failed_origins.contains(&origin.to_lowercase()));
                found.push((priority, media));
                if usable && priority <= 1 {
                    break;
                }
                if usable && grace_until.is_none() {
                    grace_until = Some(Instant::now() + PROXY_BACKUP_GRACE);
                }
            }
            // Mirrors still loading finish in the background; their results are dropped.
            while let Ok(Some(late)) = results.try_recv() {
                found.push(late);
            }
            let mut ranked: Vec<(u8, Media)> = found
                .iter()
                .filter(|(_, media)| {
                    origin_of(&media.url)
                        .is_none_or(|origin| !failed_origins.contains(&origin.to_lowercase()))
                })
                .cloned()
                .collect();
            if ranked.is_empty() && failed_origins.is_empty() {
                ranked = found;
            }
            ranked.sort_by_key(|(priority, _)| *priority);
            let mut ranked = ranked.into_iter().map(|(_, media)| media);
            let winner = ranked.next()?;
            let rest: Vec<Media> = ranked.collect();
            let mut state = self.state();
            if rest.is_empty() {
                state.alternates.remove(embed_url);
            } else {
                state.alternates.insert(embed_url.to_owned(), rest);
            }
            Some(winner)
        }
    }
}

fn parse_proxy_player(
    client: &Client,
    server: Server,
    embed_url: &str,
    proxy_url: &str,
    html: &str,
    verify_online: bool,
) -> Option<Media> {
    let proxy_origin = origin_of(proxy_url).or_else(|| origin_of(embed_url));
    let direct = PROXY_VAR_SRC
        .captures_iter(html)
        .filter_map(|caps| normalize_url(proxy_url, &caps[1]))
        .find(|url| !is_ad_url(url));
    let inner_embed = PROXY_EMBED_URL
        .captures(html)
        .and_then(|caps| normalize_url(proxy_url, &caps[1]));
    let seg_ref = PROXY_SEG_REF
        .captures(html)
        .and_then(|caps| normalize_url(proxy_url, &caps[1]));
    let subtitles = extract_subtitles(proxy_url, html);

    if let Some(direct) = direct {
        let referer = seg_ref
            .clone()
            .or(inner_embed)
            .or_else(|| proxy_origin.as_ref().map(|origin| format!("{origin}/")))?;
        let headers = playback_headers(&referer);
        let kind = if verify_online {
            let probe_headers: Vec<(&str, String)> = headers
                .iter()
                .map(|(name, value)| (name.as_str(), value.clone()))
                .chain([("Accept", "*/*".to_owned())])
                .collect();
            fetch(client, &direct, &probe_headers, 4 * 1024)
                .filter(|page| (200..300).contains(&page.status))
                .and_then(|page| {
                    let start = page.body.trim_start();
                    if page.content_type.contains("mpegurl")
                        || page.content_type.contains("m3u8")
                        || start.starts_with("#EXTM3U")
                    {
                        Some(StreamKind::Hls)
                    } else if page.content_type.contains("dash+xml") || start.starts_with("<MPD") {
                        Some(StreamKind::Dash)
                    } else if page.content_type.starts_with("video/") {
                        Some(StreamKind::File)
                    } else {
                        is_direct_media_url(&direct)
                            .then(|| infer_kind(&direct))
                            .flatten()
                    }
                })
        } else {
            infer_kind(&direct).or_else(|| {
                direct
                    .to_ascii_lowercase()
                    .contains("master")
                    .then_some(StreamKind::Hls)
            })
        };
        if let Some(kind) = kind {
            return Some(Media {
                url: direct,
                kind,
                headers,
                subtitles,
                server,
                embed_url: embed_url.to_owned(),
            });
        }
    }

    let mut parsed = parse_direct_media(server, proxy_url, html)?;
    if let Some(seg_ref) = &seg_ref {
        parsed.headers = playback_headers(seg_ref);
    }
    let mut all = subtitles;
    for subtitle in parsed.subtitles {
        if !all.iter().any(|known| known.url == subtitle.url) {
            all.push(subtitle);
        }
    }
    parsed.subtitles = all;
    parsed.embed_url = embed_url.to_owned();
    Some(parsed)
}

fn fetch(client: &Client, url: &str, headers: &[(&str, String)], max_bytes: u64) -> Option<Page> {
    let mut request = client.get(url);
    for (name, value) in headers {
        request = request.header(*name, value);
    }
    let response = request.send().ok()?;
    let status = response.status().as_u16();
    let content_type = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let mut bytes = Vec::new();
    response.take(max_bytes).read_to_end(&mut bytes).ok()?;
    Some(Page {
        status,
        content_type,
        body: String::from_utf8_lossy(&bytes).into_owned(),
    })
}

fn playback_headers(referer: &str) -> Vec<(String, String)> {
    let mut headers = vec![("Referer".to_owned(), referer.to_owned())];
    if let Some(origin) = origin_of(referer) {
        headers.push(("Origin".to_owned(), origin));
    }
    headers
}

/// Finds a stream URL written into the page itself (JSON fields, `<video>` tags, a vixsrc
/// `window.masterPlaylist` block or a bare `.m3u8` link).
pub fn parse_direct_media(server: Server, embed_url: &str, html: &str) -> Option<Media> {
    let referer = origin_of(embed_url).map_or_else(|| embed_url.to_owned(), |o| format!("{o}/"));
    let headers = playback_headers(&referer);
    let subtitles = extract_subtitles(embed_url, html);

    if let Some(url) = parse_master_playlist(embed_url, html) {
        return Some(Media {
            url,
            kind: StreamKind::Hls,
            headers,
            subtitles,
            server,
            embed_url: embed_url.to_owned(),
        });
    }

    let mut candidates: Vec<String> = Vec::new();
    for regex in MEDIA_URLS.iter() {
        for caps in regex.captures_iter(html) {
            if let Some(url) = normalize_url(embed_url, &caps[1])
                && is_direct_media_url(&url)
                && !is_ad_url(&url)
                && !candidates.contains(&url)
            {
                candidates.push(url);
            }
        }
    }
    let has = |url: &String, needle: &str| url.to_ascii_lowercase().contains(needle);
    let best = candidates
        .iter()
        .find(|url| has(url, ".m3u8"))
        .or_else(|| {
            candidates
                .iter()
                .find(|url| has(url, "master.txt") || has(url, "playlist"))
        })
        .or_else(|| candidates.iter().find(|url| has(url, ".mpd")))
        .or(candidates.first())?
        .clone();
    Some(Media {
        kind: infer_kind(&best).unwrap_or(StreamKind::Hls),
        url: best,
        headers,
        subtitles,
        server,
        embed_url: embed_url.to_owned(),
    })
}

fn parse_master_playlist(embed_url: &str, html: &str) -> Option<String> {
    let start = MASTER_PLAYLIST_START.find(html)?;
    let open = start.end() - 1;
    let bytes = html.as_bytes();
    let mut depth = 0usize;
    let mut end = None;
    for (index, byte) in bytes
        .iter()
        .enumerate()
        .take(html.len().min(open + 2_000))
        .skip(open)
    {
        match byte {
            b'{' => depth += 1,
            b'}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    end = Some(index + 1);
                    break;
                }
            }
            _ => {}
        }
    }
    let block = html.get(open..end?)?;
    let base = normalize_url(embed_url, &MASTER_URL.captures(block)?[1])?;
    let token = &MASTER_TOKEN.captures(block)?[1];
    let expires = &MASTER_EXPIRES.captures(block)?[1];
    if token.trim().is_empty() || expires.trim().is_empty() {
        return None;
    }
    let separator = if base.contains('?') { '&' } else { '?' };
    Some(format!(
        "{base}{separator}token={}&expires={}&h=1",
        encode(token),
        encode(expires)
    ))
}

#[derive(Debug, PartialEq, Eq)]
struct ProxyCandidate {
    frame_url: String,
    priority: u8,
}

fn proxy_candidates(embed_url: &str, outer_html: &str) -> Vec<ProxyCandidate> {
    let Some(origin) = origin_of(embed_url) else {
        return Vec::new();
    };
    let mut seen = HashSet::new();
    let mut list = Vec::new();
    let mut add = |platform: &str, code: Option<&str>, explicit: Option<String>| {
        let platform = platform.trim().to_ascii_lowercase();
        let code = code.unwrap_or_default().trim();
        let frame_url = match explicit {
            Some(url) => url,
            None if !platform.is_empty() && !code.is_empty() => format!(
                "{origin}/proxy.php?p={}&c={}&noredirect=1",
                encode(&platform),
                encode(code)
            ),
            None => return,
        };
        let key = if !platform.is_empty() && !code.is_empty() {
            format!("{platform}:{code}")
        } else {
            frame_url.clone()
        };
        if !seen.insert(key) {
            return;
        }
        let priority = match platform.as_str() {
            "filesunny" => 0,
            "vidara" => 1,
            "vidrift" => 2,
            "earnvids" => 3,
            "vsembed" => 4,
            _ => 5,
        };
        list.push(ProxyCandidate {
            frame_url,
            priority,
        });
    };
    for tag in DATA_TAG.find_iter(outer_html) {
        let tag = tag.as_str();
        if let (Some(platform), Some(code)) = (DATA_PLATFORM.captures(tag), DATA_CODE.captures(tag))
        {
            add(&platform[1], Some(&code[1]), None);
        }
    }
    if let Some(src) = PLAYER_FRAME_SRC.captures(outer_html)
        && let Some(frame) = normalize_url(embed_url, &src[1])
    {
        let platform = QUERY_P
            .captures(&frame)
            .map(|caps| caps[1].to_owned())
            .unwrap_or_default();
        let code = QUERY_C.captures(&frame).map(|caps| caps[1].to_owned());
        add(&platform, code.as_deref(), Some(frame));
    }
    list.sort_by_key(|candidate| candidate.priority);
    list.truncate(4);
    list
}

fn extract_subtitles(base_url: &str, html: &str) -> Vec<Subtitle> {
    let mut tracks: Vec<Subtitle> = Vec::new();
    let mut push = |raw: &str, label: Option<&str>| {
        let Some(url) = normalize_url(base_url, raw) else {
            return;
        };
        if !is_subtitle_url(&url) || tracks.iter().any(|track| track.url == url) {
            return;
        }
        let label = label.map(str::trim).filter(|label| !label.is_empty());
        let language = infer_language(label.unwrap_or(&url));
        tracks.push(Subtitle {
            label: label.map_or_else(|| language.to_uppercase(), str::to_owned),
            language: language.to_owned(),
            url,
        });
    };
    for object in TRACK_JSON_OBJECT.find_iter(html) {
        let object = object.as_str();
        if let Some(url) = TRACK_URL_FIELD.captures(object) {
            let label = TRACK_LABEL_FIELD.captures(object);
            push(&url[1], label.as_ref().map(|caps| &caps[1]));
        }
    }
    for tag in HTML_TRACK_TAG.find_iter(html) {
        let tag = tag.as_str();
        if let Some(src) = HTML_TRACK_SRC.captures(tag) {
            let label = HTML_TRACK_LABEL.captures(tag);
            push(&src[1], label.as_ref().map(|caps| &caps[1]));
        }
    }
    for caps in SUBTITLE_URL.captures_iter(html) {
        push(&caps[1], None);
    }
    tracks
}

fn infer_language(hint: &str) -> &'static str {
    let lower = hint.to_lowercase();
    let starts = |code: &str| {
        lower.starts_with(&format!("{code} ")) || lower.starts_with(&format!("{code}-"))
    };
    let has = |needle: &str| lower.contains(needle);
    if starts("en") || has("english") || has(".eng.") || has("/en") {
        "en"
    } else if starts("es") || has("spanish") || has("español") || has(".spa.") || has("/es") {
        "es"
    } else if starts("hi") || has("hindi") || has(".hin.") || has("/hi") {
        "hi"
    } else if starts("ja") || has("japanese") || has(".jpn.") || has("/ja") {
        "ja"
    } else if starts("ar") || has("arabic") || has(".ara.") || has("/ar") {
        "ar"
    } else if starts("fr") || has("french") || has("français") || has("/fr") {
        "fr"
    } else if starts("de") || has("german") || has("deutsch") || has("/de") {
        "de"
    } else if starts("it") || has("italian") || has("italiano") || has("/it") {
        "it"
    } else if starts("pt") || has("portuguese") || has("português") || has("/pt") {
        "pt"
    } else {
        "und"
    }
}

pub fn infer_kind(url: &str) -> Option<StreamKind> {
    let lower = url.to_ascii_lowercase();
    let clean = lower.split(['?', '#']).next().unwrap_or_default();
    if clean.ends_with(".m3u8")
        || lower.contains(".m3u8")
        || clean.ends_with("/master.txt")
        || clean.ends_with("/playlist.txt")
        || (clean.contains("/playlist/") && lower.contains("token="))
    {
        Some(StreamKind::Hls)
    } else if clean.ends_with(".mpd") || lower.contains(".mpd") {
        Some(StreamKind::Dash)
    } else if [".mp4", ".m4v", ".mkv", ".webm"]
        .iter()
        .any(|extension| clean.ends_with(extension))
    {
        Some(StreamKind::File)
    } else {
        None
    }
}

fn is_direct_media_url(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    if !lower.starts_with("http://") && !lower.starts_with("https://") {
        return false;
    }
    let path = lower.split(['?', '#']).next().unwrap_or_default();
    const NOT_MEDIA: [&str; 12] = [
        ".js", ".css", ".html", ".png", ".jpg", ".jpeg", ".webp", ".svg", ".woff2", ".woff", ".ts",
        ".m4s",
    ];
    if NOT_MEDIA.iter().any(|extension| path.ends_with(extension))
        || lower.contains("/ads")
        || lower.contains("doubleclick")
        || lower.contains("vast.xml")
        || path.contains("/_next/")
        || path.contains("/__next")
        || path.ends_with("/robots.txt")
    {
        return false;
    }
    infer_kind(url).is_some()
}

fn is_subtitle_url(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    if !lower.starts_with("http://") && !lower.starts_with("https://") {
        return false;
    }
    let path = lower.split(['?', '#']).next().unwrap_or_default();
    if [".vtt", ".srt", ".ass", ".ssa", ".ttml"]
        .iter()
        .any(|extension| path.ends_with(extension))
    {
        return true;
    }
    (path.contains("sub_proxy") || path.contains("subtitle"))
        && [".vtt", "%2evtt", ".srt", "%2esrt"]
            .iter()
            .any(|needle| lower.contains(needle))
}

const AD_DOMAINS: [&str; 19] = [
    "doubleclick.net",
    "googlesyndication.com",
    "adservice.google.com",
    "adsterra.com",
    "popads.net",
    "popcash.net",
    "propellerads.com",
    "monetag.com",
    "exoclick.com",
    "adkeeper.com",
    "criteo.com",
    "taboola.com",
    "outbrain.com",
    "mgid.com",
    "hilltopads.net",
    "clickadu.com",
    "ad-maven.com",
    "adcash.com",
    "juicyads.com",
];

fn is_ad_url(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    if lower.contains("/ads") || lower.contains("vast.xml") || lower.contains("/popunder") {
        return true;
    }
    url::Url::parse(url)
        .ok()
        .and_then(|url| url.host_str().map(str::to_owned))
        .is_some_and(|host| {
            AD_DOMAINS
                .iter()
                .any(|domain| host == *domain || host.ends_with(&format!(".{domain}")))
        })
}

fn looks_like_bot_challenge(html: &str) -> bool {
    let lower = html.to_ascii_lowercase();
    lower.contains("cf-turnstile")
        || lower.contains("cf-challenge")
        || lower.contains("just a moment...")
        || lower.contains("attention required! | cloudflare")
}

pub fn origin_of(url: &str) -> Option<String> {
    let scheme_end = url.find("://").filter(|index| *index > 0)?;
    let host_start = scheme_end + 3;
    let host_end = url[host_start..]
        .find(['/', '?', '#'])
        .map_or(url.len(), |index| host_start + index);
    let authority = &url[host_start..host_end];
    (!authority.is_empty()).then(|| format!("{}://{authority}", &url[..scheme_end]))
}

fn normalize_url(base: &str, raw: &str) -> Option<String> {
    let cleaned = raw
        .trim()
        .replace("\\/", "/")
        .replace("\\u0026", "&")
        .replace("\\u003d", "=")
        .replace("\\u003D", "=")
        .replace("\\u002F", "/")
        .replace("\\u002f", "/")
        .replace("&amp;", "&");
    let lower = cleaned.to_ascii_lowercase();
    if cleaned.is_empty() {
        None
    } else if lower.starts_with("https://") || lower.starts_with("http://") {
        Some(cleaned)
    } else if cleaned.starts_with("//") {
        Some(format!("https:{cleaned}"))
    } else if cleaned.starts_with('/') {
        origin_of(base).map(|origin| format!("{origin}{cleaned}"))
    } else {
        None
    }
}

pub(crate) fn curl_command() -> std::process::Command {
    let mut cmd = std::process::Command::new("curl");
    cmd.stdin(std::process::Stdio::null());
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// Fetches a URL using the system `curl` binary (for hosts whose TLS fingerprint rejects rustls).
pub(crate) fn curl_bytes(
    url: &str,
    headers: &[(&str, &str)],
    timeout: Duration,
) -> Option<Vec<u8>> {
    let mut cmd = curl_command();
    let max_secs = timeout.as_secs().max(1).to_string();
    cmd.args([
        "--silent",
        "--show-error",
        "--location",
        "--fail",
        "--max-time",
        &max_secs,
    ]);
    for (name, value) in headers {
        cmd.args(["-H", &format!("{name}: {value}")]);
    }
    cmd.args(["--", url]);
    let output = cmd.output().ok()?;
    (output.status.success() && !output.stdout.is_empty()).then_some(output.stdout)
}

/// Percent-encodes a query value, leaving values that are already encoded unchanged.
fn encode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = String::with_capacity(value.len());
    for (index, &byte) in bytes.iter().enumerate() {
        let encoded = byte == b'%'
            && bytes.get(index + 1).is_some_and(u8::is_ascii_hexdigit)
            && bytes.get(index + 2).is_some_and(u8::is_ascii_hexdigit);
        if encoded || byte.is_ascii_alphanumeric() || b"-_.~,".contains(&byte) {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

fn regex(pattern: &str) -> Regex {
    Regex::new(pattern).expect("valid extractor pattern")
}

static MASTER_PLAYLIST_START: LazyLock<Regex> =
    LazyLock::new(|| regex(r"(?i)window\.masterPlaylist\s*=\s*\{"));
static MASTER_URL: LazyLock<Regex> = LazyLock::new(|| regex(r#"url\s*:\s*["']([^"']+)["']"#));
static MASTER_TOKEN: LazyLock<Regex> =
    LazyLock::new(|| regex(r#"['"]?token['"]?\s*:\s*['"]([^'"]+)['"]"#));
static MASTER_EXPIRES: LazyLock<Regex> =
    LazyLock::new(|| regex(r#"['"]?expires['"]?\s*:\s*['"]([^'"]+)['"]"#));
static PLAYER_FRAME_SRC: LazyLock<Regex> =
    LazyLock::new(|| regex(r#"(?i)<iframe\b[^>]*\bsrc=["']([^"']*proxy\.php[^"']+)["']"#));
static DATA_TAG: LazyLock<Regex> =
    LazyLock::new(|| regex(r"(?i)<[^>]*data-(?:platform|code)=[^>]*>"));
static DATA_PLATFORM: LazyLock<Regex> =
    LazyLock::new(|| regex(r#"(?i)data-platform=["']([^"']+)["']"#));
static DATA_CODE: LazyLock<Regex> = LazyLock::new(|| regex(r#"(?i)data-code=["']([^"']+)["']"#));
static QUERY_P: LazyLock<Regex> = LazyLock::new(|| regex(r"(?i)[?&]p=([^&]+)"));
static QUERY_C: LazyLock<Regex> = LazyLock::new(|| regex(r"(?i)[?&]c=([^&]+)"));
static PROXY_VAR_SRC: LazyLock<Regex> = LazyLock::new(|| {
    regex(r#"(?i)var\s+(?:directSrc|src)\s*=\s*["']((?:https?:)?(?:\\/|/)[^"']+)["']"#)
});
static PROXY_SEG_REF: LazyLock<Regex> =
    LazyLock::new(|| regex(r#"(?i)var\s+SEG_REF\s*=\s*["']((?:https?:)?(?:\\/|/)[^"']+)["']"#));
static PROXY_EMBED_URL: LazyLock<Regex> =
    LazyLock::new(|| regex(r#"(?i)var\s+EMBED_URL\s*=\s*["']([^"']+)["']"#));
static MEDIA_URLS: LazyLock<[Regex; 3]> = LazyLock::new(|| {
    [
        regex(
            r#"(?i)["'](?:file|url|src|source|hls|playlist|streamUrl)["']\s*:\s*["']((?:https?:)?//[^"'\\]+|(?:https?:)?\\/\\/[^"']+)["']"#,
        ),
        regex(r#"(?i)<(?:video|source)\b[^>]*\bsrc=["']([^"']+)["']"#),
        regex(r#"(?i)(https?://[^\s"'<>\\]+\.(?:m3u8|mpd|mp4)(?:\?[^\s"'<>\\]*)?)"#),
    ]
});
static TRACK_JSON_OBJECT: LazyLock<Regex> = LazyLock::new(|| {
    regex(r"(?i)\{[^{}]{0,600}?(?:\.(?:vtt|srt|ass|ssa)|%2[Ee](?:vtt|srt|ass|ssa))[^{}]{0,600}?\}")
});
static TRACK_URL_FIELD: LazyLock<Regex> =
    LazyLock::new(|| regex(r#"(?i)["'](?:file|src|url)["']\s*:\s*["']([^"']+)["']"#));
static TRACK_LABEL_FIELD: LazyLock<Regex> =
    LazyLock::new(|| regex(r#"(?i)["'](?:label|lang|srclang)["']\s*:\s*["']([^"']+)["']"#));
static HTML_TRACK_TAG: LazyLock<Regex> = LazyLock::new(|| regex(r"(?i)<track\b[^>]*>"));
static HTML_TRACK_SRC: LazyLock<Regex> = LazyLock::new(|| regex(r#"(?i)\bsrc=["']([^"']+)["']"#));
static HTML_TRACK_LABEL: LazyLock<Regex> =
    LazyLock::new(|| regex(r#"(?i)\blabel=["']([^"']+)["']"#));
static SUBTITLE_URL: LazyLock<Regex> = LazyLock::new(|| {
    regex(r#"(?i)(https?:(?://|\\/\\/)[^\s"'<>]+\.(?:vtt|srt|ass|ssa)(?:\?[^\s"'<>]*)?)"#)
});

/// Plays the embed page in a hidden WebView and takes the stream it requests.
fn sniff(server: Server, embed_url: &str) -> Option<Media> {
    let captured = crate::sniffer::sniff(embed_url, Duration::from_secs(20))?;
    let lower = captured.url.to_ascii_lowercase();
    let kind = if lower.contains(".mpd") {
        StreamKind::Dash
    } else if lower.contains(".mp4") || lower.contains(".mkv") || lower.contains(".webm") {
        StreamKind::File
    } else {
        StreamKind::Hls
    };
    let subtitles = captured
        .subtitles
        .into_iter()
        .enumerate()
        .map(|(index, url)| Subtitle {
            url,
            language: "und".to_owned(),
            label: format!("Subtitle {}", index + 1),
        })
        .collect();
    Some(Media {
        url: captured.url,
        kind,
        headers: captured.headers,
        subtitles,
        server,
        embed_url: embed_url.to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const EMBED: &str = "https://rozgarlelo.modiplay.xyz/embed/tmdb/movie?id=550";

    /// Checks every server against the live sites:
    /// `cargo test live_servers -- --ignored --nocapture`.
    #[test]
    #[ignore = "uses the network"]
    fn live_servers() {
        let extractor = Extractor::default();
        let targets = [
            Target::Tmdb {
                id: 550,
                season: 1,
                episode: 1,
                series: false,
            },
            Target::Tmdb {
                id: 1396,
                season: 1,
                episode: 1,
                series: true,
            },
        ];
        for target in targets {
            for server in Server::ALL {
                let url = server.embed_url(&target);
                let started = Instant::now();
                let page = extractor.get(&url, &[("Accept", "text/html,*/*".to_owned())], 3 << 20);
                let summary = match &page {
                    Some(page) => format!(
                        "HTTP {} {} bytes{}",
                        page.status,
                        page.body.len(),
                        if looks_like_bot_challenge(&page.body) {
                            " (bot challenge)"
                        } else {
                            ""
                        }
                    ),
                    None => "no response".to_owned(),
                };
                let media = extractor.extract_via_http(server, &url);
                println!(
                    "{:<9} {:<6} {:<40} -> {} in {:.1}s",
                    server.short_label(),
                    if matches!(target, Target::Tmdb { series: true, .. }) {
                        "tv"
                    } else {
                        "movie"
                    },
                    summary,
                    media
                        .map(|media| media.url.chars().take(60).collect::<String>())
                        .unwrap_or_else(|| "FAILED".to_owned()),
                    started.elapsed().as_secs_f32()
                );
            }
        }
    }

    #[test]
    fn builds_embed_urls_for_movies_and_episodes() {
        let movie = Target::Tmdb {
            id: 550,
            series: false,
            season: 1,
            episode: 1,
        };
        let episode = Target::Tmdb {
            id: 1399,
            series: true,
            season: 2,
            episode: 3,
        };
        assert_eq!(Server::Rozgarlelo.embed_url(&movie), EMBED);
        assert_eq!(
            Server::Rozgarlelo.embed_url(&episode),
            "https://rozgarlelo.modiplay.xyz/embed/tmdb/tv?id=1399&s=2&e=3"
        );
        assert_eq!(
            Server::Ythd.embed_url(&episode),
            "https://ythd.org/embed/1399/2-3"
        );
    }

    #[test]
    fn normalizes_escaped_relative_and_protocol_relative_urls() {
        assert_eq!(
            normalize_url(EMBED, r"https:\/\/cdn.example\/a.m3u8?x=1&y=2").as_deref(),
            Some("https://cdn.example/a.m3u8?x=1&y=2")
        );
        assert_eq!(
            normalize_url(EMBED, "//cdn.example/b.mp4").as_deref(),
            Some("https://cdn.example/b.mp4")
        );
        assert_eq!(
            normalize_url(EMBED, "/proxy.php?p=a").as_deref(),
            Some("https://rozgarlelo.modiplay.xyz/proxy.php?p=a")
        );
        assert_eq!(normalize_url(EMBED, "relative.m3u8"), None);
    }

    #[test]
    fn classifies_media_and_rejects_page_assets() {
        assert_eq!(infer_kind("https://x/y/master.m3u8"), Some(StreamKind::Hls));
        assert_eq!(infer_kind("https://x/y/master.txt"), Some(StreamKind::Hls));
        assert_eq!(infer_kind("https://x/v.mp4?sig=1"), Some(StreamKind::File));
        assert_eq!(infer_kind("https://x/manifest.mpd"), Some(StreamKind::Dash));
        assert!(is_direct_media_url("https://x/a.m3u8"));
        assert!(!is_direct_media_url("https://x/_next/static/a.mp4"));
        assert!(!is_direct_media_url("https://x/seg-1.ts"));
        assert!(!is_direct_media_url("https://x/ads/preroll.mp4"));
    }

    #[test]
    fn prefers_hls_from_json_sources() {
        let html = r#"<script>var player = {"sources":[{"file":"https:\/\/cdn.example\/clip.mp4"},
            {"file":"https:\/\/cdn.example\/hls\/index.m3u8"}],
            "tracks":[{"file":"https://subs.example/en.vtt","label":"English"}]}</script>"#;
        let media = parse_direct_media(Server::Vidcore, EMBED, html).expect("media");
        assert_eq!(media.url, "https://cdn.example/hls/index.m3u8");
        assert_eq!(media.kind, StreamKind::Hls);
        assert_eq!(
            media.headers,
            vec![
                (
                    "Referer".to_owned(),
                    "https://rozgarlelo.modiplay.xyz/".to_owned()
                ),
                (
                    "Origin".to_owned(),
                    "https://rozgarlelo.modiplay.xyz".to_owned()
                )
            ]
        );
        assert_eq!(
            media.subtitles,
            vec![Subtitle {
                url: "https://subs.example/en.vtt".to_owned(),
                language: "en".to_owned(),
                label: "English".to_owned(),
            }]
        );
    }

    #[test]
    fn reads_vixsrc_master_playlist_block() {
        let html = r#"<script>window.masterPlaylist = {
            params: { 'token': 'abc123', 'expires': '1700000000', },
            url: 'https://vixsrc.to/playlist/12345?b=1',
        }</script>"#;
        let media =
            parse_direct_media(Server::Vixsrc, "https://vixsrc.to/embed/movie/1", html).unwrap();
        assert_eq!(
            media.url,
            "https://vixsrc.to/playlist/12345?b=1&token=abc123&expires=1700000000&h=1"
        );
        assert_eq!(media.kind, StreamKind::Hls);
    }

    #[test]
    fn lists_proxy_mirrors_by_cdn_priority() {
        let html = r#"
            <button data-platform="earnvids" data-code="e1">B</button>
            <button data-code="f1" data-platform="filesunny">A</button>
            <button data-platform="filesunny" data-code="f1">dup</button>
            <iframe id="playerFrame" src="/proxy.php?p=vidara&c=v1&noredirect=1"></iframe>"#;
        let list = proxy_candidates(EMBED, html);
        let urls: Vec<_> = list.iter().map(|c| c.frame_url.as_str()).collect();
        assert_eq!(
            urls,
            [
                "https://rozgarlelo.modiplay.xyz/proxy.php?p=filesunny&c=f1&noredirect=1",
                "https://rozgarlelo.modiplay.xyz/proxy.php?p=vidara&c=v1&noredirect=1",
                "https://rozgarlelo.modiplay.xyz/proxy.php?p=earnvids&c=e1&noredirect=1",
            ]
        );
    }

    #[test]
    fn reads_proxy_player_with_segment_referer() {
        let html = r#"<script>
            var EMBED_URL = "https://filesunny.example/e/abc";
            var SEG_REF = "https://cdn.filesunny.example/";
            var directSrc = "https:\/\/edge.example\/v\/master.txt";
            </script><track src="https://subs.example/hindi.srt" label="Hindi">"#;
        let client = Client::new();
        let media = parse_proxy_player(
            &client,
            Server::Rozgarlelo,
            EMBED,
            "https://rozgarlelo.modiplay.xyz/proxy.php?p=filesunny&c=f1",
            html,
            false,
        )
        .unwrap();
        assert_eq!(media.url, "https://edge.example/v/master.txt");
        assert_eq!(media.kind, StreamKind::Hls);
        assert_eq!(media.embed_url, EMBED);
        assert_eq!(
            media.headers[0],
            (
                "Referer".to_owned(),
                "https://cdn.filesunny.example/".to_owned()
            )
        );
        assert_eq!(media.subtitles[0].language, "hi");
    }

    #[test]
    fn ignores_ad_media_and_bot_challenges() {
        let html = r#"{"file":"https://doubleclick.net/promo.m3u8"}"#;
        assert!(parse_direct_media(Server::Nxsha, EMBED, html).is_none());
        assert!(looks_like_bot_challenge("<title>Just a moment...</title>"));
    }

    #[test]
    fn alternates_skip_cdns_that_failed() {
        let extractor = Extractor::default();
        let media = |url: &str| Media {
            url: url.to_owned(),
            kind: StreamKind::Hls,
            headers: Vec::new(),
            subtitles: Vec::new(),
            server: Server::Rozgarlelo,
            embed_url: EMBED.to_owned(),
        };
        extractor.state().alternates.insert(
            EMBED.to_owned(),
            vec![
                media("https://bad.example/b.m3u8"),
                media("https://good.example/c.m3u8"),
            ],
        );
        extractor
            .state()
            .failed_origins
            .entry(EMBED.to_owned())
            .or_default()
            .insert("https://bad.example".to_owned());
        let next = extractor
            .alternate(EMBED, "https://first.example/a.m3u8")
            .unwrap();
        assert_eq!(next.url, "https://good.example/c.m3u8");
        assert!(extractor.alternate(EMBED, &next.url).is_none());
    }

    #[test]
    fn encodes_query_values_once() {
        assert_eq!(encode("a b/c"), "a%20b%2Fc");
        assert_eq!(encode("already%2Fdone"), "already%2Fdone");
    }
}
