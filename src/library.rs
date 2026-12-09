// SPDX-License-Identifier: GPL-3.0-only
//! Library, laid out like the Vortex app's: a title with the layout toggle, Saved and History
//! chips, then the saved titles as rows by type (Movies, Series, Anime) or as a filtered grid
//! with the app's Type, Sort, Genre, Year and Watched drop-downs.

use super::*;
use catalog::HomeMode;
use serde::{Deserialize, Serialize};

/// Rows by type, or one grid, as the app's layout toggle.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub enum Layout {
    #[default]
    Rows,
    Grid,
}

/// The app's library sort options.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub enum Sort {
    #[default]
    AddedNewest,
    AddedOldest,
    ReleasedNewest,
    ReleasedOldest,
    TitleAz,
    TitleZa,
}

impl Sort {
    const ALL: [Sort; 6] = [
        Self::AddedNewest,
        Self::AddedOldest,
        Self::ReleasedNewest,
        Self::ReleasedOldest,
        Self::TitleAz,
        Self::TitleZa,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::AddedNewest => "Recently Added",
            Self::AddedOldest => "Oldest Added",
            Self::ReleasedNewest => "Recently Released",
            Self::ReleasedOldest => "Oldest Released",
            Self::TitleAz => "Title A–Z",
            Self::TitleZa => "Title Z–A",
        }
    }
}

/// The grid's filters; they reset when the page is left.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Filters {
    pub history: bool,
    pub kind: Option<HomeMode>,
    pub genre: Option<u32>,
    pub year: Option<u16>,
    /// `Some(true)`: started; `Some(false)`: not yet.
    pub watched: Option<bool>,
}

/// The saved titles in `sort` order. The library keeps the newest addition first.
fn sorted(titles: &[Title], sort: Sort) -> Vec<Title> {
    let mut titles = titles.to_vec();
    let released = |title: &Title| title.premiere_date().unwrap_or("").to_owned();
    match sort {
        Sort::AddedNewest => {}
        Sort::AddedOldest => titles.reverse(),
        Sort::ReleasedNewest => titles.sort_by_key(|title| std::cmp::Reverse(released(title))),
        Sort::ReleasedOldest => titles.sort_by_key(released),
        Sort::TitleAz => titles.sort_by_key(|title| title.name().to_lowercase()),
        Sort::TitleZa => titles.sort_by_key(|title| std::cmp::Reverse(title.name().to_lowercase())),
    }
    titles
}

fn type_label(mode: HomeMode) -> &'static str {
    match mode {
        HomeMode::Movies => "Movies",
        HomeMode::Series => "Series",
        HomeMode::Anime => "Anime",
    }
}

#[derive(Default)]
struct LibraryActions {
    open: Option<Title>,
    resume: Option<HistoryEntry>,
    forget: Option<(Kind, u32)>,
    filters: Option<Filters>,
    layout: Option<Layout>,
    sort: Option<Sort>,
    clear_history: bool,
    calendar: bool,
    downloads: bool,
}

impl Vortex {
    pub(crate) fn library_page(&mut self, ui: &mut Ui) {
        let mut actions = LibraryActions::default();
        let filters = self.library_filters;
        let layout = self.preferences.library_layout;

        // "Library", with the layout toggle on the right for saved titles.
        ui.horizontal(|ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new("Library").font(display(34.0)).color(TEXT));
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                let downloading = self.downloads.items.iter().any(downloads::Item::active);
                let time = ui.input(|input| input.time);
                if icon_button(ui, "Downloads", |painter, center, color| {
                    // The app's icon flows while something downloads.
                    let color = if downloading {
                        let wave = ((time * 3.0).sin() * 0.5 + 0.5) as f32;
                        Color32::from_white_alpha((150.0 + 105.0 * wave) as u8)
                    } else {
                        color
                    };
                    downloads::download_icon(painter, center, 20.0, color);
                }) {
                    actions.downloads = true;
                }
                if downloading {
                    ui.ctx().request_repaint_after(Duration::from_millis(80));
                }
                if icon_button(ui, "Episode calendar", |painter, center, color| {
                    calendar_icon(painter, center, color);
                }) {
                    actions.calendar = true;
                }
                if !filters.history {
                    let next = if layout == Layout::Rows {
                        Layout::Grid
                    } else {
                        Layout::Rows
                    };
                    let hint = if next == Layout::Grid {
                        "Show as a grid"
                    } else {
                        "Show as rows"
                    };
                    if icon_button(ui, hint, |painter, center, color| {
                        layout_icon(painter, center, color, next);
                    }) {
                        actions.layout = Some(next);
                    }
                }
            });
        });
        ui.add_space(12.0);

        // Saved and History, as the app's source chips.
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let saved = format!("Saved ({})", self.library.len());
            let history = format!("History ({})", self.history.len());
            if library_chip(ui, &saved, !filters.history) && filters.history {
                actions.filters = Some(Filters::default());
            }
            if library_chip(ui, &history, filters.history) && !filters.history {
                actions.filters = Some(Filters {
                    history: true,
                    ..Filters::default()
                });
            }
        });
        ui.add_space(18.0);

        if filters.history {
            self.history_view(ui, &mut actions);
        } else if self.library.is_empty() {
            empty_state(
                ui,
                "Your library is empty",
                "Saved titles appear here after you use Add to library on a title's page.",
            );
        } else if layout == Layout::Rows {
            self.saved_rows(ui, &mut actions);
        } else {
            self.saved_grid(ui, filters, &mut actions);
        }

        if actions.calendar {
            self.navigate(Page::Calendar);
            return;
        }
        if actions.downloads {
            self.navigate(Page::Downloads);
            return;
        }
        if let Some(filters) = actions.filters {
            self.library_filters = filters;
        }
        if let Some(layout) = actions.layout {
            self.preferences.library_layout = layout;
        }
        if let Some(sort) = actions.sort {
            self.preferences.library_sort = sort;
        }
        if actions.clear_history {
            self.history.clear();
            self.history_offset = 0.0;
        }
        if let Some(key) = actions.forget {
            self.history.retain(|entry| entry.title.key() != key);
        }
        if let Some(entry) = actions.resume {
            self.open_title(entry.title.clone());
            self.start_playback(&entry.title, entry.season, entry.episode, ui.ctx());
        } else if let Some(title) = actions.open {
            self.open_title(title);
        }
    }

    /// Rows by type: Movies, Series and Anime, each with View all into the grid.
    fn saved_rows(&mut self, ui: &mut Ui, actions: &mut LibraryActions) {
        let sort = self.preferences.library_sort;
        ui.horizontal(|ui| {
            if let Some(index) = sort_chip(ui, sort) {
                actions.sort = Some(Sort::ALL[index]);
            }
        });
        ui.add_space(22.0);
        let titles = sorted(&self.library, sort);
        for mode in HomeMode::ALL {
            let row: Vec<Title> = titles
                .iter()
                .filter(|title| HomeMode::of(title) == mode)
                .cloned()
                .collect();
            if row.is_empty() {
                continue;
            }
            let id = ui.make_persistent_id(("library row", mode));
            let offset = ui
                .ctx()
                .data(|data| data.get_temp::<f32>(id))
                .unwrap_or(0.0);
            let heading = format!("{} ({})", type_label(mode), row.len());
            let (all, movement) = row_header(ui, &heading, true, true, offset);
            if all {
                actions.layout = Some(Layout::Grid);
                actions.filters = Some(Filters {
                    kind: Some(mode),
                    ..Filters::default()
                });
            }
            ui.add_space(14.0);
            let mut new_offset = offset;
            if let Some(title) = title_rail(
                ui,
                id,
                &row,
                &mut new_offset,
                movement,
                &mut self.art,
                &self.network,
                self.preferences.poster_size.width(),
            ) {
                actions.open = Some(title);
            }
            if new_offset != offset {
                ui.ctx().data_mut(|data| data.insert_temp(id, new_offset));
            }
            ui.add_space(32.0);
        }
    }

    /// One grid with the app's filters: type, sort, genre, year and watched.
    fn saved_grid(&mut self, ui: &mut Ui, filters: Filters, actions: &mut LibraryActions) {
        let sort = self.preferences.library_sort;
        let titles = sorted(&self.library, sort);
        let started: Vec<(Kind, u32)> =
            self.history.iter().map(|entry| entry.title.key()).collect();
        let count = |mode: HomeMode| {
            titles
                .iter()
                .filter(|title| HomeMode::of(title) == mode)
                .count()
        };
        // Genres and years the saved titles of this type have, for the filters.
        let of_kind: Vec<&Title> = titles
            .iter()
            .filter(|title| filters.kind.is_none_or(|mode| HomeMode::of(title) == mode))
            .collect();
        let mut genres: Vec<(u32, &'static str)> = Vec::new();
        for title in &of_kind {
            for id in title.genre_ids() {
                let name = genre_list(Kind::Movie)
                    .iter()
                    .chain(genre_list(Kind::Tv))
                    .chain(genre_list(Kind::Anime))
                    .find(|(genre, _)| *genre == id)
                    .map(|(_, name)| *name);
                if let Some(name) = name
                    && !genres.iter().any(|(_, known)| *known == name)
                {
                    genres.push((id, name));
                }
            }
        }
        genres.sort_by_key(|(_, name)| *name);
        let mut years: Vec<u16> = of_kind
            .iter()
            .filter_map(|title| title.year().parse().ok())
            .collect();
        years.sort_unstable_by(|a, b| b.cmp(a));
        years.dedup();

        let mut next = filters;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            let types: Vec<String> = std::iter::once(format!("All Types ({})", titles.len()))
                .chain(
                    HomeMode::ALL
                        .iter()
                        .map(|mode| format!("{} ({})", type_label(*mode), count(*mode))),
                )
                .collect();
            let type_names: Vec<&str> = types.iter().map(String::as_str).collect();
            let shown = filters.kind.map_or("All Types", type_label);
            if let Some(index) = search::dropdown_chip(ui, "library type", shown, &type_names) {
                next.kind = index.checked_sub(1).map(|index| HomeMode::ALL[index]);
                next.genre = None;
                next.year = None;
            }
            if let Some(index) = sort_chip(ui, sort) {
                actions.sort = Some(Sort::ALL[index]);
            }
            if !genres.is_empty() {
                let names: Vec<&str> = std::iter::once("All")
                    .chain(genres.iter().map(|(_, name)| *name))
                    .collect();
                let current = filters
                    .genre
                    .and_then(|id| genres.iter().find(|(genre, _)| *genre == id))
                    .map_or("All", |(_, name)| *name);
                let shown = format!("Genre: {current}");
                if let Some(index) = search::dropdown_chip(ui, "library genre", &shown, &names) {
                    next.genre = index.checked_sub(1).map(|index| genres[index].0);
                }
            }
            if !years.is_empty() {
                let labels: Vec<String> = std::iter::once("All".to_owned())
                    .chain(years.iter().map(u16::to_string))
                    .collect();
                let names: Vec<&str> = labels.iter().map(String::as_str).collect();
                let shown = format!(
                    "Year: {}",
                    filters
                        .year
                        .map_or_else(|| "All".to_owned(), |year| year.to_string())
                );
                if let Some(index) = search::dropdown_chip(ui, "library year", &shown, &names) {
                    next.year = index.checked_sub(1).map(|index| years[index]);
                }
            }
            let watched = match filters.watched {
                None => "All",
                Some(true) => "Watched",
                Some(false) => "Unwatched",
            };
            if let Some(index) = search::dropdown_chip(
                ui,
                "library watched",
                &format!("Watched: {watched}"),
                &["All", "Watched", "Unwatched"],
            ) {
                next.watched = match index {
                    1 => Some(true),
                    2 => Some(false),
                    _ => None,
                };
            }
        });
        if next != filters {
            actions.filters = Some(next);
        }
        ui.add_space(20.0);

        let shown: Vec<Title> = of_kind
            .into_iter()
            .filter(|title| {
                filters
                    .genre
                    .is_none_or(|genre| title.genre_ids().contains(&genre))
            })
            .filter(|title| {
                filters
                    .year
                    .is_none_or(|year| title.year() == year.to_string())
            })
            .filter(|title| {
                filters
                    .watched
                    .is_none_or(|watched| started.contains(&title.key()) == watched)
            })
            .cloned()
            .collect();
        if shown.is_empty() {
            empty_state(
                ui,
                "Nothing matches",
                "Try another type, genre, year or watched filter.",
            );
            return;
        }
        if let Some(title) = home::discover_grid(ui, &mut self.art, &self.network, &shown) {
            actions.open = Some(title);
        }
    }

    /// Where playback stopped, as the app's landscape cards, with Clear.
    fn history_view(&mut self, ui: &mut Ui, actions: &mut LibraryActions) {
        if self.history.is_empty() {
            empty_state(
                ui,
                "No watch history yet",
                "Titles you play appear here so you can pick up where you left off.",
            );
            return;
        }
        ui.horizontal(|ui| {
            ui.set_width(ui.available_width());
            ui.label(
                RichText::new("Pick up where you left off")
                    .size(14.0)
                    .color(MUTED),
            );
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                actions.clear_history = danger_pill(ui);
            });
        });
        ui.add_space(14.0);
        let gap = 16.0;
        let columns = ((ui.available_width() + gap) / (300.0 + gap))
            .floor()
            .max(1.0) as usize;
        let width = ((ui.available_width() - gap * (columns - 1) as f32) / columns as f32).floor();
        ui.spacing_mut().item_spacing = vec2(gap, gap);
        let entries = self.history.clone();
        visible_grid(
            ui,
            &entries,
            columns,
            width * 9.0 / 16.0,
            20.0,
            |ui, entry| {
                ui.push_id(entry.title.key(), |ui| {
                    let (open, close) = home::continue_card(
                        ui,
                        &mut self.art,
                        &self.network,
                        entry,
                        vec2(width, width * 9.0 / 16.0),
                    );
                    if close {
                        actions.forget = Some(entry.title.key());
                    } else if open {
                        actions.resume = Some(entry.clone());
                    }
                });
            },
        );
    }
}

fn sort_chip(ui: &mut Ui, sort: Sort) -> Option<usize> {
    let names: Vec<&str> = Sort::ALL.iter().map(|sort| sort.label()).collect();
    search::dropdown_chip(ui, "library sort", sort.label(), &names)
}

/// The app's library source chip: white when chosen, outlined otherwise.
fn library_chip(ui: &mut Ui, text: &str, active: bool) -> bool {
    let galley = ui.painter().layout_no_wrap(
        text.to_owned(),
        semibold(14.0),
        if active { INK } else { TEXT },
    );
    let size = vec2(galley.size().x + 32.0, 38.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let response = response.on_hover_cursor(CursorIcon::PointingHand);
    let painter = ui.painter();
    if active {
        painter.rect_filled(rect, size.y / 2.0, TEXT);
    } else {
        painter.rect_filled(
            rect,
            size.y / 2.0,
            if response.hovered() { HOVER } else { CARD },
        );
    }
    painter.galley(rect.center() - galley.size() / 2.0, galley, TEXT);
    response.clicked()
}

/// "Clear history", which asks for a second click.
fn danger_pill(ui: &mut Ui) -> bool {
    let key = Id::new("library clear history");
    let asked: Option<f64> = ui.ctx().data(|data| data.get_temp(key));
    let now = ui.input(|input| input.time);
    let confirming = asked.is_some_and(|at| now - at < 4.0);
    let text = if confirming {
        "Click again to clear"
    } else {
        "Clear history"
    };
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_owned(), semibold(13.0), DANGER);
    let size = vec2(galley.size().x + 28.0, 32.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let response = response.on_hover_cursor(CursorIcon::PointingHand);
    let painter = ui.painter();
    painter.rect_filled(
        rect,
        16,
        DANGER.gamma_multiply(if response.hovered() || confirming {
            0.16
        } else {
            0.08
        }),
    );
    painter.galley(rect.center() - galley.size() / 2.0, galley, DANGER);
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

/// A round icon button in the header.
fn icon_button(ui: &mut Ui, hint: &str, icon: impl FnOnce(&Painter, Pos2, Color32)) -> bool {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(42.0), Sense::click());
    let response = response
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(hint);
    if response.hovered() {
        ui.painter().circle_filled(rect.center(), 21.0, HOVER);
    }
    icon(ui.painter(), rect.center(), SOFT_TEXT);
    response.clicked()
}

/// Material's CalendarMonth.
fn calendar_icon(painter: &Painter, center: Pos2, color: Color32) {
    let stroke = Stroke::new(1.8_f32, color);
    let body = Rect::from_center_size(center + vec2(0.0, 1.0), vec2(18.0, 16.0));
    painter.rect_stroke(body, 3, stroke, StrokeKind::Middle);
    painter.line_segment(
        [
            pos2(body.left(), body.top() + 5.0),
            pos2(body.right(), body.top() + 5.0),
        ],
        stroke,
    );
    for x in [-4.5, 4.5] {
        painter.line_segment([center + vec2(x, -10.0), center + vec2(x, -5.0)], stroke);
    }
    for (x, y) in [(-4.5, 4.0), (0.0, 4.0), (4.5, 4.0)] {
        painter.circle_filled(center + vec2(x, y), 1.4, color);
    }
}

/// The app's layout icons: a 2×2 grid for "show as a grid", stacked bars for "as rows".
fn layout_icon(painter: &Painter, center: Pos2, color: Color32, target: Layout) {
    let stroke = Stroke::new(1.8_f32, color);
    match target {
        Layout::Grid => {
            for (x, y) in [(-5.0, -5.0), (5.0, -5.0), (-5.0, 5.0), (5.0, 5.0)] {
                painter.rect_stroke(
                    Rect::from_center_size(center + vec2(x, y), Vec2::splat(7.5)),
                    2,
                    stroke,
                    StrokeKind::Middle,
                );
            }
        }
        Layout::Rows => {
            for y in [-5.0, 5.0] {
                painter.rect_stroke(
                    Rect::from_center_size(center + vec2(0.0, y), vec2(18.0, 7.5)),
                    2,
                    stroke,
                    StrokeKind::Middle,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn title(id: u32, name: &str, date: &str) -> Title {
        serde_json::from_value(serde_json::json!({
            "id": id,
            "title": name,
            "release_date": date,
        }))
        .expect("title")
    }

    #[test]
    fn sorts_like_the_app() {
        // The library keeps the newest addition first.
        let saved = vec![
            title(1, "Beta", "2020-01-01"),
            title(2, "alpha", "2024-05-01"),
            title(3, "Gamma", "1999-09-09"),
        ];
        let ids = |sort| {
            sorted(&saved, sort)
                .iter()
                .map(|t| t.id)
                .collect::<Vec<_>>()
        };
        assert_eq!(ids(Sort::AddedNewest), [1, 2, 3]);
        assert_eq!(ids(Sort::AddedOldest), [3, 2, 1]);
        assert_eq!(ids(Sort::ReleasedNewest), [2, 1, 3]);
        assert_eq!(ids(Sort::ReleasedOldest), [3, 1, 2]);
        assert_eq!(ids(Sort::TitleAz), [2, 1, 3]);
        assert_eq!(ids(Sort::TitleZa), [3, 1, 2]);
    }
}
