// SPDX-License-Identifier: GPL-3.0-only
//! Settings, laid out like the Vortex app's settings home: a profile card, quick rows, then
//! every area as a tile that opens its own page with the app's grouped rows and switches.

use super::*;

/// A Settings page beyond the home.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    Profiles,
    Shortcuts,
    Playback,
    Subtitles,
    Sources,
    Layout,
    Homescreen,
    Advanced,
    About,
}

impl Section {
    fn title(self) -> &'static str {
        match self {
            Self::Profiles => "Profiles",
            Self::Shortcuts => "Keyboard shortcuts",
            Self::Playback => "Playback",
            Self::Subtitles => "Subtitles & audio",
            Self::Sources => "Sources",
            Self::Layout => "Layout",
            Self::Homescreen => "Home",
            Self::Advanced => "Advanced",
            Self::About => "About",
        }
    }
}

/// The settings tiles, as the app's grid.
const TILES: [(Section, &str, Tile); 7] = [
    (Section::Playback, "Playback", Tile::Play),
    (Section::Subtitles, "Subtitles", Tile::Subtitles),
    (Section::Sources, "Sources", Tile::Sources),
    (Section::Layout, "Layout", Tile::Layout),
    (Section::Homescreen, "Home", Tile::Home),
    (Section::Advanced, "Advanced", Tile::Advanced),
    (Section::About, "About", Tile::About),
];

#[derive(Clone, Copy)]
enum Tile {
    Play,
    Subtitles,
    Sources,
    Layout,
    Home,
    Advanced,
    About,
    Profiles,
    Keyboard,
}

/// Subtitle sizes, with mpv's font size for each.
pub const SUBTITLE_SIZES: [(&str, u32); 4] = [
    ("Small", 38),
    ("Medium", 46),
    ("Large", 56),
    ("Extra large", 66),
];
/// Preferred subtitle languages (mpv language lists); an empty list is Off.
pub const SUBTITLE_LANGUAGES: [(&str, &str); 4] = [
    ("English", "en,eng"),
    ("Hindi", "hi,hin"),
    ("Japanese", "ja,jpn"),
    ("Off", ""),
];
/// Preferred audio languages; English falls back to Hindi, as Vortex always has.
pub const AUDIO_LANGUAGES: [(&str, &str); 4] = [
    ("English", "en,eng,hi,hin"),
    ("Hindi", "hi,hin,en,eng"),
    ("Japanese", "ja,jpn,en,eng"),
    ("Original", ""),
];

impl Vortex {
    /// Hands the subtitle and audio preferences to the player.
    pub(crate) fn apply_player_preferences(&mut self) {
        let preferences = &self.preferences;
        let languages = SUBTITLE_LANGUAGES
            .iter()
            .find(|(_, list)| *list == preferences.subtitle_languages)
            .map_or("en,eng", |(_, list)| *list);
        let (size, audio) = (
            preferences.subtitle_size,
            preferences.audio_languages.clone(),
        );
        if let Ok(mpv) = &mut self.mpv {
            mpv.apply_preferences(size, (!languages.is_empty()).then_some(languages), &audio);
        }
    }

    pub(crate) fn settings(&mut self, ui: &mut Ui) {
        let width = ui.available_width().min(760.0);
        // Centre the column on wide windows.
        let side = ((ui.available_width() - width) / 2.0).max(0.0);
        let before = (
            self.preferences.subtitle_size,
            self.preferences.subtitle_languages.clone(),
            self.preferences.audio_languages.clone(),
        );
        ui.horizontal_top(|ui| {
            ui.add_space(side);
            ui.vertical(|ui| {
                ui.set_width(width);
                match self.settings_section {
                    None => self.settings_home(ui),
                    Some(section) => {
                        if page_title(ui, section.title()) {
                            self.settings_section = None;
                            return;
                        }
                        ui.add_space(18.0);
                        match section {
                            Section::Profiles => self.profiles_page(ui),
                            Section::Shortcuts => shortcuts_page(ui),
                            Section::Playback => self.playback_page(ui),
                            Section::Subtitles => self.subtitles_page(ui),
                            Section::Sources => self.sources_page(ui),
                            Section::Layout => self.layout_page(ui),
                            Section::Homescreen => self.homescreen_page(ui),
                            Section::Advanced => self.advanced_page(ui),
                            Section::About => self.about_page(ui),
                        }
                    }
                }
            });
        });
        let after = (
            self.preferences.subtitle_size,
            self.preferences.subtitle_languages.clone(),
            self.preferences.audio_languages.clone(),
        );
        if before != after {
            self.apply_player_preferences();
        }
    }

    /// The settings home: title, profile card, quick rows and the tile grid.
    fn settings_home(&mut self, ui: &mut Ui) {
        ui.label(RichText::new("Settings").font(display(34.0)).color(TEXT));
        ui.add_space(16.0);
        if let Some(choice) = self.profile_card(ui) {
            match choice {
                CardChoice::Open => self.settings_section = Some(Section::Profiles),
                CardChoice::Switch => self.show_profiles(false),
            }
        }
        ui.add_space(14.0);
        let profiles = self.profiles.profiles.len();
        let rows = [
            (
                Section::Profiles,
                Tile::Profiles,
                "Profiles".to_owned(),
                format!("{profiles} on this device · names, colours and PIN locks"),
            ),
            (
                Section::Shortcuts,
                Tile::Keyboard,
                "Keyboard shortcuts".to_owned(),
                "Search, the player and fullscreen from the keyboard".to_owned(),
            ),
        ];
        for (section, icon, title, subtitle) in rows {
            if hub_row(ui, icon, &title, &subtitle) {
                self.settings_section = Some(section);
            }
            ui.add_space(10.0);
        }
        ui.add_space(12.0);
        ui.label(
            RichText::new("SETTINGS")
                .font(semibold(13.0))
                .extra_letter_spacing(1.5)
                .color(MUTED),
        );
        ui.add_space(10.0);
        let width = ui.available_width();
        let columns = if width >= 640.0 { 4 } else { 2 };
        let gap = 10.0;
        let tile_width = (width - gap * (columns - 1) as f32) / columns as f32;
        for chunk in TILES.chunks(columns) {
            let (row, _) = ui.allocate_exact_size(vec2(width, 104.0), Sense::hover());
            for (index, (section, title, icon)) in chunk.iter().enumerate() {
                let rect = Rect::from_min_size(
                    row.min + vec2(index as f32 * (tile_width + gap), 0.0),
                    vec2(tile_width, 104.0),
                );
                if hub_tile(ui, rect, *icon, title) {
                    self.settings_section = Some(*section);
                }
            }
            ui.add_space(gap);
        }
        ui.add_space(18.0);
        ui.vertical_centered(|ui| {
            ui.label(
                RichText::new(concat!("Vortex for desktop ", env!("CARGO_PKG_VERSION")))
                    .size(12.5)
                    .color(MUTED),
            );
        });
    }

    /// The app's profile card: the wordmark, a round avatar, the name and Switch profile.
    fn profile_card(&mut self, ui: &mut Ui) -> Option<CardChoice> {
        let profile = self.active_profile()?.clone();
        let width = ui.available_width();
        let (rect, response) = ui.allocate_exact_size(vec2(width, 150.0), Sense::click());
        let response = response.on_hover_cursor(CursorIcon::PointingHand);
        let painter = ui.painter();
        // A wash of the accent into the card colour, as the app's gradient.
        painter.rect_filled(rect, 28, CARD);
        // A wash of the accent fading to the right, as the app's gradient: faint layers that
        // all keep the card's rounded left corners.
        for step in 0..14 {
            let reach = 1.0 - step as f32 / 14.0;
            let layer = Rect::from_min_size(rect.min, vec2(rect.width() * reach, rect.height()));
            painter.rect_filled(
                layer,
                CornerRadius {
                    nw: 28,
                    sw: 28,
                    ne: if step == 0 { 28 } else { 0 },
                    se: if step == 0 { 28 } else { 0 },
                },
                ACCENT.gamma_multiply(0.014),
            );
        }
        let painter = ui.painter();
        painter.rect_stroke(
            rect,
            28,
            Stroke::new(
                1.0_f32,
                Color32::from_white_alpha(if response.hovered() { 40 } else { 18 }),
            ),
            StrokeKind::Inside,
        );
        let mut wordmark_ui = ui.new_child(UiBuilder::new().max_rect(Rect::from_min_size(
            rect.min + vec2(20.0, 18.0),
            vec2(200.0, 26.0),
        )));
        wordmark(&mut wordmark_ui, &self.logo, 20.0);
        let center = pos2(rect.left() + 52.0, rect.bottom() - 52.0);
        let color = profile.color();
        let painter = ui.painter();
        painter.circle_filled(center, 32.0, color.gamma_multiply(0.35));
        painter.circle_stroke(center, 31.0, Stroke::new(2.0_f32, color));
        painter.text(
            center,
            Align2::CENTER_CENTER,
            profile.initial(),
            strong(26.0),
            TEXT,
        );
        let name = fitted_text(ui, &profile.name, display(22.0), TEXT, width - 180.0, 1);
        let name_top = center.y - 30.0;
        ui.painter()
            .galley(pos2(rect.left() + 100.0, name_top), name, TEXT);
        // Switch profile, as a small dark pill.
        let label = ui
            .painter()
            .layout_no_wrap("Switch profile".to_owned(), strong(13.0), TEXT);
        let pill = Rect::from_min_size(
            pos2(rect.left() + 100.0, center.y + 4.0),
            vec2(label.size().x + 44.0, 30.0),
        );
        let switch = ui
            .interact(pill, Id::new("switch profile"), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand);
        let painter = ui.painter();
        painter.rect_filled(
            pill,
            15,
            Color32::from_black_alpha(if switch.hovered() { 120 } else { 77 }),
        );
        swap_icon(painter, pos2(pill.left() + 18.0, pill.center().y), ACCENT);
        painter.galley(
            pos2(pill.left() + 32.0, pill.center().y - label.size().y / 2.0),
            label,
            TEXT,
        );
        chevron(
            painter,
            pos2(rect.right() - 28.0, center.y),
            10.0,
            false,
            SOFT_TEXT,
        );
        if switch.clicked() {
            Some(CardChoice::Switch)
        } else if response.clicked() {
            Some(CardChoice::Open)
        } else {
            None
        }
    }

    fn profiles_page(&mut self, ui: &mut Ui) {
        group(ui, |ui| {
            switch_row(
                ui,
                "Open the last profile at start",
                Some("Skips the profile screen. Locked profiles still ask for their PIN."),
                &mut self.profiles.remember_last,
            );
        });
        ui.add_space(16.0);
        let mut choice = None;
        group(ui, |ui| {
            if nav_row(ui, "Switch profile", Some("Choose who's watching")) {
                choice = Some(false);
            }
            divider(ui);
            if nav_row(
                ui,
                "Manage profiles",
                Some("Add, rename or remove profiles, and set or clear PINs"),
            ) {
                choice = Some(true);
            }
        });
        note(
            ui,
            "Profiles stay on this device. Each has its own library, watch history and recent \
             searches. There's no account or sign-in.",
        );
        if let Some(managing) = choice {
            self.show_profiles(managing);
        }
    }

    fn playback_page(&mut self, ui: &mut Ui) {
        let preferences = &mut self.preferences;
        group(ui, |ui| {
            switch_row(
                ui,
                "Play the next episode automatically",
                Some("Starts the next episode when one ends"),
                &mut preferences.autoplay_next,
            );
        });
        ui.add_space(16.0);
        group(ui, |ui| {
            choice_row(
                ui,
                "Default server",
                Some("Auto picks the fastest ad-free server each time"),
                |ui| {
                    let names: Vec<&str> = (0..=Server::ALL.len()).map(server_name).collect();
                    if let Some(index) = search::dropdown_chip(
                        ui,
                        "settings server",
                        server_name(preferences.server),
                        &names,
                    ) {
                        preferences.server = index;
                    }
                },
            );
        });
    }

    fn subtitles_page(&mut self, ui: &mut Ui) {
        let preferences = &mut self.preferences;
        group(ui, |ui| {
            choice_row(ui, "Subtitle size", None, |ui| {
                for (name, size) in SUBTITLE_SIZES {
                    if pill(ui, name, preferences.subtitle_size == size, 32.0, 13.0).clicked() {
                        preferences.subtitle_size = size;
                    }
                }
            });
            divider(ui);
            choice_row(
                ui,
                "Subtitle language",
                Some(
                    "Turned on by default when a stream has it. Off starts every video without subtitles.",
                ),
                |ui| {
                    for (name, list) in SUBTITLE_LANGUAGES {
                        if pill(ui, name, preferences.subtitle_languages == list, 32.0, 13.0)
                            .clicked()
                        {
                            preferences.subtitle_languages = list.to_owned();
                        }
                    }
                },
            );
            divider(ui);
            choice_row(
                ui,
                "Audio language",
                Some("Chosen when a stream has several. Original keeps the stream's own."),
                |ui| {
                    for (name, list) in AUDIO_LANGUAGES {
                        if pill(ui, name, preferences.audio_languages == list, 32.0, 13.0).clicked()
                        {
                            preferences.audio_languages = list.to_owned();
                        }
                    }
                },
            );
        });
        note(
            ui,
            "Changes apply to the next video you play. The player's Subs and Audio buttons switch tracks for the one playing.",
        );
    }

    fn sources_page(&mut self, ui: &mut Ui) {
        group(ui, |ui| {
            info_row(ui, "Vortex servers", "Built in · always on");
        });
        ui.add_space(16.0);
        let preferences = &mut self.preferences;
        let (pengu_input, pengu_invalid) = (&mut self.pengu_input, &mut self.pengu_invalid);
        let configured = !preferences.pengu_link.is_empty();
        group(ui, |ui| {
            let status = if !configured {
                "Disabled · add your PenguPlay link to enable"
            } else if preferences.pengu_enabled {
                "Enabled · streams show as a separate group in Sources"
            } else {
                "Off · your link is saved"
            };
            if configured {
                switch_row(
                    ui,
                    pengu::NAME,
                    Some(status),
                    &mut preferences.pengu_enabled,
                );
            } else {
                info_row(ui, pengu::NAME, status);
            }
            divider(ui);
            Frame::new()
                .inner_margin(Margin::symmetric(20, 14))
                .show(ui, |ui| {
                    ui.label(
                        RichText::new(if configured {
                            "Saved. Your link is hidden for privacy."
                        } else {
                            "Sign in to PenguPlay, copy your personal addon link (it ends in \
                             manifest.json) and paste it here. Without a signed-in link PenguPlay \
                             only returns a \"You must sign in\" stream."
                        })
                        .size(13.0)
                        .color(MUTED),
                    );
                    ui.add_space(10.0);
                    if !configured {
                        let response = ui.add(
                            TextEdit::singleline(pengu_input)
                                .hint_text("PenguPlay addon link")
                                .password(true)
                                .margin(Margin::symmetric(14, 11))
                                .background_color(BACKGROUND)
                                .desired_width(ui.available_width()),
                        );
                        if response.changed() {
                            *pengu_invalid = false;
                        }
                        if *pengu_invalid {
                            ui.label(
                                RichText::new("That isn't a pengu.uk link")
                                    .size(12.5)
                                    .color(DANGER),
                            );
                        }
                        ui.add_space(8.0);
                    }
                    ui.horizontal(|ui| {
                        if !configured
                            && ui
                                .add_enabled(
                                    !pengu_input.trim().is_empty(),
                                    Button::new("Save link"),
                                )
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
        });
    }

    fn layout_page(&mut self, ui: &mut Ui) {
        let preferences = &mut self.preferences;
        group(ui, |ui| {
            choice_row(
                ui,
                "Poster size",
                Some("For rows and catalog pages"),
                |ui| {
                    for (size, name) in [
                        (PosterSize::Compact, "Compact"),
                        (PosterSize::Standard, "Standard"),
                        (PosterSize::Large, "Large"),
                    ] {
                        if pill(ui, name, preferences.poster_size == size, 32.0, 13.0).clicked() {
                            preferences.poster_size = size;
                        }
                    }
                },
            );
        });
    }

    fn homescreen_page(&mut self, ui: &mut Ui) {
        let preferences = &mut self.preferences;
        group(ui, |ui| {
            switch_row(
                ui,
                "Rotate featured titles",
                Some("The hero moves to the next title every few seconds"),
                &mut preferences.autoplay_featured,
            );
            divider(ui);
            switch_row(
                ui,
                "Show Continue Watching",
                Some("Titles you started, at the top of Home"),
                &mut preferences.show_continue_watching,
            );
        });
    }

    fn advanced_page(&mut self, ui: &mut Ui) {
        let mut clear_history = false;
        let mut clear_searches = false;
        group(ui, |ui| {
            clear_history = danger_row(
                ui,
                "clear history",
                "Clear watch history",
                "Removes Continue Watching and where you left off, for this profile",
            );
            divider(ui);
            clear_searches = danger_row(
                ui,
                "clear searches",
                "Clear recent searches",
                "For this profile",
            );
        });
        if clear_history {
            self.history.clear();
            self.history_offset = 0.0;
        }
        if clear_searches {
            self.search_history.clear();
        }
    }

    fn about_page(&mut self, ui: &mut Ui) {
        group(ui, |ui| {
            info_row(
                ui,
                "Vortex for desktop",
                concat!("Version ", env!("CARGO_PKG_VERSION"), " · GPL-3.0"),
            );
        });
        ui.add_space(16.0);
        let site = site_url();
        group(ui, |ui| {
            for (index, (path, name)) in [
                ("dmca", "DMCA policy"),
                ("terms", "Terms of service"),
                ("privacy", "Privacy policy"),
            ]
            .into_iter()
            .enumerate()
            {
                if index > 0 {
                    divider(ui);
                }
                if nav_row(ui, name, None) {
                    ui.ctx()
                        .open_url(OpenUrl::new_tab(format!("{site}/{path}")));
                }
            }
        });
        note(
            ui,
            "The bundled Inter font is under the SIL Open Font License.",
        );
    }
}

enum CardChoice {
    Open,
    Switch,
}

/// A page's title with the app's back button. Returns whether back was clicked.
fn page_title(ui: &mut Ui, title: &str) -> bool {
    ui.horizontal(|ui| {
        let (rect, response) = ui.allocate_exact_size(Vec2::splat(40.0), Sense::click());
        let response = response
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text("Back (Esc)");
        ui.painter()
            .rect_filled(rect, 12, if response.hovered() { HOVER } else { PANEL });
        draw_icon(ui.painter(), Icon::Back, rect.center(), 16.0, TEXT);
        ui.add_space(6.0);
        ui.label(RichText::new(title).font(semibold(30.0)).color(TEXT));
        response.clicked() || ui.input(|input| input.key_pressed(Key::Escape))
    })
    .inner
}

/// The app's settings group: a rounded surface with a hairline edge.
fn group(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    Frame::new()
        .fill(PANEL)
        .corner_radius(18)
        .stroke(Stroke::new(1.0_f32, Color32::from_white_alpha(14)))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 0.0;
            add(ui);
        });
}

fn divider(ui: &mut Ui) {
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(width, 1.0), Sense::hover());
    ui.painter().line_segment(
        [rect.left_center() + vec2(20.0, 0.0), rect.right_center()],
        Stroke::new(1.0_f32, Color32::from_white_alpha(14)),
    );
}

fn note(ui: &mut Ui, text: &str) {
    ui.add_space(10.0);
    ui.horizontal(|ui| {
        ui.add_space(8.0);
        ui.label(RichText::new(text).size(12.5).color(MUTED));
    });
}

/// Lays out a row's title and optional description, leaving `trailing` px on the right.
fn row_text(
    ui: &Ui,
    title: &str,
    description: Option<&str>,
    width: f32,
) -> (Arc<Galley>, Option<Arc<Galley>>) {
    let title = fitted_text(ui, title, medium(16.0), TEXT, width, 1);
    let description =
        description.map(|text| fitted_text(ui, text, FontId::proportional(14.0), MUTED, width, 2));
    (title, description)
}

fn row_height(title: &Galley, description: Option<&Arc<Galley>>) -> f32 {
    title.size().y + description.map_or(0.0, |galley| galley.size().y + 4.0) + 32.0
}

/// The app's switch row: title and description, and a switch on the right.
fn switch_row(ui: &mut Ui, title: &str, description: Option<&str>, value: &mut bool) {
    let width = ui.available_width();
    let (title_galley, description) = row_text(ui, title, description, width - 120.0);
    let height = row_height(&title_galley, description.as_ref());
    let (rect, response) = ui.allocate_exact_size(vec2(width, height), Sense::click());
    let response = response.on_hover_cursor(CursorIcon::PointingHand);
    if response.clicked() {
        *value = !*value;
    }
    let painter = ui.painter();
    if response.hovered() {
        painter.rect_filled(rect, 18, Color32::from_white_alpha(6));
    }
    let mut y = rect.top() + 16.0;
    let title_height = title_galley.size().y;
    painter.galley(pos2(rect.left() + 20.0, y), title_galley, TEXT);
    y += title_height + 4.0;
    if let Some(description) = description {
        painter.galley(pos2(rect.left() + 20.0, y), description, MUTED);
    }
    // The switch: an accent track with a dark thumb when on, as the app's.
    let on = ui.ctx().animate_bool_with_time(response.id, *value, 0.15);
    let track =
        Rect::from_center_size(pos2(rect.right() - 46.0, rect.center().y), vec2(52.0, 32.0));
    let off_track = Color32::from_white_alpha(40);
    let fill = lerp_color(off_track, ACCENT, on);
    painter.rect_filled(track, 16, fill);
    let thumb_x = egui::lerp(track.left() + 16.0..=track.right() - 16.0, on);
    let thumb_color = lerp_color(MUTED, ON_ACCENT, on);
    painter.circle_filled(
        pos2(thumb_x, track.center().y),
        egui::lerp(8.0..=12.0, on),
        thumb_color,
    );
}

fn lerp_color(from: Color32, to: Color32, t: f32) -> Color32 {
    let mix = |a: u8, b: u8| (f32::from(a) + (f32::from(b) - f32::from(a)) * t).round() as u8;
    Color32::from_rgba_premultiplied(
        mix(from.r(), to.r()),
        mix(from.g(), to.g()),
        mix(from.b(), to.b()),
        mix(from.a(), to.a()),
    )
}

/// A row that opens something: title, description and a chevron.
fn nav_row(ui: &mut Ui, title: &str, description: Option<&str>) -> bool {
    let width = ui.available_width();
    let (title_galley, description) = row_text(ui, title, description, width - 80.0);
    let height = row_height(&title_galley, description.as_ref());
    let (rect, response) = ui.allocate_exact_size(vec2(width, height), Sense::click());
    let response = response.on_hover_cursor(CursorIcon::PointingHand);
    let painter = ui.painter();
    if response.hovered() {
        painter.rect_filled(rect, 18, Color32::from_white_alpha(6));
    }
    let mut y = rect.top() + 16.0;
    let title_height = title_galley.size().y;
    painter.galley(pos2(rect.left() + 20.0, y), title_galley, TEXT);
    y += title_height + 4.0;
    if let Some(description) = description {
        painter.galley(pos2(rect.left() + 20.0, y), description, MUTED);
    }
    chevron(
        painter,
        pos2(rect.right() - 26.0, rect.center().y),
        9.0,
        false,
        MUTED,
    );
    response.clicked()
}

/// A plain row: a title and a value.
fn info_row(ui: &mut Ui, title: &str, value: &str) {
    let width = ui.available_width();
    let (title_galley, description) = row_text(ui, title, Some(value), width - 40.0);
    let height = row_height(&title_galley, description.as_ref());
    let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    let painter = ui.painter();
    let title_height = title_galley.size().y;
    painter.galley(
        pos2(rect.left() + 20.0, rect.top() + 16.0),
        title_galley,
        TEXT,
    );
    if let Some(description) = description {
        painter.galley(
            pos2(rect.left() + 20.0, rect.top() + 20.0 + title_height),
            description,
            MUTED,
        );
    }
}

/// A row with a title, a description and the choices under them, as the app's chip rows.
fn choice_row(ui: &mut Ui, title: &str, description: Option<&str>, choices: impl FnOnce(&mut Ui)) {
    Frame::new()
        .inner_margin(Margin {
            left: 20,
            right: 20,
            top: 16,
            bottom: 16,
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(title).font(medium(16.0)).color(TEXT));
            if let Some(description) = description {
                ui.add_space(4.0);
                ui.label(RichText::new(description).size(14.0).color(MUTED));
            }
            ui.add_space(10.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
                choices(ui);
            });
        });
}

/// A destructive row: the first click asks, a second within a few seconds does it.
fn danger_row(ui: &mut Ui, id: &str, title: &str, description: &str) -> bool {
    let key = Id::new(("confirm", id));
    let asked: Option<f64> = ui.ctx().data(|data| data.get_temp(key));
    let now = ui.input(|input| input.time);
    let confirming = asked.is_some_and(|at| now - at < 4.0);
    let width = ui.available_width();
    let shown_title = if confirming {
        "Click again to confirm"
    } else {
        title
    };
    let (title_galley, description) = row_text(ui, shown_title, Some(description), width - 40.0);
    let height = row_height(&title_galley, description.as_ref());
    let (rect, response) = ui.allocate_exact_size(vec2(width, height), Sense::click());
    let response = response.on_hover_cursor(CursorIcon::PointingHand);
    let painter = ui.painter();
    if response.hovered() {
        painter.rect_filled(rect, 18, DANGER.gamma_multiply(0.08));
    }
    let title_height = title_galley.size().y;
    painter.galley_with_override_text_color(
        pos2(rect.left() + 20.0, rect.top() + 16.0),
        title_galley,
        DANGER,
    );
    if let Some(description) = description {
        painter.galley(
            pos2(rect.left() + 20.0, rect.top() + 20.0 + title_height),
            description,
            MUTED,
        );
    }
    if confirming {
        ui.ctx().request_repaint_after(Duration::from_millis(500));
    }
    if response.clicked() {
        if confirming {
            ui.ctx().data_mut(|data| data.remove::<f64>(key));
            return true;
        }
        ui.ctx().data_mut(|data| data.insert_temp(key, now));
    }
    false
}

/// The app's quick row: an icon on a soft accent square, title, subtitle and a chevron.
fn hub_row(ui: &mut Ui, icon: Tile, title: &str, subtitle: &str) -> bool {
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(vec2(width, 72.0), Sense::click());
    let response = response.on_hover_cursor(CursorIcon::PointingHand);
    let painter = ui.painter();
    painter.rect_filled(rect, 20, if response.hovered() { HOVER } else { CARD });
    let badge = Rect::from_min_size(rect.left_center() + vec2(16.0, -22.0), Vec2::splat(44.0));
    painter.rect_filled(badge, 14, ACCENT.gamma_multiply(0.14));
    tile_icon(painter, icon, badge.center(), 22.0, ACCENT);
    painter.text(
        pos2(badge.right() + 14.0, rect.center().y - 10.0),
        Align2::LEFT_CENTER,
        title,
        strong(16.0),
        TEXT,
    );
    let subtitle = fitted_text(
        ui,
        subtitle,
        FontId::proportional(13.0),
        SOFT_TEXT,
        width - 140.0,
        1,
    );
    ui.painter().galley(
        pos2(badge.right() + 14.0, rect.center().y + 2.0),
        subtitle,
        SOFT_TEXT,
    );
    chevron(
        ui.painter(),
        pos2(rect.right() - 24.0, rect.center().y),
        9.0,
        false,
        MUTED,
    );
    response.clicked()
}

/// The app's settings tile: an accent icon, the name, and a big faint icon in the corner.
fn hub_tile(ui: &mut Ui, rect: Rect, icon: Tile, title: &str) -> bool {
    let response = ui
        .interact(rect, Id::new(("settings tile", title)), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand);
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 22, if response.hovered() { HOVER } else { CARD });
    tile_icon(
        &painter,
        icon,
        rect.right_bottom() + vec2(-24.0, -22.0),
        64.0,
        ACCENT.gamma_multiply(0.14),
    );
    tile_icon(
        &painter,
        icon,
        rect.left_top() + vec2(28.0, 28.0),
        22.0,
        ACCENT,
    );
    painter.text(
        rect.left_bottom() + vec2(16.0, -14.0),
        Align2::LEFT_BOTTOM,
        title,
        strong(16.0),
        TEXT,
    );
    response.clicked()
}

fn tile_icon(painter: &Painter, icon: Tile, center: Pos2, size: f32, color: Color32) {
    let h = size / 2.0;
    let stroke = Stroke::new((size / 11.0).max(1.6), color);
    let at = |x: f32, y: f32| center + vec2(x * h, y * h);
    match icon {
        Tile::Play => {
            painter.circle_stroke(center, h * 0.92, stroke);
            play_icon(painter, at(0.08, 0.0), size * 0.42, color);
        }
        Tile::Subtitles => {
            let body = Rect::from_min_max(at(-0.9, -0.65), at(0.9, 0.65));
            painter.rect_stroke(body, h * 0.18, stroke, StrokeKind::Middle);
            painter.line_segment([at(-0.55, 0.05), at(0.1, 0.05)], stroke);
            painter.line_segment([at(0.3, 0.05), at(0.55, 0.05)], stroke);
            painter.line_segment([at(-0.55, 0.35), at(0.55, 0.35)], stroke);
        }
        Tile::Sources => {
            for dy in [0.45_f32, 0.0, -0.45] {
                painter.add(Shape::closed_line(
                    vec![
                        at(0.0, dy - 0.4),
                        at(0.9, dy),
                        at(0.0, dy + 0.4),
                        at(-0.9, dy),
                    ],
                    stroke,
                ));
            }
        }
        Tile::Layout => {
            for (x, y) in [(-0.5, -0.5), (0.5, -0.5), (-0.5, 0.5), (0.5, 0.5)] {
                painter.rect_stroke(
                    Rect::from_center_size(at(x, y), vec2(h * 0.75, h * 0.75)),
                    h * 0.12,
                    stroke,
                    StrokeKind::Middle,
                );
            }
        }
        Tile::Home => home_icon(painter, center, size, color),
        Tile::Advanced => {
            painter.circle_stroke(center, h * 0.36, stroke);
            for step in 0..8 {
                let angle = step as f32 * std::f32::consts::FRAC_PI_4;
                let direction = vec2(angle.cos(), angle.sin());
                painter.line_segment(
                    [center + direction * h * 0.6, center + direction * h * 0.95],
                    stroke,
                );
            }
            painter.circle_stroke(center, h * 0.66, stroke);
        }
        Tile::About => {
            painter.circle_stroke(center, h * 0.92, stroke);
            painter.line_segment([at(0.0, -0.05), at(0.0, 0.5)], stroke);
            painter.circle_filled(at(0.0, -0.42), h * 0.1, color);
        }
        Tile::Profiles => {
            painter.circle_stroke(at(0.0, -0.35), h * 0.38, stroke);
            let points: Vec<Pos2> = (0..=12)
                .map(|step| {
                    let angle = std::f32::consts::PI * (1.0 + step as f32 / 12.0);
                    at(0.0, 0.95) + vec2(angle.cos(), angle.sin()) * h * 0.78
                })
                .collect();
            painter.add(Shape::line(points, stroke));
        }
        Tile::Keyboard => {
            let body = Rect::from_min_max(at(-0.95, -0.6), at(0.95, 0.6));
            painter.rect_stroke(body, h * 0.15, stroke, StrokeKind::Middle);
            for y in [-0.22, 0.12] {
                for x in [-0.55, -0.18, 0.18, 0.55] {
                    painter.circle_filled(at(x, y), h * 0.08, color);
                }
            }
            painter.line_segment([at(-0.4, 0.4), at(0.4, 0.4)], stroke);
        }
    }
}

/// Two arrows, as the app's swap icon on Switch profile.
fn swap_icon(painter: &Painter, center: Pos2, color: Color32) {
    let stroke = Stroke::new(1.6_f32, color);
    for (y, left) in [(-3.0, false), (3.0, true)] {
        let (from, to) = if left { (6.0, -6.0) } else { (-6.0, 6.0) };
        let start = center + vec2(from, y);
        let end = center + vec2(to, y);
        painter.line_segment([start, end], stroke);
        let back = if left { 3.0 } else { -3.0 };
        painter.line_segment([end, end + vec2(back, -2.5)], stroke);
        painter.line_segment([end, end + vec2(back, 2.5)], stroke);
    }
}

/// Every key the app answers to.
fn shortcuts_page(ui: &mut Ui) {
    for (heading, keys) in [
        (
            "Anywhere",
            &[("Ctrl+K or /", "Search"), ("Esc", "Back")][..],
        ),
        (
            "Player",
            &[
                ("Space or K", "Play or pause"),
                ("← or J", "Back 10 seconds"),
                ("→ or L", "Forward 10 seconds"),
                ("↑ and ↓", "Volume"),
                ("M", "Mute"),
                ("F or F11", "Fullscreen"),
                ("N", "Next episode"),
                ("C", "Subtitles"),
                ("Esc", "Close a panel, leave fullscreen, then the player"),
            ][..],
        ),
    ] {
        ui.label(
            RichText::new(heading.to_uppercase())
                .font(semibold(13.0))
                .extra_letter_spacing(1.5)
                .color(MUTED),
        );
        ui.add_space(8.0);
        group(ui, |ui| {
            for (index, (keys, action)) in keys.iter().enumerate() {
                if index > 0 {
                    divider(ui);
                }
                let width = ui.available_width();
                let (rect, _) = ui.allocate_exact_size(vec2(width, 48.0), Sense::hover());
                let painter = ui.painter();
                painter.text(
                    pos2(rect.left() + 20.0, rect.center().y),
                    Align2::LEFT_CENTER,
                    *action,
                    medium(15.0),
                    TEXT,
                );
                let galley = painter.layout_no_wrap((*keys).to_owned(), semibold(13.0), TEXT);
                let chip = Rect::from_min_size(
                    pos2(
                        rect.right() - 20.0 - galley.size().x - 20.0,
                        rect.center().y - 14.0,
                    ),
                    vec2(galley.size().x + 20.0, 28.0),
                );
                painter.rect_filled(chip, 8, CARD);
                painter.galley(
                    chip.min + vec2(10.0, 14.0 - galley.size().y / 2.0),
                    galley,
                    TEXT,
                );
            }
        });
        ui.add_space(20.0);
    }
}
