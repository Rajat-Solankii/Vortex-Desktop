use crate::{
    catalog::{
        CastMember, Credits, DetailInfo, Episode, Genre, Kind, Person, Season, Title, Trailer,
        Videos,
    },
    extractor::{self, Extractor, Media, Server, StreamKind, Subtitle, Target},
};
use regex::Regex;
use reqwest::{
    StatusCode,
    blocking::Client,
    header::{ACCEPT, CONTENT_TYPE, COOKIE, REFERER, SET_COOKIE, USER_AGENT},
};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::{Condvar, Mutex, OnceLock, mpsc},
    thread,
    time::{Duration, Instant},
};

const ANILIST_ENDPOINT: &str = "https://graphql.anilist.co";
const KONOHA_DATA_BASE: &str = "https://cdn.jsdelivr.net/gh/anilifecommunity/media-index@main/data";
const ANIZIP_BASE: &str = "https://api.ani.zip/mappings";
const ANIPM_BASE: &str = "https://ani.pm";
const SETTLAR_EMBED_BASE: &str = "https://embed.settlar.io";
const ANICHAN_BASE: &str = "https://anichan.to";
const ANIMEHEAVEN_BASE: &str = "https://animeheaven.me";

const CHROME_MOBILE_UA: &str = "Mozilla/5.0 (Linux; Android 14; Pixel 8) AppleWebKit/537.36 \
     (KHTML, like Gecko) Chrome/137.0.0.0 Mobile Safari/537.36";

const STREAM_CACHE_TTL: Duration = Duration::from_secs(10 * 60);
const META_CACHE_TTL: Duration = Duration::from_secs(30 * 60);
const ANIZIP_CACHE_TTL: Duration = Duration::from_secs(15 * 60);
const ANICHAN_SESSION_TTL: Duration = Duration::from_secs(90 * 60);
const NETWORK_TIMEOUT: Duration = Duration::from_secs(7);
const ANIPM_TIMEOUT: Duration = Duration::from_secs(5);
const SOURCE_STAGGER: Duration = Duration::from_millis(1_200);
const VORTEX2_HEAD_START: Duration = Duration::from_secs(8);
const ANILIST_MAX_CONCURRENT: usize = 2;
const ANILIST_MAX_RETRIES: usize = 2;

const SERIES_FORMATS: [&str; 3] = ["TV", "TV_SHORT", "ONA"];

pub const GENRE_LIST: &[(u32, &str)] = &[
    (10_000, "Action"),
    (10_001, "Adventure"),
    (10_002, "Comedy"),
    (10_003, "Drama"),
    (10_004, "Ecchi"),
    (10_005, "Fantasy"),
    (10_006, "Horror"),
    (10_007, "Mahou Shoujo"),
    (10_008, "Mecha"),
    (10_009, "Music"),
    (10_010, "Mystery"),
    (10_011, "Psychological"),
    (10_012, "Romance"),
    (10_013, "Sci-Fi"),
    (10_014, "Slice of Life"),
    (10_015, "Sports"),
    (10_016, "Supernatural"),
    (10_017, "Thriller"),
];

pub fn genre_id(name: &str) -> Option<u32> {
    GENRE_LIST
        .iter()
        .find(|(_, label)| label.eq_ignore_ascii_case(name))
        .map(|(id, _)| *id)
}

pub fn genre_name(id: u32) -> Option<&'static str> {
    GENRE_LIST
        .iter()
        .find(|(genre_id, _)| *genre_id == id)
        .map(|(_, label)| *label)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sort {
    Trending,
    Popularity,
    TopRated,
    Newest,
    Search,
}

#[derive(Clone, Debug)]
pub struct Query {
    pub sort: Sort,
    pub search: Option<String>,
    pub genre: Option<&'static str>,
    pub season: Option<&'static str>,
    pub season_year: Option<u32>,
    pub year: Option<u32>,
    pub status: Option<&'static str>,
    pub format: Option<&'static str>,
    pub page: u32,
}

impl Query {
    fn base(sort: Sort) -> Self {
        Self {
            sort,
            search: None,
            genre: None,
            season: None,
            season_year: None,
            year: None,
            status: None,
            format: None,
            page: 1,
        }
    }

    pub fn season(season: &'static str, year: u32) -> Self {
        let mut query = Self::base(Sort::Popularity);
        query.season = Some(season);
        query.season_year = Some(year);
        query
    }

    pub fn airing() -> Self {
        let mut query = Self::base(Sort::Trending);
        query.status = Some("RELEASING");
        query
    }

    pub fn trending() -> Self {
        Self::base(Sort::Trending)
    }

    pub fn popular() -> Self {
        Self::base(Sort::Popularity)
    }

    pub fn top_rated() -> Self {
        Self::base(Sort::TopRated)
    }

    pub fn movies() -> Self {
        let mut query = Self::base(Sort::Popularity);
        query.format = Some("MOVIE");
        query
    }

    pub fn discover(sort: Sort, genre: Option<&'static str>, year: Option<u32>) -> Self {
        let mut query = Self::base(sort);
        query.genre = genre;
        query.year = year;
        query
    }

    pub fn search(text: impl Into<String>, page: u32) -> Self {
        let mut query = Self::base(Sort::Search);
        query.search = Some(text.into());
        query.page = page.max(1);
        query
    }
}

struct Cached<T> {
    value: T,
    stored_at: Instant,
}

#[derive(Default)]
struct State {
    stream_cache: HashMap<String, Cached<Media>>,
    meta_titles: HashMap<u32, Cached<Vec<String>>>,
    logos: HashMap<u32, Cached<Option<String>>>,
    recommendations: HashMap<u32, Cached<Vec<Title>>>,
    ani_zip: HashMap<u32, Cached<Option<Value>>>,
    sticky_source: HashMap<u32, Server>,
    anichan_session: Option<(String, Instant)>,
}

impl State {
    fn trim<K: Clone + Eq + std::hash::Hash, V>(map: &mut HashMap<K, Cached<V>>, limit: usize) {
        while map.len() >= limit {
            let oldest = map
                .iter()
                .min_by_key(|(_, entry)| entry.stored_at)
                .map(|(key, _)| key.clone());
            let Some(key) = oldest else {
                break;
            };
            map.remove(&key);
        }
    }
}

fn cache() -> &'static Mutex<State> {
    static CACHE: OnceLock<Mutex<State>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(State::default()))
}

fn http_client(timeout: Duration) -> Result<&'static Client, String> {
    static FAST_CLIENT: OnceLock<Result<Client, String>> = OnceLock::new();
    static STANDARD_CLIENT: OnceLock<Result<Client, String>> = OnceLock::new();
    let slot = if timeout <= ANIPM_TIMEOUT {
        &FAST_CLIENT
    } else {
        &STANDARD_CLIENT
    };
    slot.get_or_init(|| {
        Client::builder()
            .connect_timeout(Duration::from_secs(4))
            .timeout(timeout)
            .user_agent(CHROME_MOBILE_UA)
            .build()
            .map_err(|error| error.to_string())
    })
    .as_ref()
    .map_err(Clone::clone)
}

fn anilist_gate() -> &'static (Mutex<usize>, Condvar) {
    static GATE: OnceLock<(Mutex<usize>, Condvar)> = OnceLock::new();
    GATE.get_or_init(|| (Mutex::new(0), Condvar::new()))
}

/// Limits concurrent AniList requests to prevent HTTP 429 burst failures.
struct AniListPermit;

impl AniListPermit {
    fn acquire() -> Self {
        let (lock, cvar) = anilist_gate();
        let mut active = lock.lock().unwrap_or_else(|poison| poison.into_inner());
        while *active >= ANILIST_MAX_CONCURRENT {
            active = cvar
                .wait(active)
                .unwrap_or_else(|poison| poison.into_inner());
        }
        *active += 1;
        Self
    }
}

impl Drop for AniListPermit {
    fn drop(&mut self) {
        let (lock, cvar) = anilist_gate();
        let mut active = lock.lock().unwrap_or_else(|poison| poison.into_inner());
        *active = active.saturating_sub(1);
        cvar.notify_one();
    }
}

fn post_anilist(query: &str, variables: Value) -> Result<Value, String> {
    let client = http_client(NETWORK_TIMEOUT)?;
    let body = json!({
        "query": query,
        "variables": variables,
    });
    let mut last_error = "Could not connect to AniList.".to_owned();
    for attempt in 0..=ANILIST_MAX_RETRIES {
        let wait = {
            let _permit = AniListPermit::acquire();
            let response = client
                .post(ANILIST_ENDPOINT)
                .header(CONTENT_TYPE, "application/json")
                .header(ACCEPT, "application/json")
                .header(USER_AGENT, CHROME_MOBILE_UA)
                .json(&body)
                .send();
            match response {
                Ok(resp) if resp.status() == StatusCode::TOO_MANY_REQUESTS => {
                    let retry_secs = resp
                        .headers()
                        .get("retry-after")
                        .and_then(|value| value.to_str().ok())
                        .and_then(|text| text.trim().parse::<u64>().ok())
                        .unwrap_or(2);
                    last_error = "AniList is busy. Retrying shortly.".to_owned();
                    Some(Duration::from_millis(
                        (retry_secs * 1000).clamp(1_000, 4_000),
                    ))
                }
                Ok(resp) => {
                    let status = resp.status();
                    if !status.is_success() {
                        last_error = format!("AniList returned HTTP {status}.");
                        Some(Duration::from_millis(600 * (attempt as u64 + 1)))
                    } else {
                        match resp.json::<Value>() {
                            Ok(parsed) => return Ok(parsed),
                            Err(_) => {
                                last_error = "AniList returned an unreadable response.".to_owned();
                                Some(Duration::from_millis(600 * (attempt as u64 + 1)))
                            }
                        }
                    }
                }
                Err(_) => {
                    last_error =
                        "Could not connect to AniList. Check your connection and try again."
                            .to_owned();
                    Some(Duration::from_millis(600 * (attempt as u64 + 1)))
                }
            }
        };
        if let Some(delay) = wait
            && attempt < ANILIST_MAX_RETRIES
        {
            thread::sleep(delay);
        }
    }
    Err(last_error)
}

fn get_text(
    url: &str,
    referer: Option<&str>,
    cookie: Option<&str>,
    timeout: Duration,
) -> Option<String> {
    let client = http_client(timeout).ok()?;
    let mut req = client.get(url).header(USER_AGENT, CHROME_MOBILE_UA);
    if let Some(referer) = referer {
        req = req.header(REFERER, referer);
    }
    if let Some(cookie) = cookie {
        req = req.header(COOKIE, cookie);
    }
    let resp = req.send().ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let text = resp.text().ok()?;
    (!text.trim().is_empty()).then_some(text)
}

fn get_json(
    url: &str,
    referer: Option<&str>,
    cookie: Option<&str>,
    timeout: Duration,
) -> Option<Value> {
    let client = http_client(timeout).ok()?;
    let mut req = client
        .get(url)
        .header(USER_AGENT, CHROME_MOBILE_UA)
        .header(ACCEPT, "application/json");
    if let Some(referer) = referer {
        req = req.header(REFERER, referer);
    }
    if let Some(cookie) = cookie {
        req = req.header(COOKIE, cookie);
    }
    if let Ok(resp) = req.send() {
        let status = resp.status();
        if status.is_success() {
            return resp.json::<Value>().ok();
        }
        if status != StatusCode::FORBIDDEN {
            return None;
        }
    }
    let mut headers = vec![
        ("User-Agent", CHROME_MOBILE_UA),
        ("Accept", "application/json"),
    ];
    if let Some(referer) = referer {
        headers.push(("Referer", referer));
    }
    if let Some(cookie) = cookie {
        headers.push(("Cookie", cookie));
    }
    let bytes = extractor::curl_bytes(url, &headers, timeout)?;
    serde_json::from_slice(&bytes).ok()
}

const PAGE_GQL: &str = r#"
query ($page: Int, $perPage: Int, $search: String, $genres: [String], $sort: [MediaSort], $season: MediaSeason, $seasonYear: Int, $status: MediaStatus, $statusIn: [MediaStatus], $format: MediaFormat) {
  Page(page: $page, perPage: $perPage) {
    pageInfo { hasNextPage currentPage }
    media(type: ANIME, search: $search, genre_in: $genres, sort: $sort, season: $season, seasonYear: $seasonYear, status: $status, status_in: $statusIn, format: $format, isAdult: false) {
      id
      idMal
      title { romaji english native userPreferred }
      description(asHtml: false)
      coverImage { large extraLarge color }
      bannerImage
      format
      status
      episodes
      seasonYear
      startDate { year month day }
      averageScore
      popularity
      genres
      relations {
        edges {
          relationType
          node {
            id
            type
            format
            seasonYear
            startDate { year month day }
          }
        }
      }
    }
  }
}
"#;

pub fn search(text: &str, page: u32) -> Result<(Vec<Title>, u32), String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok((Vec::new(), 1));
    }
    fetch_catalog(&Query::search(trimmed, page))
}

pub fn fetch_catalog(query: &Query) -> Result<(Vec<Title>, u32), String> {
    let page = query.page.max(1);
    let sort_list: Vec<&str> = if query
        .search
        .as_deref()
        .is_some_and(|s| !s.trim().is_empty())
    {
        vec!["SEARCH_MATCH"]
    } else {
        match query.sort {
            Sort::TopRated => vec!["SCORE_DESC", "POPULARITY_DESC"],
            Sort::Newest => vec!["START_DATE_DESC", "POPULARITY_DESC"],
            Sort::Popularity => vec!["POPULARITY_DESC"],
            Sort::Trending | Sort::Search => vec!["TRENDING_DESC", "POPULARITY_DESC"],
        }
    };
    let mut vars = serde_json::Map::new();
    vars.insert("page".to_owned(), json!(page));
    vars.insert("perPage".to_owned(), json!(25));
    vars.insert("sort".to_owned(), json!(sort_list));
    if let Some(search) = query
        .search
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        vars.insert("search".to_owned(), json!(search));
    }
    if let Some(genre) = query.genre {
        vars.insert("genres".to_owned(), json!([genre]));
    }
    if let Some(season) = query.season {
        vars.insert("season".to_owned(), json!(season));
    }
    if let Some(season_year) = query.season_year.or(query.year) {
        vars.insert("seasonYear".to_owned(), json!(season_year));
    }
    if let Some(status) = query.status {
        vars.insert("status".to_owned(), json!(status));
    } else if query.sort == Sort::Newest {
        vars.insert("statusIn".to_owned(), json!(["FINISHED", "RELEASING"]));
    }
    if let Some(format) = query.format {
        vars.insert("format".to_owned(), json!(format));
    }

    let root = post_anilist(PAGE_GQL, Value::Object(vars))?;
    let page_obj = &root["data"]["Page"];
    let has_next = page_obj["pageInfo"]["hasNextPage"].as_bool() == Some(true);
    let raw_items = page_obj["media"].as_array().cloned().unwrap_or_default();
    let deduped = deduplicate_catalog_entries(raw_items);
    let titles: Vec<Title> = deduped
        .iter()
        .filter_map(|item| {
            remember_summary_titles(item);
            anilist_to_title(item)
        })
        .collect();
    let total_pages = if has_next { (page + 1).min(500) } else { page };
    Ok((titles, total_pages))
}

pub fn fetch_title_summary(anilist_id: u32) -> Result<Title, String> {
    const SUMMARY_GQL: &str = r#"
query ($id: Int) {
  Media(id: $id, type: ANIME) {
    id
    title { romaji english native userPreferred }
    description(asHtml: false)
    coverImage { large extraLarge }
    bannerImage
    format
    status
    episodes
    duration
    seasonYear
    startDate { year month day }
    averageScore
    genres
  }
}
"#;
    let root = post_anilist(SUMMARY_GQL, json!({ "id": anilist_id }))?;
    let media = &root["data"]["Media"];
    if media.is_null() {
        return Err(format!("Anime #{anilist_id} not found on AniList."));
    }
    remember_summary_titles(media);
    anilist_to_title(media).ok_or_else(|| format!("Invalid AniList response for #{anilist_id}."))
}

pub(crate) fn deduplicate_catalog_entries(items: Vec<Value>) -> Vec<Value> {
    if items.len() <= 1 {
        return items;
    }
    let mut parent_by_id: HashMap<u32, u32> = HashMap::new();
    let mut children_by_id: HashMap<u32, Vec<u32>> = HashMap::new();
    for item in &items {
        let Some(id) = item["id"].as_u64().map(|v| v as u32) else {
            continue;
        };
        let Some(edges) = item["relations"]["edges"].as_array() else {
            continue;
        };
        for edge in edges {
            let rel = edge["relationType"].as_str().unwrap_or("");
            let node = &edge["node"];
            let Some(rel_id) = node["id"].as_u64().map(|v| v as u32) else {
                continue;
            };
            let rel_type = node["type"].as_str();
            let rel_format = node["format"].as_str();
            if rel_type.is_some_and(|t| !t.eq_ignore_ascii_case("ANIME")) {
                continue;
            }
            if rel_format.is_some_and(|f| !SERIES_FORMATS.iter().any(|s| s.eq_ignore_ascii_case(f)))
            {
                continue;
            }
            if rel.eq_ignore_ascii_case("PREQUEL") {
                parent_by_id.entry(id).or_insert(rel_id);
            } else if rel.eq_ignore_ascii_case("SEQUEL") {
                children_by_id.entry(id).or_default().push(rel_id);
            }
        }
    }

    let mut neighbors: HashMap<u32, Vec<u32>> = HashMap::new();
    for (&child, &parent) in &parent_by_id {
        neighbors.entry(child).or_default().push(parent);
        neighbors.entry(parent).or_default().push(child);
    }
    for (&parent, children) in &children_by_id {
        for &child in children {
            neighbors.entry(parent).or_default().push(child);
            neighbors.entry(child).or_default().push(parent);
        }
    }

    let mut component_by_id: HashMap<u32, u32> = HashMap::new();
    let mut all_ids: Vec<u32> = items
        .iter()
        .filter_map(|item| item["id"].as_u64().map(|v| v as u32))
        .collect();
    all_ids.extend(neighbors.keys().copied());

    for start in all_ids {
        if component_by_id.contains_key(&start) {
            continue;
        }
        let mut queue = VecDeque::from([start]);
        let mut visited = HashSet::from([start]);
        while let Some(cur) = queue.pop_front() {
            if let Some(nexts) = neighbors.get(&cur) {
                for &nxt in nexts {
                    if visited.insert(nxt) {
                        queue.push_back(nxt);
                    }
                }
            }
        }
        let canonical = visited.iter().copied().min().unwrap_or(start);
        for id in visited {
            component_by_id.insert(id, canonical);
        }
    }

    let mut item_by_group: HashMap<u32, Value> = HashMap::new();
    let mut ordered_groups: Vec<u32> = Vec::new();
    for item in items {
        let Some(id) = item["id"].as_u64().map(|v| v as u32) else {
            continue;
        };
        let format = item["format"].as_str().unwrap_or("");
        let group_key = if SERIES_FORMATS
            .iter()
            .any(|s| s.eq_ignore_ascii_case(format))
        {
            component_by_id.get(&id).copied().unwrap_or(id)
        } else {
            id
        };
        if let Some(existing) = item_by_group.get(&group_key) {
            let existing_id = existing["id"].as_u64().map(|v| v as u32).unwrap_or(0);
            let existing_has_prequel = parent_by_id.contains_key(&existing_id);
            let current_has_prequel = parent_by_id.contains_key(&id);
            let existing_year = existing["seasonYear"]
                .as_u64()
                .or_else(|| existing["startDate"]["year"].as_u64())
                .unwrap_or(u64::MAX);
            let current_year = item["seasonYear"]
                .as_u64()
                .or_else(|| item["startDate"]["year"].as_u64())
                .unwrap_or(u64::MAX);
            let prefer_current = (!current_has_prequel && existing_has_prequel)
                || (current_has_prequel == existing_has_prequel && current_year < existing_year);
            if prefer_current {
                item_by_group.insert(group_key, item);
            }
        } else {
            item_by_group.insert(group_key, item);
            ordered_groups.push(group_key);
        }
    }

    ordered_groups
        .into_iter()
        .filter_map(|key| item_by_group.remove(&key))
        .collect()
}

pub(crate) fn anilist_to_title(item: &Value) -> Option<Title> {
    let id = item["id"].as_u64()? as u32;
    let title_obj = &item["title"];
    let english = clean_non_empty(title_obj["english"].as_str());
    let romaji = clean_non_empty(title_obj["romaji"].as_str());
    let preferred = clean_non_empty(title_obj["userPreferred"].as_str());
    let native = clean_non_empty(title_obj["native"].as_str());
    let display = english
        .clone()
        .or_else(|| romaji.clone())
        .or_else(|| preferred.clone())
        .or(native)
        .unwrap_or_else(|| format!("Anime #{id}"));

    let format = item["format"].as_str().unwrap_or("");
    let episodes = item["episodes"].as_u64().map(|v| v as u32);
    let is_single_movie =
        format.eq_ignore_ascii_case("MOVIE") && episodes.is_none_or(|count| count <= 1);

    let poster = clean_non_empty(item["coverImage"]["extraLarge"].as_str())
        .or_else(|| clean_non_empty(item["coverImage"]["large"].as_str()));
    let backdrop = clean_non_empty(item["bannerImage"].as_str()).or_else(|| poster.clone());

    let date = format_start_date(&item["startDate"])
        .or_else(|| item["seasonYear"].as_u64().map(|year| year.to_string()));

    let score = item["averageScore"]
        .as_f64()
        .filter(|value| *value > 0.0)
        .map(|value| (value / 10.0) as f32);

    let mut genres = Vec::new();
    let mut genre_ids = Vec::new();
    for entry in item["genres"].as_array().into_iter().flatten() {
        let Some(name) = entry.as_str().map(str::trim).filter(|s| !s.is_empty()) else {
            continue;
        };
        let mapped_id = genre_id(name);
        if let Some(gid) = mapped_id {
            genre_ids.push(gid);
        }
        genres.push(Genre {
            id: mapped_id,
            name: name.to_owned(),
        });
    }

    let status = map_anilist_status(item["status"].as_str());

    Some(Title {
        id,
        media_type: Some(Kind::Anime),
        title: if is_single_movie {
            Some(display.clone())
        } else {
            None
        },
        name: if is_single_movie { None } else { Some(display) },
        overview: clean_synopsis(item["description"].as_str()),
        release_date: if is_single_movie { date.clone() } else { None },
        first_air_date: if is_single_movie { None } else { date },
        poster_path: poster,
        backdrop_path: backdrop,
        vote_average: score,
        runtime: item["duration"].as_u64().map(|v| v as u32),
        number_of_seasons: (!is_single_movie).then_some(1),
        status,
        seasons: Vec::new(),
        genres,
        genre_ids,
        original_language: Some("ja".to_owned()),
        anilist_movie: is_single_movie,
        english_title: english,
        romaji_title: romaji.or(preferred),
    })
}

fn map_anilist_status(raw: Option<&str>) -> Option<String> {
    match raw?.to_ascii_uppercase().as_str() {
        "NOT_YET_RELEASED" => Some("NOT_YET_RELEASED".to_owned()),
        "RELEASING" => Some("Returning Series".to_owned()),
        "FINISHED" => Some("Ended".to_owned()),
        "CANCELLED" => Some("Canceled".to_owned()),
        other => Some(other.to_owned()),
    }
}

// ---- Metadata, Multi-Season Episodes, Logos & Recommendations -----------------------

const DETAIL_GQL: &str = r#"
query ($id: Int) {
  Media(id: $id, type: ANIME) {
    id
    idMal
    title { romaji english native userPreferred }
    description(asHtml: false)
    coverImage { large extraLarge color }
    bannerImage
    format
    season
    seasonYear
    episodes
    duration
    status
    averageScore
    genres
    studios(isMain: true) { nodes { id name isAnimationStudio } }
    trailer { id site thumbnail }
    nextAiringEpisode { episode airingAt }
    startDate { year month day }
    endDate { year month day }
    streamingEpisodes { title thumbnail url site }
    relations {
      edges {
        relationType
        node {
          id
          idMal
          type
          format
          status
          episodes
          duration
          seasonYear
          startDate { year month day }
          title { romaji english native userPreferred }
          coverImage { large extraLarge }
          bannerImage
          isAdult
        }
      }
    }
    recommendations(perPage: 12, sort: [RATING_DESC]) {
      nodes {
        mediaRecommendation {
          id
          title { romaji english native userPreferred }
          description(asHtml: false)
          coverImage { large extraLarge color }
          bannerImage
          format
          status
          episodes
          duration
          seasonYear
          startDate { year month day }
          averageScore
          genres
          isAdult
        }
      }
    }
    characters(sort: [ROLE, RELEVANCE], perPage: 16) {
      edges {
        role
        node { name { full } image { large } }
        voiceActors(language: JAPANESE) { name { full } image { large } }
      }
    }
  }
}
"#;

const BATCH_GQL: &str = r#"
query ($ids: [Int]) {
  Page(perPage: 25) {
    media(id_in: $ids, type: ANIME) {
      id
      idMal
      title { romaji english native userPreferred }
      description(asHtml: false)
      coverImage { large extraLarge color }
      bannerImage
      format
      season
      seasonYear
      episodes
      duration
      status
      averageScore
      nextAiringEpisode { episode airingAt }
      startDate { year month day }
      streamingEpisodes { title thumbnail url site }
      relations {
        edges {
          relationType
          node {
            id
            type
            format
            seasonYear
            startDate { year month day }
          }
        }
      }
    }
  }
}
"#;

struct KonohaEpisode {
    number: u32,
    title: Option<String>,
    overview: Option<String>,
    air_date: Option<String>,
    still: Option<String>,
    runtime: Option<u32>,
}

struct AniZipEpisode {
    title: Option<String>,
    overview: Option<String>,
    still: Option<String>,
    air_date: Option<String>,
    runtime: Option<u32>,
}

fn fetch_anilist_detail(anilist_id: u32) -> Option<Value> {
    let root = post_anilist(DETAIL_GQL, json!({ "id": anilist_id })).ok()?;
    let media = root["data"]["Media"].clone();
    (!media.is_null()).then_some(media)
}

fn fetch_anilist_batch(ids: &[u32]) -> Vec<Value> {
    if ids.is_empty() {
        return Vec::new();
    }
    post_anilist(BATCH_GQL, json!({ "ids": ids }))
        .ok()
        .and_then(|root| root["data"]["Page"]["media"].as_array().cloned())
        .unwrap_or_default()
}

fn fetch_konoha_index(anilist_id: u32) -> Option<Value> {
    let bucket = anilist_id / 1000;
    let url = format!("{KONOHA_DATA_BASE}/anime/{bucket}/{anilist_id}/index.json");
    get_json(&url, None, None, Duration::from_secs(4))
}

fn fetch_konoha_episodes(anilist_id: u32) -> Vec<KonohaEpisode> {
    let bucket = anilist_id / 1000;
    let url = format!("{KONOHA_DATA_BASE}/anime/{bucket}/{anilist_id}/episodes.json");
    let Some(value) = get_json(&url, None, None, Duration::from_secs(4)) else {
        return Vec::new();
    };
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| {
            let number = item["number"].as_u64().filter(|&n| n > 0)? as u32;
            Some(KonohaEpisode {
                number,
                title: clean_non_empty(item["title"].as_str()),
                overview: clean_non_empty(item["overview"].as_str()),
                air_date: clean_non_empty(item["air_date"].as_str()),
                still: clean_non_empty(item["still"].as_str()),
                runtime: item["runtime"]
                    .as_u64()
                    .filter(|&v| v > 0)
                    .map(|v| v as u32),
            })
        })
        .collect()
}

fn fetch_ani_zip(anilist_id: u32) -> Option<Value> {
    if let Ok(mut guard) = cache().lock()
        && let Some(cached) = guard.ani_zip.get(&anilist_id)
    {
        if cached.stored_at.elapsed() < ANIZIP_CACHE_TTL {
            return cached.value.clone();
        }
        guard.ani_zip.remove(&anilist_id);
    }
    let url = format!("{ANIZIP_BASE}?anilist_id={anilist_id}");
    let fetched = get_json(&url, None, None, Duration::from_secs(5));
    if let Ok(mut guard) = cache().lock() {
        State::trim(&mut guard.ani_zip, 64);
        guard.ani_zip.insert(
            anilist_id,
            Cached {
                value: fetched.clone(),
                stored_at: Instant::now(),
            },
        );
    }
    fetched
}

fn parse_ani_zip_episodes(root: Option<&Value>) -> HashMap<u32, AniZipEpisode> {
    let mut map = HashMap::new();
    let Some(obj) = root.and_then(|value| value["episodes"].as_object()) else {
        return map;
    };
    for (key, value) in obj {
        let Ok(number) = key.trim().parse::<u32>() else {
            continue;
        };
        if number == 0 {
            continue;
        }
        let title_obj = &value["title"];
        let title = clean_non_empty(title_obj["en"].as_str())
            .or_else(|| clean_non_empty(title_obj["x-jat"].as_str()))
            .or_else(|| clean_non_empty(title_obj["ja"].as_str()));
        let air_date = clean_non_empty(value["airDate"].as_str())
            .or_else(|| clean_non_empty(value["airdate"].as_str()))
            .map(|s| s.chars().take(10).collect());
        map.insert(
            number,
            AniZipEpisode {
                title,
                overview: clean_non_empty(value["summary"].as_str())
                    .or_else(|| clean_non_empty(value["overview"].as_str())),
                still: clean_non_empty(value["image"].as_str()),
                air_date,
                runtime: value["length"]
                    .as_u64()
                    .or_else(|| value["runtime"].as_u64())
                    .filter(|&v| v > 0)
                    .map(|v| v as u32),
            },
        );
    }
    map
}

fn parse_ani_zip_max_episode(root: Option<&Value>) -> u32 {
    root.and_then(|value| value["episodes"].as_object())
        .into_iter()
        .flatten()
        .filter_map(|(k, _)| k.trim().parse::<u32>().ok())
        .max()
        .unwrap_or(0)
}

fn extract_logo(konoha_index: Option<&Value>, ani_zip: Option<&Value>) -> Option<String> {
    if let Some(logo) =
        konoha_index.and_then(|value| clean_non_empty(value["images"]["logo"].as_str()))
    {
        return Some(logo);
    }
    ani_zip
        .and_then(|value| value["images"].as_array())
        .into_iter()
        .flatten()
        .find(|img| {
            img["coverType"]
                .as_str()
                .is_some_and(|t| t.eq_ignore_ascii_case("Clearlogo"))
        })
        .and_then(|img| clean_non_empty(img["url"].as_str()))
}

fn konoha_fallback_media(konoha: &Value) -> Value {
    let poster = clean_non_empty(konoha["images"]["poster"].as_str());
    let banner = clean_non_empty(konoha["images"]["banner"].as_str());
    json!({
        "id": konoha["ids"]["anilist"],
        "idMal": konoha["ids"]["mal"],
        "title": konoha["titles"],
        "format": konoha["format"],
        "status": konoha["status"],
        "seasonYear": konoha["season_year"],
        "episodes": konoha["episodes"],
        "duration": konoha["duration"],
        "description": konoha["description"],
        "averageScore": konoha["score_anilist"],
        "genres": konoha["genres"],
        "coverImage": {
            "large": poster,
            "extraLarge": poster,
        },
        "bannerImage": banner,
    })
}

pub fn fetch_logo(anilist_id: u32) -> Option<String> {
    if let Ok(mut guard) = cache().lock()
        && let Some(cached) = guard.logos.get(&anilist_id)
    {
        if cached.stored_at.elapsed() < META_CACHE_TTL {
            return cached.value.clone();
        }
        guard.logos.remove(&anilist_id);
    }
    let (konoha_index, ani_zip) = thread::scope(|scope| {
        let konoha = scope.spawn(move || fetch_konoha_index(anilist_id));
        let zip = scope.spawn(move || fetch_ani_zip(anilist_id));
        (konoha.join().unwrap_or(None), zip.join().unwrap_or(None))
    });
    let logo = extract_logo(konoha_index.as_ref(), ani_zip.as_ref());
    if let Ok(mut guard) = cache().lock() {
        State::trim(&mut guard.logos, 128);
        guard.logos.insert(
            anilist_id,
            Cached {
                value: logo.clone(),
                stored_at: Instant::now(),
            },
        );
    }
    logo
}

pub fn fetch_detail(anilist_id: u32) -> Result<DetailInfo, String> {
    let (anilist_media, konoha_index, konoha_episodes, ani_zip) = thread::scope(|scope| {
        let a = scope.spawn(move || fetch_anilist_detail(anilist_id));
        let k = scope.spawn(move || fetch_konoha_index(anilist_id));
        let ke = scope.spawn(move || fetch_konoha_episodes(anilist_id));
        let z = scope.spawn(move || fetch_ani_zip(anilist_id));
        (
            a.join().unwrap_or(None),
            k.join().unwrap_or(None),
            ke.join().unwrap_or_default(),
            z.join().unwrap_or(None),
        )
    });

    let media = anilist_media
        .or_else(|| konoha_index.as_ref().map(konoha_fallback_media))
        .ok_or_else(|| "Unable to load anime details from AniList right now.".to_owned())?;

    remember_summary_titles(&media);

    let mut title = anilist_to_title(&media)
        .ok_or_else(|| format!("Invalid AniList metadata for anime #{anilist_id}."))?;
    let logo = extract_logo(konoha_index.as_ref(), ani_zip.as_ref());
    if let Some(banner) = konoha_index
        .as_ref()
        .and_then(|k| clean_non_empty(k["images"]["banner"].as_str()))
    {
        title.backdrop_path = Some(banner);
    }
    if let Some(poster) = konoha_index
        .as_ref()
        .and_then(|k| clean_non_empty(k["images"]["poster"].as_str()))
        && title.poster_path.is_none()
    {
        title.poster_path = Some(poster);
    }

    let recommendations: Vec<Title> = media["recommendations"]["nodes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|node| {
            let rec = &node["mediaRecommendation"];
            let rec_id = rec["id"].as_u64()? as u32;
            if rec_id == 0 || rec["isAdult"].as_bool() == Some(true) {
                return None;
            }
            anilist_to_title(rec)
        })
        .fold(Vec::new(), |mut acc, item| {
            if !acc.iter().any(|existing: &Title| existing.id == item.id) {
                acc.push(item);
            }
            acc
        });

    if let Ok(mut guard) = cache().lock() {
        State::trim(&mut guard.logos, 128);
        guard.logos.insert(
            anilist_id,
            Cached {
                value: logo.clone(),
                stored_at: Instant::now(),
            },
        );
        State::trim(&mut guard.recommendations, 64);
        guard.recommendations.insert(
            anilist_id,
            Cached {
                value: recommendations.clone(),
                stored_at: Instant::now(),
            },
        );
    }

    let format = media["format"]
        .as_str()
        .or_else(|| konoha_index.as_ref().and_then(|k| k["format"].as_str()))
        .unwrap_or("");
    let next_airing = media["nextAiringEpisode"]["episode"]
        .as_u64()
        .map(|v| v as u32);
    let total_hint = media["episodes"]
        .as_u64()
        .or_else(|| konoha_index.as_ref().and_then(|k| k["episodes"].as_u64()))
        .map(|v| v as u32);
    let max_known = konoha_episodes
        .iter()
        .map(|ep| ep.number)
        .max()
        .unwrap_or(0)
        .max(parse_ani_zip_max_episode(ani_zip.as_ref()))
        .max(next_airing.map_or(0, |ep| ep.saturating_sub(1)))
        .max(total_hint.unwrap_or(0))
        .max(
            media["streamingEpisodes"]
                .as_array()
                .map_or(0, |list| list.len() as u32),
        );
    let is_single_movie = format.eq_ignore_ascii_case("MOVIE") && max_known <= 1;
    title.anilist_movie = is_single_movie;

    let mut seasons = Vec::new();
    let mut anime_episodes = Vec::new();
    if !is_single_movie {
        let resolved_seasons = resolve_multi_season_entries(
            anilist_id,
            &media,
            konoha_index.as_ref(),
            &konoha_episodes,
            ani_zip.as_ref(),
        );
        for (season, episodes) in resolved_seasons {
            let number = season.season_number;
            seasons.push(season);
            anime_episodes.push((number, episodes));
        }
        title.number_of_seasons = (!seasons.is_empty()).then_some(seasons.len() as u32);
        title.seasons = seasons;
    }

    let cast: Vec<CastMember> = media["characters"]["edges"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|edge| {
            let char_name = clean_non_empty(edge["node"]["name"]["full"].as_str())?;
            let char_img = clean_non_empty(edge["node"]["image"]["large"].as_str());
            let va = edge["voiceActors"].as_array().and_then(|list| list.first());
            let va_name = va.and_then(|item| clean_non_empty(item["name"]["full"].as_str()));
            let va_img = va.and_then(|item| clean_non_empty(item["image"]["large"].as_str()));
            Some(CastMember {
                name: va_name.unwrap_or_else(|| char_name.clone()),
                character: Some(char_name),
                profile_path: va_img.or(char_img),
            })
        })
        .collect();

    let studios: Vec<Person> = media["studios"]["nodes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|node| clean_non_empty(node["name"].as_str()))
        .take(3)
        .map(|name| Person { name })
        .collect();

    let trailers = match (
        clean_non_empty(media["trailer"]["id"].as_str()),
        media["trailer"]["site"].as_str(),
    ) {
        (Some(key), Some(site)) if site.eq_ignore_ascii_case("YouTube") => {
            vec![Trailer::youtube(key, format!("{} Trailer", title.name()))]
        }
        _ => Vec::new(),
    };

    Ok(DetailInfo {
        title,
        credits: (!cast.is_empty()).then_some(Credits {
            cast,
            crew: Vec::new(),
        }),
        videos: (!trailers.is_empty()).then_some(Videos { results: trailers }),
        created_by: studios,
        logo,
        anime_episodes,
    })
}

pub fn fetch_related(anilist_id: u32) -> Result<Vec<Title>, String> {
    if let Ok(mut guard) = cache().lock()
        && let Some(cached) = guard.recommendations.get(&anilist_id)
    {
        if cached.stored_at.elapsed() < META_CACHE_TTL {
            return Ok(cached.value.clone());
        }
        guard.recommendations.remove(&anilist_id);
    }

    const RELATED_GQL: &str = r#"
query ($id: Int) {
  Media(id: $id, type: ANIME) {
    id
    genres
    recommendations(perPage: 12, sort: [RATING_DESC]) {
      nodes {
        mediaRecommendation {
          id
          title { romaji english native userPreferred }
          description(asHtml: false)
          coverImage { large extraLarge color }
          bannerImage
          format
          status
          episodes
          duration
          seasonYear
          startDate { year month day }
          averageScore
          genres
          isAdult
        }
      }
    }
  }
}
"#;
    let root = post_anilist(RELATED_GQL, json!({ "id": anilist_id }))?;
    let media = &root["data"]["Media"];
    let mut recs: Vec<Title> = media["recommendations"]["nodes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|node| {
            let rec = &node["mediaRecommendation"];
            let rec_id = rec["id"].as_u64()? as u32;
            if rec_id == 0 || rec["isAdult"].as_bool() == Some(true) {
                return None;
            }
            anilist_to_title(rec)
        })
        .collect();
    if recs.is_empty()
        && let Some(first_genre) = media["genres"]
            .as_array()
            .and_then(|list| list.first())
            .and_then(|v| v.as_str())
            .and_then(|g| {
                GENRE_LIST
                    .iter()
                    .find(|(_, label)| *label == g)
                    .map(|(_, l)| *l)
            })
        && let Ok((fallback, _)) =
            fetch_catalog(&Query::discover(Sort::Popularity, Some(first_genre), None))
    {
        recs = fallback
            .into_iter()
            .filter(|title| title.id != anilist_id)
            .collect();
    }
    if let Ok(mut guard) = cache().lock() {
        State::trim(&mut guard.recommendations, 64);
        guard.recommendations.insert(
            anilist_id,
            Cached {
                value: recs.clone(),
                stored_at: Instant::now(),
            },
        );
    }
    Ok(recs)
}

pub fn fetch_episodes_for_anilist(
    anilist_id: u32,
    season_number: u32,
) -> Result<Vec<Episode>, String> {
    let (media, konoha_eps, ani_zip) = thread::scope(|scope| {
        let m = scope.spawn(move || fetch_anilist_detail(anilist_id));
        let k = scope.spawn(move || fetch_konoha_episodes(anilist_id));
        let z = scope.spawn(move || fetch_ani_zip(anilist_id));
        (
            m.join().unwrap_or(None),
            k.join().unwrap_or_default(),
            z.join().unwrap_or(None),
        )
    });
    let media = media.ok_or_else(|| "Couldn't load episodes from AniList.".to_owned())?;
    Ok(build_season_episodes(
        &media,
        season_number,
        &konoha_eps,
        ani_zip.as_ref(),
    ))
}

fn resolve_multi_season_entries(
    anchor_id: u32,
    anchor_media: &Value,
    anchor_konoha_index: Option<&Value>,
    anchor_konoha_episodes: &[KonohaEpisode],
    anchor_ani_zip: Option<&Value>,
) -> Vec<(Season, Vec<Episode>)> {
    let mut relation_nodes: HashMap<u32, Value> = HashMap::new();
    for edge in anchor_media["relations"]["edges"]
        .as_array()
        .into_iter()
        .flatten()
    {
        let rel = edge["relationType"].as_str().unwrap_or("");
        let node = &edge["node"];
        let Some(node_id) = node["id"].as_u64().map(|v| v as u32) else {
            continue;
        };
        let node_format = node["format"].as_str().unwrap_or("");
        let node_type = node["type"].as_str();
        if (rel.eq_ignore_ascii_case("PREQUEL") || rel.eq_ignore_ascii_case("SEQUEL"))
            && node_type.is_none_or(|t| t.eq_ignore_ascii_case("ANIME"))
            && SERIES_FORMATS
                .iter()
                .any(|s| s.eq_ignore_ascii_case(node_format))
        {
            relation_nodes.insert(node_id, node.clone());
        }
    }

    let konoha_series_ids: Vec<u32> = anchor_konoha_index
        .and_then(|k| k["series"].as_array())
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_u64().filter(|&id| id > 0).map(|id| id as u32))
        .filter(|id| {
            *id == anchor_id
                || !relation_nodes.contains_key(id)
                || relation_nodes.get(id).is_some_and(|node| {
                    let fmt = node["format"].as_str().unwrap_or("");
                    SERIES_FORMATS.iter().any(|s| s.eq_ignore_ascii_case(fmt))
                })
        })
        .collect();

    let mut candidate_ids = Vec::new();
    for id in konoha_series_ids
        .iter()
        .copied()
        .chain(std::iter::once(anchor_id))
        .chain(relation_nodes.keys().copied())
    {
        if !candidate_ids.contains(&id) {
            candidate_ids.push(id);
            if candidate_ids.len() >= 12 {
                break;
            }
        }
    }

    let missing_first_hop: Vec<u32> = candidate_ids
        .into_iter()
        .filter(|&id| id != anchor_id)
        .collect();
    let batch_first: HashMap<u32, Value> = fetch_anilist_batch(&missing_first_hop)
        .into_iter()
        .filter_map(|m| m["id"].as_u64().map(|id| (id as u32, m)))
        .collect();

    let mut second_hop_ids = Vec::new();
    for media in batch_first.values() {
        for edge in media["relations"]["edges"].as_array().into_iter().flatten() {
            let rel = edge["relationType"].as_str().unwrap_or("");
            let node = &edge["node"];
            let Some(nid) = node["id"].as_u64().map(|v| v as u32) else {
                continue;
            };
            let nfmt = node["format"].as_str().unwrap_or("");
            let ntype = node["type"].as_str();
            if (rel.eq_ignore_ascii_case("PREQUEL") || rel.eq_ignore_ascii_case("SEQUEL"))
                && ntype.is_none_or(|t| t.eq_ignore_ascii_case("ANIME"))
                && SERIES_FORMATS.iter().any(|s| s.eq_ignore_ascii_case(nfmt))
                && nid != anchor_id
                && !batch_first.contains_key(&nid)
                && !second_hop_ids.contains(&nid)
            {
                second_hop_ids.push(nid);
                if second_hop_ids.len() >= 8 {
                    break;
                }
            }
        }
    }
    let batch_second: HashMap<u32, Value> = fetch_anilist_batch(&second_hop_ids)
        .into_iter()
        .filter_map(|m| m["id"].as_u64().map(|id| (id as u32, m)))
        .collect();

    let mut all_media = relation_nodes;
    all_media.extend(batch_second);
    all_media.extend(batch_first);
    all_media.insert(anchor_id, anchor_media.clone());

    let ordered = order_season_chain_media(anchor_id, &all_media, &konoha_series_ids);
    let ordered: Vec<Value> = ordered.into_iter().take(12).collect();

    let per_season: Vec<(u32, Value, Vec<KonohaEpisode>, Option<Value>)> = thread::scope(|scope| {
        let handles: Vec<_> = ordered
            .into_iter()
            .map(|season_media| {
                scope.spawn(move || {
                    let sid = season_media["id"]
                        .as_u64()
                        .map(|v| v as u32)
                        .unwrap_or(anchor_id);
                    let k_eps = if sid == anchor_id {
                        anchor_konoha_episodes.to_vec()
                    } else {
                        fetch_konoha_episodes(sid)
                    };
                    let z_root = if sid == anchor_id {
                        anchor_ani_zip.cloned()
                    } else {
                        fetch_ani_zip(sid)
                    };
                    (sid, season_media, k_eps, z_root)
                })
            })
            .collect();
        handles.into_iter().filter_map(|h| h.join().ok()).collect()
    });

    let mut out = Vec::new();
    for (sid, s_media, k_eps, z_root) in per_season {
        let season_number = (out.len() + 1) as u32;
        let episodes = build_season_episodes(&s_media, season_number, &k_eps, z_root.as_ref());
        if episodes.is_empty() && sid != anchor_id {
            continue;
        }
        out.push((
            Season {
                season_number,
                name: format!("Season {season_number}"),
                episode_count: episodes.len() as u32,
                anilist_id: Some(sid),
            },
            episodes,
        ));
    }
    out
}

fn build_season_episodes(
    media: &Value,
    season_number: u32,
    konoha_eps: &[KonohaEpisode],
    ani_zip: Option<&Value>,
) -> Vec<Episode> {
    let status = media["status"].as_str().unwrap_or("");
    let next_airing = media["nextAiringEpisode"]["episode"]
        .as_u64()
        .map(|v| v as u32);
    let total_hint = media["episodes"].as_u64().map(|v| v as u32);
    let streaming_eps = media["streamingEpisodes"]
        .as_array()
        .map(|v| v.as_slice())
        .unwrap_or(&[]);
    let max_konoha = konoha_eps.iter().map(|ep| ep.number).max().unwrap_or(0);
    let max_anizip = parse_ani_zip_max_episode(ani_zip);
    let max_known = max_konoha
        .max(max_anizip)
        .max(next_airing.map_or(0, |ep| ep.saturating_sub(1)))
        .max(total_hint.unwrap_or(0))
        .max(streaming_eps.len() as u32);

    let released_count = if status.eq_ignore_ascii_case("NOT_YET_RELEASED") {
        0
    } else if let Some(next_ep) = next_airing {
        next_ep.saturating_sub(1)
    } else if status.eq_ignore_ascii_case("RELEASING") {
        max_konoha
            .max(max_anizip)
            .max(streaming_eps.len() as u32)
            .max(1)
    } else if max_known > 0 {
        max_known
    } else {
        12
    };

    let konoha_map: HashMap<u32, &KonohaEpisode> =
        konoha_eps.iter().map(|ep| (ep.number, ep)).collect();
    let anizip_map = parse_ani_zip_episodes(ani_zip);
    let duration_default = media["duration"]
        .as_u64()
        .filter(|&v| v > 0)
        .map(|v| v as u32);
    let poster = clean_non_empty(media["coverImage"]["extraLarge"].as_str())
        .or_else(|| clean_non_empty(media["coverImage"]["large"].as_str()));
    let season_backdrop = clean_non_empty(media["bannerImage"].as_str()).or(poster);

    let mut episodes = Vec::with_capacity(released_count as usize);
    for ep in 1..=released_count {
        let k_ep = konoha_map.get(&ep).copied();
        let z_ep = anizip_map.get(&ep);
        let s_ep = streaming_eps.get((ep - 1) as usize);

        let air_date = k_ep
            .and_then(|k| k.air_date.clone())
            .or_else(|| z_ep.and_then(|z| z.air_date.clone()));
        if let Some(date) = &air_date
            && is_episode_future(date)
        {
            continue;
        }

        let name = k_ep
            .and_then(|k| k.title.clone())
            .or_else(|| z_ep.and_then(|z| z.title.clone()))
            .or_else(|| {
                s_ep.and_then(|s| s["title"].as_str())
                    .and_then(|raw| raw.split_once(" - ").map(|(_, right)| right))
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
            })
            .unwrap_or_else(|| format!("Episode {ep}"));

        let still = k_ep
            .and_then(|k| k.still.clone())
            .or_else(|| z_ep.and_then(|z| z.still.clone()))
            .or_else(|| s_ep.and_then(|s| clean_non_empty(s["thumbnail"].as_str())))
            .or_else(|| season_backdrop.clone());

        let overview = k_ep
            .and_then(|k| k.overview.clone())
            .or_else(|| z_ep.and_then(|z| z.overview.clone()));

        let runtime = k_ep
            .and_then(|k| k.runtime)
            .or_else(|| z_ep.and_then(|z| z.runtime))
            .or(duration_default);

        episodes.push(Episode {
            episode_number: ep,
            name,
            overview,
            still_path: still,
            air_date,
            season_number: Some(season_number),
            runtime,
        });
    }
    episodes
}

pub(crate) fn order_season_chain_media(
    anchor_id: u32,
    media_map: &HashMap<u32, Value>,
    konoha_series_order: &[u32],
) -> Vec<Value> {
    let filtered: HashMap<u32, Value> = media_map
        .iter()
        .filter_map(|(&id, media)| {
            let fmt = media["format"].as_str();
            if id == anchor_id
                || fmt.is_none()
                || fmt.is_some_and(|f| SERIES_FORMATS.iter().any(|s| s.eq_ignore_ascii_case(f)))
            {
                Some((id, media.clone()))
            } else {
                None
            }
        })
        .collect();
    if filtered.len() <= 1 {
        return filtered.get(&anchor_id).cloned().into_iter().collect();
    }
    if konoha_series_order.len() > 1 && konoha_series_order.contains(&anchor_id) {
        let mut seen = HashSet::new();
        let from_konoha: Vec<Value> = konoha_series_order
            .iter()
            .filter_map(|id| filtered.get(id).cloned())
            .filter(|m| {
                m["id"]
                    .as_u64()
                    .map(|id| seen.insert(id as u32))
                    .unwrap_or(false)
            })
            .collect();
        if from_konoha.len() > 1 {
            return from_konoha;
        }
    }

    let mut values: Vec<Value> = filtered.into_values().collect();
    values.sort_by_key(|media| {
        (
            media_start_sort_key(media),
            media["id"].as_u64().unwrap_or(u64::MAX),
        )
    });
    let mut seen = HashSet::new();
    values.retain(|m| {
        m["id"]
            .as_u64()
            .map(|id| seen.insert(id as u32))
            .unwrap_or(false)
    });
    values
}

fn media_start_sort_key(media: &Value) -> u64 {
    let sd = &media["startDate"];
    let y = sd["year"]
        .as_u64()
        .or_else(|| media["seasonYear"].as_u64())
        .unwrap_or(9999);
    let m = sd["month"].as_u64().unwrap_or(1);
    let d = sd["day"].as_u64().unwrap_or(1);
    y * 10_000 + m * 100 + d
}

fn is_episode_future(raw: &str) -> bool {
    let Some(date) = parse_ymd_prefix(raw) else {
        return false;
    };
    let today = time::OffsetDateTime::now_local()
        .unwrap_or_else(|_| time::OffsetDateTime::now_utc())
        .date();
    date > today
}

fn parse_ymd_prefix(raw: &str) -> Option<time::Date> {
    let day_part = raw.get(..10)?;
    let (year, rest) = day_part.split_once('-')?;
    let (month, day) = rest.split_once('-')?;
    let month = time::Month::try_from(month.parse::<u8>().ok()?).ok()?;
    time::Date::from_calendar_date(year.parse().ok()?, month, day.parse().ok()?).ok()
}

pub fn fetch_library_calendar_entries(
    title: &Title,
    start: time::Date,
    end: time::Date,
) -> Vec<(time::Date, Option<u32>, Option<u32>)> {
    const SCHEDULE_GQL: &str = r#"
query ($id: Int) {
  Media(id: $id, type: ANIME) {
    airingSchedule {
      nodes {
        airingAt
        episode
      }
    }
  }
}
"#;
    let offset = i64::from(
        time::UtcOffset::current_local_offset()
            .unwrap_or(time::UtcOffset::UTC)
            .whole_seconds(),
    );
    let season_ids: Vec<(Option<u32>, u32)> = if title.is_series() && !title.seasons.is_empty() {
        title
            .seasons
            .iter()
            .rev()
            .take(2)
            .filter_map(|season| season.anilist_id.map(|id| (Some(season.season_number), id)))
            .collect()
    } else {
        vec![(title.is_series().then_some(1), title.id)]
    };

    let mut out = Vec::new();
    for (season_num, anilist_id) in season_ids {
        let Ok(root) = post_anilist(SCHEDULE_GQL, json!({ "id": anilist_id })) else {
            continue;
        };
        for node in root["data"]["Media"]["airingSchedule"]["nodes"]
            .as_array()
            .into_iter()
            .flatten()
        {
            let Some(airing) = node["airingAt"].as_i64() else {
                continue;
            };
            let local = airing + offset;
            let Ok(date) =
                time::Date::from_julian_day((local.div_euclid(86_400) + 2_440_588) as i32)
            else {
                continue;
            };
            if (start..=end).contains(&date) {
                let episode = node["episode"].as_u64().map(|v| v as u32);
                out.push((date, season_num, episode));
            }
        }
    }
    out
}

// ---- Anime Stream Resolution (Vortex 2 + AniPm + AniChan + AnimeHeaven) -------------

impl Clone for KonohaEpisode {
    fn clone(&self) -> Self {
        Self {
            number: self.number,
            title: self.title.clone(),
            overview: self.overview.clone(),
            air_date: self.air_date.clone(),
            still: self.still.clone(),
            runtime: self.runtime,
        }
    }
}

pub fn resolve(
    extractor: &std::sync::Arc<Extractor>,
    target: &Target,
    preferred: Option<Server>,
    excluded: &[Server],
) -> Result<Media, String> {
    let Target::Anime {
        anilist_id,
        episode,
        english_title,
        romaji_title,
        preferred_title,
        ..
    } = target
    else {
        return Err("Expected an anime target.".to_owned());
    };
    let anilist_id = *anilist_id;
    let episode = (*episode).max(1);
    let mut title_candidates = Vec::new();
    for candidate in [
        english_title.as_deref(),
        romaji_title.as_deref(),
        Some(preferred_title.as_str()),
    ]
    .into_iter()
    .flatten()
    {
        let trimmed = candidate.trim();
        if !trimmed.is_empty() && !title_candidates.iter().any(|t| t == trimmed) {
            title_candidates.push(trimmed.to_owned());
        }
    }

    if let Some(server) = preferred {
        let key = descriptor_url(server, anilist_id, episode);
        if let Some(cached) = cached_stream(&key) {
            remember_sticky(anilist_id, server);
            return Ok(cached);
        }
        let media = extract_one(extractor, server, anilist_id, episode, &title_candidates)?;
        remember_stream(&key, &media);
        remember_sticky(anilist_id, server);
        return Ok(media);
    }

    let mut candidates: Vec<Server> = Server::ANIME_ALL
        .iter()
        .copied()
        .filter(|server| !excluded.contains(server))
        .collect();
    // Priority order matches Android: Vortex 2 multi, AniPm sub, AniChan sub, AnimeHeaven, AniPm dub, AniChan dub.
    let priority = [
        Server::AnimeVortex2,
        Server::AnimeAniPmSub,
        Server::AnimeAniChanSub,
        Server::AnimeHeaven,
        Server::AnimeAniPmDub,
        Server::AnimeAniChanDub,
    ];
    candidates.sort_by_key(|server| {
        priority
            .iter()
            .position(|p| p == server)
            .unwrap_or(usize::MAX)
    });
    if let Ok(guard) = cache().lock()
        && let Some(sticky) = guard.sticky_source.get(&anilist_id).copied()
        && let Some(pos) = candidates.iter().position(|&s| s == sticky)
    {
        candidates.remove(pos);
        candidates.insert(0, sticky);
    }

    if candidates.is_empty() {
        return Err("No other anime server has a stream right now. Try again later.".to_owned());
    }

    for &server in &candidates {
        let key = descriptor_url(server, anilist_id, episode);
        if let Some(cached) = cached_stream(&key) {
            remember_sticky(anilist_id, server);
            return Ok(cached);
        }
    }

    let (tx, rx) = mpsc::channel::<(usize, Server, Result<Media, String>)>();
    let first = candidates[0];
    let rest: Vec<(usize, Server)> = candidates.iter().copied().enumerate().skip(1).collect();

    let spawn_worker = |index: usize, server: Server| {
        let extractor = std::sync::Arc::clone(extractor);
        let tx = tx.clone();
        let title_candidates = title_candidates.clone();
        thread::spawn(move || {
            let result = extract_one(&extractor, server, anilist_id, episode, &title_candidates);
            let _ = tx.send((index, server, result));
        });
    };

    // Lead server runs first; remaining staggered servers start if it fails or hits its head start.
    spawn_worker(0, first);
    let mut running = 1usize;
    let mut results: HashMap<usize, Result<Media, String>> = HashMap::new();
    let head_start = if first == Server::AnimeVortex2 {
        VORTEX2_HEAD_START
    } else {
        SOURCE_STAGGER
    };
    match rx.recv_timeout(head_start) {
        Ok((idx, server, res)) => {
            running -= 1;
            if let Ok(media) = res {
                let key = descriptor_url(server, anilist_id, episode);
                remember_stream(&key, &media);
                remember_sticky(anilist_id, server);
                return Ok(media);
            }
            results.insert(idx, res);
        }
        Err(mpsc::RecvTimeoutError::Timeout | mpsc::RecvTimeoutError::Disconnected) => {}
    }

    if !rest.is_empty() {
        for (offset, (idx, server)) in rest.into_iter().enumerate() {
            if offset > 0 {
                let started = Instant::now();
                while started.elapsed() < SOURCE_STAGGER {
                    let left = SOURCE_STAGGER.saturating_sub(started.elapsed());
                    match rx.recv_timeout(left) {
                        Ok((done_idx, done_server, res)) => {
                            running -= 1;
                            if let Ok(media) = res {
                                let key = descriptor_url(done_server, anilist_id, episode);
                                remember_stream(&key, &media);
                                remember_sticky(anilist_id, done_server);
                                return Ok(media);
                            }
                            results.insert(done_idx, res);
                        }
                        Err(mpsc::RecvTimeoutError::Timeout) => break,
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    }
                }
            }
            spawn_worker(idx, server);
            running += 1;
        }
    }

    while running > 0 {
        match rx.recv() {
            Ok((idx, server, res)) => {
                running -= 1;
                if let Ok(media) = res {
                    let key = descriptor_url(server, anilist_id, episode);
                    remember_stream(&key, &media);
                    remember_sticky(anilist_id, server);
                    return Ok(media);
                }
                results.insert(idx, res);
            }
            Err(_) => break,
        }
    }

    for idx in 0..candidates.len() {
        if let Some(Ok(media)) = results.get(&idx) {
            return Ok(media.clone());
        }
    }
    Err("No anime server returned a playable stream for this episode.".to_owned())
}

pub fn descriptor_url(server: Server, anilist_id: u32, episode: u32) -> String {
    match server {
        Server::AnimeVortex2 => format!("anilumos://vortex2/{anilist_id}/{episode}/multi"),
        Server::AnimeAniPmSub => format!("anilumos://anipm/{anilist_id}/{episode}/sub"),
        Server::AnimeAniPmDub => format!("anilumos://anipm/{anilist_id}/{episode}/dub"),
        Server::AnimeAniChanSub => format!("anilumos://anichan/{anilist_id}/{episode}/sub"),
        Server::AnimeAniChanDub => format!("anilumos://anichan/{anilist_id}/{episode}/dub"),
        Server::AnimeHeaven => format!("anilumos://animeheaven/{anilist_id}/{episode}/sub"),
        _ => format!("anilumos://auto/{anilist_id}/{episode}/sub"),
    }
}

fn cached_stream(key: &str) -> Option<Media> {
    let mut guard = cache().lock().ok()?;
    let entry = guard.stream_cache.get(key)?;
    if entry.stored_at.elapsed() <= STREAM_CACHE_TTL {
        return Some(entry.value.clone());
    }
    guard.stream_cache.remove(key);
    None
}

fn remember_stream(key: &str, media: &Media) {
    if let Ok(mut guard) = cache().lock() {
        State::trim(&mut guard.stream_cache, 48);
        guard.stream_cache.insert(
            key.to_owned(),
            Cached {
                value: media.clone(),
                stored_at: Instant::now(),
            },
        );
    }
}

fn remember_sticky(anilist_id: u32, server: Server) {
    if let Ok(mut guard) = cache().lock() {
        if guard.sticky_source.len() >= 120
            && let Some(first_key) = guard.sticky_source.keys().next().copied()
        {
            guard.sticky_source.remove(&first_key);
        }
        guard.sticky_source.insert(anilist_id, server);
    }
}

pub fn invalidate_cached(embed_url: &str) {
    if let Ok(mut guard) = cache().lock() {
        guard.stream_cache.remove(embed_url);
    }
}

fn extract_one(
    extractor: &Extractor,
    server: Server,
    anilist_id: u32,
    episode: u32,
    title_candidates: &[String],
) -> Result<Media, String> {
    let desc = descriptor_url(server, anilist_id, episode);
    match server {
        Server::AnimeVortex2 => resolve_vortex_server2(extractor, anilist_id, episode),
        Server::AnimeAniPmSub => resolve_anipm(anilist_id, episode, "sub", server, &desc),
        Server::AnimeAniPmDub => resolve_anipm(anilist_id, episode, "dub", server, &desc),
        Server::AnimeAniChanSub => resolve_anichan(anilist_id, episode, "sub", server, &desc),
        Server::AnimeAniChanDub => resolve_anichan(anilist_id, episode, "dub", server, &desc),
        Server::AnimeHeaven => {
            resolve_animeheaven(anilist_id, episode, title_candidates, server, &desc)
        }
        _ => Err("Unsupported anime server.".to_owned()),
    }
}

fn resolve_vortex_server2(
    extractor: &Extractor,
    anilist_id: u32,
    episode: u32,
) -> Result<Media, String> {
    if !crate::sniffer::SUPPORTED {
        return Err("Anime Server 1 requires the embedded web sniffer.".to_owned());
    }
    let root = fetch_ani_zip(anilist_id)
        .ok_or_else(|| "No AniZip mapping available for Anime Server 1.".to_owned())?;
    let mappings = &root["mappings"];
    let tmdb_id = mappings["themoviedb_id"]
        .as_u64()
        .or_else(|| {
            mappings["themoviedb_id"]
                .as_str()
                .and_then(|s| s.parse::<u64>().ok())
        })
        .filter(|&id| id > 0)
        .map(|id| id as u32)
        .ok_or_else(|| "AniZip has no cross-mapping for Anime Server 1.".to_owned())?;
    let is_movie = mappings["type"]
        .as_str()
        .is_some_and(|t| t.eq_ignore_ascii_case("MOVIE"));
    let tmdb_target = if is_movie {
        Target::Tmdb {
            id: tmdb_id,
            series: false,
            season: 1,
            episode: 1,
        }
    } else {
        let ep_key = episode.to_string();
        let ep = &root["episodes"][&ep_key];
        let season = ep["seasonNumber"].as_u64().filter(|&s| s > 0).unwrap_or(1) as u32;
        let ep_num = ep["episodeNumber"]
            .as_u64()
            .filter(|&e| e > 0)
            .unwrap_or(u64::from(episode)) as u32;
        Target::Tmdb {
            id: tmdb_id,
            series: true,
            season,
            episode: ep_num,
        }
    };
    let nxsha_url = Server::Nxsha.embed_url(&tmdb_target);
    let mut media = extractor
        .extract(Server::Nxsha, &nxsha_url)
        .ok_or_else(|| "Anime Server 1 did not return a playable stream.".to_owned())?;
    media.server = Server::AnimeVortex2;
    Ok(media)
}

fn resolve_anipm(
    anilist_id: u32,
    episode: u32,
    channel: &str,
    server: Server,
    descriptor: &str,
) -> Result<Media, String> {
    let bootstrap_url = format!(
        "{ANIPM_BASE}/api/anime/playback-bootstrap/anilist/{anilist_id}?ep={episode}&lang={channel}&core=0"
    );
    let bootstrap = get_json(&bootstrap_url, None, None, ANIPM_TIMEOUT)
        .ok_or_else(|| format!("{} did not respond.", server.short_label()))?;
    if let Some(effective) = clean_non_empty(bootstrap["effectiveLanguage"].as_str())
        && !effective.eq_ignore_ascii_case(channel)
    {
        return Err(format!(
            "{} has no {channel} audio for episode {episode}.",
            server.short_label()
        ));
    }
    let selection = clean_non_empty(bootstrap["settlarSelection"].as_str()).ok_or_else(|| {
        format!(
            "{} has no stream selection for this episode.",
            server.short_label()
        )
    })?;
    let encoded_sel: String = url::form_urlencoded::byte_serialize(selection.as_bytes()).collect();
    let session_url = format!(
        "{ANIPM_BASE}/api/anime/settlar/session?selection={encoded_sel}&provider=anipm&ep={episode}&channel={channel}&telemetry=0"
    );
    let session_resp = get_json(&session_url, None, None, ANIPM_TIMEOUT)
        .ok_or_else(|| format!("{} session request failed.", server.short_label()))?;
    let embed_url = clean_non_empty(session_resp["embedUrl"].as_str())
        .ok_or_else(|| format!("{} returned no embed session.", server.short_label()))?;
    let token = extract_query_param(&embed_url, "t")
        .ok_or_else(|| format!("{} embed URL lacked session token.", server.short_label()))?;
    let encoded_token: String = url::form_urlencoded::byte_serialize(token.as_bytes()).collect();
    let embed_session_url = format!("{SETTLAR_EMBED_BASE}/api/embed/session?t={encoded_token}");
    let embed_session = get_json(&embed_session_url, None, None, ANIPM_TIMEOUT)
        .ok_or_else(|| format!("{} player session failed.", server.short_label()))?;
    let source_url = clean_non_empty(embed_session["source"].as_str())
        .filter(|u| u.starts_with("https://") || u.starts_with("http://"))
        .ok_or_else(|| format!("{} returned no playable stream URL.", server.short_label()))?;
    let kind = if embed_session["kind"]
        .as_str()
        .is_some_and(|k| k.eq_ignore_ascii_case("mp4"))
        || extractor::infer_kind(&source_url) == Some(StreamKind::File)
    {
        StreamKind::File
    } else {
        StreamKind::Hls
    };

    let mut sub_objects: Vec<&Value> = embed_session["subtitles"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|s| {
            s["url"]
                .as_str()
                .is_some_and(|u| u.starts_with("https://") || u.starts_with("http://"))
        })
        .collect();
    sub_objects.sort_by_key(|s| s["default"].as_bool() != Some(true));
    let mut seen_subs = HashSet::new();
    let subtitles: Vec<Subtitle> = sub_objects
        .into_iter()
        .filter_map(|track| {
            let sub_url = track["url"].as_str()?.to_owned();
            if !seen_subs.insert(sub_url.clone()) {
                return None;
            }
            let code = track["srclang"]
                .as_str()
                .map(|c| c.trim().to_ascii_lowercase())
                .unwrap_or_default();
            let language = normalize_settlar_lang(&code);
            let label =
                clean_non_empty(track["label"].as_str()).unwrap_or_else(|| "Subtitles".to_owned());
            Some(Subtitle {
                url: sub_url,
                language,
                label,
            })
        })
        .collect();

    Ok(Media {
        kind,
        url: source_url,
        headers: vec![("User-Agent".to_owned(), CHROME_MOBILE_UA.to_owned())],
        subtitles,
        server,
        embed_url: descriptor.to_owned(),
    })
}

fn ensure_anichan_session() -> Option<String> {
    if let Ok(mut guard) = cache().lock()
        && let Some((cookie, stored_at)) = &guard.anichan_session
    {
        if stored_at.elapsed() < ANICHAN_SESSION_TTL {
            return Some(cookie.clone());
        }
        guard.anichan_session = None;
    }

    let client = http_client(NETWORK_TIMEOUT).ok()?;
    let resp = client
        .post(format!("{ANICHAN_BASE}/api/watch/session"))
        .header(USER_AGENT, CHROME_MOBILE_UA)
        .header(CONTENT_TYPE, "application/json")
        .header(ACCEPT, "application/json")
        .header(REFERER, format!("{ANICHAN_BASE}/"))
        .body(r#"{"token":""}"#)
        .send()
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let cookie_re = anichan_cookie_regex();
    let cookie_pair = resp
        .headers()
        .get_all(SET_COOKIE)
        .iter()
        .filter_map(|header| header.to_str().ok())
        .find_map(|raw| {
            cookie_re
                .captures(raw)
                .and_then(|caps| caps.get(1))
                .map(|m| format!("anichan_ws={}", m.as_str()))
        })?;
    if let Ok(mut guard) = cache().lock() {
        guard.anichan_session = Some((cookie_pair.clone(), Instant::now()));
    }
    Some(cookie_pair)
}

fn resolve_anichan(
    anilist_id: u32,
    episode: u32,
    category: &str,
    server: Server,
    descriptor: &str,
) -> Result<Media, String> {
    let client = http_client(NETWORK_TIMEOUT)?;
    let url = format!(
        "{ANICHAN_BASE}/api/watch/servers?anilistId={anilist_id}&ep={episode}&category={category}"
    );
    let referer = format!("{ANICHAN_BASE}/");
    let mut cookie = ensure_anichan_session()
        .ok_or_else(|| format!("Could not open {} watch session.", server.short_label()))?;

    let mut resp = client
        .get(&url)
        .header(USER_AGENT, CHROME_MOBILE_UA)
        .header(ACCEPT, "application/json")
        .header(REFERER, &referer)
        .header(COOKIE, &cookie)
        .send()
        .map_err(|_| format!("{} connection failed.", server.short_label()))?;

    if resp.status() == StatusCode::UNAUTHORIZED {
        if let Ok(mut guard) = cache().lock() {
            guard.anichan_session = None;
        }
        cookie = ensure_anichan_session()
            .ok_or_else(|| format!("{} rejected session refresh.", server.short_label()))?;
        resp = client
            .get(&url)
            .header(USER_AGENT, CHROME_MOBILE_UA)
            .header(ACCEPT, "application/json")
            .header(REFERER, &referer)
            .header(COOKIE, &cookie)
            .send()
            .map_err(|_| format!("{} connection failed.", server.short_label()))?;
    }

    if !resp.status().is_success() {
        return Err(format!(
            "{} returned HTTP {}.",
            server.short_label(),
            resp.status()
        ));
    }
    let root: Value = resp
        .json()
        .map_err(|_| format!("{} returned unreadable server data.", server.short_label()))?;
    let mut servers: Vec<&Value> = root["servers"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|entry| {
            let name = entry["name"].as_str().unwrap_or("");
            let lower = name.to_ascii_lowercase();
            !lower.starts_with("megaplay") && lower != "vidhawk"
        })
        .filter(|entry| clean_non_empty(entry["stream"].as_str()).is_some())
        .collect();
    servers.sort_by_key(|entry| entry["rank"].as_u64().unwrap_or(u64::MAX));
    let chosen = servers
        .first()
        .ok_or_else(|| format!("{} has no stream for this episode.", server.short_label()))?;
    let raw_stream = clean_non_empty(chosen["stream"].as_str())
        .ok_or_else(|| format!("{} returned an empty stream.", server.short_label()))?;
    let stream_url = absolute_anichan_url(&raw_stream);
    let mut seen_subs = HashSet::new();
    let subtitles: Vec<Subtitle> = chosen["subtitles"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|track| {
            let raw_sub = clean_non_empty(track["url"].as_str())?;
            let sub_url = absolute_anichan_url(&raw_sub);
            if !seen_subs.insert(sub_url.clone()) {
                return None;
            }
            let label =
                clean_non_empty(track["lang"].as_str()).unwrap_or_else(|| "English".to_owned());
            let language = normalize_subtitle_lang_label(&label);
            Some(Subtitle {
                url: sub_url,
                language,
                label,
            })
        })
        .collect();

    Ok(Media {
        kind: extractor::infer_kind(&stream_url).unwrap_or(StreamKind::Hls),
        url: stream_url,
        headers: vec![("User-Agent".to_owned(), CHROME_MOBILE_UA.to_owned())],
        subtitles,
        server,
        embed_url: descriptor.to_owned(),
    })
}

fn resolve_title_candidates(anilist_id: u32, provided: &[String]) -> Vec<String> {
    if !provided.is_empty() {
        return provided.to_vec();
    }
    if let Ok(mut guard) = cache().lock()
        && let Some(cached) = guard.meta_titles.get(&anilist_id)
    {
        if cached.stored_at.elapsed() < META_CACHE_TTL && !cached.value.is_empty() {
            return cached.value.clone();
        }
        guard.meta_titles.remove(&anilist_id);
    }
    let mut titles = Vec::new();
    if let Some(konoha) = fetch_konoha_index(anilist_id) {
        remember_summary_from_obj(&konoha["titles"], anilist_id, &mut titles);
    }
    if titles.is_empty()
        && let Some(ani) = fetch_anilist_detail(anilist_id)
    {
        remember_summary_from_obj(&ani["title"], anilist_id, &mut titles);
    }
    titles
}

fn remember_summary_titles(media: &Value) {
    let Some(id) = media["id"].as_u64().map(|v| v as u32) else {
        return;
    };
    let mut out = Vec::new();
    remember_summary_from_obj(&media["title"], id, &mut out);
}

fn remember_summary_from_obj(title_obj: &Value, anilist_id: u32, out: &mut Vec<String>) {
    for key in ["english", "romaji", "userPreferred"] {
        if let Some(val) = clean_non_empty(title_obj[key].as_str())
            && !out.iter().any(|existing| existing == &val)
        {
            out.push(val);
        }
    }
    if !out.is_empty()
        && let Ok(mut guard) = cache().lock()
    {
        State::trim(&mut guard.meta_titles, 128);
        guard.meta_titles.insert(
            anilist_id,
            Cached {
                value: out.clone(),
                stored_at: Instant::now(),
            },
        );
    }
}

fn resolve_animeheaven(
    anilist_id: u32,
    episode: u32,
    provided_titles: &[String],
    server: Server,
    descriptor: &str,
) -> Result<Media, String> {
    let titles = resolve_title_candidates(anilist_id, provided_titles);
    let primary_query = titles
        .first()
        .ok_or_else(|| format!("{} couldn't resolve title names.", server.short_label()))?;
    let encoded_query: String =
        url::form_urlencoded::byte_serialize(primary_query.as_bytes()).collect();
    let search_url = format!("{ANIMEHEAVEN_BASE}/search.php?s={encoded_query}");
    let search_html = get_text(&search_url, None, None, NETWORK_TIMEOUT)
        .ok_or_else(|| format!("{} search failed.", server.short_label()))?;
    let results = parse_animeheaven_search(&search_html);
    let best = pick_best_animeheaven_match(&results, &titles)
        .ok_or_else(|| format!("{} found no matching series.", server.short_label()))?;
    let anime_url = format!("{ANIMEHEAVEN_BASE}/{}", best.path.trim_start_matches('/'));
    let referer = format!("{ANIMEHEAVEN_BASE}/");
    let anime_html = get_text(&anime_url, Some(&referer), None, NETWORK_TIMEOUT)
        .ok_or_else(|| format!("{} episode list failed.", server.short_label()))?;
    let episodes = parse_animeheaven_episodes(&anime_html);
    let ep_entry = episodes
        .into_iter()
        .find(|entry| entry.number == episode)
        .ok_or_else(|| format!("{} has no episode {episode}.", server.short_label()))?;
    let cookie = format!("key={}", ep_entry.gate_key);
    let gate_url = format!("{ANIMEHEAVEN_BASE}/gate.php");
    let gate_html = get_text(&gate_url, Some(&anime_url), Some(&cookie), NETWORK_TIMEOUT)
        .ok_or_else(|| format!("{} gate request failed.", server.short_label()))?;
    let video_url = parse_animeheaven_video_urls(&gate_html, Some(&ep_entry.gate_key))
        .into_iter()
        .next()
        .ok_or_else(|| format!("{} returned no MP4 stream.", server.short_label()))?;

    Ok(Media {
        kind: StreamKind::File,
        url: video_url,
        headers: vec![("User-Agent".to_owned(), CHROME_MOBILE_UA.to_owned())],
        subtitles: Vec::new(),
        server,
        embed_url: descriptor.to_owned(),
    })
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct AnimeHeavenSearchResult {
    pub path: String,
    pub title: String,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct AnimeHeavenEpisode {
    pub number: u32,
    pub gate_key: String,
}

pub(crate) fn parse_animeheaven_search(html: &str) -> Vec<AnimeHeavenSearchResult> {
    let starts: Vec<usize> = ah_card_start_regex()
        .find_iter(html)
        .map(|m| m.end())
        .collect();
    let mut results = Vec::new();
    let mut seen_paths = HashSet::new();
    for (idx, &start) in starts.iter().enumerate() {
        let end = starts.get(idx + 1).copied().unwrap_or(html.len());
        let block = &html[start..end];
        let Some(path) = ah_anchor_regex()
            .captures(block)
            .and_then(|caps| caps.get(1))
            .map(|m| m.as_str())
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let raw_name = ah_name_regex()
            .captures(block)
            .and_then(|caps| caps.get(1))
            .map(|m| {
                html_tag_regex()
                    .replace_all(m.as_str(), "")
                    .trim()
                    .to_owned()
            })
            .filter(|s| !s.is_empty())
            .or_else(|| {
                ah_img_alt_regex()
                    .captures(block)
                    .and_then(|caps| caps.get(1))
                    .map(|m| m.as_str().trim().to_owned())
                    .filter(|s| !s.is_empty())
            });
        let Some(name) = raw_name else {
            continue;
        };
        if seen_paths.insert(path.to_owned()) {
            results.push(AnimeHeavenSearchResult {
                path: path.to_owned(),
                title: decode_html_entities(&name),
            });
        }
    }
    results
}

pub(crate) fn parse_animeheaven_episodes(html: &str) -> Vec<AnimeHeavenEpisode> {
    let anchors: Vec<(String, usize)> = ah_gate_anchor_regex()
        .captures_iter(html)
        .filter_map(|caps| {
            let m = caps.get(1)?;
            let whole = caps.get(0)?;
            let key = m.as_str();
            (!key.is_empty()).then(|| (key.to_owned(), whole.end()))
        })
        .collect();
    let mut episodes = Vec::new();
    let mut seen_numbers = HashSet::new();
    for (idx, (key, start)) in anchors.iter().enumerate() {
        let end = anchors
            .get(idx + 1)
            .map(|(_, pos)| *pos)
            .unwrap_or(html.len());
        let block = &html[*start..end];
        let Some(num_str) = ah_watch_number_regex()
            .captures(block)
            .and_then(|caps| caps.get(1))
            .map(|m| m.as_str())
        else {
            continue;
        };
        let Ok(parsed) = num_str.parse::<f32>() else {
            continue;
        };
        let number = parsed.round() as u32;
        if number > 0 && seen_numbers.insert(number) {
            episodes.push(AnimeHeavenEpisode {
                number,
                gate_key: key.clone(),
            });
        }
    }
    episodes.sort_by_key(|ep| ep.number);
    episodes
}

pub(crate) fn parse_animeheaven_video_urls(html: &str, gate_key: Option<&str>) -> Vec<String> {
    let cleaned = html_comment_regex().replace_all(html, "");
    let mut seen = HashSet::new();
    let urls: Vec<String> = ah_source_src_regex()
        .captures_iter(&cleaned)
        .filter_map(|caps| {
            let url = caps.get(1)?.as_str().trim().to_owned();
            if url.to_ascii_lowercase().contains(".mp4") && seen.insert(url.clone()) {
                Some(url)
            } else {
                None
            }
        })
        .collect();
    match gate_key.map(str::trim).filter(|k| !k.is_empty()) {
        Some(key) => {
            let needle = format!("?{}", key.to_ascii_lowercase());
            urls.into_iter()
                .filter(|u| u.to_ascii_lowercase().contains(&needle))
                .collect()
        }
        None => urls,
    }
}

pub(crate) fn pick_best_animeheaven_match<'a>(
    results: &'a [AnimeHeavenSearchResult],
    titles: &[String],
) -> Option<&'a AnimeHeavenSearchResult> {
    if results.is_empty() {
        return None;
    }
    let targets: Vec<String> = titles
        .iter()
        .map(|t| normalize_title(t))
        .filter(|t| !t.is_empty())
        .collect();
    results.iter().max_by_key(|item| {
        let candidate = normalize_title(&item.title);
        let mut best_score = i32::MIN / 2;
        for target in &targets {
            if candidate == *target {
                best_score = best_score.max(1_000);
            } else if candidate.contains(target) || target.contains(&candidate) {
                best_score = best_score.max(500);
            } else {
                let t_words: HashSet<&str> = target.split_whitespace().collect();
                let c_words: HashSet<&str> = candidate.split_whitespace().collect();
                let overlap = t_words.intersection(&c_words).count() as i32;
                let diff = (t_words.len() as i32 - c_words.len() as i32).abs();
                best_score = best_score.max(overlap * 20 - diff);
            }
        }
        best_score
    })
}

// ---- Formatting & Regex Helpers -----------------------------------------------------

fn clean_non_empty(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn format_start_date(obj: &Value) -> Option<String> {
    let year = obj["year"].as_u64()?;
    match (obj["month"].as_u64(), obj["day"].as_u64()) {
        (Some(month), Some(day)) => Some(format!("{year:04}-{month:02}-{day:02}")),
        (Some(month), None) => Some(format!("{year:04}-{month:02}-01")),
        _ => Some(format!("{year:04}")),
    }
}

fn clean_synopsis(raw: Option<&str>) -> Option<String> {
    let text = clean_non_empty(raw)?;
    let with_newlines = text
        .replace("<br>", "\n")
        .replace("<BR>", "\n")
        .replace("<br/>", "\n")
        .replace("<br />", "\n");
    let stripped = html_tag_regex().replace_all(&with_newlines, "");
    let decoded = decode_html_entities(stripped.trim());
    (!decoded.is_empty()).then_some(decoded)
}

fn decode_html_entities(input: &str) -> String {
    input
        .replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&#039;", "'")
        .replace("&#39;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&nbsp;", " ")
}

fn normalize_title(value: &str) -> String {
    let mut out = String::new();
    let mut last_space = true;
    for ch in value.to_lowercase().chars() {
        if ch.is_alphanumeric() {
            out.push(ch);
            last_space = false;
        } else if !last_space {
            out.push(' ');
            last_space = true;
        }
    }
    out.trim().to_owned()
}

fn extract_query_param(url_str: &str, key: &str) -> Option<String> {
    let parsed = url::Url::parse(url_str).ok()?;
    parsed
        .query_pairs()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.into_owned())
        .filter(|v| !v.is_empty())
}

fn absolute_anichan_url(url: &str) -> String {
    let prefixed = if url.starts_with('/') {
        format!("{ANICHAN_BASE}{url}")
    } else {
        url.to_owned()
    };
    prefixed.replace(' ', "%20")
}

fn normalize_settlar_lang(code: &str) -> String {
    match code {
        "ind" => "id",
        "tha" => "th",
        "chi" | "zho" => "zh",
        "kor" => "ko",
        "pol" => "pl",
        "tur" => "tr",
        "jpn" => "ja",
        "eng" | "" => "en",
        "spa" => "es",
        "por" => "pt",
        "fre" | "fra" => "fr",
        "ger" | "deu" => "de",
        "ita" => "it",
        "rus" => "ru",
        "ara" => "ar",
        "vie" => "vi",
        "may" | "msa" => "ms",
        "hin" => "hi",
        other => return other.to_owned(),
    }
    .to_owned()
}

fn normalize_subtitle_lang_label(label: &str) -> String {
    let lower = label.to_ascii_lowercase();
    if lower.starts_with("eng") {
        "en"
    } else if lower.starts_with("spa") {
        "es"
    } else if lower.starts_with("por") {
        "pt"
    } else if lower.starts_with("fre") || lower.starts_with("fra") {
        "fr"
    } else if lower.starts_with("ger") || lower.starts_with("deu") {
        "de"
    } else if lower.starts_with("ita") {
        "it"
    } else if lower.starts_with("rus") {
        "ru"
    } else if lower.starts_with("ara") {
        "ar"
    } else if lower.starts_with("ind") {
        "id"
    } else if lower.starts_with("hin") {
        "hi"
    } else if lower.starts_with("jpn") || lower.starts_with("jap") {
        "ja"
    } else if lower.starts_with("kor") {
        "ko"
    } else {
        "en"
    }
    .to_owned()
}

fn html_tag_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"<[^>]+>").expect("valid html tag regex"))
}

fn html_comment_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?s)<!--.*?-->").expect("valid html comment regex"))
}

fn anichan_cookie_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"anichan_ws=([^;\s,]+)").expect("valid cookie regex"))
}

fn ah_card_start_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r#"(?i)<div\b[^>]*\bclass\s*=\s*['"][^'"]*\b(?:similarimg|chart)\b[^'"]*['"][^>]*>"#,
        )
        .expect("valid ah card regex")
    })
}

fn ah_anchor_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r#"(?i)<a\b[^>]*\bhref\s*=\s*['"]?/?(anime\.php\?[^'"\s>]+)"#)
            .expect("valid ah anchor regex")
    })
}

fn ah_name_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r#"(?is)<div\b[^>]*\bclass\s*=\s*['"][^'"]*\b(?:similarname|charttitle)\b[^'"]*['"][^>]*>\s*<a\b[^>]*>(.*?)</a>"#)
            .expect("valid ah name regex")
    })
}

fn ah_img_alt_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r#"(?i)<img\b[^>]*\balt\s*=\s*['"]([^'"]+)['"]"#).expect("valid ah alt regex")
    })
}

fn ah_gate_anchor_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r#"(?i)gatea\(\s*(?:"|&quot;|')([0-9a-f]+)(?:"|&quot;|')\s*\)"#)
            .expect("valid ah gate regex")
    })
}

fn ah_watch_number_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r#"(?i)<div\b[^>]*\bwatch2\b[^>]*>\s*(\d+(?:\.\d+)?)\s*</div>"#)
            .expect("valid ah watch number regex")
    })
}

fn ah_source_src_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r#"(?i)<source\b[^>]*\bsrc\s*=\s*['"]([^'"]+)['"]"#)
            .expect("valid ah source src regex")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "uses the network"]
    fn live_anime_pipeline() {
        // Catalog rows (zero TMDB).
        let (popular, _) = fetch_catalog(&Query::popular()).expect("popular anime");
        assert!(!popular.is_empty(), "popular anime must not be empty");
        println!(
            "popular count={}, first={:?} ({})",
            popular.len(),
            popular[0].name(),
            popular[0].id
        );

        let (movies, _) = fetch_catalog(&Query::movies()).expect("anime movies");
        assert!(!movies.is_empty(), "anime movies must not be empty");
        println!(
            "movies count={}, first={:?} (movie={})",
            movies.len(),
            movies[0].name(),
            movies[0].anilist_movie
        );

        let (searched, _) = search("Aoashi", 1).expect("search Aoashi");
        assert!(
            searched.iter().any(|t| t.id == 134732),
            "Aoashi 134732 must appear in search"
        );

        // Multi-season detail + episodes (Demon Slayer 101922).
        let detail = fetch_detail(101922).expect("Demon Slayer detail");
        assert!(
            detail.title.seasons.len() >= 2,
            "expected multi-season Demon Slayer, got {}",
            detail.title.seasons.len()
        );
        println!(
            "Demon Slayer seasons={}, s1_eps={}, logo={:?}, trailer={:?}, cast={}",
            detail.title.seasons.len(),
            detail.anime_episodes.first().map_or(0, |(_, e)| e.len()),
            detail.logo,
            detail
                .videos
                .as_ref()
                .and_then(|v| v.results.first())
                .map(|t| &t.name),
            detail.credits.as_ref().map_or(0, |c| c.cast.len())
        );

        // Streams for Aoashi (134732) ep 1 across servers.
        let extractor = std::sync::Arc::new(Extractor::default());
        let target = Target::Anime {
            anilist_id: 134732,
            episode: 1,
            english_title: Some("Aoashi".to_owned()),
            romaji_title: Some("Aoashi".to_owned()),
            preferred_title: "Aoashi".to_owned(),
        };
        for server in Server::ANIME_ALL {
            let started = Instant::now();
            let res = resolve(&extractor, &target, Some(server), &[]);
            match &res {
                Ok(media) => println!(
                    "{:<32} -> OK {:?} subs={} ({:.1}s) {}",
                    server.label(),
                    media.kind,
                    media.subtitles.len(),
                    started.elapsed().as_secs_f32(),
                    media.url.chars().take(72).collect::<String>()
                ),
                Err(err) => println!(
                    "{:<32} -> ERR ({:.1}s): {}",
                    server.label(),
                    started.elapsed().as_secs_f32(),
                    err
                ),
            }
            if server == Server::AnimeAniPmSub {
                let media = res.expect("AniPm Sub must resolve live");
                assert!(
                    !media.subtitles.is_empty(),
                    "AniPm Sub must include subtitles"
                );
            }
        }
    }

    #[test]
    fn deduplicates_sequels_to_earliest_season() {
        let s1 = json!({
            "id": 101,
            "format": "TV",
            "seasonYear": 2020,
            "relations": {
                "edges": [{
                    "relationType": "SEQUEL",
                    "node": { "id": 102, "type": "ANIME", "format": "TV" }
                }]
            }
        });
        let s2 = json!({
            "id": 102,
            "format": "TV",
            "seasonYear": 2022,
            "relations": {
                "edges": [{
                    "relationType": "PREQUEL",
                    "node": { "id": 101, "type": "ANIME", "format": "TV" }
                }]
            }
        });
        let standalone = json!({
            "id": 205,
            "format": "MOVIE",
            "seasonYear": 2023,
            "relations": { "edges": [] }
        });
        let out = deduplicate_catalog_entries(vec![s2, standalone, s1]);
        let ids: Vec<u64> = out.iter().filter_map(|v| v["id"].as_u64()).collect();
        assert_eq!(ids, vec![101, 205]);
    }

    #[test]
    fn orders_multi_season_chain_via_konoha_then_date() {
        let mut map = HashMap::new();
        map.insert(
            20,
            json!({ "id": 20, "format": "TV", "startDate": { "year": 2023, "month": 4, "day": 1 } }),
        );
        map.insert(
            10,
            json!({ "id": 10, "format": "TV", "startDate": { "year": 2021, "month": 1, "day": 10 } }),
        );
        let ordered = order_season_chain_media(20, &map, &[]);
        let ids: Vec<u64> = ordered.iter().filter_map(|v| v["id"].as_u64()).collect();
        assert_eq!(ids, vec![10, 20]);

        let konoha_ordered = order_season_chain_media(20, &map, &[20, 10]);
        let ids: Vec<u64> = konoha_ordered
            .iter()
            .filter_map(|v| v["id"].as_u64())
            .collect();
        assert_eq!(ids, vec![20, 10]);
    }

    #[test]
    fn converts_anilist_media_without_tmdb_ids() {
        let item = json!({
            "id": 134732,
            "title": { "english": "Aoashi", "romaji": "Aoashi" },
            "description": "Line 1<br/>Line &amp; 2",
            "coverImage": { "extraLarge": "https://s4.anilist.co/file/aoashi.jpg" },
            "bannerImage": "https://s4.anilist.co/file/aoashi-banner.jpg",
            "format": "TV",
            "status": "FINISHED",
            "episodes": 24,
            "duration": 24,
            "startDate": { "year": 2022, "month": 4, "day": 9 },
            "averageScore": 81,
            "genres": ["Drama", "Sports"]
        });
        let title = anilist_to_title(&item).expect("valid anime title");
        assert_eq!(title.kind(), Kind::Anime);
        assert!(title.is_series());
        assert_eq!(title.name(), "Aoashi");
        assert_eq!(title.rating().as_deref(), Some("8.1"));
        assert_eq!(
            title.poster().as_deref(),
            Some("https://s4.anilist.co/file/aoashi.jpg")
        );
        assert_eq!(
            title.backdrop().as_deref(),
            Some("https://s4.anilist.co/file/aoashi-banner.jpg")
        );
        assert_eq!(title.overview.as_deref(), Some("Line 1\nLine & 2"));
        assert_eq!(title.genre_ids, vec![10_003, 10_015]);
    }

    #[test]
    fn parses_animeheaven_search_episodes_and_sources() {
        let search_html = r#"
            <div class="similarimg">
              <a href="anime.php?abc123"><img src="x.jpg" alt="Aoashi"></a>
              <div class="similarname"><a href="anime.php?abc123">Aoashi &amp; More</a></div>
            </div>
        "#;
        let matches = parse_animeheaven_search(search_html);
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].path, "anime.php?abc123");
        assert_eq!(matches[0].title, "Aoashi & More");

        let anime_html = r#"
            <a onclick="gatea('deadbeef')"><div class="watch2">1</div></a>
            <a onclick="gatea(&quot;cafebabe&quot;)"><div class="watch2">2</div></a>
        "#;
        let eps = parse_animeheaven_episodes(anime_html);
        assert_eq!(
            eps,
            vec![
                AnimeHeavenEpisode {
                    number: 1,
                    gate_key: "deadbeef".to_owned()
                },
                AnimeHeavenEpisode {
                    number: 2,
                    gate_key: "cafebabe".to_owned()
                },
            ]
        );

        let gate_html = r#"
            <!-- <source src="https://bad.example/fake.mp4?deadbeef"> -->
            <video><source src="https://cdn.example/video.mp4?deadbeef" type="video/mp4"></video>
        "#;
        let urls = parse_animeheaven_video_urls(gate_html, Some("deadbeef"));
        assert_eq!(urls, vec!["https://cdn.example/video.mp4?deadbeef"]);
    }
}
