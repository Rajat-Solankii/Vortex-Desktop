use eframe::egui;
use reqwest::blocking::Client;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    sync::{Arc, Mutex, mpsc},
    thread,
    time::Duration,
};

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Movie,
    Tv,
    Anime,
    #[serde(other)]
    Other,
}

impl Kind {
    pub fn path(self) -> &'static str {
        match self {
            Self::Movie => "movie",
            Self::Tv => "tv",
            Self::Anime => "anime",
            Self::Other => "",
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Title {
    pub id: u32,
    pub media_type: Option<Kind>,
    pub title: Option<String>,
    pub name: Option<String>,
    pub overview: Option<String>,
    pub release_date: Option<String>,
    pub first_air_date: Option<String>,
    pub poster_path: Option<String>,
    pub backdrop_path: Option<String>,
    pub vote_average: Option<f32>,
    pub runtime: Option<u32>,
    pub number_of_seasons: Option<u32>,
    pub status: Option<String>,
    #[serde(default)]
    pub seasons: Vec<Season>,
    #[serde(default)]
    pub genres: Vec<Genre>,
    /// Genre ids, which catalog lists carry instead of `genres`.
    #[serde(default)]
    pub genre_ids: Vec<u32>,
    #[serde(default)]
    pub original_language: Option<String>,
    #[serde(default)]
    pub anilist_movie: bool,
    #[serde(default)]
    pub english_title: Option<String>,
    #[serde(default)]
    pub romaji_title: Option<String>,
}

impl Title {
    /// Japanese animation, which the app files under Anime.
    pub fn is_anime(&self) -> bool {
        if self.kind() == Kind::Anime {
            return true;
        }
        let animated = self.genre_ids.contains(&16) || self.genres.iter().any(|g| g.id == Some(16));
        animated && self.original_language.as_deref() == Some("ja")
    }

    pub fn is_anilist(&self) -> bool {
        self.kind() == Kind::Anime
    }

    pub fn is_series(&self) -> bool {
        match self.kind() {
            Kind::Tv => true,
            Kind::Anime => !self.anilist_movie,
            Kind::Movie | Kind::Other => false,
        }
    }

    pub fn is_movie_like(&self) -> bool {
        !self.is_series()
    }

    /// Genre ids from either form TMDB sends them in.
    pub fn genre_ids(&self) -> Vec<u32> {
        if self.genre_ids.is_empty() {
            self.genres.iter().filter_map(|genre| genre.id).collect()
        } else {
            self.genre_ids.clone()
        }
    }

    pub fn premiere_date(&self) -> Option<&str> {
        self.release_date
            .as_deref()
            .or(self.first_air_date.as_deref())
            .filter(|date| !date.is_empty())
    }

    pub fn upcoming(&self) -> bool {
        self.premiere_date()
            .and_then(parse_date)
            .is_some_and(|date| date > time::OffsetDateTime::now_utc().date())
            || matches!(self.status.as_deref(), Some("NOT_YET_RELEASED"))
            || self.kind() == Kind::Movie
                && matches!(
                    self.status.as_deref(),
                    Some("Rumored" | "Planned" | "In Production" | "Post Production")
                )
    }

    pub fn kind(&self) -> Kind {
        self.media_type.unwrap_or(if self.title.is_some() {
            Kind::Movie
        } else {
            Kind::Tv
        })
    }

    pub fn key(&self) -> (Kind, u32) {
        (self.kind(), self.id)
    }

    pub fn name(&self) -> &str {
        self.title
            .as_deref()
            .or(self.name.as_deref())
            .unwrap_or("Untitled")
    }

    pub fn year(&self) -> &str {
        self.release_date
            .as_deref()
            .or(self.first_air_date.as_deref())
            .and_then(|date| date.get(..4))
            .unwrap_or("")
    }

    pub fn rating(&self) -> Option<String> {
        self.vote_average
            .filter(|rating| *rating > 0.0)
            .map(|rating| format!("{rating:.1}"))
    }

    pub fn poster(&self) -> Option<String> {
        image_url(self.poster_path.as_deref(), "w342")
    }

    pub fn backdrop(&self) -> Option<String> {
        image_url(self.backdrop_path.as_deref(), "w1280")
    }
}

fn parse_date(date: &str) -> Option<time::Date> {
    let (year, rest) = date.split_once('-')?;
    let (month, day) = rest.split_once('-')?;
    let month = time::Month::try_from(month.parse::<u8>().ok()?).ok()?;
    time::Date::from_calendar_date(year.parse().ok()?, month, day.parse().ok()?).ok()
}

fn image_url(path: Option<&str>, size: &str) -> Option<String> {
    let path = path?;
    if path.starts_with("https://") || path.starts_with("http://") {
        Some(path.to_owned())
    } else if path.starts_with('/') {
        Some(format!("https://image.tmdb.org/t/p/{size}{path}"))
    } else {
        None
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Season {
    pub season_number: u32,
    pub name: String,
    pub episode_count: u32,
    #[serde(default)]
    pub anilist_id: Option<u32>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Genre {
    pub id: Option<u32>,
    pub name: String,
}

#[derive(Deserialize)]
pub struct DetailInfo {
    #[serde(flatten)]
    pub title: Title,
    pub credits: Option<Credits>,
    pub videos: Option<Videos>,
    /// A series' creators, shown like a film's director.
    #[serde(default)]
    pub created_by: Vec<Person>,
    #[serde(skip)]
    pub logo: Option<String>,
    #[serde(skip)]
    pub anime_episodes: Vec<(u32, Vec<Episode>)>,
}

#[derive(Deserialize)]
pub struct Person {
    pub name: String,
}

#[derive(Deserialize)]
pub struct CrewMember {
    pub name: String,
    #[serde(default)]
    pub job: String,
}

impl DetailInfo {
    /// "Director" or "Creator" and the names, as the app shows under the genres.
    pub fn credit(&self) -> Option<(&'static str, String)> {
        let join = |names: Vec<&str>| (!names.is_empty()).then(|| names.join(", "));
        if let Some(names) = join(
            self.created_by
                .iter()
                .map(|p| p.name.as_str())
                .take(3)
                .collect(),
        ) {
            let label = if self.title.is_anilist() {
                "Studio"
            } else {
                "Creator"
            };
            return Some((label, names));
        }
        let crew = &self.credits.as_ref()?.crew;
        for (job, label) in [
            ("Director", "Director"),
            ("Writer", "Writer"),
            ("Screenplay", "Writer"),
        ] {
            let names = crew
                .iter()
                .filter(|member| member.job == job)
                .map(|member| member.name.as_str())
                .take(3)
                .collect();
            if let Some(names) = join(names) {
                return Some((label, names));
            }
        }
        None
    }
}

#[derive(Default, Deserialize)]
pub struct Credits {
    pub cast: Vec<CastMember>,
    #[serde(default)]
    pub crew: Vec<CrewMember>,
}

#[derive(Deserialize)]
pub struct CastMember {
    pub name: String,
    pub character: Option<String>,
    pub profile_path: Option<String>,
}

impl CastMember {
    pub fn portrait(&self) -> Option<String> {
        image_url(self.profile_path.as_deref(), "w185")
    }
}

#[derive(Default, Deserialize)]
pub struct Videos {
    pub results: Vec<Trailer>,
}

#[derive(Clone, Deserialize)]
pub struct Trailer {
    key: String,
    pub name: String,
    site: String,
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default)]
    official: bool,
}

impl Trailer {
    pub fn youtube(key: String, name: String) -> Self {
        Self {
            key,
            name,
            site: "YouTube".to_owned(),
            kind: "Trailer".to_owned(),
            official: true,
        }
    }

    fn supported(&self) -> bool {
        self.site == "YouTube"
            && matches!(self.kind.as_str(), "Trailer" | "Teaser" | "Clip")
            && self.key.len() == 11
            && self
                .key
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    }

    pub fn thumbnail(&self) -> String {
        format!("https://i.ytimg.com/vi/{}/mqdefault.jpg", self.key)
    }

    pub fn watch_url(&self) -> String {
        format!("https://www.youtube.com/watch?v={}", self.key)
    }
}

#[derive(Clone, Debug, Deserialize)]
pub struct Episode {
    pub episode_number: u32,
    pub name: String,
    pub overview: Option<String>,
    pub still_path: Option<String>,
    pub air_date: Option<String>,
    #[serde(default)]
    pub season_number: Option<u32>,
    #[serde(default)]
    pub runtime: Option<u32>,
}

impl Episode {
    pub fn still(&self) -> Option<String> {
        image_url(self.still_path.as_deref(), "w300")
    }
}

#[derive(Deserialize)]
struct SeasonDetails {
    episodes: Vec<Episode>,
}

#[derive(Deserialize)]
pub struct Provider {
    pub provider_id: u32,
    pub provider_name: String,
    logo_path: Option<String>,
}

impl Provider {
    pub fn logo(&self) -> Option<String> {
        image_url(self.logo_path.as_deref(), "w185")
    }
}

/// Merges a service's regional and add-on listings under one brand, as the website does.
fn normalize_providers(providers: Vec<Provider>) -> Vec<Provider> {
    let mut seen = std::collections::HashSet::new();
    providers
        .into_iter()
        .filter(|provider| provider.logo_path.is_some())
        .filter_map(|mut provider| {
            let (key, name) = provider_brand(provider.provider_id, &provider.provider_name);
            if let Some(name) = name {
                provider.provider_name = name.to_owned();
            }
            seen.insert(key).then_some(provider)
        })
        .collect()
}

fn provider_brand(id: u32, name: &str) -> (String, Option<&'static str>) {
    let alias = match id {
        8 | 1796 => Some(("netflix", "Netflix")),
        9 | 10 | 119 | 2100 => Some(("prime-video", "Prime Video")),
        2 | 350 | 4751 => Some(("apple-tv", "Apple TV+")),
        15 => Some(("hulu", "Hulu")),
        337 => Some(("disney-plus", "Disney+")),
        384 | 1899 => Some(("max", "Max")),
        531 | 582 | 1853 | 2303 => Some(("paramount", "Paramount+")),
        386 | 387 => Some(("peacock", "Peacock")),
        283 => Some(("crunchyroll", "Crunchyroll")),
        258 => Some(("fubotv", "fuboTV")),
        192 => Some(("youtube", "YouTube")),
        3 => Some(("google-play", "Google Play")),
        _ => None,
    };
    if let Some((key, name)) = alias {
        return (key.to_owned(), Some(name));
    }
    let mut cleaned = name.to_lowercase();
    for phrase in [
        "standard with ads",
        "free with ads",
        "with ads",
        "amazon channel",
        "apple tv channel",
        "roku premium channel",
        "store",
    ] {
        cleaned = cleaned.replace(phrase, "");
    }
    let cleaned = cleaned.replace('+', " plus ");
    let key = cleaned
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    (if key.is_empty() { id.to_string() } else { key }, None)
}

#[derive(Deserialize)]
struct ProviderList {
    results: Vec<Provider>,
}

#[derive(Deserialize)]
struct Catalog {
    results: Vec<Title>,
    total_pages: u32,
}

#[derive(Clone)]
pub struct Query {
    pub path: String,
    pub params: Vec<(String, String)>,
    pub anime: Option<crate::anime::Query>,
}

impl Query {
    pub fn new(path: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            params: Vec::new(),
            anime: None,
        }
    }

    pub fn from_anime(anime: crate::anime::Query) -> Self {
        Self {
            path: String::new(),
            params: Vec::new(),
            anime: Some(anime),
        }
    }

    pub fn with(mut self, key: &str, value: impl ToString) -> Self {
        if key == "page"
            && let Some(anime) = &mut self.anime
            && let Ok(page) = value.to_string().parse::<u32>()
        {
            anime.page = page.max(1);
            return self;
        }
        self.params.push((key.to_owned(), value.to_string()));
        self
    }
}

/// TMDB keywords the website filters out of every catalog.
const WITHOUT_ADULT_KEYWORDS: &str = "12113,190370,181827,12053,155455,155456,155457,234333";

/// A catalog query with the website's family-safe filters.
pub fn safe(path: impl Into<String>) -> Query {
    Query::new(path)
        .with("include_adult", false)
        .with("without_keywords", WITHOUT_ADULT_KEYWORDS)
}

/// The Movies / Series / Anime switch on Home, as in the app.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Deserialize, Serialize)]
pub enum HomeMode {
    #[default]
    Movies,
    Series,
    Anime,
}

impl HomeMode {
    pub const ALL: [HomeMode; 3] = [HomeMode::Movies, HomeMode::Series, HomeMode::Anime];

    pub fn label(self) -> &'static str {
        match self {
            Self::Movies => "Movies",
            Self::Series => "Series",
            Self::Anime => "Anime",
        }
    }

    /// Which mode a title belongs to: anime is Japanese animation, the rest go by kind.
    pub fn of(title: &Title) -> Self {
        if title.is_anime() {
            Self::Anime
        } else if title.kind() == Kind::Tv {
            Self::Series
        } else {
            Self::Movies
        }
    }
}

/// How a Home row is drawn, as the app's showcase rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowStyle {
    /// One big tile, two stacked beside it, then posters.
    Mosaic,
    /// Posters with a huge outlined rank behind each.
    Top10,
    /// Wide artwork cards.
    Featured,
    /// A grid of posters with year and genre under each, this many rows tall.
    Grid(u8),
    /// The standard poster shelf.
    Shelf,
}

/// One Home row: its mode, title, look and catalog query. "For You" has no fixed query: it is
/// built from what the profile watched (see [`for_you_query`]).
pub struct HomeRow {
    pub mode: HomeMode,
    pub label: String,
    pub style: RowStyle,
    pub query: Option<Query>,
}

/// The anime season a date falls in, with its uppercase AniList name and end date.
fn anime_season(date: time::Date) -> (&'static str, &'static str, i32, time::Date) {
    use time::Month::*;
    let (name, upper, last) = match date.month() {
        January | February | March => ("Winter", "WINTER", March),
        April | May | June => ("Spring", "SPRING", June),
        July | August | September => ("Summer", "SUMMER", September),
        October | November | December => ("Fall", "FALL", December),
    };
    let year = date.year();
    let end = time::Date::from_calendar_date(year, last, last.length(year)).expect("valid date");
    (name, upper, year, end)
}

/// The app's Home rows for every mode, in its order.
pub fn home_rows() -> Vec<HomeRow> {
    let today = time::OffsetDateTime::now_utc().date();
    let year = today.year();
    let (season, season_upper, season_year, season_end) = anime_season(today);
    let next_start = season_end.next_day().expect("valid date");
    let (next, next_upper, next_year, _) = anime_season(next_start);
    let row = |mode, label: &str, style, query: Option<Query>| HomeRow {
        mode,
        label: label.to_owned(),
        style,
        query,
    };
    use HomeMode::*;
    use RowStyle::*;
    vec![
        row(Movies, "For You", Mosaic, None),
        row(
            Movies,
            "Top 10 Today",
            Top10,
            Some(safe("trending/movie/day")),
        ),
        row(
            Movies,
            "Trending",
            Grid(2),
            Some(safe("trending/movie/week")),
        ),
        row(
            Movies,
            "Featured",
            Featured,
            Some(
                safe("discover/movie")
                    .with("sort_by", "popularity.desc")
                    .with("vote_average.gte", 7)
                    .with("vote_count.gte", 300)
                    .with("primary_release_date.gte", format!("{}-01-01", year - 2)),
            ),
        ),
        row(
            Movies,
            "New This Year",
            Grid(2),
            Some(
                safe("discover/movie")
                    .with("primary_release_year", year)
                    .with("sort_by", "popularity.desc")
                    .with("vote_count.gte", 20),
            ),
        ),
        row(Movies, "Popular", Shelf, Some(safe("movie/popular"))),
        row(
            Movies,
            "Bollywood",
            Shelf,
            Some(
                safe("discover/movie")
                    .with("with_original_language", "hi")
                    .with("sort_by", "popularity.desc"),
            ),
        ),
        row(
            Movies,
            "Hollywood",
            Shelf,
            Some(
                safe("discover/movie")
                    .with("with_original_language", "en")
                    .with("sort_by", "popularity.desc"),
            ),
        ),
        row(
            Movies,
            "Drama",
            Shelf,
            Some(
                safe("discover/movie")
                    .with("with_genres", 18)
                    .with("sort_by", "popularity.desc"),
            ),
        ),
        row(
            Movies,
            "Now Playing",
            Shelf,
            Some(safe("movie/now_playing")),
        ),
        row(Movies, "Top Rated", Shelf, Some(safe("movie/top_rated"))),
        row(Series, "For You", Mosaic, None),
        row(Series, "Top 10 Today", Top10, Some(safe("trending/tv/day"))),
        row(Series, "Trending", Grid(2), Some(safe("trending/tv/week"))),
        row(Series, "Featured", Featured, Some(safe("tv/on_the_air"))),
        row(
            Series,
            "New This Year",
            Grid(2),
            Some(
                safe("discover/tv")
                    .with("first_air_date_year", year)
                    .with("sort_by", "popularity.desc")
                    .with("vote_count.gte", 10),
            ),
        ),
        row(Series, "Popular", Shelf, Some(safe("tv/popular"))),
        row(
            Series,
            "Cartoons",
            Shelf,
            Some(
                safe("discover/tv")
                    .with("with_genres", "16,10751")
                    .with("sort_by", "popularity.desc"),
            ),
        ),
        row(Series, "Top Rated", Shelf, Some(safe("tv/top_rated"))),
        row(
            Anime,
            &format!("This Season · {season} {season_year}"),
            Featured,
            Some(Query::from_anime(crate::anime::Query::season(
                season_upper,
                season_year as u32,
            ))),
        ),
        row(
            Anime,
            "New Episodes",
            Grid(2),
            Some(Query::from_anime(crate::anime::Query::airing())),
        ),
        row(
            Anime,
            "Anime",
            Top10,
            Some(Query::from_anime(crate::anime::Query::trending())),
        ),
        row(
            Anime,
            "Popular Anime",
            Mosaic,
            Some(Query::from_anime(crate::anime::Query::popular())),
        ),
        row(
            Anime,
            &format!("Coming Next · {next} {next_year}"),
            Shelf,
            Some(Query::from_anime(crate::anime::Query::season(
                next_upper,
                next_year as u32,
            ))),
        ),
        row(
            Anime,
            "Top Rated Anime",
            Shelf,
            Some(Query::from_anime(crate::anime::Query::top_rated())),
        ),
        row(
            Anime,
            "Anime Movies",
            Grid(1),
            Some(Query::from_anime(crate::anime::Query::movies())),
        ),
    ]
}

/// "For You": titles like the one most recently watched or saved, else well-rated picks.
pub fn for_you_query(mode: HomeMode, seed: Option<(Kind, u32)>) -> Query {
    if let Some((kind, id)) = seed {
        if kind == Kind::Anime {
            return Query::from_anime(crate::anime::Query::popular());
        }
        return safe(format!("{}/{id}/recommendations", kind.path()));
    }
    match mode {
        HomeMode::Movies => safe("discover/movie")
            .with("sort_by", "popularity.desc")
            .with("vote_average.gte", 7.5)
            .with("vote_count.gte", 1000),
        HomeMode::Series => safe("discover/tv")
            .with("sort_by", "popularity.desc")
            .with("vote_average.gte", 7.5)
            .with("vote_count.gte", 500),
        HomeMode::Anime => Query::from_anime(crate::anime::Query::popular()),
    }
}

pub fn anime_catalog() -> Query {
    Query::from_anime(crate::anime::Query::popular())
}

pub enum Job {
    Catalog(u64, Query),
    Details(u64, Kind, u32),
    Episodes(u64, Kind, u32, u32),
    Providers(u64),
    Related(u64, Kind, u32),
    /// The title's transparent logo, as the website's hero shows it.
    Logo(Kind, u32),
}

pub enum Reply {
    Catalog(u64, Result<(Vec<Title>, u32), String>),
    Details(u64, Result<Box<DetailInfo>, String>),
    Episodes(u64, Result<Vec<Episode>, String>),
    Providers(u64, Result<Vec<Provider>, String>),
    Related(u64, Result<Vec<Title>, String>),
    Logo(Kind, u32, Option<String>),
}

pub struct Network {
    metadata: mpsc::Sender<Job>,
    background: mpsc::Sender<Job>,
    artwork: mpsc::Sender<String>,
    pub replies: mpsc::Receiver<Reply>,
    pub images: mpsc::Receiver<(String, Option<egui::ColorImage>)>,
}

fn worker_pool<Job: Send + 'static, Output: Send + 'static>(
    count: usize,
    ctx: &egui::Context,
    client: &Result<Client, String>,
    output: &mpsc::Sender<Output>,
    run: fn(&Result<Client, String>, Job) -> Output,
) -> mpsc::Sender<Job> {
    let (sender, jobs) = mpsc::channel();
    let jobs = Arc::new(Mutex::new(jobs));
    for _ in 0..count {
        let (jobs, output, ctx, client) =
            (jobs.clone(), output.clone(), ctx.clone(), client.clone());
        thread::spawn(move || {
            loop {
                let job = jobs.lock().expect("job queue").recv();
                let Ok(job) = job else {
                    break;
                };
                if output.send(run(&client, job)).is_err() {
                    break;
                }
                ctx.request_repaint();
            }
        });
    }
    sender
}

impl Network {
    pub fn new(ctx: &egui::Context) -> Self {
        let client = Client::builder()
            .timeout(Duration::from_secs(15))
            .connect_timeout(Duration::from_secs(5))
            .user_agent(concat!("VortexDesktop/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|error| error.to_string());
        let (output, replies) = mpsc::channel();
        let (image_output, images) = mpsc::channel();
        Self {
            metadata: worker_pool(3, ctx, &client, &output, execute),
            background: worker_pool(3, ctx, &client, &output, execute),
            artwork: worker_pool(4, ctx, &client, &image_output, load_image),
            replies,
            images,
        }
    }

    pub fn send(&self, job: Job) {
        let _ = self.metadata.send(job);
    }

    pub fn send_background(&self, job: Job) {
        let _ = self.background.send(job);
    }

    pub fn send_image(&self, url: String) {
        let _ = self.artwork.send(url);
    }
}

fn request<T: DeserializeOwned>(
    client: &Result<Client, String>,
    query: Query,
) -> Result<T, String> {
    let endpoint =
        catalog_endpoint().ok_or_else(|| "This build has no configured catalog API.".to_owned())?;
    client
        .as_ref()
        .map_err(Clone::clone)?
        .get(endpoint)
        .query(&[("path", query.path)])
        .query(&query.params)
        .send()
        .and_then(|response| response.error_for_status())
        .and_then(|response| response.json())
        .map_err(|error| {
            if let Some(status) = error.status() {
                format!("Vortex returned HTTP {status}.")
            } else if error.is_decode() {
                "Vortex returned an unreadable response.".to_owned()
            } else {
                "Could not connect to Vortex. Check your connection and try again.".to_owned()
            }
        })
}

#[derive(Deserialize)]
struct ExternalIds {
    #[serde(default)]
    imdb_id: Option<String>,
}

/// A client for one-off catalog requests made on worker threads.
fn shared_client() -> &'static Result<Client, String> {
    static CLIENT: std::sync::OnceLock<Result<Client, String>> = std::sync::OnceLock::new();
    CLIENT.get_or_init(|| {
        Client::builder()
            .timeout(Duration::from_secs(15))
            .connect_timeout(Duration::from_secs(5))
            .user_agent(concat!("VortexDesktop/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|error| error.to_string())
    })
}

/// A catalog page's titles, fetched on the calling thread.
pub fn fetch_titles(query: Query) -> Result<Vec<Title>, String> {
    request::<Catalog>(shared_client(), query).map(|catalog| catalog.results)
}

/// A title's details (dates, seasons), fetched on the calling thread.
pub fn fetch_title(kind: Kind, id: u32) -> Result<Title, String> {
    if kind == Kind::Anime {
        return crate::anime::fetch_title_summary(id);
    }
    request(shared_client(), Query::new(format!("{}/{id}", kind.path())))
}

#[derive(Deserialize)]
pub struct EpisodeRef {
    pub season_number: u32,
}

/// Which seasons of a series aired last and air next.
#[derive(Deserialize)]
pub struct Schedule {
    #[serde(default)]
    pub last_episode_to_air: Option<EpisodeRef>,
    #[serde(default)]
    pub next_episode_to_air: Option<EpisodeRef>,
}

pub fn fetch_schedule(id: u32) -> Result<Schedule, String> {
    request(shared_client(), Query::new(format!("tv/{id}")))
}

pub fn fetch_season(id: u32, season: u32) -> Result<Vec<Episode>, String> {
    request::<SeasonDetails>(
        shared_client(),
        Query::new(format!("tv/{id}/season/{season}")),
    )
    .map(|data| data.episodes)
}

/// A person from TMDB's people lists.
#[derive(Deserialize)]
pub struct Star {
    pub name: String,
    #[serde(default)]
    profile_path: Option<String>,
    #[serde(default)]
    pub known_for: Vec<Title>,
}

impl Star {
    pub fn portrait(&self) -> Option<String> {
        image_url(self.profile_path.as_deref(), "w342")
    }
}

#[derive(Deserialize)]
struct People {
    results: Vec<Star>,
}

/// Popular people, or people matching `search`.
pub fn fetch_people(search: &str) -> Result<Vec<Star>, String> {
    let query = if search.is_empty() {
        Query::new("person/popular")
    } else {
        Query::new("search/person")
            .with("query", search)
            .with("include_adult", false)
    };
    request::<People>(shared_client(), query).map(|people| people.results)
}

/// The title's IMDb id ("tt…"), which addon sources such as PenguPlay key their streams by.
pub fn imdb_id(kind: Kind, id: u32) -> Result<String, String> {
    let client = Client::builder()
        .timeout(Duration::from_secs(10))
        .user_agent(concat!("VortexDesktop/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|error| error.to_string());
    request::<ExternalIds>(
        &client,
        Query::new(format!("{}/{id}/external_ids", kind.path())),
    )?
    .imdb_id
    .filter(|imdb| imdb.starts_with("tt"))
    .ok_or_else(|| "This title has no IMDb id.".to_owned())
}

fn run_catalog_job(
    client: &Result<Client, String>,
    query: Query,
) -> Result<(Vec<Title>, u32), String> {
    if let Some(anime) = &query.anime {
        return crate::anime::fetch_catalog(anime);
    }
    if query.path == "search/multi" {
        let search_text = query
            .params
            .iter()
            .find(|(k, _)| k == "query")
            .map(|(_, v)| v.as_str())
            .unwrap_or("")
            .to_owned();
        let page = query
            .params
            .iter()
            .find(|(k, _)| k == "page")
            .and_then(|(_, v)| v.parse::<u32>().ok())
            .unwrap_or(1);
        let (tmdb_res, anime_res) = thread::scope(|scope| {
            let tmdb = scope.spawn(|| {
                request::<Catalog>(client, query).map(|catalog| {
                    let titles: Vec<Title> = catalog
                        .results
                        .into_iter()
                        .filter(|title| title.kind() != Kind::Other && !title.is_anime())
                        .collect();
                    (titles, catalog.total_pages.min(500))
                })
            });
            let anime = scope.spawn(|| crate::anime::search(&search_text, page));
            (
                tmdb.join()
                    .unwrap_or_else(|_| Err("TMDB search panicked.".to_owned())),
                anime
                    .join()
                    .unwrap_or_else(|_| Err("AniList search panicked.".to_owned())),
            )
        });
        return match (tmdb_res, anime_res) {
            (Ok((mut titles, tmdb_pages)), Ok((anime_titles, anime_pages))) => {
                titles.extend(anime_titles);
                Ok((titles, tmdb_pages.max(anime_pages)))
            }
            (Ok(tmdb), Err(_)) => Ok(tmdb),
            (Err(_), Ok(anime)) => Ok(anime),
            (Err(err), Err(_)) => Err(err),
        };
    }
    request::<Catalog>(client, query).map(|catalog| {
        let titles = catalog
            .results
            .into_iter()
            .filter(|title| title.kind() != Kind::Other)
            .collect();
        (titles, catalog.total_pages.min(500))
    })
}

fn execute(client: &Result<Client, String>, job: Job) -> Reply {
    match job {
        Job::Catalog(token, query) => Reply::Catalog(token, run_catalog_job(client, query)),
        Job::Details(token, Kind::Anime, id) => {
            Reply::Details(token, crate::anime::fetch_detail(id).map(Box::new))
        }
        Job::Details(token, kind, id) => {
            Reply::Details(token, detail_info(client, kind, id).map(Box::new))
        }
        Job::Episodes(token, Kind::Anime, id, season) => {
            Reply::Episodes(token, crate::anime::fetch_episodes_for_anilist(id, season))
        }
        Job::Episodes(token, _, id, season) => Reply::Episodes(
            token,
            request::<SeasonDetails>(client, Query::new(format!("tv/{id}/season/{season}")))
                .map(|data| data.episodes),
        ),
        Job::Providers(token) => Reply::Providers(
            token,
            request::<ProviderList>(
                client,
                Query::new("watch/providers/movie").with("watch_region", "US"),
            )
            .map(|data| normalize_providers(data.results)),
        ),
        Job::Related(token, Kind::Anime, title_id) => {
            Reply::Related(token, crate::anime::fetch_related(title_id))
        }
        Job::Related(token, kind, title_id) => {
            Reply::Related(token, related_titles(client, kind, title_id))
        }
        Job::Logo(Kind::Anime, id) => Reply::Logo(Kind::Anime, id, crate::anime::fetch_logo(id)),
        Job::Logo(kind, id) => Reply::Logo(kind, id, title_logo(client, kind, id)),
    }
}

#[derive(Deserialize)]
struct Images {
    #[serde(default)]
    logos: Vec<Logo>,
}

#[derive(Deserialize)]
struct Logo {
    file_path: String,
    iso_639_1: Option<String>,
}

fn title_logo(client: &Result<Client, String>, kind: Kind, id: u32) -> Option<String> {
    let images: Images = request(
        client,
        Query::new(format!("{}/{id}/images", kind.path()))
            .with("include_image_language", "en,null"),
    )
    .ok()?;
    pick_logo(&images.logos).and_then(|path| image_url(Some(&path), "w500"))
}

/// Prefers a transparent English logo, as the website does. The image server also renders SVG
/// logos as PNG, which is what an image decoder needs.
fn pick_logo(logos: &[Logo]) -> Option<String> {
    let transparent: Vec<_> = logos
        .iter()
        .filter(|logo| {
            let path = logo.file_path.to_ascii_lowercase();
            !path.is_empty() && !path.ends_with(".jpg") && !path.ends_with(".jpeg")
        })
        .collect();
    let english = |logo: &&&Logo| logo.iso_639_1.as_deref() == Some("en");
    let pick = transparent
        .iter()
        .filter(english)
        .find(|logo| !logo.file_path.ends_with(".svg"))
        .or_else(|| transparent.iter().find(english))
        .or_else(|| transparent.first())?;
    Some(match pick.file_path.strip_suffix(".svg") {
        Some(stem) => format!("{stem}.png"),
        None => pick.file_path.clone(),
    })
}

fn load_image(client: &Result<Client, String>, url: String) -> (String, Option<egui::ColorImage>) {
    let image = (|| {
        let bytes = client
            .as_ref()
            .ok()?
            .get(&url)
            .timeout(Duration::from_secs(8))
            .send()
            .ok()?
            .error_for_status()
            .ok()?
            .bytes()
            .ok()?;
        let image = image::load_from_memory(&bytes).ok()?.into_rgba8();
        Some(egui::ColorImage::from_rgba_unmultiplied(
            [image.width() as usize, image.height() as usize],
            image.as_raw(),
        ))
    })();
    (url, image)
}

fn detail_info(client: &Result<Client, String>, kind: Kind, id: u32) -> Result<DetailInfo, String> {
    let path = format!("{}/{id}", kind.path());
    let mut details: DetailInfo = request(
        client,
        Query::new(&path).with("append_to_response", "credits,videos"),
    )?;
    // Proxies that omit appended resources can still serve the original endpoints.
    if details.credits.is_none() {
        details.credits = request(client, Query::new(format!("{path}/credits"))).ok();
    }
    if details.videos.is_none() {
        details.videos = request(client, Query::new(format!("{path}/videos"))).ok();
    }
    if let Some(credits) = &mut details.credits {
        credits.cast.truncate(16);
        credits
            .crew
            .retain(|member| matches!(member.job.as_str(), "Director" | "Writer" | "Screenplay"));
    }
    if let Some(videos) = &mut details.videos {
        videos.results.retain(Trailer::supported);
        videos.results.sort_by_key(|video| {
            let order = match video.kind.as_str() {
                "Trailer" => 0,
                "Teaser" => 1,
                _ => 2,
            };
            (order, !video.official)
        });
        videos.results.truncate(12);
    }
    Ok(details)
}

fn related_titles(
    client: &Result<Client, String>,
    kind: Kind,
    id: u32,
) -> Result<Vec<Title>, String> {
    let get_titles = |query| {
        request::<Catalog>(client, query).map(|catalog| {
            catalog
                .results
                .into_iter()
                .filter(|title| title.kind() == kind && title.id != id)
                .collect::<Vec<_>>()
        })
    };
    let path = kind.path();
    for relation in ["recommendations", "similar"] {
        let query = Query::new(format!("{path}/{id}/{relation}")).with("include_adult", false);
        let titles = get_titles(query)?;
        if !titles.is_empty() {
            return Ok(titles);
        }
    }
    let title: Title = request(client, Query::new(format!("{path}/{id}")))?;
    let Some(genre) = title.genres.iter().find_map(|genre| genre.id) else {
        return Ok(Vec::new());
    };
    get_titles(
        Query::new(format!("discover/{path}"))
            .with("with_genres", genre)
            .with("include_adult", false),
    )
}

/// The Vortex metadata proxy. It is the same `/api/tmdb` backend the Vortex app and website use:
/// set either the full endpoint (`VORTEX_CATALOG_API_URL`) or the app's `VORTEX_API_HOST`.
/// A value in the launch environment overrides the one built in.
pub fn catalog_endpoint() -> Option<&'static str> {
    static ENDPOINT: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    ENDPOINT
        .get_or_init(|| {
            let runtime = |name| std::env::var(name).ok();
            resolve_with_env(
                runtime("VORTEX_CATALOG_API_URL").as_deref(),
                runtime("VORTEX_API_HOST").as_deref(),
                option_env!("VORTEX_CATALOG_API_URL"),
                option_env!("VORTEX_API_HOST"),
            )
        })
        .as_deref()
}

fn resolve_with_env(
    runtime_url: Option<&str>,
    runtime_host: Option<&str>,
    builtin_url: Option<&str>,
    builtin_host: Option<&str>,
) -> Option<String> {
    resolve_endpoint(runtime_url, runtime_host)
        .or_else(|| resolve_endpoint(builtin_url, builtin_host))
}

fn resolve_endpoint(catalog_url: Option<&str>, api_host: Option<&str>) -> Option<String> {
    let https = |value: &&str| value.starts_with("https://") && value.len() > "https://".len();
    catalog_url
        .map(str::trim)
        .filter(https)
        .map(str::to_owned)
        .or_else(|| {
            api_host
                .map(str::trim)
                .filter(https)
                .map(|host| format!("{}/api/tmdb", host.trim_end_matches('/')))
        })
}

#[cfg(test)]
mod tests {
    use super::{
        Logo, Provider, catalog_endpoint, normalize_providers, pick_logo, resolve_endpoint,
        resolve_with_env,
    };

    #[test]
    fn merges_provider_listings_by_brand() {
        let provider = |id, name: &str| Provider {
            provider_id: id,
            provider_name: name.to_owned(),
            logo_path: Some("/logo.jpg".to_owned()),
        };
        let merged = normalize_providers(vec![
            provider(9, "Amazon Prime Video"),
            provider(119, "Amazon Prime Video"),
            provider(1796, "Netflix Standard with Ads"),
            provider(8, "Netflix"),
            provider(5000, "Shudder"),
            provider(5001, "Shudder Amazon Channel"),
        ]);
        let names: Vec<_> = merged.iter().map(|p| p.provider_name.as_str()).collect();
        assert_eq!(names, ["Prime Video", "Netflix", "Shudder"]);
    }

    #[test]
    fn picks_transparent_english_logos_like_the_website() {
        let logo = |path: &str, language: Option<&str>| Logo {
            file_path: path.to_owned(),
            iso_639_1: language.map(str::to_owned),
        };
        let logos = [
            logo("/flat.jpg", Some("en")),
            logo("/french.png", Some("fr")),
            logo("/vector.svg", Some("en")),
            logo("/english.png", Some("en")),
        ];
        assert_eq!(pick_logo(&logos).as_deref(), Some("/english.png"));
        assert_eq!(pick_logo(&logos[..3]).as_deref(), Some("/vector.png"));
        assert_eq!(pick_logo(&logos[..2]).as_deref(), Some("/french.png"));
        assert_eq!(pick_logo(&logos[..1]), None);
    }

    #[test]
    fn catalog_endpoint_accepts_the_app_api_host() {
        assert_eq!(
            resolve_endpoint(None, Some("https://api.example/")).as_deref(),
            Some("https://api.example/api/tmdb")
        );
        assert_eq!(
            resolve_endpoint(Some("https://full.example/api/tmdb"), Some("https://x")).as_deref(),
            Some("https://full.example/api/tmdb")
        );
        assert_eq!(resolve_endpoint(Some("http://insecure"), None), None);
        // Empty runtime vars must not shadow the endpoint compiled into a release build.
        assert_eq!(
            resolve_with_env(Some(""), Some("  "), Some(""), Some("https://api.example/"))
                .as_deref(),
            Some("https://api.example/api/tmdb")
        );
        // Runtime VORTEX_API_HOST overrides even a built-in placeholder URL.
        assert_eq!(
            resolve_with_env(
                None,
                Some("https://runtime.example"),
                Some("https://example.invalid/api/tmdb"),
                None,
            )
            .as_deref(),
            Some("https://runtime.example/api/tmdb")
        );
        if option_env!("VORTEX_CATALOG_API_URL")
            .into_iter()
            .chain(option_env!("VORTEX_API_HOST"))
            .any(|v| v.trim().starts_with("https://"))
        {
            assert!(catalog_endpoint().is_some());
        }
    }
}
