// SPDX-License-Identifier: GPL-3.0-only
//! Search, laid out like the Vortex app's: "Discover" with Surprise me, a rounded search
//! field, recent searches while it's focused, then either Discover (mode switch, genre
//! tiles, sort and year, and a grid that loads more as it scrolls) or the results in rows.

use super::*;
use catalog::HomeMode;
use home::Glyph;

/// The app's Discover sort options.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum DiscoverSort {
    #[default]
    Popularity,
    TopRated,
    Newest,
}

impl DiscoverSort {
    const ALL: [DiscoverSort; 3] = [Self::Popularity, Self::TopRated, Self::Newest];

    fn label(self) -> &'static str {
        match self {
            Self::Popularity => "Popularity",
            Self::TopRated => "Top rated",
            Self::Newest => "Newest",
        }
    }
}

/// What Discover shows: a genre, a sort and a year, for the Home mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Discover {
    pub genre: Option<u32>,
    pub sort: DiscoverSort,
    pub year: Option<i32>,
}

/// The TMDB query behind Discover, as the app's: family-safe, a vote floor per sort, and
/// Japanese animation uses AniList only; Movies and Series use TMDB.
fn discover_query(mode: HomeMode, discover: Discover) -> Query {
    if mode == HomeMode::Anime {
        let sort = match discover.sort {
            DiscoverSort::Popularity => crate::anime::Sort::Popularity,
            DiscoverSort::TopRated => crate::anime::Sort::TopRated,
            DiscoverSort::Newest => crate::anime::Sort::Newest,
        };
        let genre = discover.genre.and_then(crate::anime::genre_name);
        let year = discover.year.and_then(|year| u32::try_from(year).ok());
        return Query::from_anime(crate::anime::Query::discover(sort, genre, year));
    }
    let series = mode == HomeMode::Series;
    let mut query = safe(if series {
        "discover/tv"
    } else {
        "discover/movie"
    });
    let date = if series {
        "first_air_date"
    } else {
        "primary_release_date"
    };
    query = match discover.sort {
        DiscoverSort::Popularity => query
            .with("sort_by", "popularity.desc")
            .with("vote_count.gte", 20),
        DiscoverSort::TopRated => query
            .with("sort_by", "vote_average.desc")
            .with("vote_count.gte", 300),
        DiscoverSort::Newest => query
            .with("sort_by", format!("{date}.desc"))
            .with("vote_count.gte", 20)
            .with(
                &format!("{date}.lte"),
                time::OffsetDateTime::now_utc().date(),
            ),
    };
    if let Some(genre) = discover.genre {
        query = query.with("with_genres", genre);
    }
    if let Some(year) = discover.year {
        let key = if series {
            "first_air_date_year"
        } else {
            "primary_release_year"
        };
        query = query.with(key, year);
    }
    query
}

/// What the Search page asked for this frame.
#[derive(Default)]
struct SearchActions {
    open: Option<Title>,
    query: Option<String>,
    forget: Option<String>,
    mode: Option<HomeMode>,
    discover: Option<Discover>,
    page: Option<Page>,
    surprise: bool,
    more: bool,
}

impl Vortex {
    /// Starts Discover's list when the search box is empty and the list shows something else.
    fn ensure_discover(&mut self) {
        let key = (self.preferences.home_mode, self.discover);
        if self.discover_shown != Some(key) || self.listing.is_none() {
            self.discover_shown = Some(key);
            self.start_listing(discover_query(key.0, key.1));
        }
    }

    pub(crate) fn search_page(&mut self, ui: &mut Ui) {
        let mut actions = SearchActions::default();
        let width = ui.available_width();
        let query = self.query.trim().to_owned();
        let mode = self.preferences.home_mode;
        if query.is_empty() {
            self.ensure_discover();
        } else {
            self.discover_shown = None;
        }

        // "Discover" and Surprise me.
        ui.horizontal(|ui| {
            ui.set_width(width);
            ui.label(
                RichText::new("Discover")
                    .font(display(if width < 700.0 { 30.0 } else { 36.0 }))
                    .color(TEXT),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                actions.surprise = surprise_button(ui);
            });
        });
        ui.add_space(12.0);

        // The search field, with a clear button once there's text.
        if std::mem::take(&mut self.focus_search) {
            ui.memory_mut(|memory| memory.request_focus(Id::new(PANEL_SEARCH)));
        }
        let field = self.search_input(
            ui,
            Id::new(PANEL_SEARCH),
            width,
            50.0,
            "Search movies, series, anime…",
        );
        if !self.query.is_empty() {
            let clear = Rect::from_center_size(
                pos2(field.rect.right() - 26.0, field.rect.center().y),
                Vec2::splat(30.0),
            );
            let response = ui
                .interact(clear, Id::new("search clear"), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text("Clear");
            let painter = ui.painter();
            if response.hovered() {
                painter.circle_filled(clear.center(), 15.0, Color32::from_white_alpha(20));
            }
            draw_icon(painter, Icon::Close, clear.center(), 13.0, MUTED);
            if response.clicked() {
                actions.query = Some(String::new());
            }
        }
        ui.add_space(14.0);

        // Recent searches while the field is focused, as the app shows them.
        let recent_id = Id::new("recent searches area");
        let over_recent = ui
            .ctx()
            .data(|data| data.get_temp::<Rect>(recent_id))
            .is_some_and(|rect| ui.rect_contains_pointer(rect));
        if query.is_empty() && !self.search_history.is_empty() && (field.has_focus() || over_recent)
        {
            let top = ui.cursor().top();
            self.recent_searches(ui, &mut actions);
            let area = Rect::from_min_max(
                pos2(ui.max_rect().left(), top),
                pos2(ui.max_rect().right(), ui.cursor().top()),
            );
            ui.ctx().data_mut(|data| data.insert_temp(recent_id, area));
        } else {
            ui.ctx().data_mut(|data| data.remove::<Rect>(recent_id));
        }

        if query.is_empty() {
            self.discover_section(ui, mode, &mut actions);
        } else {
            self.search_results(ui, &query, &mut actions);
        }

        // Act on what was asked.
        if let Some(text) = actions.query {
            self.query = text;
            self.search_at = None;
            if self.query.is_empty() {
                self.listing = None;
                self.discover_shown = None;
            } else {
                self.remember_search();
                self.load_search();
            }
        }
        if let Some(entry) = actions.forget {
            self.search_history.retain(|item| *item != entry);
        }
        if let Some(mode) = actions.mode {
            self.preferences.home_mode = mode;
            self.discover.genre = None;
            self.load_home();
        }
        if let Some(discover) = actions.discover {
            self.discover = discover;
        }
        if actions.more {
            self.next_page();
        }
        if actions.surprise {
            let pool: Vec<Title> = match &self.listing {
                Some(listing) if self.query.trim().is_empty() => listing
                    .entries
                    .iter()
                    .filter(|title| mode == HomeMode::Anime || !title.is_anime())
                    .cloned()
                    .collect(),
                _ => self.trending_titles(),
            };
            if !pool.is_empty() {
                let seed = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |time| time.subsec_nanos() as usize);
                actions.open = Some(pool[seed % pool.len()].clone());
            }
        }
        if let Some(page) = actions.page {
            self.navigate(page);
        } else if let Some(title) = actions.open {
            if !self.query.trim().is_empty() {
                self.remember_search();
            }
            self.open_title(title);
        }
    }

    /// "Recent Searches": each search on its own row with a remove button.
    fn recent_searches(&self, ui: &mut Ui, actions: &mut SearchActions) {
        ui.label(
            RichText::new("Recent Searches")
                .font(semibold(17.0))
                .color(TEXT),
        );
        ui.add_space(6.0);
        let width = ui.available_width();
        for entry in self.search_history.iter().take(8) {
            let (row, response) = ui.allocate_exact_size(vec2(width, 40.0), Sense::click());
            let response = response.on_hover_cursor(CursorIcon::PointingHand);
            let remove =
                Rect::from_center_size(pos2(row.right() - 20.0, row.center().y), Vec2::splat(32.0));
            let remove_response = ui
                .interact(remove, Id::new(("forget search", entry)), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text("Remove");
            let painter = ui.painter();
            if response.hovered() {
                painter.rect_filled(row, 12, Color32::from_white_alpha(8));
            }
            painter.text(
                pos2(row.left() + 4.0, row.center().y),
                Align2::LEFT_CENTER,
                entry,
                FontId::proportional(16.0),
                TEXT,
            );
            draw_icon(
                painter,
                Icon::Close,
                remove.center(),
                13.0,
                if remove_response.hovered() {
                    TEXT
                } else {
                    MUTED
                },
            );
            if remove_response.clicked() {
                actions.forget = Some(entry.clone());
            } else if response.clicked() {
                actions.query = Some(entry.clone());
            }
        }
        ui.add_space(14.0);
    }

    /// Discover: the mode switch, genre tiles, sort and year, then the grid.
    fn discover_section(&mut self, ui: &mut Ui, mode: HomeMode, actions: &mut SearchActions) {
        let top = ui.cursor().top();
        // Room for the switch, which draws itself at the left of this row.
        ui.allocate_exact_size(vec2(ui.available_width(), 44.0), Sense::hover());
        if let Some(chosen) = home::mode_pill(ui, top, None, mode) {
            actions.mode = Some(chosen);
        }
        ui.add_space(12.0);
        let mut discover = self.discover;
        if let Some(genre) = home::genre_tile_rows(ui, 10.0, mode, discover.genre) {
            // A second click on the chosen genre clears it, back to every genre.
            discover.genre = (discover.genre != Some(genre)).then_some(genre);
        }
        ui.add_space(14.0);

        // Sort and year, as drop-down chips.
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            let sorts: Vec<&str> = DiscoverSort::ALL.iter().map(|sort| sort.label()).collect();
            if let Some(index) = dropdown_chip(ui, "discover sort", discover.sort.label(), &sorts) {
                discover.sort = DiscoverSort::ALL[index];
            }
            let this_year = time::OffsetDateTime::now_utc().year();
            let years: Vec<String> = std::iter::once("Any year".to_owned())
                .chain(
                    (this_year - 30..=this_year + 1)
                        .rev()
                        .map(|year| year.to_string()),
                )
                .collect();
            let year_names: Vec<&str> = years.iter().map(String::as_str).collect();
            let shown = discover
                .year
                .map_or_else(|| "Any year".to_owned(), |year| year.to_string());
            if let Some(index) = dropdown_chip(ui, "discover year", &shown, &year_names) {
                discover.year = (index > 0).then(|| this_year + 2 - index as i32);
            }
        });
        if discover != self.discover {
            actions.discover = Some(discover);
        }
        ui.add_space(12.0);

        // The desktop's other catalog pages, which the app doesn't have.
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            ui.label(RichText::new("Collections").size(13.5).color(MUTED));
            for (page, name) in BROWSE {
                if pill(ui, name, false, 30.0, 13.0).clicked() {
                    actions.page = Some(page);
                }
            }
        });
        ui.add_space(22.0);

        let heading = match discover.genre {
            Some(id) => genre_list(home::genre_kind(mode))
                .iter()
                .find(|(genre, _)| *genre == id)
                .map_or("Genre", |(_, name)| *name)
                .to_owned(),
            None => format!(
                "Popular {}",
                match mode {
                    HomeMode::Movies => "Movies",
                    HomeMode::Series => "Series",
                    HomeMode::Anime => "Anime",
                }
            ),
        };
        home::section_title(ui, &heading, Some(Glyph::Filter), None);
        ui.add_space(12.0);
        let Some(listing) = &self.listing else {
            loading(ui, "Loading titles…");
            return;
        };
        let titles: Vec<Title> = listing
            .entries
            .iter()
            .filter(|title| mode == HomeMode::Anime || !title.is_anime())
            .filter(|title| title.poster_path.is_some())
            .cloned()
            .collect();
        if let Some(title) = home::discover_grid(ui, &mut self.art, &self.network, &titles) {
            actions.open = Some(title);
        }
        // Load the next page as the end of the grid comes into view, as the app scrolls.
        let (end, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
        match &listing.load {
            Load::Loading(_) => loading(ui, "Loading more…"),
            Load::Failed(error) => {
                let error = error.clone();
                actions.more = status(ui, &error, true);
            }
            Load::Ready(()) if listing.entries.is_empty() => {
                status(ui, "Nothing found", false);
            }
            _ => {
                if listing.page < listing.total_pages
                    && ui.is_rect_visible(end.expand2(vec2(0.0, 600.0)))
                {
                    actions.more = true;
                }
            }
        }
    }

    /// Results for the query, in rows: movies, series and anime.
    fn search_results(&mut self, ui: &mut Ui, query: &str, actions: &mut SearchActions) {
        let Some(listing) = &self.listing else {
            loading(ui, "Searching…");
            return;
        };
        let entries: Vec<Title> = listing
            .entries
            .iter()
            .filter(|title| title.kind() != Kind::Other)
            .cloned()
            .collect();
        let mut any = false;
        // Rows in the order of their best match, so the likeliest result comes first.
        let mut rows = [
            (HomeMode::Movies, "Movies"),
            (HomeMode::Series, "TV Shows"),
            (HomeMode::Anime, "Anime"),
        ];
        let preferred_mode = self.preferences.home_mode;
        let query_lower = query.trim().to_ascii_lowercase();
        rows.sort_by_key(|(mode, _)| {
            let best_rank = entries
                .iter()
                .filter(|title| HomeMode::of(title) == *mode)
                .map(|title| {
                    let name = title.name().to_ascii_lowercase();
                    if name == query_lower {
                        0u8
                    } else if name.starts_with(&query_lower) {
                        1
                    } else if name.contains(&query_lower) {
                        2
                    } else {
                        3
                    }
                })
                .min()
                .unwrap_or(u8::MAX);
            (
                best_rank,
                u8::from(*mode != preferred_mode),
                entries
                    .iter()
                    .position(|title| HomeMode::of(title) == *mode)
                    .unwrap_or(usize::MAX),
            )
        });
        for (mode, label) in rows {
            let titles: Vec<Title> = entries
                .iter()
                .filter(|title| HomeMode::of(title) == mode)
                .cloned()
                .collect();
            if titles.is_empty() {
                continue;
            }
            any = true;
            let id = ui.make_persistent_id(("search row", mode, query));
            let offset = ui
                .ctx()
                .data(|data| data.get_temp::<f32>(id))
                .unwrap_or(0.0);
            let (_, movement) = row_header(ui, label, false, true, offset);
            ui.add_space(14.0);
            let mut new_offset = offset;
            if let Some(title) = title_rail(
                ui,
                id,
                &titles,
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
            ui.add_space(30.0);
        }
        match &listing.load {
            Load::Loading(_) => loading(ui, "Searching…"),
            Load::Failed(error) => {
                let error = error.clone();
                actions.more = status(ui, &error, true);
            }
            Load::Ready(()) if !any => {
                empty_state(
                    ui,
                    "No results found",
                    "Nothing matches this search. Try another title or spelling.",
                );
            }
            _ if listing.page < listing.total_pages => {
                actions.more = listing_footer(ui, listing);
            }
            _ => {}
        }
    }
}

/// The app's "Surprise me": an accent pill with a shuffle icon.
fn surprise_button(ui: &mut Ui) -> bool {
    let galley = ui
        .painter()
        .layout_no_wrap("Surprise me".to_owned(), strong(14.5), ON_ACCENT);
    let size = vec2(galley.size().x + 64.0, 42.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let response = response
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text("Open a random title");
    let painter = ui.painter();
    painter.rect_filled(
        rect,
        size.y / 2.0,
        if response.hovered() {
            ACCENT.gamma_multiply(0.88)
        } else {
            ACCENT
        },
    );
    home::draw_glyph(
        painter,
        Glyph::Shuffle,
        pos2(rect.left() + 28.0, rect.center().y),
        18.0,
        ON_ACCENT,
    );
    painter.galley(
        pos2(rect.left() + 46.0, rect.center().y - galley.size().y / 2.0),
        galley,
        ON_ACCENT,
    );
    response.clicked()
}

/// The app's drop-down chip: a pill with the current choice and a chevron, opening a list.
/// Returns the index chosen.
pub(crate) fn dropdown_chip(
    ui: &mut Ui,
    id: &str,
    current: &str,
    options: &[&str],
) -> Option<usize> {
    let galley = ui
        .painter()
        .layout_no_wrap(current.to_owned(), semibold(14.0), TEXT);
    let size = vec2(galley.size().x + 50.0, 38.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let response = response.on_hover_cursor(CursorIcon::PointingHand);
    let painter = ui.painter();
    painter.rect_filled(
        rect,
        size.y / 2.0,
        if response.hovered() { HOVER } else { CARD },
    );
    painter.rect_stroke(
        rect,
        size.y / 2.0,
        Stroke::new(1.0_f32, Color32::from_white_alpha(20)),
        StrokeKind::Inside,
    );
    painter.galley(
        pos2(rect.left() + 16.0, rect.center().y - galley.size().y / 2.0),
        galley,
        TEXT,
    );
    let chevron = pos2(rect.right() - 20.0, rect.center().y);
    painter.add(Shape::line(
        vec![
            chevron + vec2(-4.5, -2.0),
            chevron + vec2(0.0, 2.5),
            chevron + vec2(4.5, -2.0),
        ],
        Stroke::new(1.8_f32, TEXT),
    ));
    let mut chosen = None;
    Popup::menu(&response).id(Id::new(id)).gap(6.0).show(|ui| {
        ui.set_min_width(size.x.max(180.0));
        ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
            for (index, option) in options.iter().enumerate() {
                let selected = *option == current;
                if ui
                    .add(Button::selectable(
                        selected,
                        RichText::new(*option).font(medium(14.0)),
                    ))
                    .clicked()
                {
                    chosen = Some(index);
                    ui.close();
                }
            }
        });
    });
    chosen
}
