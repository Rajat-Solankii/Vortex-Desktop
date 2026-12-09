// SPDX-License-Identifier: GPL-3.0-only
//! Home, laid out like the Vortex app's: a Movies / Series / Anime switch over the hero, then
//! Continue watching, genre tiles and the mode's rows in their showcase styles (For You
//! mosaic, Top 10, Featured cards, poster grids) or as plain shelves. Wide windows get the
//! app's tablet hero; narrow ones its phone hero.

use super::*;
use catalog::{HomeMode, RowStyle};

/// Room between Home sections, as the app's 26 dp bottom padding.
const SECTION_GAP: f32 = 34.0;
/// The app's star yellow for rating badges.
const STAR: Color32 = Color32::from_rgb(0xFF, 0xC5, 0x3D);

/// What a Home section asked for this frame.
#[derive(Default)]
struct HomeActions {
    open: Option<Title>,
    play: Option<Title>,
    resume: Option<HistoryEntry>,
    forget: Option<(Kind, u32)>,
    page: Option<Page>,
    mode: Option<HomeMode>,
    retry: bool,
}

impl Vortex {
    /// The rows of the current mode, by their index in `self.home`.
    fn mode_rows(&self) -> Vec<usize> {
        let mode = self.preferences.home_mode;
        (0..self.home.len())
            .filter(|index| self.home[*index].mode == mode)
            .collect()
    }

    /// The titles of the current mode's first row of `style`, once loaded.
    fn mode_titles(&self, style: RowStyle) -> &[Title] {
        let mode = self.preferences.home_mode;
        self.home
            .iter()
            .find(|rail| rail.mode == mode && rail.style == style)
            .and_then(|rail| match &rail.items {
                Load::Ready((titles, _)) => Some(titles.as_slice()),
                _ => None,
            })
            .unwrap_or_default()
    }

    /// Trending titles for Search's empty state: the current mode's Top 10, else its Trending.
    pub(crate) fn trending_titles(&self) -> Vec<Title> {
        let top = self.mode_titles(RowStyle::Top10);
        if top.is_empty() {
            self.mode_titles(RowStyle::Grid(2)).to_vec()
        } else {
            top.to_vec()
        }
    }

    /// Rebuilds the "For You" rows from what this profile watched or saved last, as the app's
    /// For You follows the viewer's taste.
    pub(crate) fn refresh_for_you(&mut self) {
        for index in 0..self.home.len() {
            if self.home[index].label != "For You" {
                continue;
            }
            let mode = self.home[index].mode;
            let seed = self
                .history
                .iter()
                .map(|entry| &entry.title)
                .chain(self.library.iter())
                .find(|title| HomeMode::of(title) == mode)
                .map(Title::key);
            let query = catalog::for_you_query(mode, seed);
            let rail = &mut self.home[index];
            rail.query = query;
            rail.items = Load::Idle;
            rail.offset = 0.0;
        }
        self.load_home();
    }

    pub(crate) fn home_screen(&mut self, ui: &mut Ui) {
        let mut actions = HomeActions::default();
        let mode = self.preferences.home_mode;
        let slides: Vec<Title> = {
            let top = self.mode_titles(RowStyle::Top10);
            let source = if top.is_empty() {
                self.mode_titles(RowStyle::Featured)
            } else {
                top
            };
            source
                .iter()
                .filter(|title| title.backdrop_path.is_some())
                .take(5)
                .cloned()
                .collect()
        };
        let hero_top = ui.cursor().top();
        if slides.is_empty() {
            self.home_placeholder(ui, &mut actions);
        } else {
            self.home_hero(ui, &slides, &mut actions);
        }
        mode_switch(ui, hero_top, mode, &mut actions);

        let width = ui.available_width();
        let inset = f32::from(gutter(width));
        ui.add_space(18.0);
        self.home_continue_watching(ui, inset, &mut actions);
        genre_tiles(ui, inset, mode, &mut actions);

        for index in self.mode_rows() {
            ui.push_id(("home row", index), |ui| {
                self.home_row(ui, index, inset, &mut actions);
            });
        }

        if let Some(mode) = actions.mode {
            self.preferences.home_mode = mode;
            self.hero = 0;
            self.hero_changed_at = Instant::now();
            self.history_offset = 0.0;
            self.load_home();
        }
        if actions.retry {
            self.load_home();
        }
        if let Some(key) = actions.forget {
            self.history.retain(|entry| entry.title.key() != key);
        }
        if let Some(page) = actions.page {
            self.navigate(page);
        } else if let Some(entry) = actions.resume {
            self.open_title(entry.title.clone());
            self.start_playback(&entry.title, entry.season, entry.episode, ui.ctx());
        } else if let Some(title) = actions.play {
            self.play_title(title, ui.ctx());
        } else if let Some(title) = actions.open {
            self.open_title(title);
        }
    }

    /// Before the hero's row loads: room for it, and the error if every row failed.
    fn home_placeholder(&mut self, ui: &mut Ui, actions: &mut HomeActions) {
        let width = ui.available_width();
        let (rect, _) = ui.allocate_exact_size(vec2(width, hero_height(ui, width)), Sense::hover());
        ui.painter().rect_filled(
            rect,
            CornerRadius {
                nw: 0,
                ne: 0,
                sw: 28,
                se: 28,
            },
            PANEL,
        );
        let rows = self.mode_rows();
        let failed = rows
            .iter()
            .all(|index| matches!(self.home[*index].items, Load::Failed(_)));
        let mut child = ui.new_child(
            UiBuilder::new()
                .max_rect(Rect::from_center_size(rect.center(), vec2(420.0, 80.0)))
                .layout(Layout::top_down(Align::Center)),
        );
        if failed {
            let error = rows
                .first()
                .and_then(|index| match &self.home[*index].items {
                    Load::Failed(error) => Some(error.clone()),
                    _ => None,
                })
                .unwrap_or_default();
            actions.retry = status(&mut child, &error, true);
        } else {
            loading(&mut child, "Loading Vortex…");
        }
    }

    /// The app's Home hero: artwork with a soft fade and rounded bottom corners, the title's
    /// logo, a meta line and slide dots. Wide windows align it left like the app on tablets;
    /// narrow ones centre it with a "View details" button like the phone.
    fn home_hero(&mut self, ui: &mut Ui, slides: &[Title], actions: &mut HomeActions) {
        let count = slides.len();
        let current = self.hero % count;
        let title = slides[current].clone();
        let width = ui.available_width();
        let height = hero_height(ui, width);
        let (rect, response) = ui.allocate_exact_size(vec2(width, height), Sense::click());
        let visible = ui.is_rect_visible(rect);
        let image = self
            .art
            .get(&self.network, visible, title.backdrop())
            .cloned();
        let logo = self.title_logo(&title);
        if count > 1 {
            let next = &slides[(current + 1) % count];
            self.art.get(&self.network, visible, next.backdrop());
            self.title_logo(next);
        }
        let painter = ui.painter().clone();
        let bottom = CornerRadius {
            nw: 0,
            ne: 0,
            sw: 28,
            se: 28,
        };
        painter.rect_filled(rect, bottom, PANEL);
        if let Some(image) = &image {
            let source = image.size_vec2();
            let target = rect.width() / rect.height();
            let ratio = source.x / source.y;
            let uv = if ratio > target {
                Rect::from_center_size(pos2(0.5, 0.5), vec2(target / ratio, 1.0))
            } else {
                // Keep the top of tall artwork, where faces usually are.
                let h = ratio / target;
                Rect::from_min_size(pos2(0.0, (1.0 - h) * 0.25), vec2(1.0, h))
            };
            painter.add(
                egui::epaint::RectShape::filled(rect, bottom, Color32::WHITE)
                    .with_texture(image.id(), uv),
            );
        }
        // The app's overlay: the page colour from 2 % at the top to 78 % at the bottom,
        // then a solid fade into the page.
        let page = |alpha: f32| {
            let [r, g, b, _] = BACKGROUND.to_array();
            Color32::from_rgba_unmultiplied(r, g, b, (alpha * 255.0) as u8)
        };
        let stops = [(0.0, 0.02), (0.33, 0.12), (0.66, 0.34), (1.0, 0.78)];
        for pair in stops.windows(2) {
            let (y0, a0) = pair[0];
            let (y1, a1) = pair[1];
            let band = Rect::from_min_max(
                pos2(rect.left(), rect.top() + rect.height() * y0),
                pos2(rect.right(), rect.top() + rect.height() * y1),
            );
            fade(&painter, band, [page(a0), page(a0), page(a1), page(a1)]);
        }
        let wide = width >= 700.0;
        let fade_height = if wide { 190.0 } else { 220.0 };
        fade(
            &painter,
            Rect::from_min_max(pos2(rect.left(), rect.bottom() - fade_height), rect.max),
            [page(0.0), page(0.0), page(1.0), page(1.0)],
        );

        // The content block, from the bottom up.
        let (pad_x, pad_y, content_width) = if width >= 1200.0 {
            (56.0, 22.0, (width * 0.56).min(640.0))
        } else if wide {
            (40.0, 20.0, (width * 0.6).min(560.0))
        } else {
            (24.0, 16.0, (width - 48.0).min(480.0))
        };
        let logo_box = vec2(
            content_width * if wide { 0.58 } else { 0.8 },
            content_width * if wide { 0.58 } else { 0.8 } / 2.6,
        );
        let logo_texture = match &logo {
            Some(Some(url)) => self
                .art
                .get(&self.network, visible, Some(url.clone()))
                .cloned(),
            _ => None,
        };
        let logo_failed = matches!(&logo, Some(Some(url)) if self.art.failed(url));
        let show_text = matches!(logo, Some(None)) || logo_failed;
        let logo_size = logo_texture.as_ref().map(|texture| {
            let size = texture.size_vec2();
            size * (logo_box.x / size.x).min(logo_box.y / size.y)
        });
        let name = {
            let mut job = text::LayoutJob::simple(
                title.name().to_owned(),
                display(if wide { 40.0 } else { 34.0 }),
                TEXT,
                content_width,
            );
            job.wrap.max_rows = 2;
            if !wide {
                job.halign = Align::Center;
            }
            ui.painter().layout_job(job)
        };
        let meta = hero_meta_line(ui, &title, content_width, wide);
        let title_height = match logo_size {
            Some(size) => size.y,
            None if show_text => name.size().y,
            None => logo_box.y * 0.7,
        };
        let button = vec2(
            ui.painter()
                .layout_no_wrap("View details".to_owned(), strong(16.0), INK)
                .size()
                .x
                + 56.0,
            46.0,
        );
        let dots_height = if count > 1 { 8.0 + 14.0 } else { 0.0 };
        let mut block = title_height + 12.0 + meta.size().y + dots_height;
        if !wide {
            block += 14.0 + button.y;
        }
        let left = if wide {
            rect.left() + pad_x
        } else {
            rect.center().x - content_width / 2.0
        };
        let center_x = rect.center().x;
        let mut y = rect.bottom() - pad_y - block;
        let title_rect = if let (Some(texture), Some(size)) = (&logo_texture, logo_size) {
            let x = if wide { left } else { center_x - size.x / 2.0 };
            let area = Rect::from_min_size(pos2(x, y), size);
            painter.image(
                texture.id(),
                area,
                Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                Color32::WHITE,
            );
            area
        } else if show_text {
            let x = if wide { left } else { center_x };
            let area = if wide {
                Rect::from_min_size(pos2(x, y), name.size())
            } else {
                Rect::from_center_size(pos2(x, y + name.size().y / 2.0), name.size())
            };
            painter.galley(pos2(x, y), name, TEXT);
            area
        } else {
            Rect::NOTHING
        };
        y += title_height + 12.0;
        let meta_height = meta.size().y;
        painter.galley(pos2(if wide { left } else { center_x }, y), meta, TEXT);
        y += meta_height;
        if !wide {
            y += 14.0;
            let area = Rect::from_center_size(pos2(center_x, y + button.y / 2.0), button);
            let response = ui
                .interact(area, Id::new("hero details"), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand);
            let fill = if response.hovered() {
                Color32::from_gray(222)
            } else {
                TEXT
            };
            painter.rect_filled(area, button.y / 2.0, fill);
            painter.text(
                area.center(),
                Align2::CENTER_CENTER,
                "View details",
                strong(16.0),
                INK,
            );
            if response.clicked() {
                actions.open = Some(title.clone());
            }
            y += button.y;
        }
        // Clicking the logo (or anywhere on a wide hero) opens the title, as in the app.
        let logo_click = ui
            .interact(title_rect, Id::new("hero logo"), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand);
        if logo_click.clicked() || (wide && response.clicked()) {
            actions.open = Some(title.clone());
        }
        if wide && response.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }

        // Slide dots: the active one stretches, as in the app.
        let mut step: Option<usize> = None;
        if count > 1 {
            y += 14.0;
            let widths: Vec<f32> = (0..count)
                .map(|index| if index == current { 32.0 } else { 8.0 })
                .collect();
            let total = widths.iter().sum::<f32>() + 8.0 * (count - 1) as f32;
            let mut x = if wide { left } else { center_x - total / 2.0 };
            for (index, dot_width) in widths.into_iter().enumerate() {
                let dot = Rect::from_min_size(pos2(x, y), vec2(dot_width, 8.0));
                x += dot_width + 8.0;
                let dot_response = ui
                    .interact(
                        dot.expand(4.0),
                        Id::new(("hero dot", index)),
                        Sense::click(),
                    )
                    .on_hover_cursor(CursorIcon::PointingHand);
                let alpha = if index == current { 0.92 } else { 0.35 };
                painter.rect_filled(dot, 4.0, TEXT.gamma_multiply(alpha));
                if dot_response.clicked() {
                    step = Some(index);
                }
            }
            // Arrows at the sides while the pointer is over the hero, for mouse users.
            if wide && ui.rect_contains_pointer(rect) {
                for (is_left, offset) in [(true, count - 1), (false, 1)] {
                    let x = if is_left {
                        rect.left() + 20.0
                    } else {
                        rect.right() - 60.0
                    };
                    let mut arrow =
                        ui.new_child(UiBuilder::new().id_salt(("hero arrow", is_left)).max_rect(
                            Rect::from_min_size(pos2(x, rect.center().y - 20.0), vec2(40.0, 40.0)),
                        ));
                    let hint = if is_left { "Previous" } else { "Next" };
                    if round_arrow(&mut arrow, 40.0, is_left, true, hint) {
                        step = Some((current + offset) % count);
                    }
                }
            }
        }
        if let Some(index) = step {
            self.hero = index;
            self.hero_changed_at = Instant::now();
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

    /// The app's Continue watching: landscape cards with the episode, a percentage badge and
    /// a thin progress bar, for the current mode.
    fn home_continue_watching(&mut self, ui: &mut Ui, inset: f32, actions: &mut HomeActions) {
        if !self.preferences.show_continue_watching {
            return;
        }
        let mode = self.preferences.home_mode;
        let entries: Vec<HistoryEntry> = self
            .history
            .iter()
            .filter(|entry| HomeMode::of(&entry.title) == mode)
            .cloned()
            .collect();
        if entries.is_empty() {
            return;
        }
        let compact = ui.available_width() < 700.0;
        let card = if compact {
            vec2(240.0, 135.0)
        } else {
            vec2(300.0, 169.0)
        };
        let (_, movement) = padded(ui, inset, |ui| {
            row_header(ui, "Continue Watching", false, true, self.history_offset)
        });
        ui.add_space(12.0);
        let row = horizontal_rail(ui, self.history_offset, movement, card.x + 16.0)
            .id_salt(("continue watching", mode))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.x = 16.0;
                ui.horizontal_top(|ui| {
                    ui.add_space(inset - 16.0);
                    for entry in &entries {
                        ui.push_id(entry.title.key(), |ui| {
                            let (open, close) =
                                continue_card(ui, &mut self.art, &self.network, entry, card);
                            if close {
                                actions.forget = Some(entry.title.key());
                            } else if open {
                                actions.resume = Some(entry.clone());
                            }
                        });
                    }
                    ui.add_space(inset);
                });
            });
        self.history_offset = row.state.offset.x;
        ui.add_space(SECTION_GAP);
    }

    /// One Home row in its style.
    fn home_row(&mut self, ui: &mut Ui, index: usize, inset: f32, actions: &mut HomeActions) {
        let style = self.home[index].style;
        let label = self.home[index].label.clone();
        let titles: Vec<Title> = match &self.home[index].items {
            Load::Ready((titles, _)) => titles.clone(),
            Load::Failed(error) => {
                let error = error.clone();
                padded(ui, inset, |ui| {
                    section_title(ui, &label, row_icon(&label, style), None);
                    ui.add_space(12.0);
                    actions.retry |= status(ui, &error, true);
                });
                ui.add_space(SECTION_GAP);
                return;
            }
            _ => {
                padded(ui, inset, |ui| {
                    section_title(ui, &label, row_icon(&label, style), None);
                    ui.add_space(12.0);
                    loading(ui, "Loading titles…");
                });
                ui.add_space(SECTION_GAP);
                return;
            }
        };
        if titles.is_empty() {
            return;
        }
        let more = Page::Collection(index);
        let icon = row_icon(&label, style);
        match style {
            RowStyle::Mosaic => {
                let subtitle = (label == "For You").then_some("Picked from what you watch");
                padded(ui, inset, |ui| {
                    section_title(ui, &label, icon, subtitle);
                    ui.add_space(14.0);
                    if let Some(title) = mosaic(ui, &mut self.art, &self.network, &titles) {
                        actions.open = Some(title);
                    }
                    ui.add_space(14.0);
                    if show_more(ui) {
                        actions.page = Some(more);
                    }
                });
            }
            RowStyle::Top10 => {
                padded(ui, inset, |ui| section_title(ui, &label, icon, None));
                ui.add_space(12.0);
                let rail = &mut self.home[index];
                if let Some(title) = top10(
                    ui,
                    &mut self.art,
                    &self.network,
                    &titles,
                    &mut rail.offset,
                    inset,
                ) {
                    actions.open = Some(title);
                }
            }
            RowStyle::Featured => {
                padded(ui, inset, |ui| section_title(ui, &label, icon, None));
                ui.add_space(12.0);
                let rail = &mut self.home[index];
                if let Some(title) = featured_cards(
                    ui,
                    &mut self.art,
                    &self.network,
                    &titles,
                    &mut rail.offset,
                    inset,
                ) {
                    actions.open = Some(title);
                }
            }
            RowStyle::Grid(rows) => {
                padded(ui, inset, |ui| {
                    section_title(ui, &label, icon, None);
                    ui.add_space(12.0);
                    if let Some(title) =
                        poster_grid_rows(ui, &mut self.art, &self.network, &titles, rows)
                    {
                        actions.open = Some(title);
                    }
                    ui.add_space(4.0);
                    if show_more(ui) {
                        actions.page = Some(more);
                    }
                });
            }
            RowStyle::Shelf => {
                let rail = &mut self.home[index];
                let (all, movement) = padded(ui, inset, |ui| {
                    row_header(ui, &label, true, true, rail.offset)
                });
                if all {
                    actions.page = Some(more);
                }
                ui.add_space(14.0);
                let poster_width = self.preferences.poster_size.width();
                let rail = &mut self.home[index];
                ui.horizontal(|ui| {
                    ui.add_space(inset);
                    ui.vertical(|ui| {
                        if let Some(title) = title_rail(
                            ui,
                            ("home shelf", index),
                            &titles,
                            &mut rail.offset,
                            movement,
                            &mut self.art,
                            &self.network,
                            poster_width,
                        ) {
                            actions.open = Some(title);
                        }
                    });
                });
            }
        }
        ui.add_space(SECTION_GAP);
    }
}

/// The hero's height, from the app's layout: a share of the width on wide windows, most of
/// the window on narrow ones.
fn hero_height(ui: &Ui, width: f32) -> f32 {
    let screen = ui.ctx().content_rect().height();
    if width >= 1200.0 {
        (width * 0.42).clamp(360.0, 440.0)
    } else if width >= 700.0 {
        (width * 0.46).clamp(340.0, 420.0)
    } else {
        (screen * 0.66).min(width * 1.16).clamp(380.0, 620.0)
    }
}

/// Runs `add` inside the page's side margins.
fn padded<R>(ui: &mut Ui, inset: f32, add: impl FnOnce(&mut Ui) -> R) -> R {
    let width = ui.available_width() - 2.0 * inset;
    ui.horizontal(|ui| {
        ui.add_space(inset);
        ui.allocate_ui_with_layout(vec2(width, 0.0), Layout::top_down(Align::Min), add)
            .inner
    })
    .inner
}

/// The app's floating Movies / Series / Anime switch, centred over the top of the hero.
fn mode_switch(ui: &mut Ui, top: f32, mode: HomeMode, actions: &mut HomeActions) {
    let center = ui.max_rect().center().x;
    if let Some(chosen) = mode_pill(ui, top + 14.0, Some(center), mode) {
        actions.mode = Some(chosen);
    }
}

/// The app's Movies / Series / Anime pill at `top`, centred on `center` or else at the
/// left of the current row. Returns the mode clicked.
pub(crate) fn mode_pill(
    ui: &mut Ui,
    top: f32,
    center: Option<f32>,
    mode: HomeMode,
) -> Option<HomeMode> {
    let mut chosen = None;
    let font = strong(14.0);
    let labels: Vec<_> = HomeMode::ALL
        .iter()
        .map(|entry| {
            ui.painter()
                .layout_no_wrap(entry.label().to_owned(), font.clone(), TEXT)
        })
        .collect();
    let widths: Vec<f32> = labels.iter().map(|galley| galley.size().x + 36.0).collect();
    let height = 36.0;
    let total = widths.iter().sum::<f32>() + 8.0;
    let left = center.map_or(ui.cursor().left(), |center| center - total / 2.0);
    let pill = Rect::from_min_size(pos2(left, top), vec2(total, height + 8.0));
    let painter = ui.painter();
    painter.rect_filled(pill, pill.height() / 2.0, Color32::from_black_alpha(115));
    painter.rect_stroke(
        pill,
        pill.height() / 2.0,
        Stroke::new(1.0_f32, Color32::from_white_alpha(20)),
        StrokeKind::Inside,
    );
    let mut x = pill.left() + 4.0;
    for ((entry, galley), segment_width) in HomeMode::ALL.iter().zip(labels).zip(widths) {
        let segment = Rect::from_min_size(pos2(x, pill.top() + 4.0), vec2(segment_width, height));
        x += segment_width;
        let active = *entry == mode;
        let response = ui
            .interact(segment, Id::new(("home mode", *entry)), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand);
        response
            .widget_info(|| WidgetInfo::selected(WidgetType::Button, true, active, entry.label()));
        let painter = ui.painter();
        if active {
            painter.rect_filled(segment, height / 2.0, Color32::WHITE);
        } else if response.hovered() {
            painter.rect_filled(segment, height / 2.0, Color32::from_white_alpha(20));
        }
        let color = if active {
            Color32::BLACK
        } else {
            Color32::from_white_alpha(199)
        };
        painter.galley_with_override_text_color(
            segment.center() - galley.size() / 2.0,
            galley,
            color,
        );
        if response.clicked() && !active {
            chosen = Some(*entry);
        }
    }
    chosen
}

/// "Movie • Action • 2026 • ★ 7.7", the app's hero meta row.
fn hero_meta_line(ui: &Ui, title: &Title, width: f32, wide: bool) -> std::sync::Arc<Galley> {
    let kind_label = if title.is_anilist() {
        if title.anilist_movie {
            "Anime Movie"
        } else {
            "Anime"
        }
    } else if title.kind() == Kind::Tv {
        "Series"
    } else {
        "Movie"
    };
    let mut parts = vec![kind_label.to_owned()];
    if let Some(genre) = first_genre(title) {
        parts.push(genre.to_owned());
    }
    if let Some(date) = title.premiere_date().and_then(release_label) {
        parts.push(date);
    }
    let mut job = text::LayoutJob::default();
    let format = |color: Color32| text::TextFormat {
        font_id: semibold(14.0),
        color,
        ..Default::default()
    };
    for (index, part) in parts.iter().enumerate() {
        if index > 0 {
            job.append("  •  ", 0.0, format(TEXT.gamma_multiply(0.7)));
        }
        job.append(part, 0.0, format(TEXT));
    }
    if let Some(rating) = title.rating() {
        job.append("  •  ", 0.0, format(TEXT.gamma_multiply(0.7)));
        job.append(&format!("★ {rating}"), 0.0, format(RATING));
    }
    job.wrap.max_width = width;
    job.wrap.max_rows = 1;
    if !wide {
        job.halign = Align::Center;
    }
    ui.painter().layout_job(job)
}

/// "Mar 5, 2026" from "2026-03-05", or "2026" when only the year is known.
fn release_label(date: &str) -> Option<String> {
    if date.len() == 4 && date.bytes().all(|byte| byte.is_ascii_digit()) {
        return Some(date.to_owned());
    }
    let mut parts = date.split('-');
    let (year, month, day) = (parts.next()?, parts.next()?, parts.next()?);
    let month = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ]
    .get(month.parse::<usize>().ok()?.checked_sub(1)?)?;
    Some(format!("{month} {}, {year}", day.trim_start_matches('0')))
}

/// The title's first genre name.
fn first_genre(title: &Title) -> Option<&str> {
    if let Some(first) = title.genres.first() {
        return Some(first.name.as_str());
    }
    let ids = title.genre_ids();
    let id = *ids.first()?;
    genre_list(title.kind())
        .iter()
        .chain(genre_list(Kind::Tv))
        .chain(genre_list(Kind::Movie))
        .find(|(genre, _)| *genre == id)
        .map(|(_, name)| *name)
}

/// "2026 · DRAMA", under the app's grid and Top 10 posters.
fn year_and_genre(title: &Title) -> String {
    let mut parts = Vec::new();
    if !title.year().is_empty() {
        parts.push(title.year().to_owned());
    }
    if let Some(genre) = first_genre(title) {
        parts.push(genre.to_uppercase());
    }
    parts.join(" · ")
}

#[derive(Clone, Copy)]
pub(crate) enum Glyph {
    Sparkle,
    Flame,
    Star,
    Trend,
    New,
    Calendar,
    Trophy,
    Film,
    Filter,
    Shuffle,
}

fn row_icon(label: &str, style: RowStyle) -> Option<Glyph> {
    Some(match (label, style) {
        ("For You", _) => Glyph::Sparkle,
        ("Popular Anime", _) => Glyph::Trophy,
        (_, RowStyle::Top10) => Glyph::Flame,
        ("Trending", _) => Glyph::Trend,
        ("Anime Movies", _) => Glyph::Film,
        (label, RowStyle::Featured) if label.starts_with("This Season") => Glyph::Calendar,
        (_, RowStyle::Featured) => Glyph::Star,
        (_, RowStyle::Grid(_)) => Glyph::New,
        _ => return None,
    })
}

/// The app's showcase heading: an accent icon, a bold title and an optional subtitle.
pub(crate) fn section_title(ui: &mut Ui, title: &str, icon: Option<Glyph>, subtitle: Option<&str>) {
    ui.horizontal(|ui| {
        if let Some(icon) = icon {
            let (rect, _) = ui.allocate_exact_size(Vec2::splat(24.0), Sense::hover());
            draw_glyph(ui.painter(), icon, rect.center(), 22.0, ACCENT);
            ui.add_space(4.0);
        }
        ui.label(RichText::new(title).font(display(22.0)).color(TEXT));
    });
    if let Some(subtitle) = subtitle {
        ui.add_space(2.0);
        ui.label(RichText::new(subtitle).size(14.0).color(SOFT_TEXT));
    }
}

pub(crate) fn draw_glyph(painter: &Painter, glyph: Glyph, center: Pos2, size: f32, color: Color32) {
    let h = size / 2.0;
    let stroke = Stroke::new(2.0_f32, color);
    let at = |x: f32, y: f32| center + vec2(x * h, y * h);
    match glyph {
        Glyph::Sparkle => {
            let star = |c: Pos2, r: f32| {
                vec![
                    c + vec2(0.0, -r),
                    c + vec2(r * 0.25, -r * 0.25),
                    c + vec2(r, 0.0),
                    c + vec2(r * 0.25, r * 0.25),
                    c + vec2(0.0, r),
                    c + vec2(-r * 0.25, r * 0.25),
                    c + vec2(-r, 0.0),
                    c + vec2(-r * 0.25, -r * 0.25),
                ]
            };
            for points in [
                star(at(-0.15, 0.15), h * 0.8),
                star(at(0.6, -0.55), h * 0.38),
            ] {
                // Two triangles per arm keep the concave star drawable.
                let c = (points[0] + points[4].to_vec2()) / 2.0;
                for arm in 0..4 {
                    let tip = points[arm * 2];
                    painter.add(Shape::convex_polygon(
                        vec![c, points[(arm * 2 + 7) % 8], tip, points[arm * 2 + 1]],
                        color,
                        Stroke::NONE,
                    ));
                }
            }
        }
        Glyph::Flame => {
            let points: Vec<Pos2> = (0..=20)
                .map(|step| {
                    let t = step as f32 / 20.0 * std::f32::consts::TAU;
                    let r = 0.55 + 0.35 * (1.0 - t.cos()) * 0.5;
                    let y = t.cos();
                    at(
                        t.sin() * r * 0.75,
                        0.2 - y * 0.75 * if y > 0.0 { 1.2 } else { 0.75 },
                    )
                })
                .collect();
            painter.add(Shape::convex_polygon(points, color, Stroke::NONE));
        }
        Glyph::Star => {
            let points: Vec<Pos2> = (0..10)
                .map(|step| {
                    let angle =
                        -std::f32::consts::FRAC_PI_2 + step as f32 * std::f32::consts::PI / 5.0;
                    let r = if step % 2 == 0 { 0.95 } else { 0.42 };
                    at(angle.cos() * r, angle.sin() * r + 0.05)
                })
                .collect();
            let c = at(0.0, 0.05);
            for step in 0..10 {
                painter.add(Shape::convex_polygon(
                    vec![c, points[step], points[(step + 1) % 10]],
                    color,
                    Stroke::NONE,
                ));
            }
        }
        Glyph::Trend => {
            painter.add(Shape::line(
                vec![
                    at(-0.9, 0.55),
                    at(-0.25, -0.1),
                    at(0.1, 0.25),
                    at(0.85, -0.5),
                ],
                stroke,
            ));
            painter.add(Shape::line(
                vec![at(0.35, -0.5), at(0.85, -0.5), at(0.85, 0.0)],
                stroke,
            ));
        }
        Glyph::New => {
            painter.rect_filled(
                Rect::from_min_max(at(-0.95, -0.6), at(0.95, 0.6)),
                h * 0.25,
                color,
            );
            painter.text(
                center,
                Align2::CENTER_CENTER,
                "NEW",
                strong(size * 0.36),
                BACKGROUND,
            );
        }
        Glyph::Calendar => {
            let body = Rect::from_min_max(at(-0.8, -0.6), at(0.8, 0.85));
            painter.rect_stroke(body, h * 0.15, stroke, StrokeKind::Middle);
            painter.line_segment([at(-0.8, -0.2), at(0.8, -0.2)], stroke);
            painter.line_segment([at(-0.4, -0.9), at(-0.4, -0.45)], stroke);
            painter.line_segment([at(0.4, -0.9), at(0.4, -0.45)], stroke);
        }
        Glyph::Trophy => {
            painter.add(Shape::convex_polygon(
                vec![
                    at(-0.6, -0.8),
                    at(0.6, -0.8),
                    at(0.45, 0.05),
                    at(0.0, 0.25),
                    at(-0.45, 0.05),
                ],
                color,
                Stroke::NONE,
            ));
            painter.line_segment([at(0.0, 0.25), at(0.0, 0.6)], stroke);
            painter.rect_filled(
                Rect::from_min_max(at(-0.45, 0.6), at(0.45, 0.85)),
                1.0,
                color,
            );
        }
        Glyph::Filter => {
            for (y, w) in [(-0.55, 0.9), (0.0, 0.6), (0.55, 0.3)] {
                painter.line_segment([at(-w, y), at(w, y)], stroke);
            }
        }
        Glyph::Shuffle => {
            painter.add(Shape::line(
                vec![
                    at(-0.9, 0.55),
                    at(-0.35, 0.55),
                    at(0.35, -0.55),
                    at(0.85, -0.55),
                ],
                stroke,
            ));
            painter.add(Shape::line(
                vec![
                    at(-0.9, -0.55),
                    at(-0.35, -0.55),
                    at(0.35, 0.55),
                    at(0.85, 0.55),
                ],
                stroke,
            ));
            for y in [-0.55, 0.55] {
                painter.add(Shape::line(
                    vec![at(0.6, y - 0.28), at(0.88, y), at(0.6, y + 0.28)],
                    stroke,
                ));
            }
        }
        Glyph::Film => {
            let body = Rect::from_min_max(at(-0.75, -0.85), at(0.75, 0.85));
            painter.rect_stroke(body, h * 0.12, stroke, StrokeKind::Middle);
            for y in [-0.55, 0.0, 0.55] {
                painter.circle_filled(at(-0.48, y), h * 0.09, color);
                painter.circle_filled(at(0.48, y), h * 0.09, color);
            }
        }
    }
}

/// The app's "Show more" pill: an outline, a down chevron and the label.
fn show_more(ui: &mut Ui) -> bool {
    let width = ui.available_width();
    let galley = ui
        .painter()
        .layout_no_wrap("Show more".to_owned(), strong(14.0), TEXT);
    let size = vec2(galley.size().x + 70.0, 42.0);
    let (row, _) = ui.allocate_exact_size(vec2(width, size.y), Sense::hover());
    let rect = Rect::from_center_size(row.center(), size);
    let response = ui
        .interact(rect, ui.next_auto_id(), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand);
    let painter = ui.painter();
    if response.hovered() {
        painter.rect_filled(rect, size.y / 2.0, Color32::from_white_alpha(12));
    }
    painter.rect_stroke(
        rect,
        size.y / 2.0,
        Stroke::new(1.0_f32, Color32::from_white_alpha(40)),
        StrokeKind::Inside,
    );
    let chevron_center = pos2(rect.left() + 30.0, rect.center().y);
    painter.add(Shape::line(
        vec![
            chevron_center + vec2(-5.0, -2.5),
            chevron_center + vec2(0.0, 2.5),
            chevron_center + vec2(5.0, -2.5),
        ],
        Stroke::new(2.0_f32, TEXT),
    ));
    painter.galley(
        pos2(rect.left() + 44.0, rect.center().y - galley.size().y / 2.0),
        galley,
        TEXT,
    );
    response.clicked()
}

/// The app's artwork tile: rounded, its poster or wide art, with the title over a fade or
/// a rating badge in the corner. Returns whether it was clicked.
#[allow(clippy::too_many_arguments)]
fn art_tile(
    ui: &mut Ui,
    art: &mut Artwork,
    network: &Network,
    title: &Title,
    rect: Rect,
    landscape: bool,
    show_title: bool,
    show_rating: bool,
    title_font: f32,
) -> bool {
    let response = ui
        .interact(
            rect,
            Id::new((
                "art tile",
                title.key(),
                rect.min.x as i32,
                rect.min.y as i32,
            )),
            Sense::click(),
        )
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(title.name());
    if !ui.is_rect_visible(rect) {
        return response.clicked();
    }
    let painter = ui.painter();
    painter.rect_filled(rect, 18, CARD);
    let image = if landscape {
        title.backdrop().or_else(|| title.poster())
    } else {
        title.poster().or_else(|| title.backdrop())
    };
    if let Some(image) = art.get(network, true, image) {
        cover(painter, rect, image, 18);
    }
    if show_title {
        let split = rect.top() + rect.height() * 0.5;
        fade(
            painter,
            Rect::from_min_max(pos2(rect.left(), split), rect.max),
            [
                Color32::TRANSPARENT,
                Color32::TRANSPARENT,
                Color32::from_black_alpha(217),
                Color32::from_black_alpha(217),
            ],
        );
        let galley = {
            let mut job = text::LayoutJob::simple(
                title.name().to_owned(),
                strong(title_font),
                Color32::WHITE,
                rect.width() - 24.0,
            );
            job.wrap.max_rows = 2;
            ui.painter().layout_job(job)
        };
        let y = rect.bottom() - 12.0 - galley.size().y;
        ui.painter()
            .galley(pos2(rect.left() + 12.0, y), galley, Color32::WHITE);
    }
    if show_rating && let Some(rating) = title.rating() {
        rating_badge(ui.painter(), rect.right_top() + vec2(-8.0, 8.0), &rating);
    }
    if response.hovered() {
        ui.painter().rect_stroke(
            rect,
            18,
            Stroke::new(1.5_f32, Color32::from_white_alpha(110)),
            StrokeKind::Inside,
        );
    }
    response.clicked()
}

/// "★ 7.7" on black at 65 %, anchored by its top-right corner.
fn rating_badge(painter: &Painter, top_right: Pos2, rating: &str) {
    let galley = painter.layout_no_wrap(rating.to_owned(), strong(12.0), Color32::WHITE);
    let size = vec2(galley.size().x + 30.0, galley.size().y + 6.0);
    let rect = Rect::from_min_size(top_right - vec2(size.x, 0.0), size);
    painter.rect_filled(rect, 10, Color32::from_black_alpha(166));
    draw_glyph(
        painter,
        Glyph::Star,
        pos2(rect.left() + 13.0, rect.center().y),
        13.0,
        STAR,
    );
    painter.galley(
        pos2(rect.left() + 22.0, rect.center().y - galley.size().y / 2.0),
        galley,
        Color32::WHITE,
    );
}

/// The app's For You mosaic: a big tile, two wide ones stacked beside it, then posters. On a
/// phone-width window the posters sit in a row of three underneath, as in the app; wider
/// windows keep one row and fill the rest of it with posters.
fn mosaic(ui: &mut Ui, art: &mut Artwork, network: &Network, titles: &[Title]) -> Option<Title> {
    if titles.len() < 3 {
        return None;
    }
    let width = ui.available_width();
    let gap = 10.0;
    let mut chosen = None;
    if width < 700.0 {
        let height = width / 1.28;
        let (area, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
        let big = (width - gap) * 1.4 / 2.4;
        let side = width - gap - big;
        let half = (height - gap) / 2.0;
        let tiles = [
            (
                Rect::from_min_size(area.min, vec2(big, height)),
                false,
                true,
            ),
            (
                Rect::from_min_size(area.min + vec2(big + gap, 0.0), vec2(side, half)),
                true,
                true,
            ),
            (
                Rect::from_min_size(area.min + vec2(big + gap, half + gap), vec2(side, half)),
                true,
                true,
            ),
        ];
        for (index, (rect, landscape, show_title)) in tiles.into_iter().enumerate() {
            let font = if index == 0 { 17.0 } else { 14.0 };
            if art_tile(
                ui,
                art,
                network,
                &titles[index],
                rect,
                landscape,
                show_title,
                !show_title,
                font,
            ) {
                chosen = Some(titles[index].clone());
            }
        }
        if titles.len() >= 6 {
            ui.add_space(gap);
            let poster = (width - 2.0 * gap) / 3.0;
            let (row, _) = ui.allocate_exact_size(vec2(width, poster * 1.5), Sense::hover());
            for (index, title) in titles[3..6].iter().enumerate() {
                let rect = Rect::from_min_size(
                    row.min + vec2(index as f32 * (poster + gap), 0.0),
                    vec2(poster, poster * 1.5),
                );
                if art_tile(ui, art, network, title, rect, false, false, true, 14.0) {
                    chosen = Some(title.clone());
                }
            }
        }
        return chosen;
    }
    let height = (width / 1.28).min(400.0);
    let (area, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    let big = height * 1.15;
    let side = height * 0.82;
    let half = (height - gap) / 2.0;
    let mut tiles = vec![
        (
            Rect::from_min_size(area.min, vec2(big, height)),
            false,
            true,
        ),
        (
            Rect::from_min_size(area.min + vec2(big + gap, 0.0), vec2(side, half)),
            true,
            true,
        ),
        (
            Rect::from_min_size(area.min + vec2(big + gap, half + gap), vec2(side, half)),
            true,
            true,
        ),
    ];
    let poster = height * 2.0 / 3.0;
    let mut x = area.left() + big + side + 2.0 * gap;
    while x + poster <= area.right() + 0.5 && tiles.len() < titles.len().min(9) {
        tiles.push((
            Rect::from_min_size(pos2(x, area.top()), vec2(poster, height)),
            false,
            false,
        ));
        x += poster + gap;
    }
    for (index, (rect, landscape, show_title)) in tiles.into_iter().enumerate() {
        let font = if index == 0 { 18.0 } else { 15.0 };
        if art_tile(
            ui,
            art,
            network,
            &titles[index],
            rect,
            landscape,
            show_title,
            !show_title,
            font,
        ) {
            chosen = Some(titles[index].clone());
        }
    }
    chosen
}

/// The app's Top 10: posters with a huge outlined rank behind each, in a sideways row.
fn top10(
    ui: &mut Ui,
    art: &mut Artwork,
    network: &Network,
    titles: &[Title],
    offset: &mut f32,
    inset: f32,
) -> Option<Title> {
    let mut chosen = None;
    let cell = vec2(196.0, 210.0);
    let row = ScrollArea::horizontal()
        .id_salt(("top 10", titles.first().map(Title::key)))
        .auto_shrink([false, true])
        .scroll_offset(vec2(*offset, 0.0))
        .scroll_bar_visibility(scroll_area::ScrollBarVisibility::AlwaysHidden)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            ui.horizontal_top(|ui| {
                ui.add_space(inset - 4.0);
                for (index, title) in titles.iter().take(10).enumerate() {
                    // Room under the cell for the numeral's overhang, as the app's offset.
                    let (rect, _) = ui.allocate_exact_size(cell + vec2(0.0, 30.0), Sense::hover());
                    let cell_rect = Rect::from_min_size(rect.min, cell);
                    if ui.is_rect_visible(rect) {
                        rank_numeral(ui, index + 1, cell_rect);
                    }
                    let poster = Rect::from_min_size(
                        pos2(cell_rect.right() - 124.0, cell_rect.top()),
                        vec2(124.0, 186.0),
                    );
                    if art_tile(ui, art, network, title, poster, false, false, true, 14.0) {
                        chosen = Some(title.clone());
                    }
                    let label = fitted_text(
                        ui,
                        &year_and_genre(title),
                        medium(11.0),
                        SOFT_TEXT,
                        124.0,
                        1,
                    );
                    ui.painter().galley(
                        pos2(poster.left(), poster.bottom() + 4.0),
                        label,
                        SOFT_TEXT,
                    );
                }
                ui.add_space(inset);
            });
        });
    *offset = row.state.offset.x;
    chosen
}

/// A huge rank number drawn as an outline, at the cell's bottom left like the app's.
fn rank_numeral(ui: &Ui, rank: usize, cell: Rect) {
    let mut job = text::LayoutJob::default();
    job.append(
        &rank.to_string(),
        0.0,
        text::TextFormat {
            font_id: display(150.0),
            color: Color32::WHITE,
            extra_letter_spacing: -8.0,
            ..Default::default()
        },
    );
    let galley = ui.painter().layout_job(job);
    let origin = pos2(cell.left(), cell.bottom() + 30.0 - galley.size().y);
    let outline = SOFT_TEXT.gamma_multiply(0.75);
    // An outline: the numeral in the stroke colour all around, then the page colour on top.
    for step in 0..12 {
        let angle = step as f32 / 12.0 * std::f32::consts::TAU;
        let shift = vec2(angle.cos(), angle.sin()) * 2.5;
        ui.painter()
            .galley_with_override_text_color(origin + shift, galley.clone(), outline);
    }
    ui.painter()
        .galley_with_override_text_color(origin, galley, BACKGROUND);
}

/// The app's Featured row: wide 16:10 artwork cards with the title and year · genre.
fn featured_cards(
    ui: &mut Ui,
    art: &mut Artwork,
    network: &Network,
    titles: &[Title],
    offset: &mut f32,
    inset: f32,
) -> Option<Title> {
    let mut chosen = None;
    let size = vec2(300.0, 187.5);
    let row = ScrollArea::horizontal()
        .id_salt(("featured", titles.first().map(Title::key)))
        .auto_shrink([false, true])
        .scroll_offset(vec2(*offset, 0.0))
        .scroll_bar_visibility(scroll_area::ScrollBarVisibility::AlwaysHidden)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            ui.horizontal_top(|ui| {
                ui.add_space(inset - 12.0);
                for title in titles.iter().take(12) {
                    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
                    let response = response
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .on_hover_text(title.name());
                    if response.clicked() {
                        chosen = Some(title.clone());
                    }
                    if !ui.is_rect_visible(rect) {
                        continue;
                    }
                    let painter = ui.painter();
                    painter.rect_filled(rect, 20, CARD);
                    if let Some(image) =
                        art.get(network, true, title.backdrop().or_else(|| title.poster()))
                    {
                        cover(painter, rect, image, 20);
                    }
                    let split = rect.top() + rect.height() * 0.35;
                    fade(
                        painter,
                        Rect::from_min_max(pos2(rect.left(), split), rect.max),
                        [
                            Color32::TRANSPARENT,
                            Color32::TRANSPARENT,
                            Color32::from_black_alpha(230),
                            Color32::from_black_alpha(230),
                        ],
                    );
                    let meta = year_and_genre(title);
                    let mut bottom = rect.bottom() - 14.0;
                    if !meta.is_empty() {
                        let galley = fitted_text(
                            ui,
                            &meta,
                            medium(12.0),
                            Color32::from_white_alpha(204),
                            size.x - 28.0,
                            1,
                        );
                        bottom -= galley.size().y;
                        ui.painter().galley(
                            pos2(rect.left() + 14.0, bottom),
                            galley,
                            Color32::WHITE,
                        );
                    }
                    let name = fitted_text(
                        ui,
                        title.name(),
                        display(21.0),
                        Color32::WHITE,
                        size.x - 28.0,
                        2,
                    );
                    bottom -= name.size().y + 2.0;
                    ui.painter()
                        .galley(pos2(rect.left() + 14.0, bottom), name, Color32::WHITE);
                    if response.hovered() {
                        ui.painter().rect_stroke(
                            rect,
                            20,
                            Stroke::new(1.5_f32, Color32::from_white_alpha(110)),
                            StrokeKind::Inside,
                        );
                    }
                }
                ui.add_space(inset);
            });
        });
    *offset = row.state.offset.x;
    chosen
}

/// The app's poster grid: three columns on a phone-width window, more on wider ones, each
/// poster with year · genre under it.
fn poster_grid_rows(
    ui: &mut Ui,
    art: &mut Artwork,
    network: &Network,
    titles: &[Title],
    rows: u8,
) -> Option<Title> {
    let width = ui.available_width();
    let gap = 10.0;
    let columns = ((width + gap) / (170.0 + gap)).floor().clamp(3.0, 8.0) as usize;
    let poster = (width - gap * (columns - 1) as f32) / columns as f32;
    let mut chosen = None;
    for chunk in titles.chunks(columns).take(usize::from(rows)) {
        let height = poster * 1.5 + 22.0;
        let (row, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
        for (index, title) in chunk.iter().enumerate() {
            let rect = Rect::from_min_size(
                row.min + vec2(index as f32 * (poster + gap), 0.0),
                vec2(poster, poster * 1.5),
            );
            if art_tile(ui, art, network, title, rect, false, false, true, 14.0) {
                chosen = Some(title.clone());
            }
            let label = fitted_text(
                ui,
                &year_and_genre(title),
                medium(11.0),
                SOFT_TEXT,
                poster,
                1,
            );
            ui.painter()
                .galley(pos2(rect.left(), rect.bottom() + 5.0), label, SOFT_TEXT);
        }
        ui.add_space(12.0);
    }
    chosen
}

/// The app's genre tiles on Home: a tile opens that genre's catalog.
fn genre_tiles(ui: &mut Ui, inset: f32, mode: HomeMode, actions: &mut HomeActions) {
    if let Some(id) = genre_tile_rows(ui, inset, mode, None) {
        actions.page = Some(Page::Browse(genre_kind(mode), id));
    }
    ui.add_space(SECTION_GAP);
}

/// Which genre list a mode's tiles use.
pub(crate) fn genre_kind(mode: HomeMode) -> Kind {
    match mode {
        HomeMode::Movies => Kind::Movie,
        HomeMode::Series => Kind::Tv,
        HomeMode::Anime => Kind::Anime,
    }
}

/// The app's genre tiles: two rows that scroll sideways, each tile with the genre's name and
/// a large faint initial in the corner; `selected` gets the accent outline. Returns the genre
/// clicked.
pub(crate) fn genre_tile_rows(
    ui: &mut Ui,
    inset: f32,
    mode: HomeMode,
    selected: Option<u32>,
) -> Option<u32> {
    let genres = genre_list(genre_kind(mode));
    let size = vec2(158.0, 78.0);
    let gap = 10.0;
    let mut chosen = None;
    ScrollArea::horizontal()
        .id_salt(("genre tiles", mode, selected.is_some()))
        .auto_shrink([false, true])
        .scroll_bar_visibility(scroll_area::ScrollBarVisibility::AlwaysHidden)
        .show(ui, |ui| {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                ui.add_space(inset - gap);
                for pair in genres.chunks(2) {
                    let (column, _) =
                        ui.allocate_exact_size(vec2(size.x, size.y * 2.0 + gap), Sense::hover());
                    for (row, (id, name)) in pair.iter().enumerate() {
                        let rect = Rect::from_min_size(
                            column.min + vec2(0.0, row as f32 * (size.y + gap)),
                            size,
                        );
                        let active = selected == Some(*id);
                        let response = ui
                            .interact(rect, ui.id().with(("genre tile", *id)), Sense::click())
                            .on_hover_cursor(CursorIcon::PointingHand);
                        let painter = ui.painter_at(rect);
                        let fill = if active {
                            ACCENT.gamma_multiply(0.22)
                        } else if response.hovered() {
                            HOVER
                        } else {
                            CARD
                        };
                        painter.rect_filled(rect, 18, fill);
                        if active {
                            painter.rect_stroke(
                                rect,
                                18,
                                Stroke::new(1.0_f32, ACCENT),
                                StrokeKind::Inside,
                            );
                        }
                        painter.text(
                            rect.right_bottom() + vec2(6.0, 14.0),
                            Align2::RIGHT_BOTTOM,
                            name.chars().next().unwrap_or(' ').to_string(),
                            display(66.0),
                            ACCENT.gamma_multiply(0.06),
                        );
                        painter.text(
                            rect.left_top() + vec2(14.0, 12.0),
                            Align2::LEFT_TOP,
                            *name,
                            semibold(15.5),
                            TEXT,
                        );
                        if response.clicked() {
                            chosen = Some(*id);
                        }
                    }
                }
                ui.add_space(inset);
            });
        });
    chosen
}

/// The app's Discover grid: posters with the title over a fade and a rating badge, and year
/// · genre under each. Returns the title clicked.
pub(crate) fn discover_grid(
    ui: &mut Ui,
    art: &mut Artwork,
    network: &Network,
    titles: &[Title],
) -> Option<Title> {
    let width = ui.available_width();
    let gap = 10.0;
    let columns = ((width + gap) / (170.0 + gap)).floor().clamp(3.0, 8.0) as usize;
    let poster = (width - gap * (columns - 1) as f32) / columns as f32;
    let mut chosen = None;
    for chunk in titles.chunks(columns) {
        let (row, _) = ui.allocate_exact_size(vec2(width, poster * 1.5 + 22.0), Sense::hover());
        if !ui.is_rect_visible(row) {
            ui.add_space(14.0);
            continue;
        }
        for (index, title) in chunk.iter().enumerate() {
            let rect = Rect::from_min_size(
                row.min + vec2(index as f32 * (poster + gap), 0.0),
                vec2(poster, poster * 1.5),
            );
            if art_tile(ui, art, network, title, rect, false, true, true, 14.0) {
                chosen = Some(title.clone());
            }
            let label = fitted_text(
                ui,
                &year_and_genre(title),
                medium(11.0),
                SOFT_TEXT,
                poster,
                1,
            );
            ui.painter()
                .galley(pos2(rect.left(), rect.bottom() + 5.0), label, SOFT_TEXT);
        }
        ui.add_space(14.0);
    }
    chosen
}

/// The app's Continue watching card: the title's artwork in landscape, a fade with the
/// episode, title and progress, and a percentage badge. Hover shows a remove button.
/// Returns (resume, remove).
pub(crate) fn continue_card(
    ui: &mut Ui,
    art: &mut Artwork,
    network: &Network,
    entry: &HistoryEntry,
    size: Vec2,
) -> (bool, bool) {
    let title = &entry.title;
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, title.name()));
    let close = Rect::from_min_size(rect.left_top() + vec2(8.0, 8.0), vec2(28.0, 28.0));
    let close_response = ui.interact(close, ui.make_persistent_id("remove"), Sense::click());
    close_response.widget_info(|| {
        WidgetInfo::labeled(WidgetType::Button, true, "Remove from Continue watching")
    });
    if ui.is_rect_visible(rect) {
        let hovered = response.hovered() || close_response.hovered();
        let painter = ui.painter();
        painter.rect_filled(rect, 14, CARD);
        if let Some(image) = art.get(network, true, title.backdrop().or_else(|| title.poster())) {
            cover(painter, rect, image, 14);
        }
        let split = rect.top() + rect.height() * 0.35;
        fade(
            painter,
            Rect::from_min_max(pos2(rect.left(), split), rect.max),
            [
                Color32::TRANSPARENT,
                Color32::TRANSPARENT,
                Color32::from_black_alpha(225),
                Color32::from_black_alpha(225),
            ],
        );
        let fraction = entry.fraction();
        let pad = 10.0;
        let mut bottom = rect.bottom() - if fraction > 0.0 { 14.0 } else { pad };
        if title.is_series() {
            let galley = painter.layout_no_wrap(
                format!("S{} E{}", entry.season, entry.episode),
                medium(12.0),
                SOFT_TEXT,
            );
            bottom -= galley.size().y;
            painter.galley(pos2(rect.left() + pad, bottom), galley, SOFT_TEXT);
            bottom -= 1.0;
        }
        let name = fitted_text(
            ui,
            title.name(),
            strong(15.0),
            Color32::WHITE,
            size.x - 2.0 * pad,
            1,
        );
        bottom -= name.size().y;
        ui.painter()
            .galley(pos2(rect.left() + pad, bottom), name, Color32::WHITE);
        let painter = ui.painter();
        if fraction > 0.0 {
            let badge = format!("{}%", (fraction * 100.0).round() as u32);
            let galley = painter.layout_no_wrap(badge, semibold(11.5), Color32::WHITE);
            let area = Rect::from_min_size(
                pos2(
                    rect.right() - 8.0 - galley.size().x - 14.0,
                    rect.top() + 8.0,
                ),
                galley.size() + vec2(14.0, 6.0),
            );
            painter.rect_filled(area, 8, Color32::from_black_alpha(166));
            painter.galley(area.min + vec2(7.0, 3.0), galley, Color32::WHITE);
            let track = Rect::from_min_max(
                pos2(rect.left() + 8.0, rect.bottom() - 7.0),
                pos2(rect.right() - 8.0, rect.bottom() - 4.0),
            );
            painter.rect_filled(track, 2, Color32::from_white_alpha(64));
            painter.rect_filled(
                Rect::from_min_max(
                    track.min,
                    pos2(track.left() + track.width() * fraction, track.bottom()),
                ),
                2,
                ACCENT,
            );
        }
        if hovered {
            painter.rect_stroke(
                rect,
                14,
                Stroke::new(1.5_f32, Color32::from_white_alpha(110)),
                StrokeKind::Inside,
            );
            let play = Rect::from_center_size(rect.center() - vec2(0.0, 10.0), Vec2::splat(44.0));
            painter.circle_filled(play.center(), 22.0, Color32::from_black_alpha(150));
            play_icon(
                painter,
                play.center() + vec2(2.0, 0.0),
                16.0,
                Color32::WHITE,
            );
            painter.circle_filled(
                close.center(),
                14.0,
                if close_response.hovered() {
                    DANGER
                } else {
                    Color32::from_black_alpha(190)
                },
            );
            draw_icon(painter, Icon::Close, close.center(), 13.0, Color32::WHITE);
        }
    }
    let removed = close_response
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text("Remove")
        .clicked();
    let opened = response
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(title.name())
        .clicked();
    (opened && !removed, removed)
}
