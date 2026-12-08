// SPDX-License-Identifier: GPL-3.0-only
//! The full-window player, laid out like the Vortex app's: title at the top, rewind,
//! play/pause and forward in the middle, the seek bar and action pills at the bottom, and
//! side panels for subtitles, audio, speed, sources and episodes. Video comes from libmpv.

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
        }
    }
}

/// Sizes from the app's `PlayerLayoutMetrics`, by window width.
struct Metrics {
    padding: f32,
    title: f32,
    info: f32,
    gap: f32,
    play: f32,
    side: f32,
    time: f32,
}

impl Metrics {
    fn for_width(width: f32) -> Self {
        let (padding, title, info, gap, play_icon, play_pad, side_icon, side_pad, time) =
            if width >= 1440.0 {
                (28.0, 28.0, 16.0, 112.0, 44.0, 18.0, 34.0, 14.0, 14.0)
            } else if width >= 1024.0 {
                (24.0, 24.0, 15.0, 88.0, 42.0, 16.0, 32.0, 13.0, 13.0)
            } else if width >= 768.0 {
                (20.0, 22.0, 14.0, 72.0, 38.0, 14.0, 30.0, 12.0, 12.0)
            } else {
                (16.0, 18.0, 13.0, 40.0, 30.0, 10.0, 26.0, 8.0, 12.0)
            };
        Self {
            padding,
            title,
            info,
            gap,
            play: play_icon + 2.0 * (play_pad + 8.0),
            side: side_icon * 0.85 + 2.0 * (side_pad + 4.0),
            time,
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
    /// Debug builds only: `VORTEX_DEBUG_PLAY=<url or file>` opens the player on that video,
    /// so the player can be checked without a streaming server.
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
                let metrics = Metrics::for_width(rect.width());
                let surface = ui.interact(rect, Id::new("player surface"), Sense::click());
                if let Ok(mpv) = &mut self.mpv {
                    mpv.paint(ui, rect);
                } else {
                    ui.painter().rect_filled(rect, 0, Color32::BLACK);
                }
                if surface.double_clicked() {
                    actions.fullscreen = Some(!self.player_fullscreen);
                } else if surface.clicked() {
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
                // Scrims so white controls read on any picture, as the app does.
                fade(
                    painter,
                    Rect::from_min_size(rect.min, vec2(rect.width(), 170.0)),
                    [
                        Color32::from_black_alpha(190),
                        Color32::from_black_alpha(190),
                        Color32::TRANSPARENT,
                        Color32::TRANSPARENT,
                    ],
                );
                fade(
                    painter,
                    Rect::from_min_max(pos2(rect.left(), rect.bottom() - 230.0), rect.max),
                    [
                        Color32::TRANSPARENT,
                        Color32::TRANSPARENT,
                        Color32::from_black_alpha(210),
                        Color32::from_black_alpha(210),
                    ],
                );
                self.player_header(
                    ui,
                    rect,
                    &metrics,
                    &title,
                    &subtitle,
                    server,
                    &state,
                    &mut actions,
                );
                if let Some(error) = &error {
                    player_error(ui, rect, error, self.mpv.is_ok(), &mut actions);
                } else {
                    center_controls(ui, rect, &metrics, &state, loading, &mut actions);
                    if loading {
                        let message = if resolving {
                            "Finding the fastest ad-free stream…"
                        } else if state.loaded {
                            "Buffering…"
                        } else {
                            "Opening the stream…"
                        };
                        ui.painter().text(
                            rect.center() + vec2(0.0, metrics.play / 2.0 + 30.0),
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
                    .is_some_and(|playback| playback.title.kind() == Kind::Tv);
                bottom_controls(
                    ui,
                    rect,
                    &metrics,
                    &state,
                    self.mpv.as_ref().map_or(Fit::Fit, mpv::Mpv::fit),
                    has_episodes,
                    next,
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
        if playback.title.kind() != Kind::Tv {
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
        let auto = self.preferences.chosen_server().is_none();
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
            if let Some(alternate) = self.extractor.alternate(&media.embed_url, &media.url) {
                self.open_direct(alternate, ctx);
            } else {
                self.extractor.invalidate(&media);
                if auto && playback.failed.len() < Server::ALL.len() {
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
        if let Some(server) = actions.server {
            self.preferences.server = server;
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
            if let Some(playback) = &mut self.playback {
                if other && let Source::Playing(media) = &playback.source {
                    playback.failed.push(media.server);
                } else if !other {
                    playback.failed.clear();
                }
            }
            if other {
                self.preferences.server = 0;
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

    #[allow(clippy::too_many_arguments)]
    fn player_header(
        &self,
        ui: &mut Ui,
        rect: Rect,
        metrics: &Metrics,
        title: &str,
        subtitle: &str,
        server: Option<Server>,
        state: &mpv::State,
        actions: &mut Actions,
    ) {
        let top = rect.top() + metrics.padding;
        let left = rect.left() + metrics.padding;
        let back = Rect::from_min_size(pos2(left, top), Vec2::splat(44.0));
        if round_button(
            ui,
            back,
            "player back",
            "Back (Esc)",
            |painter, center, color| {
                chevron(painter, center, 15.0, true, color);
            },
        ) {
            actions.close = true;
        }
        let text_left = back.right() + 14.0;
        let painter = ui.painter();
        let title_galley = painter.layout(
            title.to_owned(),
            strong(metrics.title),
            Color32::WHITE,
            (rect.width() * 0.55).max(200.0),
        );
        let title_height = title_galley.size().y;
        painter.galley(pos2(text_left, top), title_galley, Color32::WHITE);
        let mut info = subtitle.to_owned();
        if let Some(server) = server {
            if !info.is_empty() {
                info.push_str("  ·  ");
            }
            info.push_str(server.label());
        }
        painter.text(
            pos2(text_left, top + title_height + 4.0),
            Align2::LEFT_TOP,
            info,
            medium(metrics.info),
            Color32::from_white_alpha(200),
        );
        // Volume and fullscreen at the top right.
        let right = rect.right() - metrics.padding;
        let full = Rect::from_min_size(pos2(right - 44.0, top), Vec2::splat(44.0));
        let fullscreen = self.player_fullscreen;
        if round_button(
            ui,
            full,
            "player fullscreen",
            if fullscreen {
                "Exit fullscreen (F)"
            } else {
                "Fullscreen (F)"
            },
            |painter, center, color| fullscreen_icon(painter, center, 16.0, color, fullscreen),
        ) {
            actions.fullscreen = Some(!fullscreen);
        }
        let mute = Rect::from_min_size(pos2(full.left() - 54.0, top), Vec2::splat(44.0));
        let muted = state.muted || state.volume <= 0.0;
        if round_button(
            ui,
            mute,
            "player mute",
            "Mute (M)",
            |painter, center, color| {
                speaker_icon(painter, center, 16.0, color, muted);
            },
        ) {
            actions.mute = true;
        }
        let slider = Rect::from_min_size(pos2(mute.left() - 112.0, top + 15.0), vec2(100.0, 14.0));
        let response = ui.interact(slider, Id::new("player volume"), Sense::click_and_drag());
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
        painter.rect_filled(track, 2, Color32::from_white_alpha(70));
        painter.rect_filled(
            Rect::from_min_max(
                track.min,
                pos2(track.left() + track.width() * fraction, track.bottom()),
            ),
            2,
            Color32::WHITE,
        );
        painter.circle_filled(
            pos2(track.left() + track.width() * fraction, track.center().y),
            if response.hovered() || response.dragged() {
                7.0
            } else {
                5.0
            },
            Color32::WHITE,
        );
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
                        let chosen = self.preferences.server;
                        if option_row(ui, "Auto", Some("The fastest working server"), chosen == 0) {
                            actions.server = Some(0);
                        }
                        for (index, item) in Server::ALL.iter().enumerate() {
                            let playing = server == Some(*item);
                            let detail = playing.then_some("Playing now");
                            if option_row(ui, item.label(), detail, chosen == index + 1) {
                                actions.server = Some(index + 1);
                            }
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
    let center = rect.center();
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
    painter.circle_filled(
        center + vec2(0.0, 4.0),
        metrics.play / 2.0 + 4.0,
        Color32::from_black_alpha(60),
    );
    painter.circle_filled(
        center,
        metrics.play / 2.0,
        if response.hovered() {
            Color32::from_gray(225)
        } else {
            TEXT
        },
    );
    let icon = metrics.play * 0.3;
    if loading {
        spinner(painter, center, icon * 0.8, INK, ui.input(|i| i.time));
        ui.ctx().request_repaint();
    } else if state.paused || state.ended {
        play_icon(painter, center + vec2(icon * 0.12, 0.0), icon * 1.15, INK);
    } else {
        let bar = vec2(icon * 0.28, icon * 1.1);
        for side in [-1.0, 1.0] {
            painter.rect_filled(
                Rect::from_center_size(center + vec2(side * icon * 0.3, 0.0), bar),
                2,
                INK,
            );
        }
    }
    if response.clicked() && !loading {
        actions.toggle_pause = true;
    }
}

#[allow(clippy::too_many_arguments)]
fn bottom_controls(
    ui: &mut Ui,
    rect: Rect,
    metrics: &Metrics,
    state: &mpv::State,
    fit: Fit,
    has_episodes: bool,
    next: Option<(u32, u32)>,
    actions: &mut Actions,
) {
    let left = rect.left() + metrics.padding;
    let right = rect.right() - metrics.padding;
    let pills_height = 40.0;
    let pills_top = rect.bottom() - metrics.padding - pills_height;
    let times_top = pills_top - 34.0;
    let bar_y = times_top - 12.0;
    // The seek bar.
    let bar = Rect::from_min_max(pos2(left, bar_y - 12.0), pos2(right, bar_y + 12.0));
    let response = ui
        .interact(bar, Id::new("player seek"), Sense::click_and_drag())
        .on_hover_cursor(CursorIcon::PointingHand);
    let duration = state.duration.max(0.0);
    let hover_fraction = response
        .hover_pos()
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
    let played = if duration > 0.0 {
        (position / duration).clamp(0.0, 1.0) as f32
    } else {
        0.0
    };
    let buffered = if duration > 0.0 {
        (state.buffered / duration).clamp(0.0, 1.0) as f32
    } else {
        0.0
    };
    let thick = if response.hovered() || response.dragged() {
        6.0
    } else {
        4.0
    };
    let track = Rect::from_min_max(
        pos2(left, bar_y - thick / 2.0),
        pos2(right, bar_y + thick / 2.0),
    );
    let at = |fraction: f32| left + (right - left) * fraction;
    let painter = ui.painter();
    painter.rect_filled(track, 3, Color32::from_white_alpha(60));
    painter.rect_filled(
        Rect::from_min_max(track.min, pos2(at(buffered.max(played)), track.bottom())),
        3,
        Color32::from_white_alpha(110),
    );
    painter.rect_filled(
        Rect::from_min_max(track.min, pos2(at(played), track.bottom())),
        3,
        Color32::WHITE,
    );
    painter.circle_filled(pos2(at(played), bar_y), thick + 3.0, Color32::WHITE);
    if let Some(fraction) = hover_fraction.filter(|_| duration > 0.0) {
        let x = at(fraction);
        let label = mpv::clock(f64::from(fraction) * duration);
        let galley = painter.layout_no_wrap(label, semibold(12.5), Color32::WHITE);
        let size = galley.size() + vec2(16.0, 8.0);
        let tip = Rect::from_center_size(
            pos2(
                x.clamp(left + size.x / 2.0, right - size.x / 2.0),
                bar_y - 26.0,
            ),
            size,
        );
        painter.rect_filled(tip, 8, Color32::from_black_alpha(200));
        painter.galley(tip.min + vec2(8.0, 4.0), galley, Color32::WHITE);
    }
    // Time pills, as the app shows them under the bar.
    time_pill(
        ui,
        pos2(left, times_top),
        &mpv::clock(position),
        metrics.time,
        false,
    );
    let remaining = if duration > 0.0 {
        mpv::clock(duration)
    } else {
        "--:--".to_owned()
    };
    time_pill(ui, pos2(right, times_top), &remaining, metrics.time, true);
    // The action pill row, centred.
    let mut items: Vec<(&str, String)> = vec![
        ("fit", fit.label().to_owned()),
        (
            "speed",
            if (state.speed - 1.0).abs() < 0.01 {
                "1×".to_owned()
            } else {
                format!("{}×", state.speed)
            },
        ),
        ("subs", "Subs".to_owned()),
        ("audio", "Audio".to_owned()),
        ("sources", "Sources".to_owned()),
    ];
    if has_episodes {
        items.push(("episodes", "Episodes".to_owned()));
    }
    if next.is_some() {
        items.push(("next", "Next".to_owned()));
    }
    let font = semibold(13.0);
    let widths: Vec<f32> = items
        .iter()
        .map(|(_, label)| {
            ui.painter()
                .layout_no_wrap(label.clone(), font.clone(), Color32::WHITE)
                .size()
                .x
                + 52.0
        })
        .collect();
    let total: f32 = widths.iter().sum::<f32>() + 8.0;
    let row = Rect::from_center_size(
        pos2(rect.center().x, pills_top + pills_height / 2.0),
        vec2(
            total.min(rect.width() - 2.0 * metrics.padding),
            pills_height,
        ),
    );
    let painter = ui.painter();
    painter.rect(
        row,
        20,
        Color32::from_black_alpha(128),
        Stroke::new(1.0_f32, Color32::from_white_alpha(50)),
        StrokeKind::Inside,
    );
    let mut x = row.left() + 4.0;
    for ((kind, label), width) in items.iter().zip(widths) {
        let item = Rect::from_min_size(pos2(x, row.top() + 3.0), vec2(width, pills_height - 6.0));
        x += width;
        let response = ui
            .interact(item, Id::new(("player pill", *kind)), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand);
        let painter = ui.painter();
        if response.hovered() {
            painter.rect_filled(item, 17, Color32::from_white_alpha(28));
        }
        let icon_center = pos2(item.left() + 22.0, item.center().y);
        pill_icon(painter, kind, icon_center, Color32::WHITE);
        painter.text(
            pos2(item.left() + 36.0, item.center().y),
            Align2::LEFT_CENTER,
            label,
            font.clone(),
            Color32::WHITE,
        );
        if response.clicked() {
            match *kind {
                "fit" => actions.fit = true,
                "speed" => actions.panel = Some(Panel::Speed),
                "subs" => actions.panel = Some(Panel::Subtitles),
                "audio" => actions.panel = Some(Panel::Audio),
                "sources" => actions.panel = Some(Panel::Sources),
                "episodes" => actions.panel = Some(Panel::Episodes),
                "next" => actions.next = true,
                _ => {}
            }
        }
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

fn time_pill(ui: &Ui, anchor: Pos2, text: &str, size: f32, right: bool) {
    let painter = ui.painter();
    let galley = painter.layout_no_wrap(text.to_owned(), semibold(size), Color32::WHITE);
    let pill = vec2(galley.size().x + 20.0, galley.size().y + 8.0);
    let min = if right {
        anchor - vec2(pill.x, 0.0)
    } else {
        anchor
    };
    let rect = Rect::from_min_size(min, pill);
    painter.rect_filled(rect, pill.y / 2.0, Color32::from_black_alpha(110));
    painter.galley(rect.min + vec2(10.0, 4.0), galley, Color32::WHITE);
}

fn round_button(
    ui: &mut Ui,
    rect: Rect,
    id: &str,
    hint: &str,
    icon: impl FnOnce(&Painter, Pos2, Color32),
) -> bool {
    let response = ui
        .interact(rect, Id::new(id), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(hint);
    let painter = ui.painter();
    painter.circle_filled(
        rect.center(),
        rect.width() / 2.0,
        Color32::from_black_alpha(if response.hovered() { 150 } else { 90 }),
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

fn pill_icon(painter: &Painter, kind: &str, center: Pos2, color: Color32) {
    let stroke = Stroke::new(1.6_f32, color);
    match kind {
        "fit" => {
            let rect = Rect::from_center_size(center, vec2(16.0, 11.0));
            painter.rect_stroke(rect, 2, stroke, StrokeKind::Middle);
            painter.line_segment(
                [
                    rect.left_top() + vec2(3.0, 3.0),
                    rect.left_top() + vec2(3.0, 6.0),
                ],
                stroke,
            );
            painter.line_segment(
                [
                    rect.right_bottom() - vec2(3.0, 3.0),
                    rect.right_bottom() - vec2(3.0, 6.0),
                ],
                stroke,
            );
        }
        "speed" => {
            let points: Vec<Pos2> = (0..=12)
                .map(|step| {
                    let angle = std::f32::consts::PI * (1.0 + step as f32 / 12.0);
                    center + vec2(0.0, 3.0) + vec2(angle.cos(), angle.sin()) * 8.0
                })
                .collect();
            painter.add(egui::Shape::line(points, stroke));
            painter.line_segment([center + vec2(0.0, 3.0), center + vec2(4.0, -3.0)], stroke);
        }
        "subs" => {
            let rect = Rect::from_center_size(center, vec2(17.0, 12.0));
            painter.rect_stroke(rect, 2, stroke, StrokeKind::Middle);
            painter.line_segment(
                [
                    pos2(rect.left() + 3.0, center.y + 1.5),
                    pos2(rect.left() + 8.0, center.y + 1.5),
                ],
                stroke,
            );
            painter.line_segment(
                [
                    pos2(rect.left() + 10.0, center.y + 1.5),
                    pos2(rect.right() - 3.0, center.y + 1.5),
                ],
                stroke,
            );
        }
        "audio" => speaker_icon(painter, center, 14.0, color, false),
        "sources" => {
            for dy in [-4.0, 0.0, 4.0] {
                painter.line_segment([center + vec2(-7.0, dy), center + vec2(7.0, dy)], stroke);
            }
        }
        "episodes" => {
            for dy in [-4.0, 0.0, 4.0] {
                painter.circle_filled(center + vec2(-6.0, dy), 1.3, color);
                painter.line_segment([center + vec2(-3.0, dy), center + vec2(7.0, dy)], stroke);
            }
        }
        "next" => {
            play_icon(painter, center - vec2(2.0, 0.0), 10.0, color);
            painter.line_segment(
                [center + vec2(5.0, -5.0), center + vec2(5.0, 5.0)],
                Stroke::new(2.0_f32, color),
            );
        }
        _ => {}
    }
}
