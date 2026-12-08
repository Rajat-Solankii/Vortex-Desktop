#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod account;
mod catalog;
mod extractor;
mod player;
mod screen_cast;
mod stream_server;
mod style;

use catalog::{
    DetailInfo, Episode, Job, Kind, Network, Provider, Query, Reply, Title, Trailer, anime_catalog,
    home_catalogs, safe,
};
use eframe::egui::{self, *};
use extractor::{Extractor, Media, Server, Target};
use player::{EmbeddedPlayer, PlayerEvent, PlayerMode};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, mpsc},
    thread,
    time::{Duration, Instant},
};
use style::*;

const SEARCH: &str = "catalog_search";
const PANEL_SEARCH: &str = "panel_search";
const SEARCH_HISTORY: &str = "recent-searches";
const APP_ID: &str = "me.watchvortex.desktop";
const LIBRARY: &str = "watchlist";
const HISTORY: &str = "watch-history";
const PREFERENCES: &str = "preferences";
const HERO_INTERVAL: Duration = Duration::from_secs(8);
const ICON: &[u8] = include_bytes!("../assets/vortex-icon.png");
const LOGO: &[u8] = include_bytes!("../assets/vortex-logo-round.png");
/// Height of the floating navigation bar, including its margin.
const NAV_HEIGHT: f32 = 82.0;
/// The website's sort options for catalog pages.
const SORTS: [(&str, &str); 3] = [
    ("popularity.desc", "Popular"),
    ("vote_average.desc", "Top rated"),
    ("newest", "Newest"),
];

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: ViewportBuilder::default()
            .with_app_id(APP_ID)
            .with_inner_size([1380.0, 890.0])
            .with_min_inner_size([720.0, 480.0])
            .with_icon(eframe::icon_data::from_png_bytes(ICON).expect("bundled Vortex icon")),
        #[cfg(target_os = "linux")]
        event_loop_builder: if std::env::var_os("DISPLAY")
            .is_some_and(|display| !display.is_empty())
        {
            Some(Box::new(|builder| {
                use winit::platform::x11::EventLoopBuilderExtX11;
                builder.with_x11();
            }))
        } else {
            None
        },
        ..Default::default()
    };
    eframe::run_native(
        "Vortex",
        options,
        Box::new(|cc| Ok(Box::new(Vortex::new(cc)))),
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Page {
    Home,
    Genres,
    Anime,
    Dramas,
    Hollywood,
    Bollywood,
    KDrama,
    Cartoons,
    Browse(Kind, u32),
    Library,
    Settings,
    Search,
    Providers,
    Provider(u32, Kind),
    Collection(usize),
}

/// A catalog page: its heading, subtitle and the query behind it.
struct Category {
    title: String,
    subtitle: &'static str,
    kind: Kind,
    query: Query,
}

impl Page {
    fn category(self) -> Option<Category> {
        let movies = || safe("discover/movie");
        let series = || safe("discover/tv");
        let (title, subtitle, kind, query) = match self {
            Self::Browse(Kind::Movie, 0) => (
                "Movies".to_owned(),
                "Blockbusters, indie favorites, and global releases.",
                Kind::Movie,
                movies(),
            ),
            Self::Browse(Kind::Tv, 0) => (
                "TV Shows".to_owned(),
                "Binge-worthy seasons with multi-server playback.",
                Kind::Tv,
                series(),
            ),
            Self::Browse(kind, genre) => (
                genre_list(kind)
                    .iter()
                    .find(|(id, _)| *id == genre)
                    .map_or("Genre", |(_, name)| *name)
                    .to_owned(),
                if kind == Kind::Tv {
                    "TV shows in this genre."
                } else {
                    "Movies in this genre."
                },
                kind,
                safe(format!("discover/{}", kind.path())).with("with_genres", genre),
            ),
            Self::Anime => (
                "Anime catalog".to_owned(),
                "Multi-season series, seasonal hits, and ad-free playback.",
                Kind::Tv,
                anime_catalog(),
            ),
            Self::Dramas => (
                "Global Dramas".to_owned(),
                "Discover the best Turkish, Chinese, and Filipino series.",
                Kind::Tv,
                series().with("with_original_language", "ko|tr|zh|tl"),
            ),
            Self::Hollywood => (
                "Hollywood Hits".to_owned(),
                "The best of Western cinema and global blockbusters.",
                Kind::Movie,
                movies().with("with_original_language", "en"),
            ),
            Self::Bollywood => (
                "Bollywood Blockbusters".to_owned(),
                "Best of Hindi, Tamil, and Telugu cinema.",
                Kind::Movie,
                movies().with("with_original_language", "hi|ta|te"),
            ),
            Self::KDrama => (
                "K-Drama".to_owned(),
                "Top-rated Korean series, romances, and thrillers.",
                Kind::Tv,
                series().with("with_original_language", "ko"),
            ),
            Self::Cartoons => (
                "Cartoons & Kids".to_owned(),
                "The best animation from around the world.",
                Kind::Tv,
                series()
                    .with("with_genres", "16,10762")
                    .with("with_original_language", "en|hi|ja"),
            ),
            _ => return None,
        };
        Some(Category {
            title,
            subtitle,
            kind,
            query,
        })
    }
}

enum Load<T> {
    Idle,
    Loading(u64),
    Ready(T),
    Failed(String),
}

impl<T> Load<T> {
    fn accepts(&self, token: u64) -> bool {
        matches!(self, Self::Loading(active) if *active == token)
    }

    fn resolve(&mut self, result: Result<T, String>) {
        *self = match result {
            Ok(value) => Self::Ready(value),
            Err(error) => Self::Failed(error),
        };
    }
}

struct Rail {
    label: &'static str,
    /// Where "View all" leads.
    page: Option<Page>,
    query: Query,
    items: Load<(Vec<Title>, u32)>,
    offset: f32,
    /// Scrolling requested by the row's arrows this frame.
    movement: f32,
}

struct Listing {
    query: Query,
    page: u32,
    total_pages: u32,
    entries: Vec<Title>,
    load: Load<()>,
}

impl Listing {
    fn new(query: Query) -> Self {
        Self {
            query,
            page: 0,
            total_pages: 1,
            entries: Vec::new(),
            load: Load::Idle,
        }
    }
}

struct Detail {
    summary: Title,
    metadata: Load<Box<DetailInfo>>,
    season: Option<u32>,
    episodes: Load<Vec<Episode>>,
    recommendations: Load<Vec<Title>>,
    recommendation_offset: f32,
    /// Whether the overview is shown in full.
    expanded: bool,
}

impl Detail {
    fn title(&self) -> &Title {
        match &self.metadata {
            Load::Ready(details) => &details.title,
            _ => &self.summary,
        }
    }
}

enum Art {
    Loading,
    Ready(TextureHandle),
    Failed,
}

#[derive(Default)]
struct Artwork {
    textures: HashMap<String, (Art, Instant)>,
}

impl Artwork {
    fn failed(&self, url: &str) -> bool {
        matches!(self.textures.get(url), Some((Art::Failed, _)))
    }

    fn get(
        &mut self,
        network: &Network,
        visible: bool,
        url: Option<String>,
    ) -> Option<&TextureHandle> {
        let url = url.filter(|_| visible)?;
        if let Some((art, since)) = self.textures.get_mut(&url)
            && matches!(art, Art::Failed)
            && since.elapsed() >= Duration::from_secs(30)
        {
            network.send_image(url.clone());
            *art = Art::Loading;
        }
        if !self.textures.contains_key(&url) {
            if self.textures.len() >= 260
                && let Some(key) = self
                    .textures
                    .iter()
                    .filter(|(_, (art, _))| !matches!(art, Art::Loading))
                    .min_by_key(|(_, (_, last_used))| *last_used)
                    .map(|(key, _)| key.clone())
            {
                self.textures.remove(&key);
            }
            if self.textures.len() < 260 {
                network.send_image(url.clone());
                self.textures
                    .insert(url.clone(), (Art::Loading, Instant::now()));
            }
        }
        match self.textures.get_mut(&url) {
            Some((Art::Ready(texture), last_used)) => {
                *last_used = Instant::now();
                Some(texture)
            }
            _ => None,
        }
    }
}

struct Vortex {
    account: account::Account,
    session_open: bool,
    network: Network,
    art: Artwork,
    logo: TextureHandle,
    /// Transparent title logos for the hero, by title; `None` when a title has none.
    logos: HashMap<(Kind, u32), Option<String>>,
    logo_requests: HashSet<(Kind, u32)>,
    /// Pages to return to with Back.
    page_history: Vec<Page>,
    /// The Library page's tab: the watchlist or the watch history.
    library_history: bool,
    /// Scroll the player into view on the next frame.
    reveal_player: bool,
    /// Focus the search field once it is shown.
    focus_search: bool,
    /// Where the floating navigation bar was drawn, so the native player stays below it.
    nav_rect: Option<Rect>,
    home: Vec<Rail>,
    hero: usize,
    hero_changed_at: Instant,
    page: Page,
    query: String,
    search_at: Option<Instant>,
    search_history: Vec<String>,
    listing: Option<Listing>,
    discover_sort: &'static str,
    library: Vec<Title>,
    history: Vec<HistoryEntry>,
    history_offset: f32,
    providers: Load<Vec<Provider>>,
    provider_offset: f32,
    preferences: Preferences,
    detail: Option<Detail>,
    related_backstack: Vec<Title>,
    playback: Option<Playback>,
    trailer: Option<TrailerPlayback>,
    player_fullscreen: bool,
    coming_soon: Option<(String, Option<String>)>,
    web_player: Option<EmbeddedPlayer>,
    player_surface: Option<(Rect, Rect)>,
    extractor: Arc<Extractor>,
    resolved_sender: mpsc::Sender<(u64, Result<Media, String>)>,
    resolved: mpsc::Receiver<(u64, Result<Media, String>)>,
    next_token: u64,
}

struct Playback {
    title: Title,
    episode: (u32, u32),
    target: Target,
    source: Source,
    error: Option<String>,
    /// Where the player starts, in seconds.
    resume: f64,
    /// Servers whose stream failed during this playback, skipped by Auto.
    failed: Vec<Server>,
}

enum Source {
    /// Looking for a direct stream; the token matches the resolver's reply.
    Resolving(u64),
    /// Playing in the ad-free Vortex player.
    Direct { page: String, media: Media },
    /// Playing the server's own web player behind Vortex Shield.
    Embed(Server),
}

struct TrailerPlayback {
    selected: Trailer,
    error: Option<String>,
}

#[derive(Clone, Serialize, Deserialize)]
struct HistoryEntry {
    title: Title,
    season: u32,
    episode: u32,
    #[serde(default)]
    timestamp: u64,
    /// Seconds watched, reported by the ad-free player.
    #[serde(default)]
    position: f64,
    #[serde(default)]
    duration: f64,
}

impl HistoryEntry {
    /// Where to resume, unless the episode was (nearly) finished.
    fn resume_point(&self) -> f64 {
        let finished = self.duration > 0.0 && self.position > self.duration - 90.0;
        if self.position > 10.0 && !finished {
            self.position
        } else {
            0.0
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(default)]
struct Preferences {
    autoplay_featured: bool,
    poster_size: PosterSize,
    /// Play extracted streams in the ad-free Vortex player instead of the servers' web players.
    direct_playback: bool,
    autoplay_next: bool,
    /// 0 is Auto; otherwise a 1-based index into [`Server::ALL`].
    server: usize,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            autoplay_featured: true,
            poster_size: PosterSize::Standard,
            direct_playback: true,
            autoplay_next: true,
            server: 0,
        }
    }
}

impl Preferences {
    fn chosen_server(&self) -> Option<Server> {
        self.server
            .checked_sub(1)
            .and_then(|index| Server::ALL.get(index).copied())
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
enum PosterSize {
    Compact,
    Standard,
    Large,
}

impl PosterSize {
    fn width(self) -> f32 {
        match self {
            Self::Compact => 150.0,
            Self::Standard => 174.0,
            Self::Large => 210.0,
        }
    }
}

impl Vortex {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        setup(&cc.egui_ctx);
        let logo = eframe::icon_data::from_png_bytes(LOGO).expect("bundled Vortex logo");
        let logo = cc.egui_ctx.load_texture(
            "Vortex logo",
            ColorImage::from_rgba_unmultiplied(
                [logo.width as usize, logo.height as usize],
                &logo.rgba,
            ),
            TextureOptions::LINEAR,
        );
        let (resolved_sender, resolved) = mpsc::channel();
        Self {
            account: account::Account::default(),
            session_open: false,
            network: Network::new(&cc.egui_ctx),
            art: Artwork::default(),
            logo,
            logos: HashMap::new(),
            logo_requests: HashSet::new(),
            page_history: Vec::new(),
            library_history: false,
            reveal_player: false,
            focus_search: false,
            nav_rect: None,
            home: home_catalogs()
                .into_iter()
                .enumerate()
                .map(|(index, (label, query))| Rail {
                    label,
                    page: Some(match label {
                        "Trending anime" => Page::Anime,
                        "Popular movies" => Page::Browse(Kind::Movie, 0),
                        "Bollywood blockbusters" => Page::Bollywood,
                        "K-dramas" => Page::KDrama,
                        "Top rated TV shows" => Page::Browse(Kind::Tv, 0),
                        "Turkish series" | "Chinese series" | "Filipino favorites" => Page::Dramas,
                        _ => Page::Collection(index),
                    }),
                    query,
                    items: Load::Idle,
                    offset: 0.0,
                    movement: 0.0,
                })
                .collect(),
            hero: 0,
            hero_changed_at: Instant::now(),
            page: Page::Home,
            query: String::new(),
            search_at: None,
            search_history: cc
                .storage
                .and_then(|storage| eframe::get_value(storage, SEARCH_HISTORY))
                .unwrap_or_default(),
            listing: None,
            discover_sort: "popularity.desc",
            library: cc
                .storage
                .and_then(|storage| eframe::get_value(storage, LIBRARY))
                .unwrap_or_default(),
            history: cc
                .storage
                .and_then(|storage| eframe::get_value(storage, HISTORY))
                .unwrap_or_default(),
            history_offset: 0.0,
            providers: Load::Idle,
            provider_offset: 0.0,
            preferences: cc
                .storage
                .and_then(|storage| eframe::get_value(storage, PREFERENCES))
                .unwrap_or_default(),
            detail: None,
            related_backstack: Vec::new(),
            playback: None,
            trailer: None,
            player_fullscreen: false,
            coming_soon: None,
            web_player: None,
            player_surface: None,
            extractor: Arc::new(Extractor::default()),
            resolved_sender,
            resolved,
            next_token: 0,
        }
    }

    fn token(&mut self) -> u64 {
        self.next_token += 1;
        self.next_token
    }

    fn load_home(&mut self) {
        for index in 0..self.home.len() {
            if matches!(self.home[index].items, Load::Idle | Load::Failed(_)) {
                let token = self.token();
                let rail = &mut self.home[index];
                rail.items = Load::Loading(token);
                self.network
                    .send_background(Job::Catalog(token, rail.query.clone()));
            }
        }
    }

    fn load_providers(&mut self) {
        let token = self.token();
        self.providers = Load::Loading(token);
        self.network.send(Job::Providers(token));
    }

    fn navigate(&mut self, page: Page) {
        self.stop_playback();
        self.coming_soon = None;
        self.detail = None;
        self.related_backstack.clear();
        if self.page == page {
            return;
        }
        self.page_history.push(self.page);
        if self.page_history.len() > 30 {
            self.page_history.remove(0);
        }
        self.open_page(page);
    }

    /// Returns to the previous page, like the website's Back button.
    fn go_back(&mut self) {
        let previous = self.page_history.pop().unwrap_or(Page::Home);
        self.stop_playback();
        self.detail = None;
        self.related_backstack.clear();
        if previous != self.page {
            self.open_page(previous);
        }
    }

    fn open_page(&mut self, page: Page) {
        self.page = page;
        self.hero_changed_at = Instant::now();
        self.search_at = None;
        self.listing = None;
        self.discover_sort = SORTS[0].0;
        if page != Page::Search {
            self.query.clear();
        }
        match page {
            Page::Provider(id, kind) => self.start_listing(
                safe(format!("discover/{}", kind.path()))
                    .with("with_watch_providers", id)
                    .with("watch_region", "US"),
            ),
            Page::Collection(index) => self.start_listing(self.home[index].query.clone()),
            Page::Search => self.load_search(),
            Page::Providers if matches!(self.providers, Load::Failed(_)) => self.load_providers(),
            _ => self.load_category(),
        }
    }

    fn start_listing(&mut self, query: Query) {
        self.listing = Some(Listing::new(query));
        self.next_page();
    }

    fn next_page(&mut self) {
        let token = self.token();
        if let Some(list) = &mut self.listing
            && list.page < list.total_pages
            && !matches!(list.load, Load::Loading(_))
        {
            list.load = Load::Loading(token);
            self.network.send(Job::Catalog(
                token,
                list.query.clone().with("page", list.page + 1),
            ));
        }
    }

    /// Loads the current catalog page with the chosen sort, as the website's browse pages do.
    fn load_category(&mut self) {
        let Some(category) = self.page.category() else {
            return;
        };
        let mut query = category.query;
        let movie = category.kind == Kind::Movie;
        match self.discover_sort {
            "newest" => {
                let date = if movie {
                    "primary_release_date"
                } else {
                    "first_air_date"
                };
                let today = time::OffsetDateTime::now_utc().date();
                query = query.with("sort_by", format!("{date}.desc")).with(
                    &format!("{date}.lte"),
                    format!(
                        "{:04}-{:02}-{:02}",
                        today.year(),
                        u8::from(today.month()),
                        today.day()
                    ),
                );
            }
            sort => {
                query = query.with("sort_by", sort);
                if sort == "vote_average.desc" {
                    query = query.with("vote_count.gte", if movie { 300 } else { 100 });
                }
            }
        }
        self.start_listing(query);
    }

    fn load_search(&mut self) {
        let query = self.query.trim();
        if query.is_empty() {
            self.listing = None;
        } else {
            self.start_listing(
                Query::new("search/multi")
                    .with("query", query)
                    .with("include_adult", false),
            );
        }
    }

    fn begin_search(&mut self) {
        if self.page != Page::Search {
            self.navigate(Page::Search);
        } else if self.detail.is_some() {
            self.stop_playback();
            self.detail = None;
            self.related_backstack.clear();
        }
    }

    fn remember_search(&mut self) {
        let query = self.query.trim();
        if query.is_empty() {
            return;
        }
        let key = query.to_lowercase();
        self.search_history
            .retain(|entry| entry.to_lowercase() != key);
        self.search_history.insert(0, query.to_owned());
        self.search_history.truncate(15);
    }

    fn search_input(
        &mut self,
        ui: &mut Ui,
        field: Id,
        width: f32,
        height: f32,
        hint: &str,
    ) -> Response {
        let focused = ui.memory(|memory| memory.has_focus(field));
        let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
        let painter = ui.painter();
        painter.rect(
            rect,
            12,
            BACKGROUND,
            Stroke::new(
                1.0_f32,
                if focused {
                    Color32::from_white_alpha(150)
                } else {
                    Color32::from_white_alpha(28)
                },
            ),
            StrokeKind::Inside,
        );
        search_icon(painter, pos2(rect.left() + 22.0, rect.center().y), MUTED);
        let mut field_ui = ui.new_child(
            UiBuilder::new()
                .id_salt(field)
                .max_rect(rect)
                .layout(Layout::left_to_right(Align::Center)),
        );
        let response = TextEdit::singleline(&mut self.query)
            .id(field)
            .font(FontId::proportional(15.0))
            .frame(false)
            .desired_width((width - 50.0).max(25.0))
            .margin(Margin {
                left: 40,
                right: 10,
                top: 8,
                bottom: 8,
            })
            .hint_text(RichText::new(hint).color(MUTED))
            .show(&mut field_ui)
            .response;
        if response.changed() {
            self.stop_playback();
            self.detail = None;
            self.related_backstack.clear();
            self.page = Page::Search;
            self.listing = None;
            if self.query.trim().is_empty() {
                self.search_at = None;
            } else {
                self.search_at = Some(Instant::now() + Duration::from_millis(250));
                ui.ctx().request_repaint_after(Duration::from_millis(250));
            }
        } else if field == Id::new(SEARCH) && response.clicked() {
            self.begin_search();
        }
        if response.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter)) {
            self.begin_search();
            self.remember_search();
            if self.search_at.take().is_some() || self.listing.is_none() {
                self.load_search();
            }
        }
        response
    }

    fn open_title(&mut self, title: Title) {
        self.related_backstack.clear();
        self.show_title(title);
    }

    fn show_title(&mut self, title: Title) {
        self.stop_playback();
        self.coming_soon = None;
        let token = self.token();
        self.network
            .send(Job::Details(token, title.kind(), title.id));
        self.detail = Some(Detail {
            summary: title,
            metadata: Load::Loading(token),
            season: None,
            episodes: Load::Idle,
            recommendations: Load::Idle,
            recommendation_offset: 0.0,
            expanded: false,
        });
        self.load_recommendations();
    }

    fn load_recommendations(&mut self) {
        let token = self.token();
        if let Some(detail) = &mut self.detail {
            detail.recommendations = Load::Loading(token);
            self.network.send(Job::Related(
                token,
                detail.summary.kind(),
                detail.summary.id,
            ));
        }
    }

    fn back_from_title(&mut self) {
        self.stop_playback();
        if let Some(previous) = self.related_backstack.pop() {
            self.show_title(previous);
        } else {
            self.detail = None;
        }
    }

    fn select_season(&mut self, season: u32) {
        let token = self.token();
        if let Some(detail) = &mut self.detail {
            detail.season = Some(season);
            detail.episodes = Load::Loading(token);
            self.network
                .send(Job::Episodes(token, detail.summary.id, season));
        }
    }

    fn receive(&mut self, ctx: &Context) {
        while let Ok(reply) = self.network.replies.try_recv() {
            match reply {
                Reply::Providers(token, result) => {
                    if self.providers.accepts(token) {
                        self.providers.resolve(result);
                    }
                }
                Reply::Related(token, result) => {
                    if let Some(detail) = &mut self.detail
                        && detail.recommendations.accepts(token)
                    {
                        detail.recommendations.resolve(result);
                    }
                }
                Reply::Catalog(token, result) => {
                    if let Some(rail) = self.home.iter_mut().find(|rail| rail.items.accepts(token))
                    {
                        rail.items.resolve(result);
                    } else if let Some(list) = &mut self.listing
                        && list.load.accepts(token)
                    {
                        match result {
                            Ok((titles, total)) => {
                                list.page += 1;
                                list.total_pages = total;
                                for title in titles {
                                    if !list.entries.iter().any(|item| item.key() == title.key()) {
                                        list.entries.push(title);
                                    }
                                }
                                list.load = Load::Ready(());
                            }
                            Err(error) => list.load = Load::Failed(error),
                        }
                    }
                }
                Reply::Details(token, result) => {
                    if let Some(detail) = &mut self.detail
                        && detail.metadata.accepts(token)
                    {
                        // A details response can omit the type used in a mixed catalog.
                        detail.metadata.resolve(result.map(|mut details| {
                            details.title.media_type = Some(detail.summary.kind());
                            details
                        }));
                        let premiere = if detail.summary.upcoming() {
                            None
                        } else {
                            premiere_notice(detail.title())
                        };
                        let seasons = &detail.title().seasons;
                        let resumed = self.playback.as_ref().map(|playback| playback.episode.0);
                        let season = seasons
                            .iter()
                            .find(|s| Some(s.season_number) == resumed && s.episode_count > 0)
                            .or_else(|| {
                                seasons
                                    .iter()
                                    .find(|s| s.season_number > 0 && s.episode_count > 0)
                            })
                            .or_else(|| seasons.iter().find(|s| s.episode_count > 0))
                            .map(|s| s.season_number);
                        if self.preferences.direct_playback
                            && premiere.is_none()
                            && !detail.title().upcoming()
                            && self.playback.is_none()
                        {
                            // Find the stream now so pressing Play starts at once.
                            let key = detail.summary.key();
                            let (season, episode) = self
                                .history
                                .iter()
                                .find(|entry| entry.title.key() == key)
                                .map(|entry| (entry.season, entry.episode))
                                .or(season.map(|season| (season, 1)))
                                .unwrap_or((1, 1));
                            self.extractor.prewarm(playback_target(
                                detail.title(),
                                season,
                                episode,
                            ));
                        }
                        if let Some(season) = season {
                            self.select_season(season);
                        }
                        if premiere.is_some() {
                            self.stop_playback();
                        }
                    }
                }
                Reply::Logo(kind, id, logo) => {
                    self.logos.insert((kind, id), logo);
                }
                Reply::Episodes(token, result) => {
                    if let Some(detail) = &mut self.detail
                        && detail.episodes.accepts(token)
                    {
                        detail.episodes.resolve(result);
                    }
                }
            }
        }
        while let Ok((token, result)) = self.resolved.try_recv() {
            let current = self.playback.as_ref().is_some_and(
                |playback| matches!(playback.source, Source::Resolving(t) if t == token),
            );
            if !current {
                continue;
            }
            match result {
                Ok(media) => self.open_direct(media, ctx),
                Err(error) => {
                    if let Some(playback) = &mut self.playback {
                        playback.error = Some(error);
                    }
                }
            }
            ctx.request_repaint();
        }
        let upload_limit = if self.web_player.is_some() { 1 } else { 3 };
        for _ in 0..upload_limit {
            let Ok((url, image)) = self.network.images.try_recv() else {
                return;
            };
            self.art.textures.insert(
                url.clone(),
                (
                    image.map_or(Art::Failed, |image| {
                        Art::Ready(ctx.load_texture(url, image, TextureOptions::LINEAR))
                    }),
                    Instant::now(),
                ),
            );
        }
        ctx.request_repaint_after(Duration::from_millis(12));
    }

    /// The title's transparent logo, fetched once. `None` while loading or when it has none.
    fn title_logo(&mut self, title: &Title) -> Option<Option<String>> {
        let key = title.key();
        if let Some(logo) = self.logos.get(&key) {
            return Some(logo.clone());
        }
        if self.logo_requests.insert(key) {
            self.network.send(Job::Logo(key.0, key.1));
        }
        None
    }

    fn is_saved(&self, title: &Title) -> bool {
        self.library.iter().any(|entry| entry.key() == title.key())
    }

    fn toggle_save(&mut self, title: Title) {
        if let Some(index) = self
            .library
            .iter()
            .position(|entry| entry.key() == title.key())
        {
            self.library.remove(index);
        } else {
            self.library.insert(0, title);
        }
    }

    /// The website's floating glass navigation bar, centred above the page.
    fn nav_bar(&mut self, ctx: &Context) {
        let screen = ctx.content_rect();
        let compact = screen.width() < 1180.0;
        let narrow = screen.width() < 760.0;
        let shortcut = ctx.input_mut(|input| input.consume_key(Modifiers::COMMAND, Key::K))
            || (!ctx.wants_keyboard_input()
                && !Popup::is_any_open(ctx)
                && ctx.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Slash)));
        if shortcut {
            self.begin_search();
            self.focus_search = true;
        }
        let mut next = None;
        let page = self.page;
        let response = Area::new(Id::new("navigation"))
            .order(Order::Foreground)
            .anchor(Align2::CENTER_TOP, vec2(0.0, 14.0))
            .show(ctx, |ui| {
                Frame::new()
                    .fill(GLASS)
                    .stroke(Stroke::new(1.0_f32, Color32::from_white_alpha(26)))
                    .corner_radius(18)
                    .inner_margin(Margin {
                        left: 18,
                        right: 10,
                        top: 9,
                        bottom: 9,
                    })
                    .shadow(egui::epaint::Shadow {
                        offset: [0, 10],
                        blur: 30,
                        spread: 0,
                        color: Color32::from_black_alpha(90),
                    })
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            if wordmark(ui, &self.logo, 23.0)
                                .on_hover_text("Home")
                                .clicked()
                            {
                                next = Some(Page::Home);
                            }
                            ui.add_space(if compact { 10.0 } else { 20.0 });
                            if compact {
                                ui.menu_button(
                                    RichText::new("☰  Browse").font(medium(14.0)).color(TEXT),
                                    |ui| {
                                        ui.set_min_width(210.0);
                                        for (target, name) in DRAWER {
                                            let active = page_matches(page, target);
                                            if ui
                                                .add(
                                                    Button::selectable(
                                                        active,
                                                        RichText::new(name).font(medium(15.0)),
                                                    )
                                                    .min_size(vec2(200.0, 34.0)),
                                                )
                                                .clicked()
                                            {
                                                next = Some(target);
                                                ui.close();
                                            }
                                        }
                                    },
                                );
                            } else {
                                for (target, name) in NAV_LINKS {
                                    if nav_link(ui, name, page_matches(page, target)) {
                                        next = Some(target);
                                    }
                                }
                            }
                            ui.add_space(if compact { 8.0 } else { 20.0 });
                            ui.spacing_mut().item_spacing.x = 8.0;
                            let label = |text| (!narrow).then_some(text);
                            if nav_action(ui, Icon::Search, label("Search"), page == Page::Search)
                                .on_hover_text("Search (Ctrl+K or /)")
                                .clicked()
                            {
                                next = Some(Page::Search);
                            }
                            if nav_action(
                                ui,
                                Icon::Bookmark,
                                label("Library"),
                                page == Page::Library,
                            )
                            .clicked()
                            {
                                next = Some(Page::Library);
                            }
                            if nav_action(ui, Icon::Gear, label("Settings"), true)
                                .on_hover_text("Playback and account settings")
                                .clicked()
                            {
                                next = Some(Page::Settings);
                            }
                        });
                    });
            })
            .response;
        self.nav_rect = Some(response.rect);
        if let Some(page) = next {
            if page == Page::Search {
                self.begin_search();
                self.focus_search = true;
            } else if page == self.page && self.detail.is_none() {
                // Already here.
            } else {
                self.navigate(page);
            }
        }
    }
}

const NAV_LINKS: [(Page, &str); 6] = [
    (Page::Home, "Home"),
    (Page::Browse(Kind::Movie, 0), "Movies"),
    (Page::Browse(Kind::Tv, 0), "TV Shows"),
    (Page::Anime, "Anime"),
    (Page::Dramas, "Dramas"),
    (Page::Genres, "Genres"),
];

/// The website's navigation drawer, used when the window is narrow.
const DRAWER: [(Page, &str); 14] = [
    (Page::Home, "Home"),
    (Page::Browse(Kind::Movie, 0), "Movies"),
    (Page::Browse(Kind::Tv, 0), "TV Shows"),
    (Page::Anime, "Anime"),
    (Page::Hollywood, "Hollywood"),
    (Page::Bollywood, "Bollywood"),
    (Page::Dramas, "Dramas"),
    (Page::KDrama, "K-Drama"),
    (Page::Cartoons, "Cartoons & Kids"),
    (Page::Genres, "Genres"),
    (Page::Providers, "Providers"),
    (Page::Search, "Search"),
    (Page::Library, "Library"),
    (Page::Settings, "Settings"),
];

fn page_matches(page: Page, link: Page) -> bool {
    page == link
        || link == Page::Genres && matches!(page, Page::Browse(_, 1..))
        || link == Page::Dramas && page == Page::KDrama
        || link == Page::Providers && matches!(page, Page::Provider(..))
}

/// "V", the round Vortex mark, then "rtex", as the website draws its name.
fn wordmark(ui: &mut Ui, logo: &TextureHandle, size: f32) -> Response {
    let font = strong(size);
    let painter = ui.painter();
    let first = painter.layout_no_wrap("V".to_owned(), font.clone(), TEXT);
    let rest = painter.layout_no_wrap("rtex".to_owned(), font, TEXT);
    let icon = size * 1.06;
    let width = first.size().x + icon + rest.size().x + 1.0;
    let height = first.size().y.max(icon);
    let (rect, response) = ui.allocate_exact_size(vec2(width, height), Sense::click());
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, "Vortex"));
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        let middle = rect.center().y;
        let first_width = first.size().x;
        painter.galley(
            pos2(rect.left(), middle - first.size().y / 2.0),
            first,
            TEXT,
        );
        let mark = Rect::from_center_size(
            pos2(
                rect.left() + first_width + icon / 2.0 + 0.3,
                middle + size * 0.04,
            ),
            vec2(icon, icon),
        );
        painter.add(
            egui::epaint::RectShape::filled(mark, (icon / 2.0) as u8, Color32::WHITE).with_texture(
                logo.id(),
                Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
            ),
        );
        painter.galley(
            pos2(mark.right() + 0.3, middle - rest.size().y / 2.0),
            rest,
            TEXT,
        );
    }
    response.on_hover_cursor(CursorIcon::PointingHand)
}

fn nav_link(ui: &mut Ui, name: &str, active: bool) -> bool {
    let text = RichText::new(name).font(medium(14.0)).color(if active {
        INK
    } else {
        Color32::from_rgb(181, 181, 190)
    });
    let mut link = Button::new(text)
        .min_size(vec2(0.0, 32.0))
        .corner_radius(16)
        .stroke(Stroke::NONE);
    link = if active {
        link.fill(TEXT)
    } else {
        link.frame_when_inactive(false)
    };
    ui.add(link)
        .on_hover_cursor(CursorIcon::PointingHand)
        .clicked()
}

/// A compact icon button with an optional label, like the website's Search, Library and App.
fn nav_action(ui: &mut Ui, icon: Icon, text: Option<&str>, primary: bool) -> Response {
    let font = semibold(13.5);
    let color = if primary { INK } else { TEXT };
    let galley = text.map(|text| ui.painter().layout_no_wrap(text.to_owned(), font, color));
    let width = galley
        .as_ref()
        .map_or(34.0, |galley| galley.size().x + 44.0);
    let (rect, response) = ui.allocate_exact_size(vec2(width, 32.0), Sense::click());
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, text.unwrap_or("")));
    if ui.is_rect_visible(rect) {
        let hovered = response.hovered() || response.has_focus();
        let painter = ui.painter();
        let fill = match (primary, hovered) {
            (true, false) => TEXT,
            (true, true) => Color32::from_rgb(226, 226, 230),
            (false, false) => Color32::from_white_alpha(16),
            (false, true) => Color32::from_white_alpha(30),
        };
        painter.rect_filled(rect, 10, fill);
        let icon_center = if galley.is_some() {
            pos2(rect.left() + 18.0, rect.center().y)
        } else {
            rect.center()
        };
        draw_icon(painter, icon, icon_center, 14.0, color);
        if let Some(galley) = galley {
            let size = galley.size();
            painter.galley(
                pos2(rect.left() + 31.0, rect.center().y - size.y / 2.0),
                galley,
                color,
            );
        }
    }
    response.on_hover_cursor(CursorIcon::PointingHand)
}

#[derive(Clone, Copy)]
enum Icon {
    Search,
    Bookmark,
    BookmarkFilled,
    Gear,
    Info,
    Play,
    Back,
    Close,
}

fn search_icon(painter: &Painter, center: Pos2, color: Color32) {
    draw_icon(painter, Icon::Search, center, 15.0, color);
}

/// Line icons in the style of the website's Lucide set.
fn draw_icon(painter: &Painter, icon: Icon, center: Pos2, size: f32, color: Color32) {
    let stroke = Stroke::new(1.6_f32, color);
    let half = size / 2.0;
    match icon {
        Icon::Search => {
            let lens = center - vec2(size * 0.08, size * 0.08);
            painter.circle_stroke(lens, size * 0.33, stroke);
            painter.line_segment(
                [
                    lens + vec2(size * 0.24, size * 0.24),
                    center + vec2(half * 0.9, half * 0.9),
                ],
                stroke,
            );
        }
        Icon::Bookmark | Icon::BookmarkFilled => {
            let points = vec![
                center + vec2(-half * 0.62, -half * 0.9),
                center + vec2(half * 0.62, -half * 0.9),
                center + vec2(half * 0.62, half * 0.9),
                center + vec2(0.0, half * 0.42),
                center + vec2(-half * 0.62, half * 0.9),
            ];
            if matches!(icon, Icon::BookmarkFilled) {
                painter.add(Shape::convex_polygon(
                    points[..4].to_vec(),
                    color,
                    Stroke::NONE,
                ));
                painter.add(Shape::convex_polygon(
                    vec![points[0], points[3], points[4]],
                    color,
                    Stroke::NONE,
                ));
            }
            painter.add(Shape::closed_line(points, stroke));
        }
        Icon::Gear => {
            painter.circle_stroke(center, half * 0.36, stroke);
            painter.circle_stroke(center, half * 0.72, stroke);
            for step in 0..8 {
                let angle = step as f32 * std::f32::consts::FRAC_PI_4;
                let direction = vec2(angle.cos(), angle.sin());
                painter.line_segment(
                    [center + direction * half * 0.72, center + direction * half],
                    Stroke::new(2.2_f32, color),
                );
            }
        }
        Icon::Info => {
            painter.circle_stroke(center, half * 0.92, stroke);
            painter.line_segment(
                [
                    center + vec2(0.0, -half * 0.05),
                    center + vec2(0.0, half * 0.45),
                ],
                stroke,
            );
            painter.circle_filled(center + vec2(0.0, -half * 0.42), 1.1, color);
        }
        Icon::Play => play_icon(painter, center, size * 0.8, color),
        Icon::Back => {
            painter.line_segment(
                [
                    center + vec2(-half * 0.8, 0.0),
                    center + vec2(half * 0.8, 0.0),
                ],
                stroke,
            );
            painter.line_segment(
                [
                    center + vec2(-half * 0.8, 0.0),
                    center + vec2(-half * 0.15, -half * 0.65),
                ],
                stroke,
            );
            painter.line_segment(
                [
                    center + vec2(-half * 0.8, 0.0),
                    center + vec2(-half * 0.15, half * 0.65),
                ],
                stroke,
            );
        }
        Icon::Close => {
            let a = half * 0.62;
            painter.line_segment([center + vec2(-a, -a), center + vec2(a, a)], stroke);
            painter.line_segment([center + vec2(a, -a), center + vec2(-a, a)], stroke);
        }
    }
}

/// A large button with an icon, drawn at `rect` (the website's hero and detail actions).
fn action_button(
    ui: &mut Ui,
    rect: Rect,
    id: impl std::hash::Hash,
    icon: Icon,
    text: &str,
    primary: bool,
    enabled: bool,
) -> bool {
    let response = ui.interact(rect, ui.make_persistent_id(id), Sense::click());
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, enabled, text));
    let hovered = enabled && (response.hovered() || response.has_focus());
    let painter = ui.painter();
    let fill = match (primary, hovered) {
        (true, false) => TEXT,
        (true, true) => Color32::from_rgb(228, 228, 232),
        (false, false) => Color32::from_white_alpha(24),
        (false, true) => Color32::from_white_alpha(40),
    };
    painter.rect_filled(rect, 12, fill);
    let color = if primary { INK } else { TEXT };
    let color = if enabled {
        color
    } else {
        color.gamma_multiply(0.5)
    };
    let font = semibold((rect.height() * 0.33).clamp(14.0, 17.0));
    let galley = painter.layout_no_wrap(text.to_owned(), font, color);
    let icon_size = rect.height() * 0.34;
    let total = icon_size + 9.0 + galley.size().x;
    let left = rect.center().x - total / 2.0;
    draw_icon(
        painter,
        icon,
        pos2(left + icon_size / 2.0, rect.center().y),
        icon_size,
        color,
    );
    painter.galley(
        pos2(
            left + icon_size + 9.0,
            rect.center().y - galley.size().y / 2.0,
        ),
        galley,
        color,
    );
    enabled && response.on_hover_cursor(CursorIcon::PointingHand).clicked()
}

fn action_width(ui: &Ui, text: &str, height: f32) -> f32 {
    let font = semibold((height * 0.33).clamp(14.0, 17.0));
    let galley = ui.painter().layout_no_wrap(text.to_owned(), font, TEXT);
    galley.size().x + height * 0.34 + 9.0 + height * 1.05
}

/// The website's "Back" pill.
fn back_pill(ui: &mut Ui, text: &str) -> bool {
    let font = semibold(13.0);
    let galley = ui.painter().layout_no_wrap(text.to_owned(), font, TEXT);
    let (rect, response) =
        ui.allocate_exact_size(vec2(galley.size().x + 52.0, 32.0), Sense::click());
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, text));
    let hovered = response.hovered() || response.has_focus();
    let painter = ui.painter();
    painter.rect_filled(
        rect,
        10,
        Color32::from_white_alpha(if hovered { 34 } else { 20 }),
    );
    draw_icon(
        painter,
        Icon::Back,
        pos2(rect.left() + 20.0, rect.center().y),
        13.0,
        TEXT,
    );
    painter.galley(
        pos2(rect.left() + 36.0, rect.center().y - galley.size().y / 2.0),
        galley,
        TEXT,
    );
    response.on_hover_cursor(CursorIcon::PointingHand).clicked()
}

/// A row heading with "View all" and the website's round scroll arrows.
fn row_header(
    ui: &mut Ui,
    heading: &str,
    view_all: bool,
    arrows: bool,
    offset: f32,
) -> (bool, f32) {
    let mut all = false;
    let mut movement = 0.0;
    ui.horizontal(|ui| {
        ui.set_width(ui.available_width());
        section_heading(ui, heading, 22.0);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            if arrows {
                if round_arrow(ui, 32.0, false, true, "Scroll right") {
                    movement = 1.0;
                }
                if round_arrow(ui, 32.0, true, offset > 1.0, "Scroll left") {
                    movement = -1.0;
                }
            }
            if view_all {
                ui.add_space(4.0);
                all = view_all_pill(ui);
            }
        });
    });
    (all, movement)
}

fn view_all_pill(ui: &mut Ui) -> bool {
    let galley = ui
        .painter()
        .layout_no_wrap("View all".to_owned(), semibold(13.0), TEXT);
    let (rect, response) =
        ui.allocate_exact_size(vec2(galley.size().x + 38.0, 30.0), Sense::click());
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, "View all"));
    let hovered = response.hovered() || response.has_focus();
    let painter = ui.painter();
    painter.rect_filled(
        rect,
        15,
        Color32::from_white_alpha(if hovered { 34 } else { 20 }),
    );
    painter.galley(
        pos2(rect.left() + 13.0, rect.center().y - galley.size().y / 2.0),
        galley,
        TEXT,
    );
    chevron(
        painter,
        pos2(rect.right() - 15.0, rect.center().y),
        3.4,
        false,
        TEXT,
    );
    response.on_hover_cursor(CursorIcon::PointingHand).clicked()
}

fn horizontal_rail(ui: &Ui, offset: f32, movement: f32, stride: f32) -> ScrollArea {
    let mut area = ScrollArea::horizontal()
        .auto_shrink([false, true])
        .scroll_bar_visibility(scroll_area::ScrollBarVisibility::AlwaysHidden);
    if movement != 0.0 {
        let step = (ui.available_width() / stride).floor().max(1.0) * stride;
        area = area.horizontal_scroll_offset((offset + step * movement).max(0.0));
    }
    area
}

/// A streaming service tile: its logo on a rounded square, with its name below.
fn provider_tile(ui: &mut Ui, art: &mut Artwork, network: &Network, provider: &Provider) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(96.0, 112.0), Sense::click());
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, &provider.provider_name));
    if ui.is_rect_visible(rect) {
        let hovered = response.hovered() || response.has_focus();
        let tile =
            Rect::from_center_size(pos2(rect.center().x, rect.top() + 40.0), vec2(80.0, 80.0));
        let painter = ui.painter();
        painter.rect_filled(tile, 16, if hovered { HOVER } else { PANEL });
        let logo = tile.shrink(8.0);
        if let Some(texture) = art.get(network, true, provider.logo()) {
            cover(painter, logo, texture, 12);
        } else {
            let name = fitted_text(ui, &provider.provider_name, strong(12.0), TEXT, 60.0, 2);
            painter.galley(logo.center() - name.size() / 2.0, name, TEXT);
        }
        let name = fitted_text(
            ui,
            &provider.provider_name,
            medium(13.0),
            if hovered { TEXT } else { SOFT_TEXT },
            rect.width(),
            1,
        );
        painter.galley(
            pos2(rect.center().x - name.size().x / 2.0, tile.bottom() + 10.0),
            name,
            SOFT_TEXT,
        );
    }
    response
        .on_hover_text(&provider.provider_name)
        .on_hover_cursor(CursorIcon::PointingHand)
        .clicked()
}

/// The website's sort and filter pills.
fn filter_chip(ui: &mut Ui, name: &str, active: bool) -> bool {
    pill(ui, name, active, 36.0, 14.0).clicked()
}

/// A page heading card: a large title and subtitle, with controls on the right.
fn page_header(ui: &mut Ui, title: &str, subtitle: &str, controls: impl FnOnce(&mut Ui)) {
    let width = ui.available_width();
    let compact = width < 760.0;
    surface(20, if compact { 20 } else { 28 }).show(ui, |ui| {
        ui.set_width(ui.available_width());
        let text = |ui: &mut Ui| {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 4.0;
                ui.label(
                    RichText::new(title)
                        .font(strong(if compact { 28.0 } else { 38.0 }))
                        .color(TEXT)
                        .extra_letter_spacing(-0.6),
                );
                if !subtitle.is_empty() {
                    ui.label(RichText::new(subtitle).size(15.0).color(MUTED));
                }
            });
        };
        if compact {
            text(ui);
            ui.add_space(10.0);
            ui.horizontal_wrapped(controls);
        } else {
            ui.horizontal(|ui| {
                text(ui);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    controls(ui);
                });
            });
        }
    });
}

/// The website's footer: brand, catalogs and legal links.
fn footer(ui: &mut Ui, logo: &TextureHandle) -> Option<Page> {
    let mut next = None;
    let width = ui.available_width();
    let inset = gutter(width);
    let compact = width < 900.0;
    let site = site_url();
    Frame::new()
        .fill(FOOTER)
        .inner_margin(Margin {
            left: inset,
            right: inset,
            top: 52,
            bottom: 30,
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let full = ui.available_width();
            let brand = |ui: &mut Ui, next: &mut Option<Page>| {
                ui.vertical(|ui| {
                    ui.set_width(if compact { full } else { full * 0.36 });
                    wordmark(ui, logo, 22.0);
                    ui.add_space(14.0);
                    ui.add(
                        Label::new(
                            RichText::new(
                                "Streaming hub for movies, series, and anime on macOS, Windows, and Linux.",
                            )
                            .size(15.0)
                            .color(MUTED),
                        )
                        .wrap(),
                    );
                    ui.add_space(18.0);
                    ui.horizontal(|ui| {
                        if pill(ui, "Vortex for Android", false, 32.0, 13.0).clicked() {
                            ui.ctx().open_url(OpenUrl::new_tab(format!("{site}/android")));
                        }
                        if pill(ui, "My library", false, 32.0, 13.0).clicked() {
                            *next = Some(Page::Library);
                        }
                    });
                });
            };
            let catalogs = |ui: &mut Ui, next: &mut Option<Page>| {
                ui.vertical(|ui| {
                    ui.label(RichText::new("Catalogs").font(medium(13.0)).color(MUTED));
                    ui.add_space(10.0);
                    let links = [
                        [(Page::Browse(Kind::Movie, 0), "Movies"), (Page::Browse(Kind::Tv, 0), "TV Shows")],
                        [(Page::Anime, "Anime"), (Page::Dramas, "Dramas")],
                        [(Page::Hollywood, "Hollywood"), (Page::Bollywood, "Bollywood")],
                        [(Page::Genres, "Genres"), (Page::Providers, "Providers")],
                    ];
                    for row in links {
                        ui.horizontal(|ui| {
                            for (page, name) in row {
                                let (rect, _) = ui.allocate_exact_size(vec2(190.0, 26.0), Sense::hover());
                                let mut cell = ui.new_child(UiBuilder::new().max_rect(rect));
                                if footer_link(&mut cell, name) {
                                    *next = Some(page);
                                }
                            }
                        });
                        ui.add_space(4.0);
                    }
                });
            };
            let legal = |ui: &mut Ui| {
                ui.vertical(|ui| {
                    ui.label(RichText::new("Legal").font(medium(13.0)).color(MUTED));
                    ui.add_space(10.0);
                    for (path, name) in [
                        ("dmca", "DMCA policy"),
                        ("terms", "Terms of service"),
                        ("privacy", "Privacy policy"),
                    ] {
                        if footer_link(ui, name) {
                            ui.ctx().open_url(OpenUrl::new_tab(format!("{site}/{path}")));
                        }
                        ui.add_space(4.0);
                    }
                });
            };
            if compact {
                brand(ui, &mut next);
                ui.add_space(26.0);
                ui.horizontal_top(|ui| {
                    catalogs(ui, &mut next);
                    ui.add_space(20.0);
                    legal(ui);
                });
            } else {
                ui.horizontal_top(|ui| {
                    brand(ui, &mut next);
                    ui.add_space(full * 0.39 - full * 0.36);
                    ui.allocate_ui(vec2(full * 0.29, 0.0), |ui| catalogs(ui, &mut next));
                    legal(ui);
                });
            }
            ui.add_space(34.0);
            ui.horizontal(|ui| {
                let year = time::OffsetDateTime::now_utc().year();
                ui.label(
                    RichText::new(format!("© {year} Vortex Streaming. All rights reserved."))
                        .size(13.0)
                        .color(MUTED),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(
                        RichText::new("Desktop app for macOS, Windows, and Linux")
                            .size(13.0)
                            .color(MUTED),
                    );
                });
            });
        });
    next
}

fn footer_link(ui: &mut Ui, name: &str) -> bool {
    let response =
        ui.add(Label::new(RichText::new(name).size(15.5).color(SOFT_TEXT)).sense(Sense::click()));
    if response.hovered() {
        ui.painter().text(
            response.rect.left_top(),
            Align2::LEFT_TOP,
            name,
            FontId::proportional(15.5),
            TEXT,
        );
    }
    response.on_hover_cursor(CursorIcon::PointingHand).clicked()
}

/// The Vortex website, for links the app opens in the browser. `VORTEX_SITE_URL` overrides it.
fn site_url() -> String {
    std::env::var("VORTEX_SITE_URL")
        .ok()
        .or_else(|| option_env!("VORTEX_SITE_URL").map(str::to_owned))
        .filter(|url| url.starts_with("https://"))
        .map(|url| url.trim_end_matches('/').to_owned())
        .unwrap_or_else(|| "https://watchvortex.me".to_owned())
}

fn genre_list(kind: Kind) -> &'static [(u32, &'static str)] {
    match kind {
        Kind::Movie => &[
            (28, "Action"),
            (12, "Adventure"),
            (16, "Animation"),
            (35, "Comedy"),
            (80, "Crime"),
            (99, "Documentary"),
            (18, "Drama"),
            (10751, "Family"),
            (14, "Fantasy"),
            (36, "History"),
            (27, "Horror"),
            (10402, "Music"),
            (9648, "Mystery"),
            (10749, "Romance"),
            (878, "Science Fiction"),
            (10770, "TV Movie"),
            (53, "Thriller"),
            (10752, "War"),
            (37, "Western"),
        ],
        Kind::Tv => &[
            (10759, "Action & Adventure"),
            (16, "Animation"),
            (35, "Comedy"),
            (80, "Crime"),
            (99, "Documentary"),
            (18, "Drama"),
            (10751, "Family"),
            (10762, "Kids"),
            (9648, "Mystery"),
            (10763, "News"),
            (10764, "Reality"),
            (10765, "Sci-Fi & Fantasy"),
            (10766, "Soap"),
            (10767, "Talk"),
            (10768, "War & Politics"),
            (37, "Western"),
        ],
        Kind::Other => &[],
    }
}

impl eframe::App for Vortex {
    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        eframe::set_value(storage, LIBRARY, &self.library);
        eframe::set_value(storage, HISTORY, &self.history);
        eframe::set_value(storage, SEARCH_HISTORY, &self.search_history);
        eframe::set_value(storage, PREFERENCES, &self.preferences);
    }

    fn update(&mut self, ctx: &Context, frame: &mut eframe::Frame) {
        // Browsing needs no account, as on the website; signing in only syncs the library.
        self.account.signed_in(ctx);
        if !self.session_open {
            self.session_open = true;
            self.load_home();
            self.load_providers();
        }
        self.receive(ctx);
        if let Some(deadline) = self.search_at {
            let now = Instant::now();
            if now >= deadline {
                self.search_at = None;
                self.load_search();
            } else {
                ctx.request_repaint_after(deadline.duration_since(now));
            }
        }
        self.player_surface = None;
        if self.player_fullscreen {
            self.nav_rect = None;
            self.fullscreen_player(ctx, frame);
            return;
        }
        if ctx.input(|input| input.key_pressed(Key::Escape))
            && !Popup::is_any_open(ctx)
            && self.coming_soon.is_none()
        {
            if self.playback.is_some() || self.trailer.is_some() {
                self.stop_playback();
            } else if self.detail.is_some() {
                self.back_from_title();
            } else if self.page != Page::Home && !ctx.wants_keyboard_input() {
                self.go_back();
            }
        }
        CentralPanel::default()
            .frame(Frame::NONE.fill(BACKGROUND))
            .show(ctx, |ui| {
                let detail_key = self.detail.as_ref().map(|detail| detail.summary.key());
                ScrollArea::vertical()
                    .id_salt((self.page, detail_key))
                    .scroll_source(
                        scroll_area::ScrollSource::SCROLL_BAR
                            | scroll_area::ScrollSource::MOUSE_WHEEL,
                    )
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        if self.detail.is_some() {
                            self.details(ui);
                        } else if self.page == Page::Home {
                            self.home_screen(ui);
                        } else {
                            let inset = gutter(ui.available_width());
                            Frame::new()
                                .inner_margin(Margin {
                                    left: inset,
                                    right: inset,
                                    top: NAV_HEIGHT as i8 + 26,
                                    bottom: 56,
                                })
                                .show(ui, |ui| {
                                    ui.spacing_mut().item_spacing.y = 9.0;
                                    match self.page {
                                        Page::Settings => self.settings(ui),
                                        Page::Search => self.search_page(ui),
                                        Page::Genres => self.genres(ui),
                                        Page::Library => self.library_page(ui),
                                        Page::Providers => self.providers_page(ui),
                                        _ => self.catalog_screen(ui),
                                    }
                                });
                        }
                        if let Some(page) = footer(ui, &self.logo) {
                            self.navigate(page);
                        }
                    });
            });
        self.nav_bar(ctx);
        self.coming_soon_dialog(ctx);
        self.sync_player(ctx, frame);
    }
}

impl Vortex {
    /// The episode to start a title at: where it was left, else the first.
    fn resume_episode(&self, title: &Title) -> (u32, u32) {
        self.history
            .iter()
            .find(|entry| entry.title.key() == title.key())
            .map_or((1, 1), |entry| (entry.season, entry.episode))
    }

    fn play_title(&mut self, title: Title, ctx: &Context) {
        let (season, episode) = self.resume_episode(&title);
        self.open_title(title.clone());
        self.start_playback(&title, season, episode, ctx);
        self.reveal_player = true;
    }

    fn rail_titles(&self, label: &str) -> &[Title] {
        self.home
            .iter()
            .find(|rail| rail.label == label)
            .and_then(|rail| match &rail.items {
                Load::Ready((titles, _)) => Some(titles.as_slice()),
                _ => None,
            })
            .unwrap_or_default()
    }

    fn home_screen(&mut self, ui: &mut Ui) {
        let source = if self.rail_titles("Trending today").is_empty() {
            self.rail_titles("Popular movies")
        } else {
            self.rail_titles("Trending today")
        };
        let slides: Vec<_> = source
            .iter()
            .filter(|title| title.backdrop_path.is_some())
            .take(5)
            .cloned()
            .collect();
        if slides.is_empty() {
            let failed = self
                .home
                .iter()
                .all(|rail| matches!(rail.items, Load::Failed(_)));
            ui.add_space(NAV_HEIGHT + 60.0);
            let inset = gutter(ui.available_width());
            Frame::new()
                .inner_margin(Margin::symmetric(inset, 0))
                .show(ui, |ui| {
                    if failed {
                        let error = match &self.home[0].items {
                            Load::Failed(error) => error.clone(),
                            _ => String::new(),
                        };
                        if status(ui, &error, true) {
                            self.load_home();
                        }
                    } else {
                        loading(ui, "Loading Vortex…");
                    }
                });
            ui.add_space(40.0);
        } else {
            self.featured(ui, &slides);
        }
        if self.detail.is_some() {
            return;
        }
        ui.add_space(8.0);
        self.continue_watching(ui);
        if self.detail.is_some() {
            return;
        }
        self.provider_row(ui);
        if self.page != Page::Home {
            return;
        }

        let mut open = None;
        let mut page = None;
        let mut retry = false;
        let inset = gutter(ui.available_width());
        let poster_width = self.preferences.poster_size.width();
        Frame::new()
            .inner_margin(Margin {
                left: inset,
                right: 0,
                top: 0,
                bottom: 40,
            })
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                for (index, rail) in self.home.iter_mut().enumerate() {
                    ui.push_id(index, |ui| {
                        let ready =
                            matches!(&rail.items, Load::Ready((titles, _)) if !titles.is_empty());
                        ui.allocate_ui_with_layout(
                            vec2(ui.available_width() - f32::from(inset), 0.0),
                            Layout::top_down(Align::Min),
                            |ui| {
                                let (all, movement) =
                                    row_header(ui, rail.label, ready, ready, rail.offset);
                                if all {
                                    page = rail.page;
                                }
                                rail.movement = movement;
                            },
                        );
                        ui.add_space(16.0);
                        match &rail.items {
                            Load::Ready((titles, _)) if !titles.is_empty() => {
                                let skip = usize::from(rail.label == "Trending today");
                                let titles = &titles[skip.min(titles.len())..];
                                if let Some(title) = title_rail(
                                    ui,
                                    ("home rail", index),
                                    titles,
                                    &mut rail.offset,
                                    rail.movement,
                                    &mut self.art,
                                    &self.network,
                                    poster_width,
                                ) {
                                    open = Some(title);
                                }
                            }
                            Load::Failed(error) => retry |= status(ui, error, true),
                            Load::Ready(_) => {
                                status(ui, "No titles are available in this collection.", false);
                            }
                            _ => loading(ui, "Loading titles…"),
                        }
                        ui.add_space(44.0);
                    });
                }
            });
        if retry {
            self.load_home();
        }
        if let Some(page) = page {
            self.navigate(page);
        }
        if let Some(title) = open {
            self.open_title(title);
        }
    }

    /// The website's hero: centred title logo, details, actions and slide dots over the artwork.
    fn featured(&mut self, ui: &mut Ui, slides: &[Title]) {
        let count = slides.len();
        let current = self.hero % count;
        let title = slides[current].clone();
        let width = ui.available_width();
        let screen = ui.ctx().content_rect().height();
        let height = (screen * 0.9).clamp(440.0, 960.0);
        let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
        let visible = ui.is_rect_visible(rect);
        let image = self
            .art
            .get(&self.network, visible, title.backdrop())
            .cloned();
        backdrop(ui.painter(), rect, image.as_ref());
        let logo = self.title_logo(&title);
        if count > 1 {
            let next = &slides[(current + 1) % count];
            self.art.get(&self.network, visible, next.backdrop());
            self.title_logo(next);
        }
        let compact = width < 820.0;
        let inset = f32::from(gutter(width));
        let column = (width - 2.0 * inset).min(700.0);
        let logo_texture = match &logo {
            Some(Some(url)) => self
                .art
                .get(&self.network, visible, Some(url.clone()))
                .cloned(),
            _ => None,
        };
        let logo_failed = matches!(&logo, Some(Some(url)) if self.art.failed(url));
        let show_text = matches!(logo, Some(None)) || logo_failed;
        let logo_box = vec2(column.min(440.0), if compact { 100.0 } else { 150.0 });
        let logo_size = logo_texture.as_ref().map(|texture| {
            let size = texture.size_vec2();
            let scale = (logo_box.x / size.x).min(logo_box.y / size.y);
            size * scale
        });
        let name = centered_text(
            ui,
            title.name(),
            display(if compact { 40.0 } else { 56.0 }),
            TEXT,
            column,
            2,
        );
        let meta = hero_meta(ui, &title, column);
        let overview = centered_text(
            ui,
            title.overview.as_deref().unwrap_or_default(),
            FontId::proportional(if compact { 15.0 } else { 17.0 }),
            Color32::from_rgb(190, 192, 200),
            column,
            3,
        );
        let title_height = match logo_size {
            Some(size) => size.y,
            None if show_text => name.size().y,
            None => logo_box.y * 0.6,
        };
        let button_height = if compact { 46.0 } else { 52.0 };
        let block =
            title_height + 18.0 + meta.size().y + 16.0 + overview.size().y + 30.0 + button_height;
        let bottom = rect.bottom() - if compact { 64.0 } else { 86.0 };
        let mut y = (bottom - block).max(rect.top() + NAV_HEIGHT + 20.0);
        let center = rect.center().x;
        let painter = ui.painter().clone();
        if let (Some(texture), Some(size)) = (&logo_texture, logo_size) {
            painter.image(
                texture.id(),
                Rect::from_min_size(pos2(center - size.x / 2.0, y), size),
                Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                Color32::WHITE,
            );
        } else if show_text {
            painter.galley(pos2(center, y), name, TEXT);
        }
        y += title_height + 18.0;
        let meta_height = meta.size().y;
        painter.galley(pos2(center, y), meta, TEXT);
        y += meta_height + 16.0;
        let overview_height = overview.size().y;
        painter.galley(pos2(center, y), overview, TEXT);
        y += overview_height + 30.0;
        let details_width = action_width(ui, "View details", button_height);
        let play_width = action_width(ui, "Play now", button_height);
        let gap = 12.0;
        let left = center - (details_width + gap + play_width) / 2.0;
        let info = action_button(
            ui,
            Rect::from_min_size(pos2(left, y), vec2(details_width, button_height)),
            "hero details",
            Icon::Info,
            "View details",
            true,
            true,
        );
        let play = action_button(
            ui,
            Rect::from_min_size(
                pos2(left + details_width + gap, y),
                vec2(play_width, button_height),
            ),
            "hero play",
            Icon::Play,
            "Play now",
            false,
            true,
        );

        // Slide dots, as on the website.
        let dots_y = rect.bottom() - if compact { 34.0 } else { 52.0 };
        let total: f32 = (0..count)
            .map(|index| if index == current { 28.0 } else { 8.0 })
            .sum::<f32>()
            + 8.0 * (count - 1) as f32;
        let mut x = center - total / 2.0;
        for index in 0..count {
            let selected = index == current;
            let dot = Rect::from_min_size(
                pos2(x, dots_y - 4.0),
                vec2(if selected { 28.0 } else { 8.0 }, 8.0),
            );
            x += dot.width() + 8.0;
            let response = ui.interact(
                dot.expand(4.0),
                ui.make_persistent_id(("hero dot", index)),
                Sense::click(),
            );
            let caption = format!("Featured title {}", index + 1);
            response
                .widget_info(|| WidgetInfo::selected(WidgetType::Button, true, selected, &caption));
            let color = if selected {
                TEXT
            } else if response.hovered() {
                Color32::from_white_alpha(170)
            } else {
                Color32::from_white_alpha(90)
            };
            painter.rect_filled(dot, 4, color);
            if response.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                self.hero = index;
            }
        }
        let mut step = 0_isize;
        if count > 1 && !compact {
            for (left, offset) in [(true, -1), (false, 1)] {
                let x = if left {
                    rect.left() + 28.0
                } else {
                    rect.right() - 68.0
                };
                let mut arrow =
                    ui.new_child(UiBuilder::new().id_salt(("hero arrow", left)).max_rect(
                        Rect::from_min_size(pos2(x, rect.center().y - 20.0), vec2(40.0, 40.0)),
                    ));
                let hint = if left { "Previous" } else { "Next" };
                if round_arrow(&mut arrow, 40.0, left, true, hint) {
                    step = offset;
                }
            }
        }
        if step != 0 {
            self.hero = (current as isize + step).rem_euclid(count as isize) as usize;
            self.hero_changed_at = Instant::now();
        }
        if info {
            self.open_title(title.clone());
        } else if play {
            self.play_title(title, ui.ctx());
        }
        if self.hero % count != current || !visible || !ui.input(|input| input.focused) {
            self.hero_changed_at = Instant::now();
        } else if self.preferences.autoplay_featured && count > 1 {
            let elapsed = self.hero_changed_at.elapsed();
            if elapsed >= HERO_INTERVAL {
                self.hero = (current + 1) % count;
                self.hero_changed_at = Instant::now();
                ui.ctx().request_repaint();
            } else {
                ui.ctx().request_repaint_after(HERO_INTERVAL - elapsed);
            }
        }
    }

    fn continue_watching(&mut self, ui: &mut Ui) {
        if self.history.is_empty() {
            return;
        }
        let inset = gutter(ui.available_width());
        let mut resume = None;
        let mut remove = None;
        let mut clear = false;
        Frame::new()
            .inner_margin(Margin {
                left: inset,
                right: 0,
                top: 8,
                bottom: 44,
            })
            .show(ui, |ui| {
                let mut movement = 0.0;
                ui.allocate_ui_with_layout(
                    vec2(ui.available_width() - f32::from(inset), 0.0),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ui.horizontal(|ui| {
                            ui.set_width(ui.available_width());
                            section_heading(ui, "Continue watching", 22.0);
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.spacing_mut().item_spacing.x = 8.0;
                                if round_arrow(ui, 32.0, false, true, "Scroll right") {
                                    movement = 1.0;
                                }
                                if round_arrow(
                                    ui,
                                    32.0,
                                    true,
                                    self.history_offset > 1.0,
                                    "Scroll left",
                                ) {
                                    movement = -1.0;
                                }
                                ui.add_space(4.0);
                                clear = pill(ui, "Clear", false, 30.0, 13.0).clicked();
                            });
                        });
                    },
                );
                ui.add_space(16.0);
                let width = 300.0;
                let row = horizontal_rail(ui, self.history_offset, movement, width + 16.0)
                    .id_salt("history")
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.x = 16.0;
                        ui.horizontal_top(|ui| {
                            for entry in &self.history {
                                ui.push_id(entry.title.key(), |ui| {
                                    let (open, close) = history_card(
                                        ui,
                                        &mut self.art,
                                        &self.network,
                                        entry,
                                        width,
                                    );
                                    if close {
                                        remove = Some(entry.title.key());
                                    } else if open {
                                        resume = Some(entry.clone());
                                    }
                                });
                            }
                            ui.add_space(f32::from(inset));
                        });
                    });
                self.history_offset = row.state.offset.x;
            });
        if clear {
            self.history.clear();
            self.history_offset = 0.0;
        } else if let Some(key) = remove {
            self.history.retain(|entry| entry.title.key() != key);
        } else if let Some(entry) = resume {
            self.open_title(entry.title.clone());
            self.start_playback(&entry.title, entry.season, entry.episode, ui.ctx());
            self.reveal_player = true;
        }
    }

    /// The website's "Streaming hubs" row.
    fn provider_row(&mut self, ui: &mut Ui) {
        let mut page = None;
        let mut retry = false;
        let inset = gutter(ui.available_width());
        Frame::new()
            .inner_margin(Margin {
                left: inset,
                right: 0,
                top: 0,
                bottom: 40,
            })
            .show(ui, |ui| {
                let ready = matches!(&self.providers, Load::Ready(list) if !list.is_empty());
                let mut movement = 0.0;
                ui.allocate_ui_with_layout(
                    vec2(ui.available_width() - f32::from(inset), 0.0),
                    Layout::top_down(Align::Min),
                    |ui| {
                        let (all, step) =
                            row_header(ui, "Streaming hubs", ready, ready, self.provider_offset);
                        if all {
                            page = Some(Page::Providers);
                        }
                        movement = step;
                    },
                );
                ui.add_space(14.0);
                match &self.providers {
                    Load::Ready(providers) if !providers.is_empty() => {
                        let row = horizontal_rail(ui, self.provider_offset, movement, 112.0)
                            .id_salt("providers rail")
                            .show(ui, |ui| {
                                ui.spacing_mut().item_spacing.x = 16.0;
                                ui.horizontal_top(|ui| {
                                    for provider in providers.iter().take(24) {
                                        if provider_tile(ui, &mut self.art, &self.network, provider)
                                        {
                                            page = Some(Page::Provider(
                                                provider.provider_id,
                                                Kind::Movie,
                                            ));
                                        }
                                    }
                                    ui.add_space(f32::from(inset));
                                });
                            });
                        self.provider_offset = row.state.offset.x;
                    }
                    Load::Ready(_) => {
                        status(ui, "No streaming hubs are available.", false);
                    }
                    Load::Failed(error) => retry = status(ui, error, true),
                    _ => loading(ui, "Loading streaming hubs…"),
                }
            });
        if retry {
            self.load_providers();
        }
        if let Some(page) = page {
            self.navigate(page);
        }
    }

    fn providers_page(&mut self, ui: &mut Ui) {
        if back_pill(ui, "Back") {
            self.go_back();
            return;
        }
        ui.add_space(16.0);
        page_header(
            ui,
            "Streaming hubs",
            "Browse movies and series sorted by platform catalog.",
            |_| {},
        );
        ui.add_space(28.0);
        let mut page = None;
        let mut retry = false;
        match &self.providers {
            Load::Ready(providers) if !providers.is_empty() => {
                let columns = ((ui.available_width() + 16.0) / 112.0).floor().max(1.0) as usize;
                ui.spacing_mut().item_spacing = vec2(16.0, 16.0);
                visible_grid(ui, providers, columns, 112.0, 20.0, |ui, provider| {
                    if provider_tile(ui, &mut self.art, &self.network, provider) {
                        page = Some(Page::Provider(provider.provider_id, Kind::Movie));
                    }
                });
            }
            Load::Ready(_) => {
                status(ui, "No streaming hubs are available.", false);
            }
            Load::Failed(error) => retry = status(ui, error, true),
            _ => loading(ui, "Loading streaming hubs…"),
        }
        if retry {
            self.load_providers();
        }
        if let Some(page) = page {
            self.navigate(page);
        }
    }

    fn settings(&mut self, ui: &mut Ui) {
        if back_pill(ui, "Back") {
            self.go_back();
            return;
        }
        ui.add_space(16.0);
        page_header(
            ui,
            "Settings",
            "Playback, appearance, and your optional Vortex account.",
            |_| {},
        );
        ui.add_space(22.0);
        let card = |ui: &mut Ui, heading: &str, body: &mut dyn FnMut(&mut Ui)| {
            surface(16, 22).show(ui, |ui| {
                ui.set_width(ui.available_width().min(640.0));
                ui.label(label(heading, 19.0));
                ui.add_space(8.0);
                body(ui);
            });
            ui.add_space(16.0);
        };
        let preferences = &mut self.preferences;
        card(ui, "Playback", &mut |ui| {
            ui.checkbox(
                &mut preferences.direct_playback,
                "Ad-free Vortex player (recommended)",
            )
            .on_hover_text(
                "Plays the stream itself in Vortex's own player. Turn off to use the \
                 servers' web players behind Vortex Shield.",
            );
            ui.checkbox(
                &mut preferences.autoplay_next,
                "Play the next episode automatically",
            );
            ui.horizontal_wrapped(|ui| {
                ui.label("Default server");
                ComboBox::from_id_salt("settings server")
                    .width(220.0)
                    .selected_text(server_name(preferences.server))
                    .show_ui(ui, |ui| {
                        for index in 0..=Server::ALL.len() {
                            ui.selectable_value(&mut preferences.server, index, server_name(index));
                        }
                    });
            });
            ui.label(
                RichText::new(
                    "Player keys: Space play/pause · ←/→ seek 10s · ↑/↓ volume · \
                     F fullscreen · M mute · N next episode",
                )
                .size(12.5)
                .color(MUTED),
            );
        });
        card(ui, "Appearance", &mut |ui| {
            ui.checkbox(
                &mut preferences.autoplay_featured,
                "Rotate featured titles on the home page",
            );
            ui.horizontal_wrapped(|ui| {
                ui.label("Poster size");
                for (size, name) in [
                    (PosterSize::Compact, "Compact"),
                    (PosterSize::Standard, "Standard"),
                    (PosterSize::Large, "Large"),
                ] {
                    if pill(ui, name, preferences.poster_size == size, 32.0, 13.0).clicked() {
                        preferences.poster_size = size;
                    }
                }
            });
        });
        let mut restored = None;
        let data = serde_json::json!({
            "library": self.library,
            "progress": self.history,
            "searchHistory": self.search_history,
            "preferences": self.preferences,
        });
        let account = &mut self.account;
        card(ui, "Vortex account", &mut |ui| {
            ui.label(muted(
                "Optional: sign in to back up and restore your library, history and settings.",
            ));
            ui.add_space(6.0);
            restored = account.show(ui, || data.clone());
        });
        if let Some(mut data) = restored {
            if let Ok(library) = serde_json::from_value(data["library"].take()) {
                self.library = library;
            }
            if let Ok(history) = serde_json::from_value(data["progress"].take()) {
                self.history = history;
                self.history_offset = 0.0;
            }
            if let Ok(search) = serde_json::from_value(data["searchHistory"].take()) {
                self.search_history = search;
            }
            if let Ok(preferences) = serde_json::from_value(data["preferences"].take()) {
                self.preferences = preferences;
            }
        }
    }

    fn search_page(&mut self, ui: &mut Ui) {
        if back_pill(ui, "Back") {
            self.go_back();
            return;
        }
        ui.add_space(16.0);
        let mut chosen = None;
        let mut submit = false;
        let mut clear_history = false;
        let compact = ui.available_width() < 760.0;
        surface(20, if compact { 20 } else { 28 }).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(
                RichText::new("Search Vortex")
                    .font(strong(if compact { 28.0 } else { 34.0 }))
                    .extra_letter_spacing(-0.6),
            );
            ui.label(
                RichText::new(
                    "Type to search instantly. Recent searches stay saved on this device.",
                )
                .size(15.0)
                .color(MUTED),
            );
            ui.add_space(20.0);
            ui.horizontal(|ui| {
                let width = ui.available_width() - 130.0;
                if std::mem::take(&mut self.focus_search) {
                    ui.memory_mut(|memory| memory.request_focus(Id::new(PANEL_SEARCH)));
                }
                self.search_input(
                    ui,
                    Id::new(PANEL_SEARCH),
                    width.max(160.0),
                    46.0,
                    "Search movies, TV shows, dramas, anime...",
                );
                let (rect, _) = ui.allocate_exact_size(vec2(118.0, 46.0), Sense::hover());
                submit = action_button(
                    ui,
                    rect,
                    "search submit",
                    Icon::Search,
                    "Search",
                    true,
                    true,
                );
            });
            ui.add_space(16.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                ui.label(RichText::new("Popular:").size(13.5).color(MUTED));
                for query in [
                    "One Piece",
                    "Breaking Bad",
                    "Solo Leveling",
                    "Inception",
                    "Demon Slayer",
                ] {
                    if pill(ui, query, false, 30.0, 13.0).clicked() {
                        chosen = Some(query.to_owned());
                    }
                }
            });
            if !self.search_history.is_empty() {
                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    ui.label(RichText::new("Recent:").size(13.5).color(MUTED));
                    for query in self.search_history.iter().take(8) {
                        if pill(ui, query, false, 30.0, 13.0).clicked() {
                            chosen = Some(query.clone());
                        }
                    }
                    clear_history = ui
                        .add(
                            Button::new(RichText::new("Clear").size(13.0).color(MUTED))
                                .frame(false),
                        )
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .clicked();
                });
            }
        });
        if clear_history {
            self.search_history.clear();
        }
        if let Some(query) = chosen {
            self.query = query;
            submit = true;
        }
        if submit {
            self.remember_search();
            self.search_at = None;
            self.load_search();
        }
        ui.add_space(32.0);
        let poster_width = self.preferences.poster_size.width();
        let mut open = None;
        let mut next = false;
        let query = self.query.trim().to_owned();
        if query.is_empty() {
            section_heading(ui, "Trending movies and series", 22.0);
            ui.add_space(16.0);
            let trending = self.rail_titles("Trending today").to_vec();
            if trending.is_empty() {
                loading(ui, "Loading trending titles…");
            }
            open = poster_grid(ui, &mut self.art, &self.network, &trending, poster_width);
        } else {
            section_heading(ui, &format!("Results for “{query}”"), 22.0);
            ui.add_space(16.0);
            if let Some(listing) = &self.listing {
                open = poster_grid(
                    ui,
                    &mut self.art,
                    &self.network,
                    &listing.entries,
                    poster_width,
                );
                next = listing_footer(ui, listing);
            } else {
                loading(ui, "Searching…");
            }
        }
        if next {
            self.next_page();
        }
        if let Some(title) = open {
            if !query.is_empty() {
                self.remember_search();
            }
            self.open_title(title);
        }
    }

    fn catalog_screen(&mut self, ui: &mut Ui) {
        let in_nav = NAV_LINKS.iter().any(|(page, _)| *page == self.page);
        if !in_nav && back_pill(ui, "Back") {
            self.go_back();
            return;
        }
        if !in_nav {
            ui.add_space(16.0);
        }
        let mut sort = None;
        let mut provider_kind = None;
        match self.page {
            Page::Collection(index) => {
                page_header(
                    ui,
                    self.home[index].label,
                    "Fresh picks from today's catalog.",
                    |_| {},
                );
            }
            Page::Provider(id, kind) => {
                let name = match &self.providers {
                    Load::Ready(providers) => providers
                        .iter()
                        .find(|provider| provider.provider_id == id)
                        .map_or("Streaming hub".to_owned(), |provider| {
                            provider.provider_name.clone()
                        }),
                    _ => "Streaming hub".to_owned(),
                };
                page_header(
                    ui,
                    &name,
                    "Movies and series in this platform's catalog.",
                    |ui| {
                        for (option, text) in [(Kind::Tv, "TV Shows"), (Kind::Movie, "Movies")] {
                            if filter_chip(ui, text, kind == option) && kind != option {
                                provider_kind = Some(option);
                            }
                        }
                    },
                );
            }
            page => {
                if let Some(category) = page.category() {
                    let current = self.discover_sort;
                    page_header(ui, &category.title, category.subtitle, |ui| {
                        for (value, text) in SORTS.iter().rev() {
                            if filter_chip(ui, text, current == *value) && current != *value {
                                sort = Some(*value);
                            }
                        }
                    });
                }
            }
        }
        if let Some(kind) = provider_kind
            && let Page::Provider(id, _) = self.page
        {
            self.page = Page::Provider(id, kind);
            self.open_page(self.page);
            return;
        }
        if let Some(sort) = sort {
            self.discover_sort = sort;
            self.load_category();
        }
        ui.add_space(28.0);
        let mut next = false;
        let mut open = None;
        if let Some(listing) = &self.listing {
            open = poster_grid(
                ui,
                &mut self.art,
                &self.network,
                &listing.entries,
                self.preferences.poster_size.width(),
            );
            next = listing_footer(ui, listing);
        }
        if next {
            self.next_page();
        }
        if let Some(title) = open {
            self.open_title(title);
        }
    }

    fn library_page(&mut self, ui: &mut Ui) {
        if back_pill(ui, "Back") {
            self.go_back();
            return;
        }
        ui.add_space(16.0);
        let history = self.library_history;
        let (saved, watched) = (self.library.len(), self.history.len());
        let mut tab = None;
        page_header(
            ui,
            "Your library",
            "Watchlist bookmarks and resume history across movies, series, and anime.",
            |ui| {
                if filter_chip(ui, &format!("History ({watched})"), history) {
                    tab = Some(true);
                }
                if filter_chip(ui, &format!("Watchlist ({saved})"), !history) {
                    tab = Some(false);
                }
            },
        );
        if let Some(tab) = tab {
            self.library_history = tab;
        }
        ui.add_space(28.0);
        if self.library_history {
            if self.history.is_empty() {
                empty_state(
                    ui,
                    "No watch history yet",
                    "Titles you play appear here so you can pick up where you left off.",
                );
                return;
            }
            let gap = 16.0;
            let columns = ((ui.available_width() + gap) / (300.0 + gap))
                .floor()
                .max(1.0) as usize;
            let width =
                ((ui.available_width() - gap * (columns - 1) as f32) / columns as f32).floor();
            ui.spacing_mut().item_spacing = vec2(gap, gap);
            let mut resume = None;
            let mut remove = None;
            let entries = self.history.clone();
            visible_grid(
                ui,
                &entries,
                columns,
                width * 9.0 / 16.0 + 62.0,
                20.0,
                |ui, entry| {
                    ui.push_id(entry.title.key(), |ui| {
                        let (open, close) =
                            history_card(ui, &mut self.art, &self.network, entry, width);
                        if close {
                            remove = Some(entry.title.key());
                        } else if open {
                            resume = Some(entry.clone());
                        }
                    });
                },
            );
            if let Some(key) = remove {
                self.history.retain(|entry| entry.title.key() != key);
            } else if let Some(entry) = resume {
                self.open_title(entry.title.clone());
                self.start_playback(&entry.title, entry.season, entry.episode, ui.ctx());
                self.reveal_player = true;
            }
        } else {
            if self.library.is_empty() {
                empty_state(
                    ui,
                    "Your watchlist is empty",
                    "Use “Add to library” on any movie or series to save it here.",
                );
                return;
            }
            if let Some(title) = poster_grid(
                ui,
                &mut self.art,
                &self.network,
                &self.library,
                self.preferences.poster_size.width(),
            ) {
                self.open_title(title);
            }
        }
    }

    fn genres(&mut self, ui: &mut Ui) {
        if back_pill(ui, "Back") {
            self.go_back();
            return;
        }
        ui.add_space(16.0);
        page_header(
            ui,
            "Browse by genre",
            "Explore curated hubs and movie and series categories.",
            |_| {},
        );
        ui.add_space(36.0);
        let mut next = None;
        section_heading(ui, "Featured hubs", 22.0);
        ui.add_space(18.0);
        let hubs = [
            (
                Page::Anime,
                "Anime catalog",
                "Multi-season series with ad-free playback.",
            ),
            (
                Page::Dramas,
                "International dramas",
                "Korean, Turkish, Chinese, and Filipino series.",
            ),
            (
                Page::Hollywood,
                "Hollywood cinema",
                "Popular films and top-rated releases.",
            ),
        ];
        let gap = 16.0;
        let width = ui.available_width();
        let columns = if width < 760.0 { 1 } else { 3 };
        let tile = (width - gap * (columns - 1) as f32) / columns as f32;
        for row in hubs.chunks(columns) {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for (page, title, subtitle) in row {
                    if hub_card(ui, tile, title, subtitle) {
                        next = Some(*page);
                    }
                }
            });
            ui.add_space(gap);
        }
        for (kind, name) in [(Kind::Movie, "Movie genres"), (Kind::Tv, "TV show genres")] {
            ui.add_space(28.0);
            section_heading(ui, name, 22.0);
            ui.add_space(18.0);
            let gap = 12.0;
            let columns = ((width + gap) / (180.0 + gap)).floor().clamp(2.0, 6.0) as usize;
            let tile = (width - gap * (columns - 1) as f32) / columns as f32 - 0.5;
            for row in genre_list(kind).chunks(columns) {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    for &(genre, name) in row {
                        if genre_tile(ui, tile, name) {
                            next = Some(Page::Browse(kind, genre));
                        }
                    }
                });
                ui.add_space(gap);
            }
        }
        if let Some(page) = next {
            self.navigate(page);
        }
    }
}

/// "Load more", or the listing's loading and empty states.
fn listing_footer(ui: &mut Ui, listing: &Listing) -> bool {
    match &listing.load {
        Load::Failed(error) => status(ui, error, true),
        Load::Loading(_) => {
            ui.add_space(12.0);
            loading(ui, "Loading titles…");
            false
        }
        Load::Ready(()) if listing.entries.is_empty() => {
            empty_state(ui, "Nothing here yet", "No matching titles were found.");
            false
        }
        _ if listing.page < listing.total_pages => {
            ui.add_space(20.0);
            ui.vertical_centered(|ui| {
                sized_button(ui, "Load more", false, vec2(160.0, 42.0), 14.0).clicked()
            })
            .inner
        }
        _ => false,
    }
}

fn empty_state(ui: &mut Ui, heading: &str, message: &str) {
    surface(20, 40).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.vertical_centered(|ui| {
            ui.label(label(heading, 18.0));
            ui.label(RichText::new(message).size(14.0).color(MUTED));
        });
    });
}

fn hub_card(ui: &mut Ui, width: f32, title: &str, subtitle: &str) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(width, 92.0), Sense::click());
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, title));
    if ui.is_rect_visible(rect) {
        let hovered = response.hovered() || response.has_focus();
        let painter = ui.painter();
        painter.rect(
            rect,
            16,
            if hovered { HOVER } else { PANEL },
            Stroke::new(1.0_f32, Color32::from_white_alpha(10)),
            StrokeKind::Inside,
        );
        painter.text(
            pos2(rect.left() + 24.0, rect.center().y - 11.0),
            Align2::LEFT_CENTER,
            title,
            strong(17.0),
            TEXT,
        );
        let sub = fitted_text(
            ui,
            subtitle,
            FontId::proportional(13.0),
            MUTED,
            width - 80.0,
            1,
        );
        ui.painter()
            .galley(pos2(rect.left() + 24.0, rect.center().y + 4.0), sub, MUTED);
        let arrow = pos2(rect.right() - 32.0, rect.center().y);
        let stroke = Stroke::new(1.6_f32, if hovered { TEXT } else { MUTED });
        ui.painter()
            .line_segment([arrow - vec2(6.0, 0.0), arrow + vec2(6.0, 0.0)], stroke);
        chevron(
            ui.painter(),
            arrow + vec2(3.0, 0.0),
            4.0,
            false,
            if hovered { TEXT } else { MUTED },
        );
    }
    response.on_hover_cursor(CursorIcon::PointingHand).clicked()
}

fn genre_tile(ui: &mut Ui, width: f32, name: &str) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(width, 48.0), Sense::click());
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, name));
    if ui.is_rect_visible(rect) {
        let hovered = response.hovered() || response.has_focus();
        let painter = ui.painter();
        painter.rect(
            rect,
            12,
            if hovered { HOVER } else { PANEL },
            Stroke::new(1.0_f32, Color32::from_white_alpha(8)),
            StrokeKind::Inside,
        );
        painter.text(
            rect.center(),
            Align2::CENTER_CENTER,
            name,
            semibold(15.0),
            TEXT,
        );
    }
    response.on_hover_cursor(CursorIcon::PointingHand).clicked()
}

/// Text laid out centred on the x coordinate it is painted at.
fn centered_text(
    ui: &Ui,
    text: &str,
    font: FontId,
    color: Color32,
    width: f32,
    lines: usize,
) -> std::sync::Arc<Galley> {
    let mut job = text::LayoutJob::simple(text.to_owned(), font, color, width);
    job.wrap.max_rows = lines;
    job.halign = Align::Center;
    ui.painter().layout_job(job)
}

/// "Movie · 2026 · ★ 7.7", as under the website's hero titles.
fn hero_meta(ui: &Ui, title: &Title, width: f32) -> std::sync::Arc<Galley> {
    let mut job = text::LayoutJob::default();
    let format = |font: FontId, color: Color32| text::TextFormat {
        font_id: font,
        color,
        ..Default::default()
    };
    job.append(title.kind().label(), 0.0, format(semibold(15.0), TEXT));
    let dot = format(FontId::proportional(15.0), MUTED);
    if !title.year().is_empty() {
        job.append("  ·  ", 0.0, dot.clone());
        job.append(title.year(), 0.0, format(medium(15.0), SOFT_TEXT));
    }
    if let Some(rating) = title.rating() {
        job.append("  ·  ", 0.0, dot);
        job.append("★ ", 0.0, format(FontId::proportional(14.0), TEXT));
        job.append(&rating, 0.0, format(semibold(15.0), TEXT));
    }
    job.wrap.max_width = width;
    job.halign = Align::Center;
    ui.painter().layout_job(job)
}

#[derive(Default)]
struct HeroActions {
    back: bool,
    play: bool,
    save: bool,
    expand: bool,
}

impl Vortex {
    fn details(&mut self, ui: &mut Ui) {
        let Some(detail) = &self.detail else {
            return;
        };
        let title = detail.title().clone();
        let expanded = detail.expanded;
        let logo = self.title_logo(&title);
        let saved = self.is_saved(&title);
        let resume = self
            .history
            .iter()
            .find(|entry| entry.title.key() == title.key())
            .cloned();
        let first_season = title
            .seasons
            .iter()
            .find(|season| season.season_number > 0 && season.episode_count > 0)
            .map_or(1, |season| season.season_number);
        let play_label = if title.upcoming() {
            "Coming soon".to_owned()
        } else if title.kind() == Kind::Tv {
            match &resume {
                Some(entry) => format!("Resume S{} E{}", entry.season, entry.episode),
                None => format!("Watch S{first_season} E1"),
            }
        } else if resume
            .as_ref()
            .is_some_and(|entry| entry.resume_point() > 0.0)
        {
            "Resume".to_owned()
        } else {
            "Play".to_owned()
        };
        let actions = self.detail_hero(ui, &title, logo, saved, expanded, &play_label);
        if actions.back {
            self.back_from_title();
            return;
        }
        if actions.save {
            self.toggle_save(title.clone());
        }
        if actions.expand
            && let Some(detail) = &mut self.detail
        {
            detail.expanded = !detail.expanded;
        }
        if actions.play {
            let (season, episode) = resume
                .as_ref()
                .map_or((first_season, 1), |entry| (entry.season, entry.episode));
            self.start_playback(&title, season, episode, ui.ctx());
            self.reveal_player = true;
        }

        let width = ui.available_width();
        let inset = gutter(width);
        let ready = self.web_player.as_ref().is_some_and(EmbeddedPlayer::ready);
        let screen = ui.ctx().content_rect().height();
        let mut player = None;
        let mut episodes = (None, None);
        let mut extras = ExtraActions::default();
        let mut retry_details = false;
        let mut recommended = None;
        let mut retry_recommendations = false;
        let poster_width = self.preferences.poster_size.width();
        Frame::new()
            .inner_margin(Margin {
                left: inset,
                right: inset,
                top: 8,
                bottom: 48,
            })
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 9.0;
                let detail = self.detail.as_mut().expect("open detail page");
                if self.playback.is_some() {
                    player = Some(player_section(
                        ui,
                        &title,
                        self.playback.as_ref(),
                        &mut self.preferences.server,
                        &mut self.art,
                        &self.network,
                        ready && self.playback.is_some(),
                        &mut self.reveal_player,
                        screen,
                    ));
                    ui.add_space(36.0);
                }
                match &detail.metadata {
                    Load::Failed(error) => {
                        retry_details = status(ui, error, true);
                        ui.add_space(24.0);
                    }
                    Load::Loading(_) => {
                        loading(ui, "Loading details…");
                        ui.add_space(24.0);
                    }
                    _ => {}
                }
                if title.kind() == Kind::Tv && matches!(detail.metadata, Load::Ready(_)) {
                    let active = self.playback.as_ref().map(|playback| playback.episode);
                    episodes = episodes_section(ui, detail, &mut self.art, &self.network, active);
                    ui.add_space(36.0);
                }
                extras = detail_extras(
                    ui,
                    detail,
                    &mut self.art,
                    &self.network,
                    self.trailer.as_ref(),
                    ready && self.trailer.is_some(),
                );
                let heading = if title.kind() == Kind::Tv {
                    "Recommended TV shows"
                } else {
                    "Recommended movies"
                };
                let has_items =
                    matches!(&detail.recommendations, Load::Ready(items) if !items.is_empty());
                let (_, movement) =
                    row_header(ui, heading, false, has_items, detail.recommendation_offset);
                ui.add_space(16.0);
                match &detail.recommendations {
                    Load::Ready(items) if !items.is_empty() => {
                        recommended = title_rail(
                            ui,
                            "recommendations",
                            items,
                            &mut detail.recommendation_offset,
                            movement,
                            &mut self.art,
                            &self.network,
                            poster_width,
                        );
                    }
                    Load::Ready(_) => {
                        status(
                            ui,
                            "No recommendations are available for this title.",
                            false,
                        );
                    }
                    Load::Failed(error) => retry_recommendations = status(ui, error, true),
                    _ => loading(ui, "Loading recommendations…"),
                }
            });

        self.player_surface = if self.trailer.is_some() {
            extras.surface
        } else {
            player.as_ref().map(|player| (player.rect, player.clip))
        };
        if let Some(player) = &player {
            if player.stop {
                self.stop_playback();
            }
            if player.use_web_player {
                let server = self
                    .preferences
                    .chosen_server()
                    .unwrap_or(Server::Rozgarlelo);
                if let Some(playback) = &mut self.playback {
                    playback.source = Source::Embed(server);
                    playback.error = None;
                    self.web_player = None;
                }
            }
            if player.fullscreen {
                self.set_player_fullscreen(ui.ctx(), true);
            }
            if let Some((season, episode)) = player.restart {
                self.start_playback(&title, season, episode, ui.ctx());
            }
        }
        if extras.fullscreen {
            self.set_player_fullscreen(ui.ctx(), true);
        }
        if extras.close {
            self.stop_playback();
        }
        if let Some(trailer) = extras.selected {
            self.stop_playback();
            self.trailer = Some(TrailerPlayback {
                selected: trailer,
                error: None,
            });
            self.player_surface = None;
            ui.ctx().request_repaint();
        }
        if retry_recommendations {
            self.load_recommendations();
        }
        if let Some(next) = recommended {
            self.related_backstack.push(title);
            self.show_title(next);
        } else if retry_details {
            self.show_title(title);
        } else if let Some(season) = episodes.1 {
            self.select_season(season);
        } else if let Some((season, episode)) = episodes.0 {
            self.start_playback(&title, season, episode, ui.ctx());
            self.reveal_player = true;
        }
    }

    /// The website's title hero: artwork, centred logo, metadata, actions and overview.
    fn detail_hero(
        &mut self,
        ui: &mut Ui,
        title: &Title,
        logo: Option<Option<String>>,
        saved: bool,
        expanded: bool,
        play_label: &str,
    ) -> HeroActions {
        let mut actions = HeroActions::default();
        let width = ui.available_width();
        let compact = width < 820.0;
        let inset = f32::from(gutter(width));
        let column = (width - 2.0 * inset).min(700.0);
        let screen = ui.ctx().content_rect().height();
        let logo_texture = match &logo {
            Some(Some(url)) => self
                .art
                .get(&self.network, true, Some(url.clone()))
                .cloned(),
            _ => None,
        };
        let logo_failed = matches!(&logo, Some(Some(url)) if self.art.failed(url));
        let show_text = matches!(logo, Some(None)) || logo_failed;
        let logo_box = vec2(column.min(420.0), if compact { 96.0 } else { 140.0 });
        let logo_size = logo_texture.as_ref().map(|texture| {
            let size = texture.size_vec2();
            let scale = (logo_box.x / size.x).min(logo_box.y / size.y);
            size * scale
        });
        let name = centered_text(
            ui,
            title.name(),
            display(if compact { 36.0 } else { 50.0 }),
            TEXT,
            column,
            3,
        );
        let genres = title
            .genres
            .iter()
            .map(|genre| genre.name.as_str())
            .collect::<Vec<_>>()
            .join(" · ");
        let genres = centered_text(ui, &genres, FontId::proportional(15.0), MUTED, column, 1);
        let facts = detail_facts(ui, title, column);
        let overview_text = title.overview.as_deref().unwrap_or_default();
        let overview = centered_text(
            ui,
            overview_text,
            FontId::proportional(if compact { 15.0 } else { 17.0 }),
            Color32::from_rgb(180, 183, 192),
            column,
            if expanded { 60 } else { 3 },
        );
        let can_expand = expanded || overview.elided;
        let title_height = match logo_size {
            Some(size) => size.y,
            None if show_text => name.size().y,
            None => logo_box.y * 0.6,
        };
        let button_height = if compact { 46.0 } else { 52.0 };
        let mut block = title_height + 18.0;
        if !genres.is_empty() {
            block += genres.size().y + 8.0;
        }
        block += facts.size().y + 24.0 + button_height + 26.0 + overview.size().y;
        if can_expand {
            block += 30.0;
        }
        let top_space = NAV_HEIGHT + 56.0;
        let height = (screen * 0.8)
            .clamp(470.0, 800.0)
            .max(top_space + block + 70.0);
        let (hero, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
        let visible = ui.is_rect_visible(hero);
        let image = self
            .art
            .get(&self.network, visible, title.backdrop())
            .cloned();
        backdrop(ui.painter(), hero, image.as_ref());
        ui.painter()
            .rect_filled(hero, 0, Color32::from_black_alpha(40));

        let mut back = ui.new_child(
            UiBuilder::new()
                .id_salt("detail back")
                .max_rect(Rect::from_min_size(
                    hero.min + vec2(inset, NAV_HEIGHT + 12.0),
                    vec2(260.0, 32.0),
                ))
                .layout(Layout::left_to_right(Align::Center)),
        );
        let back_text = if self.related_backstack.is_empty() && self.page == Page::Home {
            "Back to home"
        } else {
            "Back"
        };
        actions.back = back_pill(&mut back, back_text);

        let available = hero.bottom() - 50.0 - (hero.top() + top_space);
        let mut y = hero.top() + top_space + ((available - block) / 2.0).max(0.0);
        let center = hero.center().x;
        let painter = ui.painter().clone();
        if let (Some(texture), Some(size)) = (&logo_texture, logo_size) {
            painter.image(
                texture.id(),
                Rect::from_min_size(pos2(center - size.x / 2.0, y), size),
                Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                Color32::WHITE,
            );
        } else if show_text {
            painter.galley(pos2(center, y), name, TEXT);
        }
        y += title_height + 18.0;
        if !genres.is_empty() {
            let height = genres.size().y;
            painter.galley(pos2(center, y), genres, MUTED);
            y += height + 8.0;
        }
        let facts_height = facts.size().y;
        painter.galley(pos2(center, y), facts, TEXT);
        y += facts_height + 24.0;
        let play_width = action_width(ui, play_label, button_height);
        let save_label = if saved {
            "In library"
        } else {
            "Add to library"
        };
        let save_width = action_width(ui, save_label, button_height);
        let left = center - (play_width + 12.0 + save_width) / 2.0;
        actions.play = action_button(
            ui,
            Rect::from_min_size(pos2(left, y), vec2(play_width, button_height)),
            "detail play",
            Icon::Play,
            play_label,
            true,
            !title.upcoming(),
        );
        actions.save = action_button(
            ui,
            Rect::from_min_size(
                pos2(left + play_width + 12.0, y),
                vec2(save_width, button_height),
            ),
            "detail save",
            if saved {
                Icon::BookmarkFilled
            } else {
                Icon::Bookmark
            },
            save_label,
            false,
            true,
        );
        y += button_height + 26.0;
        let overview_height = overview.size().y;
        painter.galley(pos2(center, y), overview, TEXT);
        y += overview_height + 8.0;
        if can_expand {
            let text = if expanded { "Show less" } else { "Read more" };
            let galley = painter.layout_no_wrap(text.to_owned(), semibold(14.0), TEXT);
            let rect = Rect::from_center_size(
                pos2(center, y + galley.size().y / 2.0),
                galley.size() + vec2(12.0, 6.0),
            );
            let response = ui.interact(rect, ui.make_persistent_id("read more"), Sense::click());
            painter.galley(rect.center() - galley.size() / 2.0, galley, TEXT);
            actions.expand = response.on_hover_cursor(CursorIcon::PointingHand).clicked();
        }
        if title.kind() == Kind::Tv || title.upcoming() {
            ui.add_space(12.0);
        }
        actions
    }
}

/// Year, rating and runtime or season count, with the website's small icons.
fn detail_facts(ui: &Ui, title: &Title, width: f32) -> std::sync::Arc<Galley> {
    let mut job = text::LayoutJob::default();
    let format = |font: FontId, color: Color32| text::TextFormat {
        font_id: font,
        color,
        ..Default::default()
    };
    let mut first = true;
    let mut fact = |job: &mut text::LayoutJob, icon: &str, value: &str, color: Color32| {
        if !first {
            job.append("     ", 0.0, format(FontId::proportional(15.0), MUTED));
        }
        first = false;
        job.append(icon, 0.0, format(FontId::proportional(14.0), color));
        job.append(value, 0.0, format(medium(15.5), color));
    };
    if !title.year().is_empty() {
        fact(&mut job, "", title.year(), SOFT_TEXT);
    }
    if let Some(rating) = title.rating() {
        fact(&mut job, "★ ", &rating, TEXT);
    }
    if title.kind() == Kind::Movie {
        if let Some(runtime) = title.runtime.filter(|minutes| *minutes > 0) {
            fact(&mut job, "", &format!("{runtime}m"), MUTED);
        }
    } else if let Some(seasons) = title.number_of_seasons.filter(|count| *count > 0) {
        let unit = if seasons == 1 { "Season" } else { "Seasons" };
        fact(&mut job, "", &format!("{seasons} {unit}"), MUTED);
    }
    if title.upcoming() {
        let date = title
            .premiere_date()
            .map(|date| format!("Coming {date}"))
            .unwrap_or_else(|| "Coming soon".to_owned());
        fact(&mut job, "", &date, TEXT);
    }
    job.wrap.max_width = width;
    job.halign = Align::Center;
    ui.painter().layout_job(job)
}

struct PlayerActions {
    rect: Rect,
    clip: Rect,
    restart: Option<(u32, u32)>,
    stop: bool,
    fullscreen: bool,
    use_web_player: bool,
}

fn server_name(index: usize) -> &'static str {
    index
        .checked_sub(1)
        .and_then(|index| Server::ALL.get(index))
        .map_or("Auto · Fastest server", |server| server.label())
}

/// The player below the hero while something plays.
#[allow(clippy::too_many_arguments)]
fn player_section(
    ui: &mut Ui,
    title: &Title,
    playback: Option<&Playback>,
    server: &mut usize,
    art: &mut Artwork,
    network: &Network,
    ready: bool,
    reveal: &mut bool,
    screen: f32,
) -> PlayerActions {
    let active = playback.map(|playback| playback.episode);
    let mut restart = None;
    let mut stop = false;
    let mut fullscreen = false;
    let mut use_web_player = false;
    let heading = ui
        .horizontal(|ui| {
            ui.set_width(ui.available_width());
            section_heading(ui, "Now playing", 22.0);
            if let (Some((season, episode)), Kind::Tv) = (active, title.kind()) {
                ui.label(
                    RichText::new(format!("Season {season} · Episode {episode}"))
                        .size(15.0)
                        .color(MUTED),
                );
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                stop = pill(ui, "Stop", false, 32.0, 13.0).clicked();
                fullscreen = pill(ui, "Fullscreen", false, 32.0, 13.0)
                    .on_hover_text("Fill the display with the player")
                    .clicked();
                screen_cast::button(ui);
                let previous = *server;
                ComboBox::from_id_salt("watch server")
                    .width(200.0)
                    .selected_text(server_name(*server))
                    .show_ui(ui, |ui| {
                        for index in 0..=Server::ALL.len() {
                            ui.selectable_value(server, index, server_name(index));
                        }
                    });
                if previous != *server {
                    // Switch straight away, carrying on from the same position.
                    restart = active;
                }
                match playback.map(|state| &state.source) {
                    Some(Source::Direct { media, .. }) if ready => {
                        ui.label(
                            RichText::new(format!("Ad-free · {}", media.server.short_label()))
                                .font(semibold(12.5))
                                .color(SOFT_TEXT),
                        );
                    }
                    Some(Source::Embed(_)) if ready => {
                        ui.label(
                            RichText::new("Web player · Vortex Shield on")
                                .font(semibold(12.5))
                                .color(SOFT_TEXT),
                        );
                    }
                    _ => {}
                }
            });
        })
        .response
        .rect;
    ui.add_space(14.0);
    let available = ui.available_width();
    let max_height = (screen - NAV_HEIGHT - 140.0).max(260.0);
    let width = available.min(max_height * 16.0 / 9.0);
    let (row, _) = ui.allocate_exact_size(vec2(available, width * 9.0 / 16.0), Sense::hover());
    let rect = Rect::from_center_size(row.center(), vec2(width, width * 9.0 / 16.0));
    if std::mem::take(reveal) {
        ui.scroll_to_rect(
            Rect::from_min_max(heading.min - vec2(0.0, NAV_HEIGHT + 8.0), rect.max),
            Some(Align::Min),
        );
    }
    let painter = ui.painter().clone();
    painter.rect_filled(rect, 16, Color32::BLACK);
    if !ready {
        if let Some(image) = art.get(network, ui.is_rect_visible(rect), title.backdrop()) {
            cover(&painter, rect, image, 16);
        }
        painter.rect_filled(rect, 16, Color32::from_black_alpha(185));
        if let Some(state) = playback
            && let Some(error) = state.error.as_deref()
        {
            let controls =
                Rect::from_center_size(rect.center(), vec2((width - 32.0).min(480.0), 130.0));
            let mut child = ui.new_child(
                UiBuilder::new()
                    .id_salt("player status")
                    .max_rect(controls)
                    .layout(Layout::top_down(Align::Center)),
            );
            if status(&mut child, error, true) {
                restart = active;
            }
            if !matches!(state.source, Source::Embed(_)) {
                child.add_space(6.0);
                use_web_player = pill(
                    &mut child,
                    "Use web player (Vortex Shield)",
                    false,
                    32.0,
                    13.0,
                )
                .on_hover_text("Plays the server's own page, with ads blocked by Vortex Shield")
                .clicked();
            }
        } else if let Some(state) = playback {
            let message = if matches!(state.source, Source::Resolving(_)) {
                "Finding the fastest ad-free stream…"
            } else {
                "Starting player…"
            };
            let controls = Rect::from_center_size(rect.center(), vec2(330.0, 36.0));
            let mut child = ui.new_child(
                UiBuilder::new()
                    .id_salt("player startup")
                    .max_rect(controls)
                    .layout(Layout::left_to_right(Align::Center)),
            );
            loading(&mut child, message);
        }
    }
    painter.rect_stroke(
        rect,
        16,
        Stroke::new(1.0_f32, Color32::from_white_alpha(14)),
        StrokeKind::Inside,
    );
    PlayerActions {
        rect: rect.shrink(1.0),
        clip: ui.clip_rect(),
        restart,
        stop,
        fullscreen,
        use_web_player,
    }
}

/// Seasons and the selected season's episodes. Returns an episode to play and a season to show.
fn episodes_section(
    ui: &mut Ui,
    detail: &Detail,
    art: &mut Artwork,
    network: &Network,
    active: Option<(u32, u32)>,
) -> (Option<(u32, u32)>, Option<u32>) {
    let title = detail.title();
    let mut play = None;
    let mut choose = None;
    // Like the website, list specials only when a show has nothing else.
    let mut seasons: Vec<_> = title
        .seasons
        .iter()
        .filter(|season| season.episode_count > 0 && season.season_number > 0)
        .collect();
    if seasons.is_empty() {
        seasons = title
            .seasons
            .iter()
            .filter(|season| season.episode_count > 0)
            .collect();
    }
    if seasons.is_empty() {
        return (None, None);
    }
    section_heading(ui, &format!("Seasons ({})", seasons.len()), 22.0);
    ui.add_space(14.0);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(10.0, 10.0);
        for season in &seasons {
            let selected = detail.season == Some(season.season_number);
            if pill(ui, &season.name, selected, 36.0, 14.0).clicked() && !selected {
                choose = Some(season.season_number);
            }
        }
    });
    ui.add_space(30.0);
    let season_name = detail
        .season
        .and_then(|number| seasons.iter().find(|season| season.season_number == number))
        .map(|season| season.name.clone())
        .unwrap_or_default();
    match (&detail.episodes, detail.season) {
        (Load::Ready(episodes), Some(season)) if !episodes.is_empty() => {
            ui.horizontal(|ui| {
                section_heading(ui, &format!("Episodes ({})", episodes.len()), 22.0);
                ui.label(RichText::new(season_name).size(15.0).color(MUTED));
            });
            ui.add_space(16.0);
            let gap = 16.0;
            let width = ui.available_width();
            let columns = ((width + gap) / (300.0 + gap)).floor().clamp(1.0, 4.0) as usize;
            let card = ((width - gap * (columns - 1) as f32) / columns as f32).floor();
            let height = card * 9.0 / 16.0 + 112.0;
            ui.spacing_mut().item_spacing = vec2(gap, gap);
            visible_grid(ui, episodes, columns, height, gap, |ui, episode| {
                let key = (season, episode.episode_number);
                if episode_card(ui, art, network, episode, card, active == Some(key)) {
                    play = Some(key);
                }
            });
        }
        (Load::Loading(_), _) => loading(ui, "Loading episodes…"),
        (Load::Failed(error), current) => {
            if status(ui, error, true) {
                choose = current;
            }
        }
        _ => {
            status(ui, "No episodes are available.", false);
        }
    }
    (play, choose)
}

#[derive(Default)]
struct ExtraActions {
    selected: Option<Trailer>,
    surface: Option<(Rect, Rect)>,
    close: bool,
    fullscreen: bool,
}

/// "Trailers and clips" and "Cast", as on the website's title page.
fn detail_extras(
    ui: &mut Ui,
    detail: &Detail,
    art: &mut Artwork,
    network: &Network,
    active: Option<&TrailerPlayback>,
    ready: bool,
) -> ExtraActions {
    let mut actions = ExtraActions::default();
    let Load::Ready(details) = &detail.metadata else {
        return actions;
    };
    let width = ui.available_width();
    if let Some(videos) = details
        .videos
        .as_ref()
        .filter(|videos| !videos.results.is_empty())
    {
        let heading = ui.cursor().min;
        detail_rail(ui, "trailers", "Trailers and clips", 272.0, |ui| {
            for trailer in &videos.results {
                if trailer_card(ui, art, network, trailer) {
                    actions.selected = Some(trailer.clone());
                }
            }
        });
        if actions.selected.is_some() && heading.y < ui.clip_rect().top() + NAV_HEIGHT {
            ui.scroll_to_rect(
                Rect::from_min_size(heading - vec2(0.0, NAV_HEIGHT + 8.0), vec2(1.0, 1.0)),
                Some(Align::Min),
            );
        }
        if let Some(active) = active {
            ui.add_space(14.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                ui.label(label(&active.selected.name, 16.0));
                actions.close = pill(ui, "Close trailer", false, 30.0, 13.0).clicked();
                actions.fullscreen = pill(ui, "Fullscreen", false, 30.0, 13.0).clicked();
                if pill(ui, "Open on YouTube ↗", false, 30.0, 13.0).clicked() {
                    ui.ctx()
                        .open_url(OpenUrl::new_tab(active.selected.watch_url()));
                }
            });
            ui.add_space(8.0);
            let trailer_width = width.min(1100.0);
            let (rect, _) = ui.allocate_exact_size(
                vec2(trailer_width, trailer_width * 9.0 / 16.0),
                Sense::hover(),
            );
            let clip = ui.clip_rect();
            ui.painter().rect(
                rect,
                16,
                Color32::BLACK,
                Stroke::new(1.0_f32, BORDER),
                StrokeKind::Inside,
            );
            actions.surface = Some((rect.shrink(1.0), clip));
            if !ready {
                let mut overlay = ui.new_child(
                    UiBuilder::new()
                        .id_salt("trailer status")
                        .max_rect(Rect::from_center_size(
                            rect.center(),
                            vec2(trailer_width.min(420.0), 40.0),
                        ))
                        .layout(Layout::top_down(Align::Center)),
                );
                if let Some(error) = &active.error {
                    if status(&mut overlay, error, true) {
                        actions.selected = Some(active.selected.clone());
                    }
                } else {
                    loading(&mut overlay, "Loading trailer…");
                }
            }
        }
        ui.add_space(40.0);
    }
    if let Some(credits) = details
        .credits
        .as_ref()
        .filter(|credits| !credits.cast.is_empty())
    {
        detail_rail(ui, "cast", "Cast", 150.0, |ui| {
            for member in &credits.cast {
                cast_card(ui, art, network, member);
            }
        });
        ui.add_space(40.0);
    }
    actions
}

fn detail_rail(ui: &mut Ui, key: &str, name: &str, tile_width: f32, draw: impl FnOnce(&mut Ui)) {
    let id = ui.make_persistent_id(key);
    let offset = ui
        .ctx()
        .data(|data| data.get_temp::<f32>(id))
        .unwrap_or(0.0);
    let (_, movement) = row_header(ui, name, false, true, offset);
    ui.add_space(16.0);
    let row = horizontal_rail(ui, offset, movement, tile_width + 16.0)
        .id_salt(id)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.x = 16.0;
            ui.horizontal_top(draw);
        });
    if row.state.offset.x != offset {
        ui.ctx()
            .data_mut(|data| data.insert_temp(id, row.state.offset.x));
    }
}

fn trailer_card(ui: &mut Ui, art: &mut Artwork, network: &Network, trailer: &Trailer) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(272.0, 153.0), Sense::click());
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, &trailer.name));
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        let active = response.hovered() || response.has_focus();
        painter.rect_filled(rect, 12, CARD);
        if let Some(image) = art.get(network, true, Some(trailer.thumbnail())) {
            cover(painter, rect, image, 12);
        }
        fade(
            painter,
            Rect::from_min_max(pos2(rect.left(), rect.center().y - 10.0), rect.max),
            [
                Color32::TRANSPARENT,
                Color32::TRANSPARENT,
                Color32::from_black_alpha(220),
                Color32::from_black_alpha(220),
            ],
        );
        let button = Rect::from_center_size(rect.center() - vec2(0.0, 8.0), vec2(44.0, 44.0));
        painter.rect_filled(
            button,
            10,
            if active {
                Color32::WHITE
            } else {
                Color32::from_rgb(236, 236, 240)
            },
        );
        play_icon(painter, button.center() + vec2(1.0, 0.0), 16.0, INK);
        let text = fitted_text(
            ui,
            &trailer.name,
            semibold(13.0),
            TEXT,
            rect.width() - 24.0,
            1,
        );
        ui.painter()
            .galley(pos2(rect.left() + 12.0, rect.bottom() - 26.0), text, TEXT);
        if active {
            ui.painter().rect_stroke(
                rect,
                12,
                Stroke::new(1.0_f32, Color32::from_white_alpha(70)),
                StrokeKind::Inside,
            );
        }
    }
    response
        .on_hover_text(format!("{} · {}", trailer.kind, trailer.name))
        .on_hover_cursor(CursorIcon::PointingHand)
        .clicked()
}

fn cast_card(ui: &mut Ui, art: &mut Artwork, network: &Network, member: &catalog::CastMember) {
    let (rect, response) = ui.allocate_exact_size(vec2(150.0, 262.0), Sense::hover());
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        painter.rect_filled(rect, 14, PANEL);
        let portrait = Rect::from_min_size(rect.min, vec2(150.0, 200.0));
        painter.rect_filled(
            portrait,
            CornerRadius {
                nw: 14,
                ne: 14,
                sw: 0,
                se: 0,
            },
            CARD,
        );
        if let Some(image) = art.get(network, true, member.portrait()) {
            let source = image.size_vec2();
            let target = portrait.width() / portrait.height();
            let ratio = source.x / source.y;
            let uv = if ratio > target {
                vec2(target / ratio, 1.0)
            } else {
                vec2(1.0, ratio / target)
            };
            painter.add(
                egui::epaint::RectShape::filled(
                    portrait,
                    CornerRadius {
                        nw: 14,
                        ne: 14,
                        sw: 0,
                        se: 0,
                    },
                    Color32::WHITE,
                )
                .with_texture(image.id(), Rect::from_center_size(pos2(0.5, 0.5), uv)),
            );
        }
        let name = fitted_text(ui, &member.name, strong(13.5), TEXT, 130.0, 1);
        ui.painter().galley(
            pos2(rect.left() + 10.0, portrait.bottom() + 12.0),
            name,
            TEXT,
        );
        if let Some(role) = member.character.as_deref() {
            let text = fitted_text(ui, role, FontId::proportional(12.5), MUTED, 130.0, 1);
            ui.painter().galley(
                pos2(rect.left() + 10.0, portrait.bottom() + 32.0),
                text,
                MUTED,
            );
        }
    }
    response.on_hover_text(
        member
            .character
            .as_deref()
            .filter(|role| !role.is_empty())
            .map(|role| format!("{} as {role}", member.name))
            .unwrap_or_else(|| member.name.clone()),
    );
}

fn loading(ui: &mut Ui, message: &str) {
    ui.horizontal(|ui| {
        ui.add(Spinner::new().color(MUTED).size(16.0));
        ui.label(muted(message));
    });
}

fn status(ui: &mut Ui, message: &str, retry: bool) -> bool {
    surface(12, 14)
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(message).size(14.0).color(SOFT_TEXT));
                retry && pill(ui, "Try again", true, 30.0, 13.0).clicked()
            })
            .inner
        })
        .inner
}

fn poster_grid(
    ui: &mut Ui,
    art: &mut Artwork,
    network: &Network,
    titles: &[Title],
    preferred_width: f32,
) -> Option<Title> {
    let available = ui.available_width();
    let gap = 16.0;
    ui.spacing_mut().item_spacing = vec2(gap, 20.0);
    let columns = ((available + gap) / (preferred_width + gap))
        .floor()
        .max(1.0) as usize;
    let width = ((available - (columns - 1) as f32 * gap) / columns as f32)
        .min(preferred_width + 40.0)
        .floor();
    let mut selected = None;
    visible_grid(
        ui,
        titles,
        columns,
        width * 1.5 + CARD_TEXT,
        24.0,
        |ui, title| {
            if poster(ui, art, network, title, width) {
                selected = Some(title.clone());
            }
        },
    );
    selected
}

/// A horizontally scrolling row of posters, as in the website's media rows.
#[allow(clippy::too_many_arguments)]
fn title_rail(
    ui: &mut Ui,
    salt: impl std::hash::Hash,
    titles: &[Title],
    offset: &mut f32,
    movement: f32,
    art: &mut Artwork,
    network: &Network,
    width: f32,
) -> Option<Title> {
    let mut selected = None;
    let row = horizontal_rail(ui, *offset, movement, width + 16.0)
        .id_salt(salt)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.x = 16.0;
            ui.horizontal_top(|ui| {
                for title in titles.iter().take(20) {
                    if poster(ui, art, network, title, width) {
                        selected = Some(title.clone());
                    }
                }
            });
        });
    *offset = row.state.offset.x;
    selected
}

/// Room under a poster for its title and year.
const CARD_TEXT: f32 = 52.0;

/// The website's media card: poster, rating badge, hover overlay, then title and year.
fn poster(ui: &mut Ui, art: &mut Artwork, network: &Network, title: &Title, width: f32) -> bool {
    let height = width * 1.5;
    let (rect, response) = ui.allocate_exact_size(vec2(width, height + CARD_TEXT), Sense::click());
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, title.name()));
    if ui.is_rect_visible(rect) {
        let picture = Rect::from_min_size(rect.min, vec2(width, height));
        let painter = ui.painter();
        let active = response.hovered() || response.has_focus();
        let upcoming = title.upcoming();
        painter.rect_filled(picture, 12, CARD);
        if let Some(image) = art.get(network, true, title.poster()) {
            cover(painter, picture, image, 12);
        } else {
            let name = fitted_text(ui, title.name(), semibold(13.0), MUTED, width - 24.0, 3);
            ui.painter()
                .galley(picture.center() - name.size() / 2.0, name, MUTED);
        }
        let painter = ui.painter();
        let badge = |text: &str, right: bool| {
            let galley = painter.layout_no_wrap(text.to_owned(), semibold(12.0), Color32::WHITE);
            let size = vec2(galley.size().x + 16.0, 24.0);
            let origin = if right {
                pos2(picture.right() - 8.0 - size.x, picture.top() + 8.0)
            } else {
                picture.min + vec2(8.0, 8.0)
            };
            let rect = Rect::from_min_size(origin, size);
            painter.rect_filled(rect, 8, Color32::from_black_alpha(178));
            painter.galley(rect.center() - galley.size() / 2.0, galley, Color32::WHITE);
        };
        if let Some(rating) = title.rating() {
            badge(&format!("★ {rating}"), true);
        }
        if upcoming {
            badge("Coming soon", false);
        }
        if active {
            fade(
                painter,
                Rect::from_min_max(pos2(picture.left(), picture.center().y), picture.max),
                [
                    Color32::TRANSPARENT,
                    Color32::TRANSPARENT,
                    Color32::from_black_alpha(225),
                    Color32::from_black_alpha(225),
                ],
            );
            painter.text(
                pos2(picture.left() + 12.0, picture.bottom() - 21.0),
                Align2::LEFT_CENTER,
                "View details",
                semibold(13.0),
                Color32::WHITE,
            );
            let play =
                Rect::from_min_size(picture.right_bottom() - vec2(44.0, 38.0), vec2(34.0, 34.0));
            painter.rect_filled(play, 9, Color32::WHITE);
            play_icon(painter, play.center() + vec2(1.0, 0.0), 13.0, INK);
            painter.rect_stroke(
                picture,
                12,
                Stroke::new(1.0_f32, Color32::from_white_alpha(60)),
                StrokeKind::Inside,
            );
        }
        let name = fitted_text(ui, title.name(), semibold(15.0), TEXT, width - 4.0, 1);
        ui.painter()
            .galley(pos2(rect.left() + 2.0, picture.bottom() + 10.0), name, TEXT);
        if !title.year().is_empty() {
            ui.painter().text(
                pos2(rect.left() + 2.0, picture.bottom() + 31.0),
                Align2::LEFT_TOP,
                title.year(),
                FontId::proportional(13.0),
                MUTED,
            );
        }
    }
    response.on_hover_cursor(CursorIcon::PointingHand).clicked()
}

/// A "Continue watching" card: artwork with progress, then the title and where it was left.
fn history_card(
    ui: &mut Ui,
    art: &mut Artwork,
    network: &Network,
    entry: &HistoryEntry,
    width: f32,
) -> (bool, bool) {
    let title = &entry.title;
    let image_height = width * 9.0 / 16.0;
    let (rect, response) = ui.allocate_exact_size(vec2(width, image_height + 62.0), Sense::click());
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, title.name()));
    let picture = Rect::from_min_size(rect.min, vec2(width, image_height));
    let close = Rect::from_min_size(picture.right_top() + vec2(-38.0, 8.0), vec2(30.0, 30.0));
    let close_response = ui.interact(close, ui.make_persistent_id("remove"), Sense::click());
    close_response.widget_info(|| {
        WidgetInfo::labeled(WidgetType::Button, true, "Remove from Continue watching")
    });
    if ui.is_rect_visible(rect) {
        let active = response.hovered() || response.has_focus() || close_response.hovered();
        let painter = ui.painter();
        painter.rect_filled(picture, 14, CARD);
        if let Some(image) = art.get(network, true, title.backdrop().or_else(|| title.poster())) {
            cover(painter, picture, image, 14);
        }
        fade(
            painter,
            Rect::from_min_max(pos2(picture.left(), picture.center().y), picture.max),
            [
                Color32::TRANSPARENT,
                Color32::TRANSPARENT,
                Color32::from_black_alpha(200),
                Color32::from_black_alpha(200),
            ],
        );
        let badge = if title.kind() == Kind::Tv {
            format!("S{} · E{}", entry.season, entry.episode)
        } else {
            "Movie".to_owned()
        };
        let galley = painter.layout_no_wrap(badge, semibold(12.0), Color32::WHITE);
        let badge = Rect::from_min_size(
            picture.left_bottom() + vec2(10.0, -36.0),
            galley.size() + vec2(16.0, 8.0),
        );
        painter.rect_filled(badge, 8, Color32::from_black_alpha(178));
        painter.galley(badge.center() - galley.size() / 2.0, galley, Color32::WHITE);
        if entry.duration > 0.0 && entry.position > 0.0 {
            let progress = (entry.position / entry.duration).clamp(0.0, 1.0) as f32;
            let bar = Rect::from_min_size(
                picture.left_bottom() + vec2(10.0, -10.0),
                vec2(width - 20.0, 4.0),
            );
            painter.rect_filled(bar, 2, Color32::from_white_alpha(60));
            painter.rect_filled(
                Rect::from_min_size(bar.min, vec2(bar.width() * progress, 4.0)),
                2,
                Color32::WHITE,
            );
        }
        if active {
            let play = Rect::from_center_size(picture.center(), vec2(48.0, 48.0));
            painter.rect_filled(play, 12, Color32::WHITE);
            play_icon(painter, play.center() + vec2(1.0, 0.0), 18.0, INK);
            painter.circle_filled(
                close.center(),
                15.0,
                if close_response.hovered() {
                    Color32::from_rgb(220, 38, 38)
                } else {
                    Color32::from_black_alpha(190)
                },
            );
            draw_icon(painter, Icon::Close, close.center(), 14.0, Color32::WHITE);
        }
        let name = fitted_text(ui, title.name(), strong(15.5), TEXT, width - 4.0, 1);
        ui.painter()
            .galley(pos2(rect.left() + 2.0, picture.bottom() + 10.0), name, TEXT);
        let mut meta = vec![title.kind().label().to_owned()];
        if entry.duration > 0.0 && entry.position > 0.0 {
            let left = ((entry.duration - entry.position) / 60.0).round().max(0.0);
            meta.push(format!("{left} min left"));
        } else if !title.year().is_empty() {
            meta.push(title.year().to_owned());
        }
        ui.painter().text(
            pos2(rect.left() + 2.0, picture.bottom() + 33.0),
            Align2::LEFT_TOP,
            meta.join(" · "),
            FontId::proportional(13.0),
            MUTED,
        );
    }
    let removed = close_response
        .on_hover_cursor(CursorIcon::PointingHand)
        .clicked();
    let opened = response.on_hover_cursor(CursorIcon::PointingHand).clicked();
    (opened && !removed, removed)
}

fn episode_card(
    ui: &mut Ui,
    art: &mut Artwork,
    network: &Network,
    episode: &Episode,
    width: f32,
    active: bool,
) -> bool {
    let image_height = width * 9.0 / 16.0;
    let (rect, response) =
        ui.allocate_exact_size(vec2(width, image_height + 112.0), Sense::click());
    response.widget_info(|| WidgetInfo::selected(WidgetType::Button, true, active, &episode.name));
    if ui.is_rect_visible(rect) {
        let hovered = response.hovered() || response.has_focus();
        let painter = ui.painter();
        painter.rect(
            rect,
            14,
            if hovered { HOVER } else { PANEL },
            Stroke::new(
                1.0_f32,
                if active {
                    Color32::WHITE
                } else {
                    Color32::from_white_alpha(10)
                },
            ),
            StrokeKind::Inside,
        );
        let picture = Rect::from_min_size(rect.min, vec2(width, image_height));
        let top = CornerRadius {
            nw: 14,
            ne: 14,
            sw: 0,
            se: 0,
        };
        painter.rect_filled(picture, top, CARD);
        if let Some(image) = art.get(network, true, episode.still()) {
            let source = image.size_vec2();
            let target = picture.width() / picture.height();
            let ratio = source.x / source.y;
            let uv = if ratio > target {
                vec2(target / ratio, 1.0)
            } else {
                vec2(1.0, ratio / target)
            };
            painter.add(
                egui::epaint::RectShape::filled(picture, top, Color32::WHITE)
                    .with_texture(image.id(), Rect::from_center_size(pos2(0.5, 0.5), uv)),
            );
        }
        if hovered || active {
            painter.rect_filled(picture, top, Color32::from_black_alpha(70));
            let play = Rect::from_center_size(picture.center(), vec2(46.0, 46.0));
            painter.rect_filled(play, 12, Color32::WHITE);
            play_icon(painter, play.center() + vec2(1.0, 0.0), 17.0, INK);
        }
        let number = if active {
            format!("E{} · Playing", episode.episode_number)
        } else {
            format!("E{}", episode.episode_number)
        };
        let galley = painter.layout_no_wrap(number, semibold(12.0), Color32::WHITE);
        let badge = Rect::from_min_size(
            picture.left_bottom() + vec2(10.0, -32.0),
            galley.size() + vec2(14.0, 8.0),
        );
        painter.rect_filled(badge, 7, Color32::from_black_alpha(190));
        painter.galley(badge.center() - galley.size() / 2.0, galley, Color32::WHITE);
        let x = rect.left() + 14.0;
        let available = width - 28.0;
        ui.painter().galley(
            pos2(x, picture.bottom() + 12.0),
            fitted_text(ui, &episode.name, strong(15.0), TEXT, available, 1),
            TEXT,
        );
        if let Some(text) = episode.overview.as_deref() {
            ui.painter().galley(
                pos2(x, picture.bottom() + 36.0),
                fitted_text(ui, text, FontId::proportional(13.0), MUTED, available, 2),
                MUTED,
            );
        }
        if let Some(date) = episode.air_date.as_deref() {
            ui.painter().text(
                pos2(x, rect.bottom() - 14.0),
                Align2::LEFT_BOTTOM,
                date,
                FontId::proportional(12.0),
                MUTED,
            );
        }
    }
    response
        .on_hover_text(&episode.name)
        .on_hover_cursor(CursorIcon::PointingHand)
        .clicked()
}

impl Vortex {
    fn start_playback(&mut self, title: &Title, season: u32, episode: u32, ctx: &Context) {
        if let Some(premiere) = premiere_notice(title) {
            self.coming_soon = Some(premiere);
            ctx.request_repaint();
            return;
        }
        if self.trailer.is_some() {
            self.stop_playback();
            self.player_surface = None;
        }
        let previous = self
            .history
            .iter()
            .position(|entry| entry.title.key() == title.key())
            .map(|index| self.history.remove(index))
            .filter(|entry| entry.season == season && entry.episode == episode);
        let resume = previous.as_ref().map_or(0.0, HistoryEntry::resume_point);
        self.history.insert(
            0,
            HistoryEntry {
                title: title.clone(),
                season,
                episode,
                timestamp: u64::try_from(
                    time::OffsetDateTime::now_utc().unix_timestamp_nanos() / 1_000_000,
                )
                .unwrap_or_default(),
                position: previous.as_ref().map_or(0.0, |entry| entry.position),
                duration: previous.as_ref().map_or(0.0, |entry| entry.duration),
            },
        );
        self.history.truncate(20);
        self.history_offset = 0.0;
        self.playback = Some(Playback {
            title: title.clone(),
            episode: (season, episode),
            target: playback_target(title, season, episode),
            source: Source::Resolving(0),
            error: None,
            resume,
            failed: Vec::new(),
        });
        self.find_stream(ctx);
        ctx.request_repaint();
    }

    /// Looks for an ad-free stream for the current playback on a worker thread, or opens the
    /// server's web player when direct playback is turned off.
    fn find_stream(&mut self, ctx: &Context) {
        let token = self.token();
        let chosen = self.preferences.chosen_server();
        let direct = self.preferences.direct_playback;
        let Some(playback) = &mut self.playback else {
            return;
        };
        playback.error = None;
        // The old video stops at once instead of playing on while the next one loads.
        self.web_player = None;
        if !direct {
            playback.source = Source::Embed(chosen.unwrap_or(Server::Rozgarlelo));
            return;
        }
        playback.source = Source::Resolving(token);
        let (extractor, sender, ctx) = (
            Arc::clone(&self.extractor),
            self.resolved_sender.clone(),
            ctx.clone(),
        );
        let (target, failed) = (playback.target, playback.failed.clone());
        thread::spawn(move || {
            let result = extractor.resolve(target, chosen, &failed);
            let _ = sender.send((token, result));
            ctx.request_repaint();
        });
    }

    fn open_direct(&mut self, media: Media, ctx: &Context) {
        let has_next = self.next_episode().is_some();
        let Some(playback) = &mut self.playback else {
            return;
        };
        let title = playback.title.name().to_owned();
        let name = if playback.title.kind() == Kind::Tv {
            let (season, episode) = playback.episode;
            let episode_name = self
                .detail
                .as_ref()
                .filter(|detail| detail.season == Some(season))
                .and_then(|detail| match &detail.episodes {
                    Load::Ready(episodes) => episodes
                        .iter()
                        .find(|item| item.episode_number == episode)
                        .map(|item| item.name.clone()),
                    _ => None,
                })
                .filter(|name| !name.is_empty());
            match episode_name {
                Some(episode_name) => format!("{title} · S{season} E{episode} · {episode_name}"),
                None => format!("{title} · S{season} E{episode}"),
            }
        } else {
            title
        };
        match stream_server::server() {
            Ok(server) => {
                let page = server.open(
                    &media,
                    &stream_server::PlayerOptions {
                        title: name,
                        resume: playback.resume,
                        has_next,
                        autoplay_next: self.preferences.autoplay_next,
                    },
                );
                playback.source = Source::Direct { page, media };
                playback.error = None;
            }
            Err(error) => playback.error = Some(error),
        }
        ctx.request_repaint();
    }

    /// The episode after the one playing: the next in its season, else the next season's first.
    fn next_episode(&self) -> Option<(u32, u32)> {
        let playback = self.playback.as_ref()?;
        if playback.title.kind() != Kind::Tv {
            return None;
        }
        let (season, episode) = playback.episode;
        let detail = self
            .detail
            .as_ref()
            .filter(|detail| detail.summary.key() == playback.title.key())?;
        if detail.season == Some(season)
            && let Load::Ready(episodes) = &detail.episodes
            && let Some(next) = episodes
                .iter()
                .map(|item| item.episode_number)
                .filter(|number| *number > episode)
                .min()
        {
            return Some((season, next));
        }
        let seasons = &detail.title().seasons;
        let current_count = seasons
            .iter()
            .find(|item| item.season_number == season)
            .map_or(0, |item| item.episode_count);
        if episode < current_count {
            return Some((season, episode + 1));
        }
        seasons
            .iter()
            .filter(|item| item.season_number > season && item.episode_count > 0)
            .map(|item| item.season_number)
            .min()
            .map(|next| (next, 1))
    }

    fn handle_player_events(&mut self, events: Vec<PlayerEvent>, ctx: &Context) {
        for event in events {
            match event {
                PlayerEvent::Progress { position, duration } => {
                    let Some(playback) = &mut self.playback else {
                        continue;
                    };
                    playback.resume = position;
                    let key = playback.title.key();
                    let (season, episode) = playback.episode;
                    if let Some(entry) = self.history.iter_mut().find(|entry| {
                        entry.title.key() == key
                            && entry.season == season
                            && entry.episode == episode
                    }) {
                        entry.position = position;
                        entry.duration = duration;
                    }
                }
                PlayerEvent::Playing => {}
                PlayerEvent::Ended => {
                    if let Some(playback) = &mut self.playback {
                        playback.resume = 0.0;
                    }
                }
                PlayerEvent::Next => {
                    let next = self.next_episode();
                    let title = self
                        .playback
                        .as_ref()
                        .map(|playback| playback.title.clone());
                    if let (Some((season, episode)), Some(title)) = (next, title) {
                        if self
                            .detail
                            .as_ref()
                            .is_some_and(|d| d.season != Some(season))
                        {
                            self.select_season(season);
                        }
                        self.start_playback(&title, season, episode, ctx);
                    }
                }
                PlayerEvent::Fullscreen => {
                    self.set_player_fullscreen(ctx, !self.player_fullscreen);
                }
                PlayerEvent::Escape => {
                    if self.player_fullscreen {
                        self.set_player_fullscreen(ctx, false);
                    }
                }
                PlayerEvent::Error {
                    message,
                    position,
                    retry,
                } => {
                    let auto = self.preferences.chosen_server().is_none();
                    let Some(playback) = &mut self.playback else {
                        continue;
                    };
                    if position > 0.0 {
                        playback.resume = position;
                    }
                    let Source::Direct { media, .. } = &playback.source else {
                        continue;
                    };
                    let media = media.clone();
                    if !retry {
                        playback.error = Some(message);
                        self.web_player = None;
                        continue;
                    }
                    // Another CDN mirror of the same server first, then (on Auto) the next server.
                    if let Some(alternate) = self.extractor.alternate(&media.embed_url, &media.url)
                    {
                        self.web_player = None;
                        self.open_direct(alternate, ctx);
                    } else {
                        self.extractor.invalidate(&media);
                        if auto {
                            playback.failed.push(media.server);
                            self.find_stream(ctx);
                        } else {
                            playback.error = Some(format!(
                                "{message} Try Auto or another server, or use the web player."
                            ));
                            self.web_player = None;
                        }
                    }
                }
            }
        }
    }

    fn stop_playback(&mut self) {
        self.web_player = None;
        self.playback = None;
        self.trailer = None;
    }

    fn coming_soon_dialog(&mut self, ctx: &Context) {
        let Some((name, date)) = &self.coming_soon else {
            return;
        };
        let id = Id::new("upcoming release");
        let response = Modal::new(id)
            .area(Modal::default_area(id).fade_in(false))
            .backdrop_color(Color32::from_black_alpha(170))
            .frame(
                Frame::new()
                    .fill(PANEL)
                    .stroke(Stroke::new(1.0_f32, BORDER))
                    .corner_radius(16)
                    .inner_margin(Margin::symmetric(22, 16)),
            )
            .show(ctx, |ui| {
                ui.set_max_width(370.0);
                ui.set_min_width(340.0);
                ui.vertical_centered(|ui| {
                    ui.add_space(10.0);
                    ui.label(label("Coming soon", 29.0));
                    ui.label(label(name, 20.0));
                    let message = date
                        .as_ref()
                        .map(|date| format!("Scheduled for {date}"))
                        .unwrap_or_else(|| "Release date to be announced".to_owned());
                    ui.label(muted(message));
                    ui.add_space(8.0);
                    button(ui, "OK", true).clicked()
                })
                .inner
            });
        if response.inner || response.should_close() {
            self.coming_soon = None;
        }
    }

    fn set_player_fullscreen(&mut self, ctx: &Context, fullscreen: bool) {
        self.player_fullscreen = fullscreen;
        ctx.send_viewport_cmd(ViewportCommand::Fullscreen(fullscreen));
        ctx.request_repaint();
    }

    fn fullscreen_player(&mut self, ctx: &Context, frame: &eframe::Frame) {
        if ctx.input(|input| input.key_pressed(Key::Escape) || input.key_pressed(Key::F11))
            || (self.playback.is_none() && self.trailer.is_none())
        {
            self.set_player_fullscreen(ctx, false);
            return;
        }
        let mut close = false;
        TopBottomPanel::top("fullscreen player controls")
            .frame(
                Frame::new()
                    .fill(PANEL)
                    .inner_margin(Margin::symmetric(14, 5)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    close = ui.button("Exit fullscreen").clicked();
                    screen_cast::button(ui);
                });
            });
        if close {
            self.set_player_fullscreen(ctx, false);
            return;
        }
        CentralPanel::default()
            .frame(Frame::NONE.fill(BACKGROUND))
            .show(ctx, |ui| {
                let rect = ui.max_rect();
                self.player_surface = Some((rect, ui.clip_rect()));
                if let Some(error) = self
                    .playback
                    .as_ref()
                    .and_then(|video| video.error.as_deref())
                    .or_else(|| {
                        self.trailer
                            .as_ref()
                            .and_then(|video| video.error.as_deref())
                    })
                {
                    status(ui, error, false);
                } else if self
                    .playback
                    .as_ref()
                    .is_some_and(|video| matches!(video.source, Source::Resolving(_)))
                {
                    loading(ui, "Finding the fastest ad-free stream…");
                }
            });
        self.sync_player(ctx, frame);
    }

    fn sync_player(&mut self, ctx: &Context, frame: &eframe::Frame) {
        let video = if let Some(playback) = &mut self.playback {
            match &playback.source {
                Source::Resolving(_) => {
                    self.web_player = None;
                    return;
                }
                Source::Direct { page, .. } => {
                    Some((page.clone(), &mut playback.error, PlayerMode::Direct))
                }
                Source::Embed(server) => Some((
                    server.embed_url(&playback.target),
                    &mut playback.error,
                    PlayerMode::Stream,
                )),
            }
        } else {
            self.trailer.as_mut().map(|trailer| {
                (
                    trailer.selected.embed_url(),
                    &mut trailer.error,
                    PlayerMode::Trailer,
                )
            })
        };
        let (Some((source, playback_error, mode)), Some((rect, clip))) =
            (video, self.player_surface)
        else {
            self.web_player = None;
            return;
        };
        if playback_error.is_some() {
            self.web_player = None;
            return;
        }
        if self
            .web_player
            .as_ref()
            .is_some_and(|player| player.mode() != mode)
        {
            self.web_player = None;
        }
        // The native child sits above egui. Hide it temporarily while a menu overlaps it.
        let visible = if Popup::is_any_open(ctx) {
            Rect::NOTHING
        } else if let Some(nav) = self.nav_rect.filter(|_| !self.player_fullscreen) {
            // Keep the player below the floating navigation bar as the page scrolls.
            let mut visible = clip;
            visible.min.y = visible.min.y.max(nav.bottom() + 6.0);
            visible
        } else {
            clip
        };
        let zoom = ctx.zoom_factor();
        let scaled = |r: Rect| {
            Rect::from_min_max(
                (r.min.to_vec2() * zoom).to_pos2(),
                (r.max.to_vec2() * zoom).to_pos2(),
            )
        };
        if self.web_player.is_none() {
            if !rect.intersect(visible).is_positive() {
                return;
            }
            match EmbeddedPlayer::new(frame, scaled(rect), ctx, mode) {
                Ok(Some(player)) => self.web_player = Some(player),
                Ok(None) => return,
                Err(error) => {
                    *playback_error = Some(error);
                    ctx.request_repaint();
                    return;
                }
            }
        }
        let player = self.web_player.as_mut().expect("player created");
        let ready = player.ready();
        if let Err(error) = player.update(scaled(rect), scaled(visible), &source, ctx) {
            self.web_player = None;
            *playback_error = Some(error);
            ctx.request_repaint();
        } else if ready != player.ready() {
            if mode == PlayerMode::Direct {
                player.focus();
            }
            ctx.request_repaint();
        }
        let events = self
            .web_player
            .as_ref()
            .map(EmbeddedPlayer::take_events)
            .unwrap_or_default();
        if !events.is_empty() {
            self.handle_player_events(events, ctx);
        }
    }
}

fn playback_target(title: &Title, season: u32, episode: u32) -> Target {
    let series = title.kind() == Kind::Tv;
    Target {
        tmdb_id: title.id,
        series,
        season: if series { season } else { 1 },
        episode: if series { episode } else { 1 },
    }
}

fn premiere_notice(title: &Title) -> Option<(String, Option<String>)> {
    title.upcoming().then(|| {
        (
            title.name().to_owned(),
            title.premiere_date().map(str::to_owned),
        )
    })
}

fn fitted_text(
    ui: &Ui,
    text: &str,
    font: FontId,
    color: Color32,
    width: f32,
    lines: usize,
) -> std::sync::Arc<Galley> {
    let mut job = text::LayoutJob::simple(text.to_owned(), font, color, width);
    job.wrap.max_rows = lines;
    ui.painter().layout_job(job)
}
fn visible_grid<T>(
    ui: &mut Ui,
    items: &[T],
    columns: usize,
    row_height: f32,
    row_gap: f32,
    mut draw: impl FnMut(&mut Ui, &T),
) {
    if items.is_empty() {
        return;
    }
    let stride = row_height + row_gap;
    let rows = items.len().div_ceil(columns);
    let width = ui.available_width();
    let (grid, _) =
        ui.allocate_exact_size(vec2(width, rows as f32 * stride - row_gap), Sense::hover());
    let visible = grid.intersect(ui.clip_rect());
    if !visible.is_positive() {
        return;
    }
    let first = ((visible.top() - grid.top()) / stride).floor() as usize;
    let end = (((visible.bottom() - grid.top()) / stride).ceil() as usize).min(rows);
    for row in first..end {
        let start = row * columns;
        let stop = (start + columns).min(items.len());
        let rect = Rect::from_min_size(
            grid.min + vec2(0.0, row as f32 * stride),
            vec2(width, row_height),
        );
        let mut cells = ui.new_child(
            UiBuilder::new()
                .id_salt(("grid row", row))
                .max_rect(rect)
                .layout(Layout::left_to_right(Align::Min)),
        );
        for item in &items[start..stop] {
            draw(&mut cells, item);
        }
    }
}
