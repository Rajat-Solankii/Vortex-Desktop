#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod catalog;
mod extractor;
mod mpv;
mod pengu;
mod player_ui;
mod profiles;
mod stream_server;
mod style;

use catalog::{
    DetailInfo, Episode, Job, Kind, Network, Provider, Query, Reply, Title, Trailer, anime_catalog,
    home_catalogs, safe,
};
use eframe::egui::{self, *};
use extractor::{Extractor, Media, Server, Target};
use profiles::{ProfileData, ProfileScreen, ProfileStore};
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
            .with_min_inner_size([360.0, 560.0])
            .with_icon(eframe::icon_data::from_png_bytes(ICON).expect("bundled Vortex icon")),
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
    player_fullscreen: bool,
    coming_soon: Option<(String, Option<String>)>,
    /// The native player; an error when libmpv couldn't start.
    mpv: Result<mpv::Mpv, String>,
    /// Controls stay visible until this moment.
    controls_until: Instant,
    player_panel: player_ui::Panel,
    /// The player's lock: controls hidden until it's tapped again.
    player_locked: bool,
    /// The runtime pill shows the time left instead of position / length.
    player_remaining: bool,
    /// The action row shows every action, not only the first five.
    player_more: bool,
    extractor: Arc<Extractor>,
    resolved_sender: mpsc::Sender<(u64, Result<Media, String>)>,
    resolved: mpsc::Receiver<(u64, Result<Media, String>)>,
    pengu_sender: mpsc::Sender<(u64, Result<Vec<pengu::Stream>, String>)>,
    pengu_streams: mpsc::Receiver<(u64, Result<Vec<pengu::Stream>, String>)>,
    next_token: u64,
    profiles: ProfileStore,
    /// Library and history of the profiles not in use.
    profile_data: HashMap<u32, ProfileData>,
    /// The profile in use.
    profile: Option<u32>,
    profile_screen: Option<ProfileScreen>,
    /// Deleted this session, so their saved data is cleared.
    removed_profiles: Vec<u32>,
    /// The PenguPlay link being typed in Settings, and whether the last one was rejected.
    pengu_input: String,
    pengu_invalid: bool,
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
    /// PenguPlay's streams for this title, when PenguPlay is added and on.
    pengu: Option<Load<Vec<pengu::Stream>>>,
}

enum Source {
    /// Looking for a direct stream; the token matches the resolver's reply.
    Resolving(u64),
    /// Playing in the native Vortex player.
    Playing(Media),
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
    /// How far through the episode or film playback got, from 0 to 1.
    fn fraction(&self) -> f32 {
        if self.duration > 0.0 {
            (self.position / self.duration).clamp(0.0, 1.0) as f32
        } else {
            0.0
        }
    }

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
    autoplay_next: bool,
    /// 0 is Auto; otherwise a 1-based index into [`Server::ALL`].
    server: usize,
    /// The viewer's signed-in PenguPlay addon link; empty until added in Settings.
    pengu_link: String,
    pengu_enabled: bool,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            autoplay_featured: true,
            poster_size: PosterSize::Standard,
            autoplay_next: true,
            server: 0,
            pengu_link: String::new(),
            pengu_enabled: false,
        }
    }
}

impl Preferences {
    fn chosen_server(&self) -> Option<Server> {
        self.server
            .checked_sub(1)
            .and_then(|index| Server::ALL.get(index).copied())
    }

    /// The PenguPlay link to use, or `None` while PenguPlay is off or not added.
    fn pengu_manifest(&self) -> Option<String> {
        (self.pengu_enabled && !self.pengu_link.is_empty()).then(|| self.pengu_link.clone())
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
        let (pengu_sender, pengu_streams) = mpsc::channel();
        let mut app = Self {
            session_open: false,
            network: Network::new(&cc.egui_ctx),
            art: Artwork::default(),
            logo,
            logos: HashMap::new(),
            logo_requests: HashSet::new(),
            page_history: Vec::new(),
            library_history: false,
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
            player_fullscreen: false,
            coming_soon: None,
            mpv: Err(String::new()),
            controls_until: Instant::now(),
            player_panel: player_ui::Panel::None,
            player_locked: false,
            player_remaining: false,
            player_more: false,
            extractor: Arc::new(Extractor::default()),
            resolved_sender,
            resolved,
            pengu_sender,
            pengu_streams,
            next_token: 0,
            profiles: ProfileStore::default(),
            profile_data: HashMap::new(),
            profile: None,
            profile_screen: None,
            removed_profiles: Vec::new(),
            pengu_input: String::new(),
            pengu_invalid: false,
        };
        app.mpv = mpv::Mpv::new(cc);
        app.load_profiles(cc.storage);
        app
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
                        if premiere.is_none()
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
        while let Ok((token, result)) = self.pengu_streams.try_recv() {
            if let Some(Some(streams)) = self.playback.as_mut().map(|playback| &mut playback.pengu)
                && streams.accepts(token)
            {
                streams.resolve(result);
                ctx.request_repaint();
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
        let upload_limit = if self.playback.is_some() { 1 } else { 3 };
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
        let mut menu = None;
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
                                .on_hover_text("Playback and appearance settings")
                                .clicked()
                            {
                                next = Some(Page::Settings);
                            }
                            menu = self.profile_menu(ui);
                        });
                    });
            })
            .response;
        self.nav_rect = Some(response.rect);
        if let Some(choice) = menu {
            self.profile_menu_action(choice);
            return;
        }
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
        Icon::Bookmark => {
            let points = vec![
                center + vec2(-half * 0.62, -half * 0.9),
                center + vec2(half * 0.62, -half * 0.9),
                center + vec2(half * 0.62, half * 0.9),
                center + vec2(0.0, half * 0.42),
                center + vec2(-half * 0.62, half * 0.9),
            ];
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
        self.save_profiles(storage);
        eframe::set_value(storage, PREFERENCES, &self.preferences);
    }

    fn update(&mut self, ctx: &Context, frame: &mut eframe::Frame) {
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
        if let Ok(mpv) = &mut self.mpv {
            mpv.prepare(frame);
        }
        #[cfg(debug_assertions)]
        {
            self.debug_autoplay(ctx);
            self.debug_details();
        }
        if self.profile_gate(ctx) {
            return;
        }
        if self.playback.is_some() {
            self.nav_rect = None;
            self.player_screen(ctx);
            return;
        }
        if self.player_fullscreen {
            self.set_player_fullscreen(ctx, false);
        }
        if ctx.input(|input| input.key_pressed(Key::Escape))
            && !Popup::is_any_open(ctx)
            && self.coming_soon.is_none()
        {
            if self.detail.is_some() {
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
        page_header(ui, "Settings", "Profiles, playback and appearance.", |_| {});
        ui.add_space(22.0);
        self.profile_settings(ui);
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
        let (pengu_input, pengu_invalid) = (&mut self.pengu_input, &mut self.pengu_invalid);
        card(ui, "Sources", &mut |ui| {
            ui.label(
                RichText::new("Where Vortex finds streams")
                    .size(13.0)
                    .color(MUTED),
            );
            ui.add_space(10.0);
            ui.label(RichText::new("Vortex servers").font(semibold(15.0)));
            ui.label(
                RichText::new("Built in · always on")
                    .size(13.0)
                    .color(MUTED),
            );
            ui.add_space(14.0);
            let configured = !preferences.pengu_link.is_empty();
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(RichText::new(pengu::NAME).font(semibold(15.0)));
                    let status = if !configured {
                        "Disabled · add your PenguPlay link to enable"
                    } else if preferences.pengu_enabled {
                        "Enabled · streams show as a separate group in Sources"
                    } else {
                        "Off · your link is saved"
                    };
                    ui.label(RichText::new(status).size(13.0).color(MUTED));
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.add_enabled_ui(configured, |ui| {
                        ui.checkbox(&mut preferences.pengu_enabled, "");
                    });
                });
            });
            ui.add_space(8.0);
            ui.label(
                RichText::new(if configured {
                    "Saved. Your link is hidden for privacy."
                } else {
                    "Sign in to PenguPlay, copy your personal addon link (it ends in                      manifest.json) and paste it here. Without a signed-in link PenguPlay                      only returns a \"You must sign in\" stream."
                })
                .size(12.5)
                .color(MUTED),
            );
            ui.add_space(8.0);
            if !configured {
                let response = ui.add(
                    TextEdit::singleline(pengu_input)
                        .hint_text("PenguPlay addon link")
                        .password(true)
                        .desired_width(ui.available_width().min(520.0)),
                );
                if response.changed() {
                    *pengu_invalid = false;
                }
                if *pengu_invalid {
                    ui.label(
                        RichText::new("That isn't a pengu.uk link")
                            .size(12.5)
                            .color(Color32::from_rgb(0xF2, 0x6D, 0x6D)),
                    );
                }
            }
            ui.horizontal(|ui| {
                if !configured
                    && ui
                        .add_enabled(!pengu_input.trim().is_empty(), Button::new("Save link"))
                        .clicked()
                {
                    match pengu::normalize_link(pengu_input) {
                        Some(link) => {
                            preferences.pengu_link = link;
                            preferences.pengu_enabled = true;
                            pengu_input.clear();
                        }
                        None => *pengu_invalid = true,
                    }
                }
                if ui.button("Open pengu.uk").clicked() {
                    ui.ctx().open_url(OpenUrl::new_tab(pengu::WEBSITE_URL));
                }
                if configured && ui.button("Remove link").clicked() {
                    preferences.pengu_link.clear();
                    preferences.pengu_enabled = false;
                }
            });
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
        let credit = match &detail.metadata {
            Load::Ready(info) => info.credit(),
            _ => None,
        };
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
        let actions = self.detail_hero(ui, &title, logo, saved, expanded, &play_label, credit);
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
        }

        let width = ui.available_width();
        let inset = gutter(width);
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
                // The app's section order: cast, trailers, episodes, then more like this.
                extras = detail_extras(ui, detail, &mut self.art, &self.network);
                if title.kind() == Kind::Tv && matches!(detail.metadata, Load::Ready(_)) {
                    let active = self.playback.as_ref().map(|playback| playback.episode);
                    let progress = self
                        .history
                        .iter()
                        .find(|entry| entry.title.key() == title.key())
                        .map(|entry| ((entry.season, entry.episode), entry.fraction()));
                    episodes = episodes_section(
                        ui,
                        detail,
                        &mut self.art,
                        &self.network,
                        active,
                        progress,
                    );
                    ui.add_space(40.0);
                }
                let heading = "More like this";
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
                        status(ui, "Nothing similar is available for this title.", false);
                    }
                    Load::Failed(error) => retry_recommendations = status(ui, error, true),
                    _ => loading(ui, "Loading recommendations…"),
                }
            });

        if let Some(trailer) = extras.selected {
            ui.ctx().open_url(OpenUrl::new_tab(trailer.watch_url()));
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
        }
    }

    /// The app's wide title hero: artwork fading in from the left, and at the bottom left the
    /// logo, facts, genres, credit, overview, and the Play pill with its actions menu.
    #[allow(clippy::too_many_arguments)]
    fn detail_hero(
        &mut self,
        ui: &mut Ui,
        title: &Title,
        logo: Option<Option<String>>,
        saved: bool,
        expanded: bool,
        play_label: &str,
        credit: Option<(&'static str, String)>,
    ) -> HeroActions {
        let mut actions = HeroActions::default();
        let width = ui.available_width();
        let compact = width < 760.0;
        let inset = f32::from(gutter(width));
        let column = (width - 2.0 * inset).min(760.0);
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
        let logo_box = if compact {
            vec2(column.min(320.0), 90.0)
        } else {
            vec2(column.min(560.0), 120.0)
        };
        let logo_size = logo_texture.as_ref().map(|texture| {
            let size = texture.size_vec2();
            size * (logo_box.x / size.x).min(logo_box.y / size.y)
        });
        let name = fitted_text(
            ui,
            title.name(),
            display(if compact { 34.0 } else { 48.0 }),
            TEXT,
            column,
            3,
        );
        let facts = detail_facts(ui, title, column, compact);
        let genres_text = title
            .genres
            .iter()
            .take(4)
            .map(|genre| genre.name.as_str())
            .collect::<Vec<_>>()
            .join(" • ");
        let genres = fitted_text(
            ui,
            &genres_text,
            semibold(if compact { 13.5 } else { 14.0 }),
            SOFT_TEXT,
            column,
            1,
        );
        let credit = credit.map(|(label, names)| {
            let mut job = text::LayoutJob::default();
            let format = |font: FontId, color: Color32| text::TextFormat {
                font_id: font,
                color,
                ..Default::default()
            };
            job.append(label, 0.0, format(semibold(14.0), MUTED));
            job.append(&names, 8.0, format(medium(14.0), TEXT));
            job.wrap.max_width = column;
            job.wrap.max_rows = 1;
            ui.painter().layout_job(job)
        });
        let overview_text = title.overview.as_deref().unwrap_or_default();
        let overview = fitted_text(
            ui,
            overview_text,
            FontId::proportional(if compact { 15.0 } else { 16.0 }),
            SOFT_TEXT,
            column,
            if expanded { 60 } else { 4 },
        );
        let can_expand = expanded || overview.elided;
        let title_height = match logo_size {
            Some(size) => size.y,
            None if show_text => name.size().y,
            None => logo_box.y * 0.6,
        };
        let button = if compact { 52.0 } else { 56.0 };
        let mut block = title_height;
        if !facts.is_empty() {
            block += 20.0 + facts.size().y;
        }
        if !genres_text.is_empty() {
            block += 12.0 + genres.size().y;
        }
        if let Some(credit) = &credit {
            block += 8.0 + credit.size().y;
        }
        if !overview_text.is_empty() {
            block += 16.0 + overview.size().y;
            if can_expand {
                block += 26.0;
            }
        }
        block += 28.0 + button;
        let top_space = NAV_HEIGHT + 64.0;
        let bottom_space = 40.0;
        let minimum: f32 = if compact { 460.0 } else { 660.0 };
        let height = (screen * 0.86)
            .clamp(minimum.min(screen), 760.0)
            .max(top_space + block + bottom_space);
        let (hero, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
        let visible = ui.is_rect_visible(hero);
        let image = self
            .art
            .get(&self.network, visible, title.backdrop())
            .cloned();
        hero_artwork(ui.painter(), hero, image.as_ref(), compact);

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

        let left = hero.left() + inset;
        let mut y = hero.bottom() - bottom_space - block;
        let painter = ui.painter().clone();
        if let (Some(texture), Some(size)) = (&logo_texture, logo_size) {
            painter.image(
                texture.id(),
                Rect::from_min_size(pos2(left, y), size),
                Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                Color32::WHITE,
            );
        } else if show_text {
            painter.galley(pos2(left, y), name, TEXT);
        }
        y += title_height;
        if !facts.is_empty() {
            y += 20.0;
            let height = facts.size().y;
            painter.galley(pos2(left, y), facts, TEXT);
            y += height;
        }
        if !genres_text.is_empty() {
            y += 12.0;
            let height = genres.size().y;
            painter.galley(pos2(left, y), genres, SOFT_TEXT);
            y += height;
        }
        if let Some(credit) = credit {
            y += 8.0;
            let height = credit.size().y;
            painter.galley(pos2(left, y), credit, TEXT);
            y += height;
        }
        if !overview_text.is_empty() {
            y += 16.0;
            let height = overview.size().y;
            painter.galley(pos2(left, y), overview, SOFT_TEXT);
            y += height;
            if can_expand {
                let text = if expanded { "Show less" } else { "Read more" };
                let galley = painter.layout_no_wrap(text.to_owned(), semibold(14.0), TEXT);
                let rect =
                    Rect::from_min_size(pos2(left - 4.0, y + 4.0), galley.size() + vec2(8.0, 4.0));
                let response =
                    ui.interact(rect, ui.make_persistent_id("read more"), Sense::click());
                painter.galley(rect.min + vec2(4.0, 2.0), galley, TEXT);
                actions.expand = response.on_hover_cursor(CursorIcon::PointingHand).clicked();
                y += 26.0;
            }
        }
        y += 28.0;
        self.detail_actions(
            ui,
            Rect::from_min_size(
                pos2(left, y),
                vec2(column.min(if compact { 420.0 } else { 520.0 }), button),
            ),
            title,
            saved,
            play_label,
            &mut actions,
        );
        actions
    }

    /// The app's action row: a wide Play pill, then a "…" button that slides out Add to
    /// library and Share.
    fn detail_actions(
        &self,
        ui: &mut Ui,
        row: Rect,
        title: &Title,
        saved: bool,
        play_label: &str,
        actions: &mut HeroActions,
    ) {
        let button = row.height();
        let gap = 12.0;
        let menu_id = ui.make_persistent_id(("detail actions", title.key()));
        let open = ui
            .data(|data| data.get_temp::<bool>(menu_id))
            .unwrap_or(false);
        let progress = ui.ctx().animate_bool_with_time_and_easing(
            menu_id.with("progress"),
            open,
            0.24,
            emath::easing::cubic_out,
        );
        let secondary: [(&str, &str); 2] = [
            (
                "library",
                if saved {
                    "Remove from library"
                } else {
                    "Add to library"
                },
            ),
            ("share", "Copy link"),
        ];
        let secondary_width = secondary.len() as f32 * (button + gap) * progress;
        let play = Rect::from_min_size(
            row.min,
            vec2(row.width() - button - gap - secondary_width, button),
        );
        let enabled = !title.upcoming();
        let response = ui.interact(play, ui.make_persistent_id("detail play"), Sense::click());
        response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, enabled, play_label));
        let hovered = enabled && (response.hovered() || response.has_focus());
        let painter = ui.painter();
        let (fill, ink) = if !enabled {
            (Color32::from_white_alpha(30), TEXT)
        } else if hovered {
            (Color32::from_rgb(222, 222, 226), INK)
        } else {
            (TEXT, INK)
        };
        painter.rect_filled(play, button / 2.0, fill);
        let galley = painter.layout_no_wrap(play_label.to_owned(), semibold(16.0), ink);
        let icon = 18.0;
        let total = icon + 8.0 + galley.size().x;
        let start = play.center().x - total / 2.0;
        if enabled {
            play_icon(
                painter,
                pos2(start + icon / 2.0 + 1.0, play.center().y),
                icon,
                ink,
            );
        } else {
            draw_icon(
                painter,
                Icon::Info,
                pos2(start + icon / 2.0, play.center().y),
                icon,
                ink,
            );
        }
        painter.galley(
            pos2(start + icon + 8.0, play.center().y - galley.size().y / 2.0),
            galley,
            ink,
        );
        actions.play = enabled && response.on_hover_cursor(CursorIcon::PointingHand).clicked();

        let mut x = play.right() + gap;
        if progress > 0.01 {
            for (kind, hint) in secondary {
                let slot = Rect::from_min_size(pos2(x, row.top()), vec2(button * progress, button));
                x += (button + gap) * progress;
                let response = ui
                    .interact(slot, menu_id.with(kind), Sense::click())
                    .on_hover_text(hint)
                    .on_hover_cursor(CursorIcon::PointingHand);
                let active = kind == "library" && saved;
                let radius = button / 2.0 * (0.86 + 0.14 * progress);
                let painter = ui.painter_at(slot);
                let (fill, ink) = if active {
                    (TEXT, INK)
                } else {
                    (
                        Color32::from_white_alpha(if response.hovered() { 48 } else { 30 }),
                        TEXT,
                    )
                };
                painter.circle_filled(slot.center(), radius, fill.gamma_multiply(progress));
                let ink = ink.gamma_multiply(progress);
                match kind {
                    "library" if saved => check_icon(&painter, slot.center(), 18.0, ink),
                    "library" => plus_icon(&painter, slot.center(), 18.0, ink),
                    _ => share_icon(&painter, slot.center(), 18.0, ink),
                }
                if response.clicked() {
                    match kind {
                        "library" => actions.save = true,
                        _ => {
                            let kind = if title.kind() == Kind::Tv {
                                "tv"
                            } else {
                                "movie"
                            };
                            ui.ctx().copy_text(format!(
                                "https://www.themoviedb.org/{kind}/{}",
                                title.id
                            ));
                        }
                    }
                }
            }
        }
        let more = Rect::from_min_size(
            pos2(play.right() + gap + secondary_width, row.top()),
            Vec2::splat(button),
        );
        let response = ui
            .interact(more, menu_id.with("more"), Sense::click())
            .on_hover_text(if open {
                "Fewer actions"
            } else {
                "More actions"
            })
            .on_hover_cursor(CursorIcon::PointingHand);
        let painter = ui.painter();
        let fill = if open {
            TEXT
        } else {
            Color32::from_white_alpha(if response.hovered() { 48 } else { 30 })
        };
        painter.circle_filled(more.center(), button / 2.0, fill);
        // Three dots that turn upright as the menu opens.
        let angle = std::f32::consts::FRAC_PI_2 * progress;
        let step = vec2(angle.cos(), angle.sin()) * 6.0;
        for offset in [-1.0, 0.0, 1.0] {
            painter.circle_filled(
                more.center() + step * offset,
                2.2,
                if open { INK } else { TEXT },
            );
        }
        if response.clicked() {
            ui.data_mut(|data| data.insert_temp(menu_id, !open));
        }
    }
}

/// The app's wide hero artwork: the backdrop, faded into the page from the left and at the
/// bottom so the text over it reads. Narrow windows fade from the bottom only, like the phone.
fn hero_artwork(painter: &Painter, rect: Rect, art: Option<&TextureHandle>, compact: bool) {
    painter.rect_filled(rect, 0, BACKGROUND);
    if let Some(art) = art {
        cover(painter, rect, art, 0);
    }
    let page = |alpha: f32| {
        let [r, g, b, _] = BACKGROUND.to_array();
        Color32::from_rgba_unmultiplied(r, g, b, (alpha * 255.0).round() as u8)
    };
    if !compact {
        // The app's side fade stops: 0, 12, 34, 62, 86 and 100 % of the width.
        let stops = [
            (0.0, 1.0),
            (0.12, 0.98),
            (0.34, 0.82),
            (0.62, 0.35),
            (0.86, 0.06),
            (1.0, 0.0),
        ];
        for pair in stops.windows(2) {
            let (x0, a0) = pair[0];
            let (x1, a1) = pair[1];
            let band = Rect::from_min_max(
                pos2(rect.left() + rect.width() * x0, rect.top()),
                pos2(rect.left() + rect.width() * x1, rect.bottom()),
            );
            fade(painter, band, [page(a0), page(a1), page(a1), page(a0)]);
        }
    }
    // A soft top shade for the back button, and the fade into the page below.
    fade(
        painter,
        Rect::from_min_size(rect.min, vec2(rect.width(), 160.0)),
        [page(0.55), page(0.55), page(0.0), page(0.0)],
    );
    let split = rect.top() + rect.height() * if compact { 0.35 } else { 0.6 };
    fade(
        painter,
        Rect::from_min_max(pos2(rect.left(), split), rect.max),
        [page(0.0), page(0.0), page(1.0), page(1.0)],
    );
}

/// Year, seasons or runtime and the rating, bold and spaced like the app's hero row.
fn detail_facts(ui: &Ui, title: &Title, width: f32, compact: bool) -> std::sync::Arc<Galley> {
    let mut job = text::LayoutJob::default();
    let font = strong(if compact { 14.5 } else { 16.0 });
    let format = |color: Color32| text::TextFormat {
        font_id: font.clone(),
        color,
        ..Default::default()
    };
    let fact = |job: &mut text::LayoutJob, value: &str, color: Color32| {
        let space = if job.text.is_empty() { 0.0 } else { 16.0 };
        job.append(value, space, format(color));
    };
    if !title.year().is_empty() {
        fact(&mut job, title.year(), TEXT);
    }
    if title.kind() == Kind::Movie {
        if let Some(runtime) = title.runtime.filter(|minutes| *minutes > 0) {
            fact(&mut job, &runtime_label(runtime), TEXT);
        }
    } else if let Some(seasons) = title.number_of_seasons.filter(|count| *count > 0) {
        let unit = if seasons == 1 { "Season" } else { "Seasons" };
        fact(&mut job, &format!("{seasons} {unit}"), TEXT);
    }
    if let Some(rating) = title.rating() {
        fact(&mut job, &format!("★ {rating}"), RATING);
    }
    if title.upcoming() {
        let date = title
            .premiere_date()
            .map(|date| format!("Coming {date}"))
            .unwrap_or_else(|| "Coming soon".to_owned());
        fact(&mut job, &date, TEXT);
    }
    job.wrap.max_width = width;
    ui.painter().layout_job(job)
}

/// "2h 19m", or "45m" under an hour, like the app's runtime label.
fn runtime_label(minutes: u32) -> String {
    match (minutes / 60, minutes % 60) {
        (0, minutes) => format!("{minutes}m"),
        (hours, 0) => format!("{hours}h"),
        (hours, minutes) => format!("{hours}h {minutes}m"),
    }
}

fn plus_icon(painter: &Painter, center: Pos2, size: f32, color: Color32) {
    let h = size * 0.42;
    let stroke = Stroke::new(2.0_f32, color);
    painter.line_segment([center - vec2(h, 0.0), center + vec2(h, 0.0)], stroke);
    painter.line_segment([center - vec2(0.0, h), center + vec2(0.0, h)], stroke);
}

fn check_icon(painter: &Painter, center: Pos2, size: f32, color: Color32) {
    let h = size / 2.0;
    painter.add(Shape::line(
        vec![
            center + vec2(-h * 0.75, 0.0),
            center + vec2(-h * 0.2, h * 0.55),
            center + vec2(h * 0.8, -h * 0.55),
        ],
        Stroke::new(2.2_f32, color),
    ));
}

/// Material's Share: three dots joined by two lines.
fn share_icon(painter: &Painter, center: Pos2, size: f32, color: Color32) {
    let h = size / 2.0;
    let (a, b, c) = (
        center + vec2(h * 0.6, -h * 0.65),
        center + vec2(-h * 0.6, 0.0),
        center + vec2(h * 0.6, h * 0.65),
    );
    let stroke = Stroke::new(1.6_f32, color);
    painter.line_segment([a, b], stroke);
    painter.line_segment([b, c], stroke);
    for point in [a, b, c] {
        painter.circle_filled(point, h * 0.26, color);
    }
}

fn server_name(index: usize) -> &'static str {
    index
        .checked_sub(1)
        .and_then(|index| Server::ALL.get(index))
        .map_or("Auto · Fastest server", |server| server.label())
}

/// The app's episode browser: season chips, then the season's episodes as wide cards in a
/// row. Returns an episode to play and a season to show.
fn episodes_section(
    ui: &mut Ui,
    detail: &Detail,
    art: &mut Artwork,
    network: &Network,
    active: Option<(u32, u32)>,
    progress: Option<((u32, u32), f32)>,
) -> (Option<(u32, u32)>, Option<u32>) {
    let title = detail.title();
    let mut play = None;
    let mut choose = None;
    // Like the app, list specials only when a show has nothing else.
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
    let rail_id = ui.make_persistent_id(("episodes", detail.season));
    let offset = ui
        .ctx()
        .data(|data| data.get_temp::<f32>(rail_id))
        .unwrap_or(0.0);
    let has_episodes = matches!(&detail.episodes, Load::Ready(items) if !items.is_empty());
    let (_, movement) = row_header(ui, "Episodes", false, has_episodes, offset);
    ui.add_space(10.0);
    // Season chips: the chosen one bold on a soft fill, the others muted.
    ScrollArea::horizontal()
        .id_salt("season chips")
        .auto_shrink([false, true])
        .scroll_bar_visibility(scroll_area::ScrollBarVisibility::AlwaysHidden)
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                for season in &seasons {
                    let selected = detail.season == Some(season.season_number);
                    let font = if selected {
                        strong(16.0)
                    } else {
                        semibold(16.0)
                    };
                    let color = if selected { TEXT } else { MUTED };
                    let galley = ui
                        .painter()
                        .layout_no_wrap(season.name.clone(), font, color);
                    let (rect, response) =
                        ui.allocate_exact_size(galley.size() + vec2(28.0, 16.0), Sense::click());
                    if selected {
                        ui.painter()
                            .rect_filled(rect, 12, Color32::from_white_alpha(26));
                    } else if response.hovered() {
                        ui.painter()
                            .rect_filled(rect, 12, Color32::from_white_alpha(12));
                    }
                    ui.painter()
                        .galley(rect.min + vec2(14.0, 8.0), galley, color);
                    if response.on_hover_cursor(CursorIcon::PointingHand).clicked() && !selected {
                        choose = Some(season.season_number);
                    }
                }
            });
        });
    ui.add_space(16.0);
    match (&detail.episodes, detail.season) {
        (Load::Ready(episodes), Some(season)) if !episodes.is_empty() => {
            let width = ui.available_width();
            let size = if width >= 1100.0 {
                vec2(420.0, 256.0)
            } else if width >= 760.0 {
                vec2(384.0, 236.0)
            } else {
                vec2(300.0, 186.0)
            };
            let gap = if width >= 1100.0 { 18.0 } else { 16.0 };
            let row = horizontal_rail(ui, offset, movement, size.x + gap)
                .id_salt(rail_id)
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    ui.horizontal_top(|ui| {
                        for episode in episodes {
                            let key = (season, episode.episode_number);
                            let watched = progress
                                .filter(|(at, _)| *at == key)
                                .map(|(_, fraction)| fraction);
                            if episode_card(
                                ui,
                                art,
                                network,
                                season,
                                episode,
                                size,
                                active == Some(key),
                                watched,
                            ) {
                                play = Some(key);
                            }
                        }
                    });
                });
            if row.state.offset.x != offset {
                ui.ctx()
                    .data_mut(|data| data.insert_temp(rail_id, row.state.offset.x));
            }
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
}

/// "Cast" then "Trailers", in the app's order.
fn detail_extras(
    ui: &mut Ui,
    detail: &Detail,
    art: &mut Artwork,
    network: &Network,
) -> ExtraActions {
    let mut actions = ExtraActions::default();
    let Load::Ready(details) = &detail.metadata else {
        return actions;
    };
    if let Some(credits) = details
        .credits
        .as_ref()
        .filter(|credits| !credits.cast.is_empty())
    {
        let compact = ui.available_width() < 760.0;
        let (avatar, item) = if compact {
            (90.0, 102.0)
        } else {
            (100.0, 112.0)
        };
        detail_rail(ui, "cast", "Cast", item + 4.0, |ui| {
            ui.spacing_mut().item_spacing.x = 20.0;
            for member in &credits.cast {
                cast_card(ui, art, network, member, avatar, item);
            }
        });
        ui.add_space(40.0);
    }
    if let Some(videos) = details
        .videos
        .as_ref()
        .filter(|videos| !videos.results.is_empty())
    {
        detail_rail(ui, "trailers", "Trailers", 272.0, |ui| {
            for trailer in &videos.results {
                if trailer_card(ui, art, network, trailer) {
                    actions.selected = Some(trailer.clone());
                }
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

/// The app's cast item: a round portrait with the name and role centred below.
fn cast_card(
    ui: &mut Ui,
    art: &mut Artwork,
    network: &Network,
    member: &catalog::CastMember,
    avatar: f32,
    width: f32,
) {
    let (rect, response) = ui.allocate_exact_size(vec2(width, avatar + 62.0), Sense::hover());
    if ui.is_rect_visible(rect) {
        let center = pos2(rect.center().x, rect.top() + avatar / 2.0);
        let painter = ui.painter();
        painter.circle_filled(center, avatar / 2.0, CARD);
        match art.get(network, true, member.portrait()) {
            Some(image) => {
                let source = image.size_vec2();
                let ratio = source.x / source.y;
                // A centred square of the portrait, a little above the middle where faces are.
                let uv = if ratio > 1.0 {
                    Rect::from_center_size(pos2(0.5, 0.5), vec2(1.0 / ratio, 1.0))
                } else {
                    let h = ratio;
                    Rect::from_min_size(pos2(0.0, ((1.0 - h) * 0.3).max(0.0)), vec2(1.0, h))
                };
                let mut mesh = egui::Mesh::with_texture(image.id());
                let steps = 48;
                mesh.vertices.push(egui::epaint::Vertex {
                    pos: center,
                    uv: uv.center(),
                    color: Color32::WHITE,
                });
                for step in 0..=steps {
                    let angle = std::f32::consts::TAU * step as f32 / steps as f32;
                    let dir = vec2(angle.cos(), angle.sin());
                    mesh.vertices.push(egui::epaint::Vertex {
                        pos: center + dir * avatar / 2.0,
                        uv: uv.center() + dir * uv.size() / 2.0,
                        color: Color32::WHITE,
                    });
                    if step > 0 {
                        mesh.add_triangle(0, step, step + 1);
                    }
                }
                painter.add(Shape::mesh(mesh));
            }
            None => {
                let initial = member.name.chars().next().unwrap_or('?').to_string();
                painter.text(
                    center,
                    Align2::CENTER_CENTER,
                    initial,
                    strong(avatar * 0.36),
                    MUTED,
                );
            }
        }
        painter.circle_stroke(
            center,
            avatar / 2.0,
            Stroke::new(1.0_f32, Color32::from_white_alpha(18)),
        );
        let name = centered_text(ui, &member.name, semibold(15.0), TEXT, width, 2);
        let name_height = name.size().y;
        ui.painter()
            .galley(pos2(rect.center().x, rect.top() + avatar + 8.0), name, TEXT);
        if let Some(role) = member.character.as_deref().filter(|role| !role.is_empty()) {
            let text = centered_text(ui, role, FontId::proportional(13.0), MUTED, width, 1);
            ui.painter().galley(
                pos2(rect.center().x, rect.top() + avatar + 10.0 + name_height),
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

/// The app's wide episode card: the still fills the card under a dark fade, with the
/// "S1 E3" badge, title, overview and date/runtime over it, and the watched progress.
#[allow(clippy::too_many_arguments)]
fn episode_card(
    ui: &mut Ui,
    art: &mut Artwork,
    network: &Network,
    season: u32,
    episode: &Episode,
    size: Vec2,
    active: bool,
    watched: Option<f32>,
) -> bool {
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    response.widget_info(|| WidgetInfo::selected(WidgetType::Button, true, active, &episode.name));
    if ui.is_rect_visible(rect) {
        let hovered = response.hovered() || response.has_focus();
        let painter = ui.painter();
        let radius = 16;
        painter.rect_filled(rect, radius, CARD);
        if let Some(image) = art.get(network, true, episode.still()) {
            cover(painter, rect, image, radius);
        }
        // The app's bottom fade: clear to 42 %, then darkening to 92 % black.
        let stops = [
            (0.42, 0.0),
            (0.56, 0.20),
            (0.70, 0.45),
            (0.84, 0.68),
            (1.0, 0.92),
        ];
        for pair in stops.windows(2) {
            let (y0, a0) = pair[0];
            let (y1, a1) = pair[1];
            let band = Rect::from_min_max(
                pos2(rect.left(), rect.top() + rect.height() * y0),
                pos2(rect.right(), rect.top() + rect.height() * y1),
            );
            let (c0, c1) = (
                Color32::from_black_alpha((a0 * 255.0) as u8),
                Color32::from_black_alpha((a1 * 255.0) as u8),
            );
            fade(painter, band, [c0, c0, c1, c1]);
        }
        let compact = size.x < 340.0;
        let pad = if compact { 12.0 } else { 16.0 };
        let inner = rect.width() - 2.0 * pad;
        let x = rect.left() + pad;
        let mut bottom = rect.bottom() - if watched.is_some() { 18.0 } else { pad + 2.0 };
        // From the bottom up: date and runtime, overview, title, badge.
        let mut meta = episode
            .air_date
            .clone()
            .filter(|date| !date.is_empty())
            .unwrap_or_default();
        if let Some(runtime) = episode.runtime.filter(|minutes| *minutes > 0) {
            if !meta.is_empty() {
                meta.push_str(" · ");
            }
            meta.push_str(&runtime_label(runtime));
        }
        if !meta.is_empty() {
            let galley = fitted_text(ui, &meta, medium(12.0), SOFT_TEXT, inner, 1);
            bottom -= galley.size().y;
            ui.painter().galley(pos2(x, bottom), galley, SOFT_TEXT);
            bottom -= 6.0;
        }
        if let Some(text) = episode.overview.as_deref().filter(|text| !text.is_empty()) {
            let lines = if compact { 1 } else { 2 };
            let galley = fitted_text(
                ui,
                text,
                FontId::proportional(if compact { 13.0 } else { 14.0 }),
                SOFT_TEXT,
                inner,
                lines,
            );
            bottom -= galley.size().y;
            ui.painter().galley(pos2(x, bottom), galley, SOFT_TEXT);
            bottom -= 6.0;
        }
        let name = fitted_text(
            ui,
            &episode.name,
            display(if compact { 16.0 } else { 18.0 }),
            TEXT,
            inner,
            1,
        );
        bottom -= name.size().y;
        ui.painter().galley(pos2(x, bottom), name, TEXT);
        bottom -= 6.0;
        let code = format!("S{season} E{}", episode.episode_number);
        let galley = ui
            .painter()
            .layout_no_wrap(code, semibold(11.0), Color32::WHITE);
        let badge = Rect::from_min_size(
            pos2(x, bottom - galley.size().y - 10.0),
            galley.size() + vec2(20.0, 10.0),
        );
        let painter = ui.painter();
        painter.rect_filled(badge, 8, Color32::from_black_alpha(107));
        painter.galley(badge.min + vec2(10.0, 5.0), galley, Color32::WHITE);
        if active {
            let galley = painter.layout_no_wrap("Playing".to_owned(), semibold(11.0), INK);
            let pill = Rect::from_min_size(
                pos2(
                    rect.right() - pad - galley.size().x - 20.0,
                    rect.top() + pad,
                ),
                galley.size() + vec2(20.0, 10.0),
            );
            painter.rect_filled(pill, 8, TEXT);
            painter.galley(pill.min + vec2(10.0, 5.0), galley, INK);
        }
        if let Some(fraction) = watched.filter(|fraction| *fraction > 0.0) {
            let track = Rect::from_min_max(
                pos2(x, rect.bottom() - 12.0),
                pos2(rect.right() - pad, rect.bottom() - 8.0),
            );
            painter.rect_filled(track, 2, Color32::from_white_alpha(60));
            painter.rect_filled(
                Rect::from_min_max(
                    track.min,
                    pos2(
                        track.left() + track.width() * fraction.min(1.0),
                        track.bottom(),
                    ),
                ),
                2,
                ACCENT,
            );
        }
        if hovered {
            painter.rect_stroke(
                rect,
                radius,
                Stroke::new(1.5_f32, Color32::from_white_alpha(90)),
                StrokeKind::Inside,
            );
            let play = Rect::from_center_size(
                rect.center() - vec2(0.0, rect.height() * 0.12),
                Vec2::splat(52.0),
            );
            painter.circle_filled(play.center(), 26.0, Color32::from_black_alpha(140));
            play_icon(
                painter,
                play.center() + vec2(2.0, 0.0),
                18.0,
                Color32::WHITE,
            );
        } else {
            painter.rect_stroke(
                rect,
                radius,
                Stroke::new(1.0_f32, Color32::from_white_alpha(20)),
                StrokeKind::Inside,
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
            pengu: None,
        });
        self.find_stream(ctx);
        self.load_pengu(ctx);
        ctx.request_repaint();
    }

    /// Fetches PenguPlay's streams for the Sources panel, when PenguPlay is added and on.
    fn load_pengu(&mut self, ctx: &Context) {
        let Some(manifest) = self.preferences.pengu_manifest() else {
            return;
        };
        let token = self.token();
        let Some(playback) = &mut self.playback else {
            return;
        };
        playback.pengu = Some(Load::Loading(token));
        let (target, sender, ctx) = (playback.target, self.pengu_sender.clone(), ctx.clone());
        thread::spawn(move || {
            let _ = sender.send((token, pengu::streams(&manifest, target)));
            ctx.request_repaint();
        });
    }

    /// Looks for an ad-free stream for the current playback on a worker thread.
    fn find_stream(&mut self, ctx: &Context) {
        let token = self.token();
        let chosen = self.preferences.chosen_server();
        let Some(playback) = &mut self.playback else {
            return;
        };
        playback.error = None;
        // The old video stops at once instead of playing on while the next one loads.
        if let Ok(mpv) = &mut self.mpv {
            mpv.stop();
        }
        playback.source = Source::Resolving(token);
        let (extractor, sender, ctx) = (
            Arc::clone(&self.extractor),
            self.resolved_sender.clone(),
            ctx.clone(),
        );
        let (target, failed) = (playback.target, playback.failed.clone());
        // Like the app: when no Vortex server has a stream, PenguPlay (if added) is tried next.
        let pengu = self
            .preferences
            .pengu_manifest()
            .filter(|_| chosen.is_none() && !failed.contains(&Server::Pengu));
        thread::spawn(move || {
            let result = extractor.resolve(target, chosen, &failed).or_else(|error| {
                let Some(manifest) = pengu else {
                    return Err(error);
                };
                pengu::streams(&manifest, target)
                    .map(|streams| streams[0].media.clone())
                    .map_err(|_| error)
            });
            let _ = sender.send((token, result));
            ctx.request_repaint();
        });
    }

    /// Plays `media` in the native player, through the local stream proxy that adds the
    /// headers its CDN expects.
    fn open_direct(&mut self, media: Media, ctx: &Context) {
        let Some(playback) = &mut self.playback else {
            return;
        };
        let mpv = match &mut self.mpv {
            Ok(mpv) => mpv,
            Err(error) => {
                playback.error = Some(player_ui::missing_mpv(error));
                return;
            }
        };
        match stream_server::server() {
            Ok(server) => {
                let (url, subtitles) = server.register(&media);
                mpv.load(&url, playback.resume, subtitles);
                playback.source = Source::Playing(media);
                playback.error = None;
                self.controls_until = Instant::now() + Duration::from_secs(3);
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

    fn stop_playback(&mut self) {
        if let Ok(mpv) = &mut self.mpv {
            mpv.stop();
        }
        self.playback = None;
        self.player_panel = player_ui::Panel::None;
        self.player_locked = false;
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
