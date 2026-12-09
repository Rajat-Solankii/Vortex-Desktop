// SPDX-License-Identifier: GPL-3.0-only
//! The full-window player, laid out like the Vortex app's: lock and back at the top right,
//! rewind, play/pause and forward in the middle, and at the bottom the title, the timeline and
//! a row of round action buttons with the runtime pill. Side panels hold subtitles, audio,
//! speed, sources and episodes. Video comes from libmpv.

use super::*;
use crate::mpv::{self, Fit};

const SPEEDS: [f64; 7] = [0.5, 0.75, 1.0, 1.25, 1.5, 1.75, 2.0];
const CONTROLS_TIMEOUT: Duration = Duration::from_secs(3);
/// Show "Next episode" this many seconds before the end.
const NEXT_EPISODE_LEAD: f64 = 25.0;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Panel {
    None,
    Subtitles,
    Audio,
    Speed,
    Sources,
    Episodes,
    Quality,
}

impl Panel {
    fn title(self) -> &'static str {
        match self {
            Self::None => "",
            Self::Subtitles => "Subtitles",
            Self::Audio => "Audio",
            Self::Speed => "Playback speed",
            Self::Sources => "Sources",
            Self::Episodes => "Episodes",
            Self::Quality => "Quality",
        }
    }
}

/// Sizes from the app's `PlayerLayoutMetrics`, by window width.
struct Metrics {
    padding: f32,
    title: f32,
    info: f32,
    meta: f32,
    gap: f32,
    lift: f32,
    play: f32,
    side: f32,
    time: f32,
    /// A window taller than wide gets the app's compact portrait controls.
    compact: bool,
}

impl Metrics {
    fn for_size(size: Vec2) -> Self {
        let compact = size.y > size.x;
        let (padding, title, info, meta, gap, lift, play_icon, play_pad, side_pad, time) =
            if size.x >= 1440.0 {
                (28.0, 28.0, 16.0, 14.0, 112.0, 24.0, 44.0, 18.0, 14.0, 14.0)
            } else if size.x >= 1024.0 {
                (24.0, 24.0, 15.0, 13.0, 88.0, 18.0, 42.0, 16.0, 13.0, 13.0)
            } else if size.x >= 768.0 {
                (20.0, 22.0, 14.0, 12.0, 72.0, 14.0, 38.0, 15.0, 12.0, 12.0)
            } else {
                (20.0, 18.0, 14.0, 12.0, 56.0, 10.0, 34.0, 13.0, 10.0, 12.0)
            };
        if compact {
            return Self {
                padding: 8.0,
                title,
                info,
                meta,
                gap: 38.0,
                lift: 28.0,
                play: 30.0 + 2.0 * (10.0 + 8.0),
                side: 26.0 * 0.85 + 2.0 * (8.0 + 4.0),
                time,
                compact,
            };
        }
        Self {
            padding,
            title,
            info,
            meta,
            gap,
            lift,
            play: play_icon + 2.0 * (play_pad + 8.0),
            // The app sizes the side icons like the play icon.
            side: play_icon * 0.85 + 2.0 * (side_pad + 4.0),
            time,
            compact,
        }
    }
}

/// What the player screen asked for this frame.
#[derive(Default)]
struct Actions {
    close: bool,
    toggle_pause: bool,
    seek_by: Option<f64>,
    seek_to: Option<f64>,
    fullscreen: Option<bool>,
    panel: Option<Panel>,
    next: bool,
    retry: bool,
    other_server: bool,
    server: Option<usize>,
    episode: Option<(u32, u32)>,
    subtitle: Option<Option<i64>>,
    audio: Option<i64>,
    speed: Option<f64>,
    fit: bool,
    volume: Option<f64>,
    mute: bool,
    lock: Option<bool>,
    /// A video track from the Quality panel; `Some(None)` is Auto.
    quality: Option<Option<i64>>,
    /// One of PenguPlay's streams, by index.
    pengu: Option<usize>,
    remaining: bool,
    more: bool,
}

pub fn missing_mpv(error: &str) -> String {
    let install = if cfg!(target_os = "windows") {
        "Put libmpv-2.dll (from mpv's Windows builds) next to vortex-desktop.exe."
    } else if cfg!(target_os = "macos") {
        "Install it with Homebrew: brew install mpv"
    } else {
        "Install it with your package manager, for example: sudo apt install libmpv2"
    };
    format!("Vortex plays video with libmpv, which isn't available. {install} ({error})")
}

impl Vortex {
    /// Debug builds only: `VORTEX_DEBUG_LIBRARY=rows|grid|history` opens Library; an empty
    /// test library is filled from the loaded Home rows first.
    #[cfg(debug_assertions)]
    pub fn debug_library(&mut self) {
        let Some(view) = std::env::var("VORTEX_DEBUG_LIBRARY")
            .ok()
            .filter(|view| !view.is_empty())
        else {
            return;
        };
        self.debug_profile();
        if self.library.is_empty() {
            let titles: Vec<Title> = self
                .home
                .iter()
                .filter_map(|rail| match &rail.items {
                    Load::Ready((titles, _)) => Some(titles.iter().take(6).cloned()),
                    _ => None,
                })
                .flatten()
                .take(24)
                .collect();
            if titles.len() < 12 {
                return;
            }
            for title in titles {
                if !self.library.iter().any(|saved| saved.key() == title.key()) {
                    self.library.push(title);
                }
            }
        }
        // SAFETY: only read on the UI thread, before anything else reads it.
        unsafe { std::env::remove_var("VORTEX_DEBUG_LIBRARY") };
        self.navigate(Page::Library);
        match view.as_str() {
            "grid" => self.preferences.library_layout = crate::library::Layout::Grid,
            "history" => self.library_filters.history = true,
            _ => self.preferences.library_layout = crate::library::Layout::Rows,
        }
    }

    /// Debug builds only: `VORTEX_DEBUG_SETTINGS=<page>` opens Settings on that page
    /// (playback, subtitles, sources, layout, home, advanced, about, profiles, shortcuts), or on
    /// its home for `1`.
    #[cfg(debug_assertions)]
    pub fn debug_settings(&mut self) {
        use crate::settings::Section;
        let Some(page) = std::env::var("VORTEX_DEBUG_SETTINGS")
            .ok()
            .filter(|page| !page.is_empty())
        else {
            return;
        };
        self.debug_profile();
        // SAFETY: only read on the UI thread, before anything else reads it.
        unsafe { std::env::remove_var("VORTEX_DEBUG_SETTINGS") };
        self.navigate(Page::Settings);
        self.settings_section = match page.as_str() {
            "playback" => Some(Section::Playback),
            "subtitles" => Some(Section::Subtitles),
            "sources" => Some(Section::Sources),
            "layout" => Some(Section::Layout),
            "home" => Some(Section::Homescreen),
            "advanced" => Some(Section::Advanced),
            "about" => Some(Section::About),
            "profiles" => Some(Section::Profiles),
            "shortcuts" => Some(Section::Shortcuts),
            _ => None,
        };
    }

    /// Debug builds only: `VORTEX_DEBUG_SEARCH=<query>` opens Search with that query, or
    /// with an empty box for `1`, so it can be checked without clicking.
    #[cfg(debug_assertions)]
    pub fn debug_search(&mut self) {
        let Some(query) = std::env::var("VORTEX_DEBUG_SEARCH")
            .ok()
            .filter(|query| !query.is_empty())
        else {
            return;
        };
        self.debug_profile();
        // SAFETY: only read on the UI thread, before anything else reads it.
        unsafe { std::env::remove_var("VORTEX_DEBUG_SEARCH") };
        self.navigate(Page::Search);
        if query != "1" {
            self.query = query;
            self.load_search();
        }
    }

    /// Debug builds only: `VORTEX_DEBUG_DETAILS=<name>` opens the first home title whose name
    /// contains `name` (any title for `1`), so the title page can be checked without clicking.
    #[cfg(debug_assertions)]
    pub fn debug_details(&mut self) {
        let Some(name) = std::env::var("VORTEX_DEBUG_DETAILS")
            .ok()
            .filter(|name| !name.is_empty())
        else {
            return;
        };
        self.debug_profile();
        let wanted = name.to_lowercase();
        if let Some(id_str) = wanted.strip_prefix("anime:")
            && let Ok(anilist_id) = id_str.parse::<u32>()
        {
            // SAFETY: only read on the UI thread, before anything else reads it.
            unsafe { std::env::remove_var("VORTEX_DEBUG_DETAILS") };
            let title = crate::anime::fetch_title_summary(anilist_id).unwrap_or(Title {
                id: anilist_id,
                media_type: Some(Kind::Anime),
                title: None,
                name: Some(format!("Anime #{anilist_id}")),
                overview: None,
                release_date: None,
                first_air_date: None,
                poster_path: None,
                backdrop_path: None,
                vote_average: None,
                runtime: None,
                number_of_seasons: Some(1),
                status: None,
                seasons: Vec::new(),
                genres: Vec::new(),
                genre_ids: Vec::new(),
                original_language: Some("ja".to_owned()),
                anilist_movie: false,
                english_title: None,
                romaji_title: None,
            });
            self.preferences.home_mode = catalog::HomeMode::Anime;
            self.open_title(title);
            return;
        }
        let found = self.home.iter().find_map(|rail| match &rail.items {
            Load::Ready(items) => items
                .0
                .iter()
                .find(|title| wanted == "1" || title.name().to_lowercase().contains(&wanted))
                .cloned(),
            _ => None,
        });
        if let Some(title) = found {
            // SAFETY: only read on the UI thread, before anything else reads it.
            unsafe { std::env::remove_var("VORTEX_DEBUG_DETAILS") };
            self.open_title(title);
        }
    }

    /// Debug builds only: `VORTEX_DEBUG_PLAY=<url or file>` opens the player on that video,
    /// or `server2:movie:<id>` / `server2:tv:<id>:<s>:<e>` resolves and plays via Server 2.
    #[cfg(debug_assertions)]
    pub fn debug_autoplay(&mut self, ctx: &Context) {
        let Some(url) = std::env::var("VORTEX_DEBUG_PLAY")
            .ok()
            .filter(|u| !u.is_empty())
        else {
            return;
        };
        self.debug_profile();
        if self.playback.is_some() {
            return;
        }
        // SAFETY: only read once, on the UI thread, before anything else reads it.
        unsafe { std::env::remove_var("VORTEX_DEBUG_PLAY") };
        if let Some(spec) = url.strip_prefix("anime:") {
            let parts: Vec<_> = spec.split(':').collect();
            if let Some(id) = parts.first().and_then(|s| s.parse::<u32>().ok()) {
                let episode = parts
                    .get(1)
                    .and_then(|s| s.parse::<u32>().ok())
                    .filter(|&e| e > 0)
                    .unwrap_or(1);
                let server = parts
                    .get(2)
                    .and_then(|s| s.parse::<usize>().ok())
                    .filter(|&n| n <= Server::ANIME_ALL.len())
                    .unwrap_or(0);
                let title = crate::anime::fetch_title_summary(id).unwrap_or(Title {
                    id,
                    media_type: Some(Kind::Anime),
                    title: None,
                    name: Some(format!("Anime #{id}")),
                    overview: None,
                    release_date: None,
                    first_air_date: None,
                    poster_path: None,
                    backdrop_path: None,
                    vote_average: None,
                    runtime: None,
                    number_of_seasons: Some(1),
                    status: None,
                    seasons: Vec::new(),
                    genres: Vec::new(),
                    genre_ids: Vec::new(),
                    original_language: Some("ja".to_owned()),
                    anilist_movie: false,
                    english_title: None,
                    romaji_title: None,
                });
                self.preferences.home_mode = catalog::HomeMode::Anime;
                self.preferences.anime_server = server;
                self.start_playback(&title, 1, episode, ctx);
                return;
            }
        }
        if let Some(spec) = url.strip_prefix("server2:") {
            let parts: Vec<_> = spec.split(':').collect();
            let parsed = match parts.as_slice() {
                ["movie", id] => id.parse::<u32>().ok().map(|id| (Kind::Movie, id, 1, 1)),
                ["tv", id, s, e] => Some((
                    Kind::Tv,
                    id.parse().ok().unwrap_or(0),
                    s.parse().ok().unwrap_or(1),
                    e.parse().ok().unwrap_or(1),
                ))
                .filter(|(_, id, _, _)| *id > 0),
                _ => None,
            };
            if let Some((kind, id, season, episode)) = parsed {
                let title = Title {
                    id,
                    media_type: Some(kind),
                    title: (kind == Kind::Movie).then(|| format!("Debug #{id}")),
                    name: (kind == Kind::Tv).then(|| format!("Debug #{id}")),
                    overview: None,
                    release_date: None,
                    first_air_date: None,
                    poster_path: None,
                    backdrop_path: None,
                    vote_average: None,
                    runtime: None,
                    number_of_seasons: None,
                    status: None,
                    seasons: Vec::new(),
                    genres: Vec::new(),
                    genre_ids: Vec::new(),
                    original_language: None,
                    anilist_movie: false,
                    english_title: None,
                    romaji_title: None,
                };
                self.preferences.server = Server::ALL
                    .iter()
                    .position(|server| *server == Server::Nxsha)
                    .map_or(0, |index| index + 1);
                self.start_playback(&title, season, episode, ctx);
                return;
            }
        }
        let Some(title) = self
            .history
            .first()
            .map(|entry| entry.title.clone())
            .or_else(|| {
                self.home.iter().find_map(|rail| match &rail.items {
                    Load::Ready(items) => items.0.first().cloned(),
                    _ => None,
                })
            })
        else {
            unsafe { std::env::set_var("VORTEX_DEBUG_PLAY", url) };
            return;
        };
        self.playback = Some(Playback {
            target: playback_target(&title, 1, 1),
            title,
            episode: (1, 1),
            source: Source::Resolving(u64::MAX),
            error: None,
            resume: 0.0,
            failed: Vec::new(),
            pengu: None,
        });
        let media = Media {
            url: url.clone(),
            kind: crate::extractor::StreamKind::File,
            headers: Vec::new(),
            subtitles: Vec::new(),
            server: Server::ALL[0],
            embed_url: String::new(),
        };
        if let (Ok(mpv), Some(playback)) = (&mut self.mpv, &mut self.playback) {
            mpv.load(&url, 0.0, Vec::new());
            playback.source = Source::Playing(media);
        }
        ctx.request_repaint();
    }

    /// The player, over the whole window.
    pub fn player_screen(&mut self, ctx: &Context) {
        self.poll_player(ctx);
        if self.playback.is_none() {
            return;
        }
        let now = Instant::now();
        let input_moved = ctx.input(|input| {
            input.pointer.delta() != Vec2::ZERO
                || input.pointer.any_pressed()
                || !input.events.is_empty()
                    && input.events.iter().any(|e| matches!(e, Event::Key { .. }))
        });
        if input_moved {
            self.controls_until = now + CONTROLS_TIMEOUT;
        }
        let mut actions = self.player_keys(ctx);
        if self.player_locked {
            actions = Actions::default();
        }
        let state = self
            .mpv
            .as_ref()
            .map(|mpv| mpv.state.clone())
            .unwrap_or_default();
        let playback = self.playback.as_ref().expect("playing");
        let resolving = matches!(playback.source, Source::Resolving(_));
        let error = playback.error.clone().or_else(|| state.error.clone());
        let loading = error.is_none() && (resolving || !state.loaded || state.buffering);
        let show_controls = now < self.controls_until
            || state.paused
            || loading
            || error.is_some()
            || self.player_panel != Panel::None;
        if show_controls {
            ctx.request_repaint_after(self.controls_until.saturating_duration_since(now));
        }
        let next = self.next_episode();
        let (title, subtitle) = self.player_titles();
        let server = match &playback.source {
            Source::Playing(media) => Some(media.server),
            Source::Resolving(_) => None,
        };
        CentralPanel::default()
            .frame(Frame::NONE.fill(Color32::BLACK))
            .show(ctx, |ui| {
                let rect = ui.max_rect();
                let metrics = Metrics::for_size(rect.size());
                let locked = self.player_locked;
                let surface = ui.interact(rect, Id::new("player surface"), Sense::click());
                if let Ok(mpv) = &mut self.mpv {
                    mpv.paint(ui, rect);
                } else {
                    ui.painter().rect_filled(rect, 0, Color32::BLACK);
                }
                if surface.double_clicked() {
                    actions.fullscreen = Some(!self.player_fullscreen);
                } else if surface.clicked() && !locked {
                    if self.player_panel != Panel::None {
                        actions.panel = Some(Panel::None);
                    } else if show_controls {
                        actions.toggle_pause = true;
                    }
                }
                if !show_controls {
                    ctx.set_cursor_icon(CursorIcon::None);
                    return;
                }
                let painter = ui.painter();
                let (top_scrim, bottom_scrim) = if metrics.compact {
                    (76.0, 110.0)
                } else {
                    (160.0, 260.0)
                };
                // Scrims so white controls read on any picture, as the app does.
                fade(
                    painter,
                    Rect::from_min_size(rect.min, vec2(rect.width(), top_scrim)),
                    [
                        Color32::from_black_alpha(178),
                        Color32::from_black_alpha(178),
                        Color32::TRANSPARENT,
                        Color32::TRANSPARENT,
                    ],
                );
                fade(
                    painter,
                    Rect::from_min_max(pos2(rect.left(), rect.bottom() - bottom_scrim), rect.max),
                    [
                        Color32::TRANSPARENT,
                        Color32::TRANSPARENT,
                        Color32::from_black_alpha(204),
                        Color32::from_black_alpha(204),
                    ],
                );
                if locked {
                    locked_overlay(ui, rect, &mut actions);
                    return;
                }
                self.player_toolbar(ui, rect, &metrics, &state, &mut actions);
                if let Some(error) = &error {
                    player_error(ui, rect, error, self.mpv.is_ok(), &mut actions);
                } else {
                    center_controls(ui, rect, &metrics, &state, loading, &mut actions);
                    if loading && !metrics.compact {
                        let message = if resolving {
                            "Finding the fastest ad-free stream…"
                        } else if state.loaded {
                            "Buffering…"
                        } else {
                            "Opening the stream…"
                        };
                        ui.painter().text(
                            rect.center() + vec2(0.0, metrics.play / 2.0 + 30.0 - metrics.lift),
                            Align2::CENTER_TOP,
                            message,
                            medium(14.0),
                            Color32::from_white_alpha(220),
                        );
                    }
                }
                let has_episodes = self
                    .playback
                    .as_ref()
                    .is_some_and(|playback| playback.title.is_series());
                let release = match server {
                    Some(server) if subtitle.is_empty() => server.label().to_owned(),
                    Some(server) if has_episodes => server.label().to_owned(),
                    Some(server) => format!("{subtitle}  ·  {}", server.label()),
                    None => String::new(),
                };
                let episode_line = if has_episodes { subtitle.as_str() } else { "" };
                bottom_controls(
                    ui,
                    rect,
                    &metrics,
                    &state,
                    Details {
                        title: &title,
                        episode: episode_line,
                        release: &release,
                    },
                    Row {
                        fit: self.mpv.as_ref().map_or(Fit::Fit, mpv::Mpv::fit),
                        has_episodes,
                        next,
                        remaining: self.player_remaining,
                        more: self.player_more,
                        fullscreen: self.player_fullscreen,
                    },
                    &mut actions,
                );
                if let Some(next) = next
                    && state.duration > 60.0
                    && state.duration - state.position < NEXT_EPISODE_LEAD
                    && error.is_none()
                {
                    next_episode_card(ui, rect, &metrics, next, &mut actions);
                }
                if self.player_panel != Panel::None {
                    self.player_side_panel(ui, rect, &state, server, &mut actions);
                }
            });
        self.apply_player_actions(actions, ctx);
    }

    fn player_titles(&self) -> (String, String) {
        let Some(playback) = &self.playback else {
            return (String::new(), String::new());
        };
        let title = playback.title.name().to_owned();
        if !playback.title.is_series() {
            return (title, playback.title.year().to_owned());
        }
        let (season, episode) = playback.episode;
        let name = self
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
        let info = match name {
            Some(name) => format!("S{season} E{episode} · {name}"),
            None => format!("Season {season} · Episode {episode}"),
        };
        (title, info)
    }

    /// Reads mpv's events: progress, the end of the stream and errors.
    fn poll_player(&mut self, ctx: &Context) {
        let Ok(mpv) = &mut self.mpv else {
            return;
        };
        mpv.poll();
        let state = mpv.state.clone();
        let auto = self.playback.as_ref().is_some_and(|playback| {
            if playback.target.is_anime() {
                self.preferences.chosen_anime_server().is_none()
            } else {
                self.preferences.chosen_server().is_none()
            }
        });
        let autoplay_next = self.preferences.autoplay_next;
        let Some(playback) = &mut self.playback else {
            return;
        };
        let Source::Playing(media) = &playback.source else {
            return;
        };
        if let Some(error) = state.error.clone() {
            // Another mirror of the same server first, then (on Auto) the next server.
            let media = media.clone();
            if state.position > 0.0 {
                playback.resume = state.position;
            }
            if media.server == Server::Downloaded {
                // A download that won't play: stream it instead.
                playback.failed.push(Server::Downloaded);
                self.find_stream(ctx);
                return;
            }
            if let Some(alternate) = self.extractor.alternate(&media.embed_url, &media.url) {
                self.open_direct(alternate, ctx);
            } else {
                self.extractor.invalidate(&media);
                let server_count = if playback.target.is_anime() {
                    Server::ANIME_ALL.len()
                } else {
                    Server::ALL.len()
                };
                if auto && playback.failed.len() < server_count {
                    playback.failed.push(media.server);
                    self.find_stream(ctx);
                } else {
                    playback.error = Some(format!("{error}. Try another source."));
                    mpv.stop();
                }
            }
            return;
        }
        if state.loaded && state.duration > 0.0 {
            playback.resume = state.position;
            let key = playback.title.key();
            let (season, episode) = playback.episode;
            if let Some(entry) = self.history.iter_mut().find(|entry| {
                entry.title.key() == key && entry.season == season && entry.episode == episode
            }) {
                entry.position = state.position;
                entry.duration = state.duration;
            }
        }
        if state.ended {
            if let Some(playback) = &mut self.playback {
                playback.resume = 0.0;
            }
            if autoplay_next && self.next_episode().is_some() {
                self.play_next_episode(ctx);
            }
        }
    }

    fn play_next_episode(&mut self, ctx: &Context) {
        let next = self.next_episode();
        let title = self
            .playback
            .as_ref()
            .map(|playback| playback.title.clone());
        if let (Some((season, episode)), Some(title)) = (next, title) {
            self.play_episode(&title, season, episode, ctx);
        }
    }

    fn play_episode(&mut self, title: &Title, season: u32, episode: u32, ctx: &Context) {
        if self
            .detail
            .as_ref()
            .is_some_and(|detail| detail.season != Some(season))
        {
            self.select_season(season);
        }
        self.start_playback(title, season, episode, ctx);
    }

    fn player_keys(&mut self, ctx: &Context) -> Actions {
        let mut actions = Actions::default();
        if ctx.wants_keyboard_input() {
            return actions;
        }
        ctx.input_mut(|input| {
            let mut pressed = |key| input.consume_key(Modifiers::NONE, key);
            if pressed(Key::Space) || pressed(Key::K) {
                actions.toggle_pause = true;
            }
            if pressed(Key::ArrowLeft) || pressed(Key::J) {
                actions.seek_by = Some(-10.0);
            }
            if pressed(Key::ArrowRight) || pressed(Key::L) {
                actions.seek_by = Some(10.0);
            }
            if pressed(Key::ArrowUp) {
                actions.volume = Some(5.0);
            }
            if pressed(Key::ArrowDown) {
                actions.volume = Some(-5.0);
            }
            if pressed(Key::M) {
                actions.mute = true;
            }
            if pressed(Key::F) || pressed(Key::F11) {
                actions.fullscreen = Some(!self.player_fullscreen);
            }
            if pressed(Key::N) {
                actions.next = true;
            }
            if pressed(Key::C) {
                actions.panel = Some(Panel::Subtitles);
            }
            if pressed(Key::Escape) {
                if self.player_panel != Panel::None {
                    actions.panel = Some(Panel::None);
                } else if self.player_fullscreen {
                    actions.fullscreen = Some(false);
                } else {
                    actions.close = true;
                }
            }
        });
        actions
    }

    fn apply_player_actions(&mut self, actions: Actions, ctx: &Context) {
        if let Some(locked) = actions.lock {
            self.player_locked = locked;
            self.player_panel = Panel::None;
            self.controls_until = Instant::now() + CONTROLS_TIMEOUT;
        }
        self.player_remaining ^= actions.remaining;
        self.player_more ^= actions.more;
        if actions.close {
            self.set_player_fullscreen(ctx, false);
            self.stop_playback();
            return;
        }
        if let Some(fullscreen) = actions.fullscreen {
            self.set_player_fullscreen(ctx, fullscreen);
        }
        if let Some(panel) = actions.panel {
            self.player_panel = if self.player_panel == panel {
                Panel::None
            } else {
                panel
            };
        }
        if actions.next {
            self.play_next_episode(ctx);
            return;
        }
        if let Some((season, episode)) = actions.episode {
            if let Some(title) = self
                .playback
                .as_ref()
                .map(|playback| playback.title.clone())
            {
                self.player_panel = Panel::None;
                self.play_episode(&title, season, episode, ctx);
            }
            return;
        }
        if let Some(index) = actions.pengu {
            let stream = self
                .playback
                .as_ref()
                .and_then(|playback| match &playback.pengu {
                    Some(Load::Ready(streams)) => streams.get(index).cloned(),
                    _ => None,
                });
            if let Some(stream) = stream {
                self.player_panel = Panel::None;
                if let (Some(playback), Ok(mpv)) = (&mut self.playback, &self.mpv)
                    && mpv.state.position > 0.0
                {
                    playback.resume = mpv.state.position;
                }
                self.open_direct(stream.media, ctx);
            }
            return;
        }
        if let Some(server) = actions.server {
            let is_anime = self
                .playback
                .as_ref()
                .is_some_and(|playback| playback.target.is_anime());
            if is_anime {
                self.preferences.anime_server = server;
            } else {
                self.preferences.server = server;
            }
            self.player_panel = Panel::None;
            if let Some(playback) = &mut self.playback {
                playback.failed.clear();
                if let Ok(mpv) = &self.mpv
                    && mpv.state.position > 0.0
                {
                    playback.resume = mpv.state.position;
                }
            }
            self.find_stream(ctx);
            return;
        }
        if actions.retry || actions.other_server {
            let other = actions.other_server;
            let is_anime = self
                .playback
                .as_ref()
                .is_some_and(|playback| playback.target.is_anime());
            if let Some(playback) = &mut self.playback {
                if other && let Source::Playing(media) = &playback.source {
                    playback.failed.push(media.server);
                } else if !other {
                    playback.failed.clear();
                }
            }
            if other {
                if is_anime {
                    self.preferences.anime_server = 0;
                } else {
                    self.preferences.server = 0;
                }
            }
            self.find_stream(ctx);
            return;
        }
        let Ok(mpv) = &mut self.mpv else {
            return;
        };
        if actions.toggle_pause {
            mpv.toggle_pause();
        }
        if let Some(seconds) = actions.seek_by {
            mpv.seek_by(seconds);
        }
        if let Some(seconds) = actions.seek_to {
            mpv.seek_to(seconds);
        }
        if let Some(subtitle) = actions.subtitle {
            mpv.select_subtitle(subtitle);
        }
        if let Some(audio) = actions.audio {
            mpv.select_audio(audio);
        }
        if let Some(video) = actions.quality {
            mpv.select_video(video);
        }
        if let Some(speed) = actions.speed {
            mpv.set_speed(speed);
        }
        if actions.fit {
            mpv.set_fit(mpv.fit().next());
        }
        if let Some(change) = actions.volume {
            let volume = mpv.state.volume + change;
            mpv.set_volume(volume);
        }
        if actions.mute {
            mpv.toggle_mute();
        }
    }

    /// Volume, lock and back at the top right, like the app's `PlayerToolbar`.
    fn player_toolbar(
        &self,
        ui: &mut Ui,
        rect: Rect,
        metrics: &Metrics,
        state: &mpv::State,
        actions: &mut Actions,
    ) {
        let (button, top) = if metrics.compact {
            (38.0, rect.top() + 2.0)
        } else {
            (48.0, rect.top() + metrics.padding / 2.0)
        };
        let right = rect.right()
            - if metrics.compact {
                6.0
            } else {
                metrics.padding
            };
        let row = |index: f32| {
            Rect::from_min_size(
                pos2(right - button * (index + 1.0), top),
                Vec2::splat(button),
            )
        };
        let back = if metrics.compact {
            Rect::from_min_size(pos2(rect.left() + 6.0, top), Vec2::splat(button))
        } else {
            Rect::from_center_size(row(0.0).center(), Vec2::splat(42.0))
        };
        if action_button(
            ui,
            back,
            "player back",
            "Close (Esc)",
            |painter, center, color| {
                back_arrow(painter, center, 20.0, color);
            },
        ) {
            actions.close = true;
        }
        let lock = if metrics.compact { row(0.0) } else { row(1.0) };
        if action_button(
            ui,
            lock,
            "player lock",
            "Lock controls",
            |painter, center, color| {
                lock_icon(painter, center, 18.0, color, false);
            },
        ) {
            actions.lock = Some(true);
        }
        // Desktop has no volume keys on the device, so mute and a volume bar sit beside the lock.
        let mute = Rect::from_min_size(pos2(lock.left() - button, top), Vec2::splat(button));
        let muted = state.muted || state.volume <= 0.0;
        if action_button(
            ui,
            mute,
            "player mute",
            "Mute (M)",
            |painter, center, color| {
                speaker_icon(painter, center, 18.0, color, muted);
            },
        ) {
            actions.mute = true;
        }
        if metrics.compact {
            return;
        }
        let slider = Rect::from_min_size(
            pos2(mute.left() - 104.0, mute.center().y - 7.0),
            vec2(96.0, 14.0),
        );
        let response = ui
            .interact(slider, Id::new("player volume"), Sense::click_and_drag())
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text("Volume (↑ ↓)");
        if let Some(pointer) = response.interact_pointer_pos()
            && (response.dragged() || response.clicked())
        {
            let fraction = ((pointer.x - slider.left()) / slider.width()).clamp(0.0, 1.0);
            actions.volume = Some(f64::from(fraction) * 100.0 - state.volume);
        }
        let fraction = if muted {
            0.0
        } else {
            (state.volume / 100.0).clamp(0.0, 1.0) as f32
        };
        let track = Rect::from_center_size(slider.center(), vec2(slider.width(), 4.0));
        let painter = ui.painter();
        painter.rect_filled(track, 2, Color32::from_white_alpha(77));
        painter.rect_filled(
            Rect::from_min_max(
                track.min,
                pos2(track.left() + track.width() * fraction, track.bottom()),
            ),
            2,
            ACCENT,
        );
        if response.hovered() || response.dragged() {
            painter.circle_filled(
                pos2(track.left() + track.width() * fraction, track.center().y),
                6.0,
                ACCENT,
            );
        }
    }

    fn player_side_panel(
        &self,
        ui: &mut Ui,
        rect: Rect,
        state: &mpv::State,
        server: Option<Server>,
        actions: &mut Actions,
    ) {
        let width = (rect.width() * 0.32).clamp(300.0, 420.0);
        let panel = Rect::from_min_max(pos2(rect.right() - width, rect.top()), rect.max);
        // Clicks inside the panel must not reach the video below.
        ui.interact(panel, Id::new("player panel"), Sense::click());
        ui.painter()
            .rect_filled(panel, 0, Color32::from_rgba_premultiplied(13, 13, 13, 240));
        ui.painter().line_segment(
            [panel.left_top(), panel.left_bottom()],
            Stroke::new(1.0_f32, Color32::from_white_alpha(20)),
        );
        let mut child = ui.new_child(
            UiBuilder::new()
                .id_salt("player side panel")
                .max_rect(panel.shrink2(vec2(22.0, 24.0)))
                .layout(Layout::top_down(Align::Min)),
        );
        let ui = &mut child;
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(self.player_panel.title())
                    .font(strong(22.0))
                    .color(Color32::WHITE),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .add(Button::new(RichText::new("Close").font(semibold(13.0))).corner_radius(14))
                    .clicked()
                {
                    actions.panel = Some(Panel::None);
                }
            });
        });
        ui.add_space(14.0);
        ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                match self.player_panel {
                    Panel::Subtitles => {
                        let none = !state.subtitle_tracks().any(|track| track.selected);
                        if option_row(ui, "Off", None, none) {
                            actions.subtitle = Some(None);
                        }
                        let mut any = false;
                        for track in state.subtitle_tracks() {
                            any = true;
                            let detail = track.external.then_some("Added by Vortex");
                            if option_row(ui, &track.label(), detail, track.selected) {
                                actions.subtitle = Some(Some(track.id));
                            }
                        }
                        if !any {
                            ui.add_space(8.0);
                            ui.label(muted("This stream has no subtitles."));
                        }
                    }
                    Panel::Audio => {
                        let mut any = false;
                        for track in state.audio_tracks() {
                            any = true;
                            if option_row(
                                ui,
                                &track.label(),
                                track.codec.as_deref(),
                                track.selected,
                            ) {
                                actions.audio = Some(track.id);
                            }
                        }
                        if !any {
                            ui.label(muted("Audio tracks appear once the stream loads."));
                        }
                    }
                    Panel::Speed => {
                        for speed in SPEEDS {
                            let label = if speed == 1.0 {
                                "Normal".to_owned()
                            } else {
                                format!("{speed}×")
                            };
                            if option_row(ui, &label, None, (state.speed - speed).abs() < 0.01) {
                                actions.speed = Some(speed);
                            }
                        }
                    }
                    Panel::Sources => {
                        let is_anime = self
                            .playback
                            .as_ref()
                            .is_some_and(|playback| playback.target.is_anime());
                        let (chosen, list): (usize, &[Server]) = if is_anime {
                            (self.preferences.anime_server, &Server::ANIME_ALL)
                        } else {
                            (self.preferences.server, &Server::ALL)
                        };
                        if option_row(ui, "Auto", Some("The fastest working server"), chosen == 0) {
                            actions.server = Some(0);
                        }
                        for (index, item) in list.iter().enumerate() {
                            let playing = server == Some(*item);
                            let detail = playing.then_some("Playing now");
                            if option_row(ui, item.label(), detail, chosen == index + 1) {
                                actions.server = Some(index + 1);
                            }
                        }
                        // Shown only once PenguPlay is added in Settings, as in the app.
                        if let Some(streams) = self.playback.as_ref().and_then(|p| p.pengu.as_ref()) {
                            ui.add_space(14.0);
                            ui.label(RichText::new(pengu::NAME).font(semibold(14.0)).color(MUTED));
                            ui.add_space(6.0);
                            match streams {
                                Load::Ready(streams) => {
                                    let playing = self.playback.as_ref().and_then(|p| match &p.source {
                                        Source::Playing(media) => Some(media.url.clone()),
                                        Source::Resolving(_) => None,
                                    });
                                    for (index, stream) in streams.iter().enumerate() {
                                        let label = format!("{} · {}", pengu::NAME, stream.quality);
                                        let detail = (!stream.detail.is_empty()).then_some(stream.detail.as_str());
                                        let current = playing.as_deref() == Some(stream.media.url.as_str());
                                        if option_row(ui, &label, detail, current) && !current {
                                            actions.pengu = Some(index);
                                        }
                                    }
                                }
                                Load::Failed(error) => {
                                    ui.label(muted(error.clone()));
                                }
                                _ => {
                                    ui.label(muted(format!("Looking for {} streams…", pengu::NAME)));
                                }
                            }
                        }
                    }
                    Panel::Quality => {
                        let tracks = state.video_tracks();
                        let auto = state.video_choice.is_none();
                        let best = tracks.first().map(|track| track.quality_label());
                        if option_row(ui, "Auto", best.as_deref().map(|_| "The best the stream offers"), auto) {
                            actions.quality = Some(None);
                        }
                        for track in &tracks {
                            let chosen = state.video_choice == Some(track.id);
                            let detail = (auto && track.selected).then_some("Playing now");
                            if option_row(ui, &track.quality_label(), detail, chosen) {
                                actions.quality = Some(Some(track.id));
                            }
                        }
                        if tracks.len() <= 1 {
                            ui.add_space(8.0);
                            ui.label(muted(if tracks.is_empty() {
                                "Qualities appear once the stream loads."
                            } else {
                                "This stream comes in one quality. Other servers in Sources may offer more."
                            }));
                        }
                    }
                    Panel::Episodes => self.episodes_panel(ui, actions),
                    Panel::None => {}
                }
            });
    }

    fn episodes_panel(&self, ui: &mut Ui, actions: &mut Actions) {
        let Some(playback) = &self.playback else {
            return;
        };
        let Some(detail) = self
            .detail
            .as_ref()
            .filter(|detail| detail.summary.key() == playback.title.key())
        else {
            ui.label(muted("Open the show's page to choose an episode."));
            return;
        };
        let season = detail.season.unwrap_or(playback.episode.0);
        match &detail.episodes {
            Load::Ready(episodes) => {
                for item in episodes {
                    let current = playback.episode == (season, item.episode_number);
                    let label = format!("{}. {}", item.episode_number, item.name);
                    let detail = item.air_date.clone().filter(|date| !date.is_empty());
                    if option_row(ui, &label, detail.as_deref(), current) && !current {
                        actions.episode = Some((season, item.episode_number));
                    }
                }
            }
            Load::Failed(error) => {
                ui.label(muted(error.clone()));
            }
            _ => {
                ui.label(muted("Loading episodes…"));
            }
        }
    }
}

fn center_controls(
    ui: &mut Ui,
    rect: Rect,
    metrics: &Metrics,
    state: &mpv::State,
    loading: bool,
    actions: &mut Actions,
) {
    let center = rect.center() - vec2(0.0, metrics.lift);
    let offset = metrics.play / 2.0 + metrics.gap + metrics.side / 2.0;
    let back = Rect::from_center_size(center - vec2(offset, 0.0), Vec2::splat(metrics.side));
    if side_button(ui, back, "player rewind", "Back 10 seconds (←)", true) {
        actions.seek_by = Some(-10.0);
    }
    let forward = Rect::from_center_size(center + vec2(offset, 0.0), Vec2::splat(metrics.side));
    if side_button(
        ui,
        forward,
        "player forward",
        "Forward 10 seconds (→)",
        false,
    ) {
        actions.seek_by = Some(10.0);
    }
    let play = Rect::from_center_size(center, Vec2::splat(metrics.play));
    let response = ui
        .interact(play, Id::new("player play"), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(if state.paused {
            "Play (Space)"
        } else {
            "Pause (Space)"
        });
    let painter = ui.painter();
    // The app's play button: the accent colour, with a soft shadow.
    for (grow, alpha) in [(10.0, 14), (6.0, 24), (3.0, 40)] {
        painter.circle_filled(
            center + vec2(0.0, 4.0),
            metrics.play / 2.0 + grow,
            Color32::from_black_alpha(alpha),
        );
    }
    painter.circle_filled(
        center,
        metrics.play / 2.0,
        if response.hovered() {
            ACCENT.gamma_multiply(0.88)
        } else {
            ACCENT
        },
    );
    let icon = metrics.play * 0.3;
    if loading {
        spinner(painter, center, icon * 0.8, ON_ACCENT, ui.input(|i| i.time));
        ui.ctx().request_repaint();
    } else if state.paused || state.ended {
        play_icon(
            painter,
            center + vec2(icon * 0.12, 0.0),
            icon * 1.15,
            ON_ACCENT,
        );
    } else {
        let bar = vec2(icon * 0.28, icon * 1.1);
        for side in [-1.0, 1.0] {
            painter.rect_filled(
                Rect::from_center_size(center + vec2(side * icon * 0.3, 0.0), bar),
                2,
                ON_ACCENT,
            );
        }
    }
    if response.clicked() && !loading {
        actions.toggle_pause = true;
    }
}

/// The title block above the timeline.
struct Details<'a> {
    title: &'a str,
    episode: &'a str,
    release: &'a str,
}

/// What the action row offers.
struct Row {
    fit: Fit,
    has_episodes: bool,
    next: Option<(u32, u32)>,
    remaining: bool,
    more: bool,
    fullscreen: bool,
}

/// "12:03 / 45:10", or "−33:07" when showing the time left, like the app's runtime pill.
fn runtime(position: f64, duration: f64, remaining: bool) -> String {
    if remaining {
        format!("−{}", mpv::clock((duration - position).max(0.0)))
    } else {
        format!(
            "{} / {}",
            mpv::clock(position),
            mpv::clock(duration.max(0.0))
        )
    }
}

fn speed_label(speed: f64) -> String {
    let text = format!("{speed:.2}");
    format!("{}x", text.trim_end_matches('0').trim_end_matches('.'))
}

/// The bottom of the player, like the app's: title and episode, the timeline, then the action
/// buttons with the runtime pill and fullscreen on the right.
fn bottom_controls(
    ui: &mut Ui,
    rect: Rect,
    metrics: &Metrics,
    state: &mpv::State,
    details: Details<'_>,
    row: Row,
    actions: &mut Actions,
) {
    let compact = metrics.compact;
    let left = rect.left() + metrics.padding;
    let right = rect.right() - metrics.padding;
    let button = if compact { 36.0 } else { 48.0 };
    let row_top = rect.bottom() - if compact { 4.0 } else { metrics.padding * 0.6 } - button;
    // The track sits a little above the action row, as in the app's Slider.
    let track_y = if compact {
        row_top - 11.0
    } else {
        row_top - 13.0
    };
    let position = timeline(ui, left, right, track_y, compact, state, actions);
    let duration = state.duration.max(0.0);

    // Text above the timeline.
    let painter = ui.painter();
    if compact {
        let y = track_y - 13.0;
        let text = runtime(position, duration, row.remaining);
        let galley = painter.layout_no_wrap(text, medium(12.0), Color32::from_white_alpha(235));
        let pill = Rect::from_min_size(
            pos2(left + 4.0, y - galley.size().y - 4.0),
            galley.size() + vec2(8.0, 4.0),
        );
        painter.galley(pill.min + vec2(4.0, 2.0), galley, Color32::WHITE);
        if ui
            .interact(pill, Id::new("player runtime compact"), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand)
            .clicked()
        {
            actions.remaining = true;
        }
        let label = format!("{} · {}", speed_label(state.speed), row.fit.label());
        let galley =
            ui.painter()
                .layout_no_wrap(label, medium(11.0), Color32::from_white_alpha(210));
        let chip = Rect::from_min_size(
            pos2(
                right - 4.0 - galley.size().x - 14.0,
                y - galley.size().y - 4.0,
            ),
            galley.size() + vec2(14.0, 4.0),
        );
        let response = ui
            .interact(chip, Id::new("player speed chip"), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand);
        let painter = ui.painter();
        painter.rect_filled(chip, 6, Color32::from_black_alpha(90));
        painter.galley(chip.min + vec2(7.0, 2.0), galley, Color32::WHITE);
        if response.clicked() {
            actions.panel = Some(Panel::Speed);
        }
    } else {
        let width = right - left;
        let mut y = track_y - 26.0;
        let line = |text: &str, font: FontId, color: Color32, y: &mut f32| {
            if text.is_empty() {
                return;
            }
            let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font, color);
            job.wrap.max_width = width;
            job.wrap.max_rows = 1;
            job.wrap.break_anywhere = true;
            let galley = ui.painter().layout_job(job);
            *y -= galley.size().y;
            ui.painter().galley(pos2(left + 2.0, *y), galley, color);
        };
        line(
            details.release,
            medium(metrics.meta),
            Color32::from_white_alpha(173),
            &mut y,
        );
        line(
            details.episode,
            medium(metrics.info),
            Color32::from_white_alpha(230),
            &mut y,
        );
        line(
            details.title,
            semibold(metrics.title),
            Color32::WHITE,
            &mut y,
        );
    }

    // The action buttons.
    let mut items: Vec<(&'static str, String)> = Vec::new();
    if let Some((season, episode)) = row.next {
        items.push(("next", format!("Next episode: S{season} E{episode} (N)")));
    }
    items.push(("subs", "Subtitles (C)".to_owned()));
    items.push(("audio", "Audio".to_owned()));
    items.push(("quality", "Quality".to_owned()));
    items.push(("fit", row.fit.label().to_owned()));
    items.push(("sources", "Sources".to_owned()));
    if row.has_episodes {
        items.push(("episodes", "Episodes".to_owned()));
    }
    items.push(("speed", format!("Speed {}", speed_label(state.speed))));
    let overflow = !compact && items.len() > 5;
    let shown = if overflow && !row.more {
        5
    } else {
        items.len()
    };
    let mut x = left - if compact { 0.0 } else { 3.0 };
    let glyph = if compact { 20.0 } else { 24.0 };
    for (kind, hint) in items.iter().take(shown) {
        let cell = Rect::from_min_size(pos2(x, row_top), Vec2::splat(button));
        x += button;
        let size = if *kind == "next" && !compact {
            34.0
        } else {
            glyph
        };
        if action_button(ui, cell, kind, hint, |painter, center, color| {
            action_icon(painter, kind, center, size * 0.86, color);
        }) {
            match *kind {
                "next" => actions.next = true,
                "subs" => actions.panel = Some(Panel::Subtitles),
                "audio" => actions.panel = Some(Panel::Audio),
                "fit" => actions.fit = true,
                "quality" => actions.panel = Some(Panel::Quality),
                "sources" => actions.panel = Some(Panel::Sources),
                "episodes" => actions.panel = Some(Panel::Episodes),
                "speed" => actions.panel = Some(Panel::Speed),
                _ => {}
            }
        }
    }
    if overflow {
        let cell = Rect::from_min_size(pos2(x, row_top), Vec2::splat(button));
        let more = row.more;
        let hint = if more {
            "Fewer actions"
        } else {
            "More actions"
        };
        if action_button(ui, cell, "player more", hint, |painter, center, color| {
            chevron(painter, center, 14.0, more, color);
        }) {
            actions.more = true;
        }
    }

    // Fullscreen, then the runtime pill, on the right.
    let full = Rect::from_min_size(pos2(right - button, row_top), Vec2::splat(button));
    let fullscreen = row.fullscreen;
    let hint = if fullscreen {
        "Exit full screen (F)"
    } else {
        "Full screen (F)"
    };
    if action_button(
        ui,
        full,
        "player fullscreen",
        hint,
        |painter, center, color| {
            fullscreen_icon(painter, center, glyph * 0.62, color, fullscreen);
        },
    ) {
        actions.fullscreen = Some(!fullscreen);
    }
    if compact {
        return;
    }
    let text = runtime(position, duration, row.remaining);
    let galley = ui
        .painter()
        .layout_no_wrap(text, semibold(metrics.time + 1.0), Color32::WHITE);
    let pill_size = galley.size() + vec2(24.0, 12.0);
    let pill = Rect::from_min_size(
        pos2(
            full.left() - 12.0 - pill_size.x,
            row_top + (button - pill_size.y) / 2.0,
        ),
        pill_size,
    );
    let response = ui
        .interact(pill, Id::new("player runtime"), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(if row.remaining {
            "Show elapsed time"
        } else {
            "Show remaining time"
        });
    let painter = ui.painter();
    painter.rect_filled(
        pill,
        pill.height() / 2.0,
        Color32::from_white_alpha(if response.hovered() { 40 } else { 26 }),
    );
    painter.galley(pill.min + vec2(12.0, 6.0), galley, Color32::WHITE);
    if response.clicked() {
        actions.remaining = true;
    }
}

/// The app's timeline: a rounded track, buffered and played parts in the accent colour, and a
/// ringed thumb that grows while it's held. Returns the position to show (the drag position
/// while scrubbing).
fn timeline(
    ui: &mut Ui,
    left: f32,
    right: f32,
    y: f32,
    compact: bool,
    state: &mpv::State,
    actions: &mut Actions,
) -> f64 {
    let bar = Rect::from_min_max(pos2(left, y - 14.0), pos2(right, y + 14.0));
    let response = ui
        .interact(bar, Id::new("player seek"), Sense::click_and_drag())
        .on_hover_cursor(CursorIcon::PointingHand);
    let duration = state.duration.max(0.0);
    let hover_fraction = response
        .hover_pos()
        .or_else(|| response.interact_pointer_pos())
        .map(|pos| ((pos.x - left) / (right - left)).clamp(0.0, 1.0));
    let drag_id = Id::new("player seek drag");
    if let Some(fraction) = hover_fraction.filter(|_| response.dragged() && duration > 0.0) {
        ui.ctx()
            .data_mut(|data| data.insert_temp(drag_id, fraction));
    }
    let dragging: Option<f32> = ui.ctx().data(|data| data.get_temp(drag_id));
    if (response.drag_stopped() || response.clicked()) && duration > 0.0 {
        if let Some(fraction) = dragging.or(hover_fraction) {
            actions.seek_to = Some(f64::from(fraction) * duration);
        }
        ui.ctx().data_mut(|data| data.remove::<f32>(drag_id));
    }
    let position = dragging
        .filter(|_| response.dragged())
        .map_or(state.position, |fraction| f64::from(fraction) * duration);
    let fraction_of = |value: f64| {
        if duration > 0.0 {
            (value / duration).clamp(0.0, 1.0) as f32
        } else {
            0.0
        }
    };
    let played = fraction_of(position);
    let buffered = fraction_of(state.buffered).max(played);
    let active = duration > 0.0 && (response.is_pointer_button_down_on() || response.dragged());
    let thick = match (compact, active || response.hovered()) {
        (true, true) => 7.0,
        (true, false) => 4.0,
        (false, true) => 10.0,
        (false, false) => 6.0,
    };
    let at = |fraction: f32| left + (right - left) * fraction;
    let track = Rect::from_min_max(pos2(left, y - thick / 2.0), pos2(right, y + thick / 2.0));
    let radius = thick / 2.0;
    let painter = ui.painter();
    painter.rect_filled(track, radius, Color32::from_white_alpha(77));
    painter.rect_filled(
        Rect::from_min_max(track.min, pos2(at(buffered), track.bottom())),
        radius,
        ACCENT.gamma_multiply(0.35),
    );
    painter.rect_filled(
        Rect::from_min_max(track.min, pos2(at(played), track.bottom())),
        radius,
        ACCENT,
    );
    if duration > 0.0 && !compact {
        let center = pos2(at(played), y);
        let thumb = thick * if active { 1.25 } else { 1.05 };
        painter.circle_filled(center, thumb + 2.0, Color32::from_black_alpha(64));
        painter.circle_filled(center, thumb, ACCENT);
        painter.circle_filled(center, thumb * 0.42, Color32::WHITE);
    }
    if let Some(fraction) = hover_fraction.filter(|_| duration > 0.0 && response.hovered()) {
        let label = mpv::clock(f64::from(fraction) * duration);
        let galley = painter.layout_no_wrap(label, semibold(12.5), Color32::WHITE);
        let size = galley.size() + vec2(16.0, 8.0);
        let tip = Rect::from_center_size(
            pos2(
                // `clamp` panics when the bar is narrower than the tip, as in a small window.
                at(fraction)
                    .min(right - size.x / 2.0)
                    .max(left + size.x / 2.0),
                y - 28.0,
            ),
            size,
        );
        painter.rect_filled(tip, 8, Color32::from_black_alpha(200));
        painter.galley(tip.min + vec2(8.0, 4.0), galley, Color32::WHITE);
    }
    position
}

/// The app's locked overlay: a big lock in the middle; clicking it unlocks.
fn locked_overlay(ui: &mut Ui, rect: Rect, actions: &mut Actions) {
    let center = rect.center() - vec2(0.0, 12.0);
    let circle = Rect::from_center_size(center, Vec2::splat(78.0));
    let response = ui
        .interact(circle, Id::new("player unlock"), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand);
    let painter = ui.painter();
    painter.circle_filled(
        center,
        39.0,
        Color32::from_white_alpha(if response.hovered() { 40 } else { 26 }),
    );
    painter.circle_stroke(
        center,
        39.0,
        Stroke::new(1.0_f32, Color32::from_white_alpha(40)),
    );
    lock_icon(painter, center, 30.0, Color32::WHITE, false);
    painter.text(
        pos2(center.x, circle.bottom() + 12.0),
        Align2::CENTER_TOP,
        "Click to unlock",
        semibold(14.0),
        Color32::WHITE,
    );
    if response.clicked() {
        actions.lock = Some(false);
    }
}

fn next_episode_card(
    ui: &mut Ui,
    rect: Rect,
    metrics: &Metrics,
    next: (u32, u32),
    actions: &mut Actions,
) {
    let card = Rect::from_min_size(
        pos2(
            rect.right() - metrics.padding - 250.0,
            rect.bottom() - 210.0,
        ),
        vec2(250.0, 64.0),
    );
    let response = ui
        .interact(card, Id::new("player next card"), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand);
    let painter = ui.painter();
    painter.rect(
        card,
        16,
        if response.hovered() {
            Color32::WHITE
        } else {
            TEXT
        },
        Stroke::NONE,
        StrokeKind::Inside,
    );
    play_icon(
        painter,
        pos2(card.left() + 30.0, card.center().y),
        16.0,
        INK,
    );
    painter.text(
        pos2(card.left() + 52.0, card.center().y - 9.0),
        Align2::LEFT_CENTER,
        "Next episode",
        strong(15.0),
        INK,
    );
    painter.text(
        pos2(card.left() + 52.0, card.center().y + 11.0),
        Align2::LEFT_CENTER,
        format!("Season {} · Episode {}", next.0, next.1),
        medium(12.5),
        Color32::from_gray(70),
    );
    if response.clicked() {
        actions.next = true;
    }
}

fn player_error(ui: &mut Ui, rect: Rect, error: &str, has_player: bool, actions: &mut Actions) {
    let width = (rect.width() - 48.0).min(520.0);
    let card = Rect::from_center_size(rect.center(), vec2(width, 200.0));
    let mut child = ui.new_child(
        UiBuilder::new()
            .id_salt("player error")
            .max_rect(card)
            .layout(Layout::top_down(Align::Center)),
    );
    let ui = &mut child;
    ui.label(
        RichText::new("Couldn't play this")
            .font(strong(24.0))
            .color(Color32::WHITE),
    );
    ui.add_space(8.0);
    ui.label(
        RichText::new(error)
            .size(14.5)
            .color(Color32::from_white_alpha(200)),
    );
    ui.add_space(18.0);
    ui.horizontal(|ui| {
        let buttons = if has_player { 3.0 } else { 1.0 };
        ui.add_space(((width - buttons * 150.0 - (buttons - 1.0) * 8.0) / 2.0).max(0.0));
        if has_player {
            if sized_button(ui, "Try again", true, vec2(150.0, 42.0), 14.5).clicked() {
                actions.retry = true;
            }
            if sized_button(ui, "Another server", false, vec2(150.0, 42.0), 14.5).clicked() {
                actions.other_server = true;
            }
        }
        if sized_button(ui, "Back", false, vec2(150.0, 42.0), 14.5).clicked() {
            actions.close = true;
        }
    });
}

fn option_row(ui: &mut Ui, label: &str, detail: Option<&str>, selected: bool) -> bool {
    let height = if detail.is_some() { 54.0 } else { 44.0 };
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click());
    let response = response.on_hover_cursor(CursorIcon::PointingHand);
    let painter = ui.painter();
    let fill = if selected {
        Color32::from_white_alpha(30)
    } else if response.hovered() {
        Color32::from_white_alpha(14)
    } else {
        Color32::TRANSPARENT
    };
    painter.rect_filled(rect, 12, fill);
    let text_left = rect.left() + 14.0;
    if let Some(detail) = detail {
        painter.text(
            pos2(text_left, rect.center().y - 9.0),
            Align2::LEFT_CENTER,
            label,
            if selected {
                semibold(15.0)
            } else {
                medium(15.0)
            },
            Color32::WHITE,
        );
        painter.text(
            pos2(text_left, rect.center().y + 11.0),
            Align2::LEFT_CENTER,
            detail,
            medium(12.5),
            MUTED,
        );
    } else {
        painter.text(
            pos2(text_left, rect.center().y),
            Align2::LEFT_CENTER,
            label,
            if selected {
                semibold(15.0)
            } else {
                medium(15.0)
            },
            Color32::WHITE,
        );
    }
    if selected {
        let check = pos2(rect.right() - 22.0, rect.center().y);
        let stroke = Stroke::new(2.2_f32, Color32::WHITE);
        painter.line_segment([check + vec2(-6.0, 0.0), check + vec2(-2.0, 4.0)], stroke);
        painter.line_segment([check + vec2(-2.0, 4.0), check + vec2(6.0, -5.0)], stroke);
    }
    response.clicked()
}

/// The app's round player action: a faint white disc with a hairline ring, 3 px inside `rect`.
fn action_button(
    ui: &mut Ui,
    rect: Rect,
    id: &str,
    hint: &str,
    icon: impl FnOnce(&Painter, Pos2, Color32),
) -> bool {
    let response = ui
        .interact(rect, Id::new(("player action", id)), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(hint);
    let painter = ui.painter();
    let radius = rect.width() / 2.0 - 3.0;
    painter.circle_filled(
        rect.center(),
        radius,
        Color32::from_white_alpha(if response.hovered() { 46 } else { 26 }),
    );
    painter.circle_stroke(
        rect.center(),
        radius,
        Stroke::new(1.0_f32, Color32::from_white_alpha(20)),
    );
    icon(painter, rect.center(), Color32::WHITE);
    response.clicked()
}

fn side_button(ui: &mut Ui, rect: Rect, id: &str, hint: &str, back: bool) -> bool {
    let response = ui
        .interact(rect, Id::new(id), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(hint);
    let painter = ui.painter();
    painter.circle_filled(
        rect.center(),
        rect.width() / 2.0,
        Color32::from_white_alpha(if response.hovered() { 50 } else { 31 }),
    );
    painter.circle_stroke(
        rect.center(),
        rect.width() / 2.0,
        Stroke::new(1.0_f32, Color32::from_white_alpha(26)),
    );
    skip_icon(
        painter,
        rect.center(),
        rect.width() * 0.26,
        Color32::WHITE,
        back,
    );
    response.clicked()
}

/// A circular arrow with "10" inside, like the app's Replay10 / Forward10.
fn skip_icon(painter: &Painter, center: Pos2, radius: f32, color: Color32, back: bool) {
    let stroke = Stroke::new(2.2_f32, color);
    let (start, end) = (-0.35 * std::f32::consts::PI, 1.45 * std::f32::consts::PI);
    let direction = if back { -1.0 } else { 1.0 };
    let points: Vec<Pos2> = (0..=24)
        .map(|step| {
            let angle = start + (end - start) * step as f32 / 24.0;
            center + vec2(direction * radius * angle.cos(), -radius * angle.sin())
        })
        .collect();
    let tip = points[0];
    painter.add(egui::Shape::line(points, stroke));
    let arrow = radius * 0.42;
    painter.add(egui::Shape::convex_polygon(
        vec![
            tip + vec2(direction * arrow * 0.9, -arrow * 0.1),
            tip + vec2(-direction * arrow * 0.3, -arrow * 0.75),
            tip + vec2(-direction * arrow * 0.25, arrow * 0.6),
        ],
        color,
        Stroke::NONE,
    ));
    painter.text(
        center,
        Align2::CENTER_CENTER,
        "10",
        strong(radius * 0.8),
        color,
    );
}

fn spinner(painter: &Painter, center: Pos2, radius: f32, color: Color32, time: f64) {
    let start = (time * 5.0) as f32;
    let points: Vec<Pos2> = (0..=20)
        .map(|step| {
            let angle = start + 4.4 * step as f32 / 20.0;
            center + vec2(angle.cos(), angle.sin()) * radius
        })
        .collect();
    painter.add(egui::Shape::line(points, Stroke::new(3.0_f32, color)));
}

fn fullscreen_icon(painter: &Painter, center: Pos2, size: f32, color: Color32, exit: bool) {
    let stroke = Stroke::new(2.0_f32, color);
    let h = size / 2.0;
    let arm = size * 0.32;
    for (sx, sy) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
        let corner = center + vec2(sx * h, sy * h);
        let (along_x, along_y) = if exit {
            (vec2(sx * arm, 0.0), vec2(0.0, sy * arm))
        } else {
            (vec2(-sx * arm, 0.0), vec2(0.0, -sy * arm))
        };
        let pivot = if exit {
            corner - vec2(sx * arm, sy * arm)
        } else {
            corner
        };
        painter.line_segment([pivot, pivot + along_x], stroke);
        painter.line_segment([pivot, pivot + along_y], stroke);
    }
}

fn speaker_icon(painter: &Painter, center: Pos2, size: f32, color: Color32, muted: bool) {
    let h = size / 2.0;
    let body = vec![
        center + vec2(-h, -h * 0.35),
        center + vec2(-h * 0.45, -h * 0.35),
        center + vec2(h * 0.1, -h * 0.9),
        center + vec2(h * 0.1, h * 0.9),
        center + vec2(-h * 0.45, h * 0.35),
        center + vec2(-h, h * 0.35),
    ];
    painter.add(egui::Shape::convex_polygon(body, color, Stroke::NONE));
    let stroke = Stroke::new(1.8_f32, color);
    if muted {
        let c = center + vec2(h * 0.65, 0.0);
        let d = h * 0.32;
        painter.line_segment([c + vec2(-d, -d), c + vec2(d, d)], stroke);
        painter.line_segment([c + vec2(-d, d), c + vec2(d, -d)], stroke);
    } else {
        for radius in [h * 0.55, h * 0.95] {
            let points: Vec<Pos2> = (0..=10)
                .map(|step| {
                    let angle = -0.8 + 1.6 * step as f32 / 10.0;
                    center + vec2(h * 0.1, 0.0) + vec2(angle.cos(), angle.sin()) * radius
                })
                .collect();
            painter.add(egui::Shape::line(points, stroke));
        }
    }
}

/// The action row's glyphs, drawn to fit a `size` square.
fn action_icon(painter: &Painter, kind: &str, center: Pos2, size: f32, color: Color32) {
    let k = size / 20.0;
    let stroke = Stroke::new(1.7_f32, color);
    let at = |x: f32, y: f32| center + vec2(x * k, y * k);
    match kind {
        "fit" => {
            // Aspect ratio: a frame with two corner marks.
            let rect = Rect::from_min_max(at(-9.0, -6.5), at(9.0, 6.5));
            painter.rect_stroke(rect, 2.0 * k, stroke, StrokeKind::Middle);
            painter.line_segment([at(-5.5, -3.0), at(-5.5, 0.0)], stroke);
            painter.line_segment([at(-5.5, -3.0), at(-2.5, -3.0)], stroke);
            painter.line_segment([at(5.5, 3.0), at(5.5, 0.0)], stroke);
            painter.line_segment([at(5.5, 3.0), at(2.5, 3.0)], stroke);
        }
        "quality" => {
            // An "HD" badge.
            let rect = Rect::from_min_max(at(-9.5, -7.0), at(9.5, 7.0));
            painter.rect_stroke(rect, 2.5 * k, stroke, StrokeKind::Middle);
            painter.text(center, Align2::CENTER_CENTER, "HD", strong(9.5 * k), color);
        }
        "speed" => {
            let points: Vec<Pos2> = (0..=14)
                .map(|step| {
                    let angle = std::f32::consts::PI * (0.85 + 1.3 * step as f32 / 14.0);
                    at(0.0, 3.0) + vec2(angle.cos(), angle.sin()) * 9.0 * k
                })
                .collect();
            painter.add(egui::Shape::line(points, stroke));
            painter.line_segment([at(0.0, 3.0), at(4.5, -3.5)], Stroke::new(2.0_f32, color));
            painter.circle_filled(at(0.0, 3.0), 1.6 * k, color);
        }
        "subs" => {
            let rect = Rect::from_min_max(at(-9.0, -7.0), at(9.0, 7.0));
            painter.rect_filled(rect, 2.5 * k, color);
            let ink = Color32::from_black_alpha(200);
            let line = Stroke::new(1.8_f32, ink);
            painter.line_segment([at(-5.5, 1.0), at(-1.5, 1.0)], line);
            painter.line_segment([at(0.5, 1.0), at(5.5, 1.0)], line);
            painter.line_segment([at(-5.5, 4.0), at(2.0, 4.0)], line);
        }
        "audio" => {
            // A filled waveform.
            for (x, h) in [
                (-7.5, 4.0),
                (-3.75, 9.0),
                (0.0, 13.0),
                (3.75, 8.0),
                (7.5, 5.0),
            ] {
                painter.rect_filled(
                    Rect::from_center_size(at(x, 0.0), vec2(2.4 * k, h * k)),
                    1.2 * k,
                    color,
                );
            }
        }
        "sources" => {
            // Stacked layers.
            for dy in [3.5_f32, 0.0, -3.5] {
                painter.add(egui::Shape::convex_polygon(
                    vec![
                        at(0.0, dy - 4.0),
                        at(9.0, dy),
                        at(0.0, dy + 4.0),
                        at(-9.0, dy),
                    ],
                    if dy < 0.0 {
                        color
                    } else {
                        Color32::TRANSPARENT
                    },
                    stroke,
                ));
            }
        }
        "episodes" => {
            for dy in [-5.0, 0.0, 5.0] {
                painter.rect_filled(
                    Rect::from_center_size(at(-6.5, dy), vec2(3.0 * k, 3.0 * k)),
                    0.8 * k,
                    color,
                );
                painter.line_segment([at(-3.0, dy), at(8.5, dy)], stroke);
            }
        }
        "next" => {
            play_icon(painter, at(-1.5, 0.0), 13.0 * k, color);
            painter.rect_filled(
                Rect::from_center_size(at(7.0, 0.0), vec2(2.4 * k, 12.0 * k)),
                1.0 * k,
                color,
            );
        }
        _ => {}
    }
}

/// Material's ArrowBack: a shaft with an open arrow head.
fn back_arrow(painter: &Painter, center: Pos2, size: f32, color: Color32) {
    let h = size / 2.0;
    let stroke = Stroke::new(2.2_f32, color);
    painter.line_segment(
        [center + vec2(-h * 0.8, 0.0), center + vec2(h * 0.8, 0.0)],
        stroke,
    );
    painter.line_segment(
        [
            center + vec2(-h * 0.8, 0.0),
            center + vec2(-h * 0.05, -h * 0.75),
        ],
        stroke,
    );
    painter.line_segment(
        [
            center + vec2(-h * 0.8, 0.0),
            center + vec2(-h * 0.05, h * 0.75),
        ],
        stroke,
    );
}

/// A padlock; `open` lifts the shackle off one side.
fn lock_icon(painter: &Painter, center: Pos2, size: f32, color: Color32, open: bool) {
    let h = size / 2.0;
    let body = Rect::from_min_max(
        center + vec2(-h * 0.75, -h * 0.1),
        center + vec2(h * 0.75, h * 0.9),
    );
    painter.rect_filled(body, h * 0.15, color);
    let shackle_center = center + vec2(if open { h * 0.45 } else { 0.0 }, -h * 0.1);
    let radius = h * 0.45;
    let points: Vec<Pos2> = (0..=12)
        .map(|step| {
            let angle = std::f32::consts::PI * (1.0 + step as f32 / 12.0);
            shackle_center + vec2(angle.cos() * radius, angle.sin() * radius * 1.25)
        })
        .collect();
    painter.add(egui::Shape::line(points, Stroke::new(h * 0.18, color)));
    painter.circle_filled(body.center(), h * 0.12, Color32::from_black_alpha(180));
}
