// SPDX-License-Identifier: GPL-3.0-only
//! The episode calendar, as the Vortex app's: a week strip (or the whole month) with a dot on
//! days that have something, and the selected day's episodes and releases. "Explore" is
//! everything airing (TMDB for Movies and Series, AniList's schedule for Anime); "My List" is
//! the profile's saved titles: new episodes of saved series, and saved movies' release dates.

use super::*;
use catalog::HomeMode;
use std::collections::HashMap;
use time::{Date, Duration as Days, OffsetDateTime, UtcOffset};

/// What opens when an entry is clicked.
#[derive(Clone, Debug)]
pub enum Opens {
    Title(Box<Title>),
    /// An AniList show, looked up on TMDB by name when clicked.
    Anime(String),
}

/// One thing on the calendar: an episode airing, or a movie coming out.
#[derive(Clone, Debug)]
pub struct Entry {
    pub date: Date,
    pub title: String,
    pub poster: Option<String>,
    pub season: Option<u32>,
    pub episode: Option<u32>,
    /// Local time of day, "7:30 PM", when known (AniList gives exact times).
    pub time: Option<String>,
    pub minutes: u32,
    pub opens: Opens,
}

enum Message {
    Entries(String, Result<Vec<Entry>, String>),
    Open(Result<Box<Title>, String>),
}

/// The calendar's place and loaded days.
pub struct State {
    selected: Date,
    full_month: bool,
    my_list: bool,
    loads: HashMap<String, Load<Vec<Entry>>>,
    opening: bool,
    sender: mpsc::Sender<Message>,
    receiver: mpsc::Receiver<Message>,
}

impl Default for State {
    fn default() -> Self {
        let (sender, receiver) = mpsc::channel();
        Self {
            selected: today(),
            full_month: false,
            my_list: false,
            loads: HashMap::new(),
            opening: false,
            sender,
            receiver,
        }
    }
}

/// This computer's offset from UTC, read once; UTC where the system won't say.
fn local_offset() -> UtcOffset {
    static OFFSET: std::sync::OnceLock<UtcOffset> = std::sync::OnceLock::new();
    *OFFSET.get_or_init(|| UtcOffset::current_local_offset().unwrap_or(UtcOffset::UTC))
}

pub fn today() -> Date {
    OffsetDateTime::now_utc().to_offset(local_offset()).date()
}

fn parse_date(text: &str) -> Option<Date> {
    let mut parts = text.split('-');
    let year = parts.next()?.parse().ok()?;
    let month = time::Month::try_from(parts.next()?.parse::<u8>().ok()?).ok()?;
    let day = parts.next()?.get(..2)?.parse().ok()?;
    Date::from_calendar_date(year, month, day).ok()
}

/// "7:30 PM".
fn clock(minutes: u32) -> String {
    let (hour, minute) = (minutes / 60, minutes % 60);
    let hour12 = match hour {
        0 => 12,
        13.. => hour - 12,
        _ => hour,
    };
    format!(
        "{hour12}:{minute:02} {}",
        if hour < 12 { "AM" } else { "PM" }
    )
}

/// Monday on or before `date`.
fn week_start(date: Date) -> Date {
    date - Days::days(i64::from(date.weekday().number_days_from_monday()))
}

/// The days the strip shows: the selected week, or every week of its month.
fn range(selected: Date, full_month: bool) -> (Date, Date) {
    if !full_month {
        let start = week_start(selected);
        return (start, start + Days::days(6));
    }
    let first = selected.replace_day(1).expect("valid day");
    let last = selected
        .replace_day(selected.month().length(selected.year()))
        .expect("valid day");
    let end = last + Days::days(6 - i64::from(last.weekday().number_days_from_monday()));
    (week_start(first), end)
}

/// Entries for `mode` between `start` and `end`, inclusive, sorted by day and time.
fn load(
    mode: HomeMode,
    my_list: bool,
    start: Date,
    end: Date,
    library: &[Title],
) -> Result<Vec<Entry>, String> {
    let mut entries = if my_list {
        library_entries(mode, start, end, library)
    } else if mode == HomeMode::Anime {
        anime_entries(start, end)?
    } else {
        explore_entries(mode, start)?
    };
    entries.sort_by_key(|entry| (entry.date, entry.minutes));
    Ok(entries)
}

/// Movies released, or series airing, on `day`, by popularity, as the app's Explore.
fn explore_entries(mode: HomeMode, day: Date) -> Result<Vec<Entry>, String> {
    let series = mode == HomeMode::Series;
    let query = if series {
        safe("discover/tv")
            .with("sort_by", "popularity.desc")
            .with("air_date.gte", day)
            .with("air_date.lte", day)
            .with("vote_count.gte", 5)
    } else {
        safe("discover/movie")
            .with("sort_by", "popularity.desc")
            .with("primary_release_date.gte", day)
            .with("primary_release_date.lte", day)
            .with("with_release_type", "2|3|4")
    };
    Ok(catalog::fetch_titles(query)?
        .into_iter()
        .filter(|title| !title.is_anime() && title.poster_path.is_some())
        .map(|title| Entry {
            date: day,
            title: title.name().to_owned(),
            poster: title.poster(),
            season: None,
            episode: None,
            time: None,
            minutes: 0,
            opens: Opens::Title(Box::new(title)),
        })
        .collect())
}

/// The profile's saved titles of `mode`: new episodes of series, and movies' release dates.
fn library_entries(mode: HomeMode, start: Date, end: Date, library: &[Title]) -> Vec<Entry> {
    let titles: Vec<Title> = library
        .iter()
        .filter(|title| HomeMode::of(title) == mode)
        .cloned()
        .collect();
    // A few at a time, so a long library doesn't flood the catalog API.
    let mut entries = Vec::new();
    for chunk in titles.chunks(6) {
        let found: Vec<Vec<Entry>> = std::thread::scope(|scope| {
            let handles: Vec<_> = chunk
                .iter()
                .map(|title| scope.spawn(move || title_entries(title, start, end)))
                .collect();
            handles
                .into_iter()
                .map(|handle| handle.join().unwrap_or_default())
                .collect()
        });
        entries.extend(found.into_iter().flatten());
    }
    entries
}

fn title_entries(title: &Title, start: Date, end: Date) -> Vec<Entry> {
    let entry = |date: Date, season: Option<u32>, episode: Option<u32>| Entry {
        date,
        title: title.name().to_owned(),
        poster: title.poster(),
        season,
        episode,
        time: None,
        minutes: 0,
        opens: Opens::Title(Box::new(title.clone())),
    };
    if title.kind() == Kind::Movie {
        let date = catalog::fetch_title(Kind::Movie, title.id)
            .ok()
            .and_then(|details| details.release_date)
            .and_then(|date| parse_date(&date));
        return date
            .filter(|date| (start..=end).contains(date))
            .map(|date| vec![entry(date, None, None)])
            .unwrap_or_default();
    }
    // The seasons that aired last and air next, as the app checks.
    let Ok(schedule) = catalog::fetch_schedule(title.id) else {
        return Vec::new();
    };
    let mut seasons: Vec<u32> = [schedule.last_episode_to_air, schedule.next_episode_to_air]
        .into_iter()
        .flatten()
        .map(|episode| episode.season_number)
        .collect();
    seasons.dedup();
    seasons
        .into_iter()
        .filter_map(|season| {
            catalog::fetch_season(title.id, season)
                .ok()
                .map(|episodes| (season, episodes))
        })
        .flat_map(|(season, episodes)| {
            episodes.into_iter().filter_map(move |episode| {
                let date = episode.air_date.as_deref().and_then(parse_date)?;
                (start..=end).contains(&date).then(|| {
                    (
                        date,
                        episode.season_number.unwrap_or(season),
                        episode.episode_number,
                    )
                })
            })
        })
        .map(|(date, season, episode)| entry(date, Some(season), Some(episode)))
        .collect()
}

/// AniList's airing schedule between `start` and `end`, in local time.
fn anime_entries(start: Date, end: Date) -> Result<Vec<Entry>, String> {
    let offset = i64::from(local_offset().whole_seconds());
    let day_start = |date: Date| (i64::from(date.to_julian_day()) - 2_440_588) * 86_400 - offset;
    let (from, to) = (day_start(start), day_start(end + Days::days(1)));
    let client = reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(15))
        .user_agent(concat!("VortexDesktop/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|error| error.to_string())?;
    const QUERY: &str = "query ($page: Int, $start: Int, $end: Int) { Page(page: $page, perPage: 50) { \
        pageInfo { hasNextPage } airingSchedules(airingAt_greater: $start, airingAt_lesser: $end, \
        sort: TIME) { airingAt episode media { id isAdult title { english userPreferred romaji } \
        coverImage { large } } } } }";
    let mut entries = Vec::new();
    for page in 1..=8 {
        let body = serde_json::json!({
            "query": QUERY,
            "variables": { "page": page, "start": from, "end": to },
        });
        let root: serde_json::Value = client
            .post("https://graphql.anilist.co")
            .json(&body)
            .send()
            .and_then(|response| response.error_for_status())
            .and_then(|response| response.json())
            .map_err(|_| "Couldn't load the anime schedule.".to_owned())?;
        let page_data = &root["data"]["Page"];
        for schedule in page_data["airingSchedules"]
            .as_array()
            .into_iter()
            .flatten()
        {
            let media = &schedule["media"];
            if media["isAdult"].as_bool() == Some(true) {
                continue;
            }
            let Some(airing) = schedule["airingAt"].as_i64() else {
                continue;
            };
            let names = &media["title"];
            let Some(name) = ["english", "userPreferred", "romaji"]
                .iter()
                .find_map(|key| names[key].as_str().filter(|name| !name.is_empty()))
            else {
                continue;
            };
            let local = airing + offset;
            let Ok(date) = Date::from_julian_day((local.div_euclid(86_400) + 2_440_588) as i32)
            else {
                continue;
            };
            let minutes = (local.rem_euclid(86_400) / 60) as u32;
            entries.push(Entry {
                date,
                title: name.to_owned(),
                poster: media["coverImage"]["large"].as_str().map(str::to_owned),
                season: None,
                episode: schedule["episode"].as_u64().map(|episode| episode as u32),
                time: Some(clock(minutes)),
                minutes,
                opens: Opens::Anime(name.to_owned()),
            });
        }
        if page_data["pageInfo"]["hasNextPage"].as_bool() != Some(true) {
            break;
        }
    }
    Ok(entries)
}

/// The best TMDB match for an AniList show: anime first, then any series.
fn find_anime(name: &str) -> Result<Title, String> {
    let results = catalog::fetch_titles(
        Query::new("search/multi")
            .with("query", name)
            .with("include_adult", false),
    )?;
    results
        .iter()
        .find(|title| title.is_anime())
        .or_else(|| results.iter().find(|title| title.kind() != Kind::Other))
        .cloned()
        .ok_or_else(|| format!("Couldn't find {name} on Vortex."))
}

impl Vortex {
    /// Takes in finished calendar loads, and opens a looked-up anime.
    pub(crate) fn receive_calendar(&mut self) {
        while let Ok(message) = self.calendar.receiver.try_recv() {
            match message {
                Message::Entries(key, result) => {
                    self.calendar.loads.insert(
                        key,
                        match result {
                            Ok(entries) => Load::Ready(entries),
                            Err(error) => Load::Failed(error),
                        },
                    );
                }
                Message::Open(result) => {
                    self.calendar.opening = false;
                    if let Ok(title) = result
                        && self.page == Page::Calendar
                    {
                        self.open_title(*title);
                    }
                }
            }
        }
    }

    /// Debug builds only: `VORTEX_DEBUG_CALENDAR=explore|anime|mylist` opens the calendar.
    #[cfg(debug_assertions)]
    pub(crate) fn debug_calendar(&mut self) {
        let Some(view) = std::env::var("VORTEX_DEBUG_CALENDAR")
            .ok()
            .filter(|view| !view.is_empty())
        else {
            return;
        };
        self.debug_profile();
        // SAFETY: only read on the UI thread, before anything else reads it.
        unsafe { std::env::remove_var("VORTEX_DEBUG_CALENDAR") };
        self.navigate(Page::Calendar);
        self.preferences.home_mode = if view == "anime" {
            HomeMode::Anime
        } else {
            HomeMode::Movies
        };
        self.calendar.my_list = view == "mylist";
    }

    pub(crate) fn calendar_page(&mut self, ui: &mut Ui) {
        let mode = self.preferences.home_mode;
        let state = &self.calendar;
        let today = today();
        let selected = state.selected;
        let (start, end) = range(selected, state.full_month);
        // Explore for Movies and Series loads one day; the rest load the whole strip.
        let per_day = mode != HomeMode::Anime && !state.my_list;
        let (load_start, load_end) = if per_day {
            (selected, selected)
        } else {
            (start, end)
        };
        let key = format!("{mode:?}|{}|{load_start}|{load_end}", state.my_list);
        if !self.calendar.loads.contains_key(&key) {
            self.calendar.loads.insert(key.clone(), Load::Loading(0));
            let (sender, ctx) = (self.calendar.sender.clone(), ui.ctx().clone());
            let (my_list, library, key) =
                (self.calendar.my_list, self.library.clone(), key.clone());
            thread::spawn(move || {
                let result = load(mode, my_list, load_start, load_end, &library);
                let _ = sender.send(Message::Entries(key, result));
                ctx.request_repaint();
            });
        }
        let load = self.calendar.loads.get(&key);
        let entries: &[Entry] = match load {
            Some(Load::Ready(entries)) => entries,
            _ => &[],
        };
        let marked: Vec<Date> = if per_day {
            Vec::new()
        } else {
            entries.iter().map(|entry| entry.date).collect()
        };
        let day_entries: Vec<Entry> = entries
            .iter()
            .filter(|entry| entry.date == selected)
            .cloned()
            .collect();
        let ready = matches!(load, Some(Load::Ready(_)));
        let failed = match load {
            Some(Load::Failed(error)) => Some(error.clone()),
            _ => None,
        };

        let mut back = false;
        let mut refresh = false;
        let mut pick = None;
        let mut full_month = self.calendar.full_month;
        let mut my_list = self.calendar.my_list;
        let mut mode_choice = None;
        let mut open = None;
        let width = ui.available_width().min(760.0);
        let side = ((ui.available_width() - width) / 2.0).max(0.0);
        ui.horizontal_top(|ui| {
            ui.add_space(side);
            ui.vertical(|ui| {
                ui.set_width(width);
                // Back, the title and refresh.
                ui.horizontal(|ui| {
                    ui.set_width(width);
                    back = round_icon(ui, "Back (Esc)", |painter, center| {
                        draw_icon(painter, Icon::Back, center, 16.0, TEXT);
                    });
                    ui.add_space(6.0);
                    ui.label(RichText::new("Calendar").font(display(26.0)).color(TEXT));
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        refresh = round_icon(ui, "Refresh", |painter, center| {
                            refresh_icon(painter, center, TEXT);
                        });
                    });
                });
                ui.add_space(12.0);
                let top = ui.cursor().top();
                ui.allocate_exact_size(vec2(width, 44.0), Sense::hover());
                mode_choice = home::mode_pill(ui, top, None, mode);
                ui.add_space(14.0);

                // The month, with previous and next.
                ui.horizontal(|ui| {
                    ui.set_width(width);
                    let step = if full_month {
                        i64::from(selected.month().length(selected.year()))
                    } else {
                        7
                    };
                    if round_icon(ui, "Previous", |painter, center| {
                        chevron(painter, center, 9.0, true, SOFT_TEXT);
                    }) {
                        pick = Some(selected - Days::days(step));
                    }
                    let label = format!("{} {}", selected.month(), selected.year());
                    let galley = ui.painter().layout_no_wrap(label, strong(17.0), TEXT);
                    let middle = width - 2.0 * 44.0 - 2.0 * ui.spacing().item_spacing.x;
                    let (area, response) =
                        ui.allocate_exact_size(vec2(middle, 40.0), Sense::click());
                    let response = response
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .on_hover_text(if full_month {
                            "Show one week"
                        } else {
                            "Show the whole month"
                        });
                    let painter = ui.painter();
                    if response.hovered() {
                        painter.rect_filled(
                            area.shrink2(vec2(middle / 2.0 - galley.size().x / 2.0 - 30.0, 0.0)),
                            12,
                            Color32::from_white_alpha(8),
                        );
                    }
                    let text_left = area.center().x - (galley.size().x + 18.0) / 2.0;
                    let chevron_center = pos2(text_left + galley.size().x + 14.0, area.center().y);
                    painter.galley(
                        pos2(text_left, area.center().y - galley.size().y / 2.0),
                        galley,
                        TEXT,
                    );
                    let (a, b) = if full_month { (2.5, -2.5) } else { (-2.5, 2.5) };
                    painter.add(Shape::line(
                        vec![
                            chevron_center + vec2(-4.5, a),
                            chevron_center + vec2(0.0, b),
                            chevron_center + vec2(4.5, a),
                        ],
                        Stroke::new(1.8_f32, TEXT),
                    ));
                    if response.clicked() {
                        full_month = !full_month;
                    }
                    if round_icon(ui, "Next", |painter, center| {
                        chevron(painter, center, 9.0, false, SOFT_TEXT);
                    }) {
                        pick = Some(selected + Days::days(step));
                    }
                });
                ui.add_space(8.0);

                // Weekday letters, then the days.
                let cell = width / 7.0;
                let (letters, _) = ui.allocate_exact_size(vec2(width, 22.0), Sense::hover());
                for (index, letter) in ["M", "T", "W", "T", "F", "S", "S"].iter().enumerate() {
                    ui.painter().text(
                        pos2(
                            letters.left() + cell * (index as f32 + 0.5),
                            letters.center().y,
                        ),
                        Align2::CENTER_CENTER,
                        *letter,
                        semibold(13.0),
                        MUTED,
                    );
                }
                ui.add_space(4.0);
                let mut day = start;
                while day <= end {
                    let (row, _) = ui.allocate_exact_size(vec2(width, 58.0), Sense::hover());
                    for index in 0..7 {
                        let rect = Rect::from_min_size(
                            pos2(row.left() + cell * index as f32, row.top()),
                            vec2(cell, 58.0),
                        )
                        .shrink2(vec2(3.0, 3.0));
                        if day_cell(
                            ui,
                            rect,
                            day,
                            day == selected,
                            day == today,
                            !full_month || day.month() == selected.month(),
                            marked.contains(&day),
                        ) {
                            pick = Some(day);
                        }
                        day += Days::days(1);
                    }
                }
                ui.add_space(14.0);

                // Explore / My List, and the count.
                ui.horizontal(|ui| {
                    ui.set_width(width);
                    if scope_chip(ui, "Explore", !my_list) {
                        my_list = false;
                    }
                    ui.add_space(4.0);
                    if scope_chip(ui, "My List", my_list) {
                        my_list = true;
                    }
                    if ready {
                        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                            let count = day_entries.len();
                            let unit = if count == 1 { "title" } else { "titles" };
                            ui.label(
                                RichText::new(format!("{count} {unit}"))
                                    .size(14.0)
                                    .color(MUTED),
                            );
                        });
                    }
                });
                ui.add_space(14.0);

                if let Some(error) = &failed {
                    status(ui, error, false);
                } else if !ready {
                    loading(ui, "Loading the schedule…");
                } else if day_entries.is_empty() {
                    ui.add_space(30.0);
                    ui.vertical_centered(|ui| {
                        ui.label(
                            RichText::new(if my_list {
                                "Nothing from your list airs this day."
                            } else {
                                "Nothing airs this day."
                            })
                            .size(15.0)
                            .color(MUTED),
                        );
                    });
                } else {
                    for entry in &day_entries {
                        if entry_card(ui, &mut self.art, &self.network, entry) {
                            open = Some(entry.opens.clone());
                        }
                        ui.add_space(10.0);
                    }
                }
                if self.calendar.opening {
                    loading(ui, "Finding it on Vortex…");
                }
            });
        });

        if back {
            self.go_back();
            return;
        }
        if let Some(mode) = mode_choice {
            self.preferences.home_mode = mode;
        }
        if refresh {
            self.calendar.loads.clear();
        }
        if let Some(day) = pick {
            self.calendar.selected = day;
        }
        self.calendar.full_month = full_month;
        if my_list != self.calendar.my_list {
            self.calendar.my_list = my_list;
        }
        match open {
            Some(Opens::Title(title)) => self.open_title(*title),
            Some(Opens::Anime(name)) if !self.calendar.opening => {
                self.calendar.opening = true;
                let (sender, ctx) = (self.calendar.sender.clone(), ui.ctx().clone());
                thread::spawn(move || {
                    let _ = sender.send(Message::Open(find_anime(&name).map(Box::new)));
                    ctx.request_repaint();
                });
            }
            _ => {}
        }
    }
}

/// The app's day cell: the date, white when chosen, with a dot on days that have something.
fn day_cell(
    ui: &mut Ui,
    rect: Rect,
    day: Date,
    selected: bool,
    is_today: bool,
    in_month: bool,
    marked: bool,
) -> bool {
    let response = ui
        .interact(
            rect,
            Id::new(("calendar day", day.to_julian_day())),
            Sense::click(),
        )
        .on_hover_cursor(CursorIcon::PointingHand);
    let painter = ui.painter();
    if selected {
        painter.rect_filled(rect, 14, ACCENT);
    } else if response.hovered() {
        painter.rect_filled(rect, 14, Color32::from_white_alpha(10));
    }
    let color = if selected {
        ON_ACCENT
    } else if !in_month {
        MUTED.gamma_multiply(0.45)
    } else if is_today {
        ACCENT
    } else {
        TEXT
    };
    let font = if is_today || selected {
        display(17.0)
    } else {
        medium(17.0)
    };
    painter.text(
        pos2(rect.center().x, rect.top() + 20.0),
        Align2::CENTER_CENTER,
        day.day().to_string(),
        font,
        color,
    );
    if marked {
        painter.circle_filled(
            pos2(rect.center().x, rect.bottom() - 11.0),
            2.5,
            if selected { ON_ACCENT } else { ACCENT },
        );
    }
    response.clicked()
}

/// The app's scope chip: the accent when chosen, a card otherwise.
fn scope_chip(ui: &mut Ui, text: &str, active: bool) -> bool {
    let color = if active { ON_ACCENT } else { TEXT };
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_owned(), strong(14.0), color);
    let size = vec2(galley.size().x + 32.0, 38.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let response = response.on_hover_cursor(CursorIcon::PointingHand);
    let painter = ui.painter();
    painter.rect_filled(
        rect,
        12,
        if active {
            ACCENT
        } else if response.hovered() {
            HOVER
        } else {
            CARD
        },
    );
    painter.galley(rect.center() - galley.size() / 2.0, galley, color);
    response.clicked() && !active
}

/// The app's calendar card: a small poster, the title and "S1 E3 • 7:30 PM".
fn entry_card(ui: &mut Ui, art: &mut Artwork, network: &Network, entry: &Entry) -> bool {
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(vec2(width, 78.0), Sense::click());
    let response = response.on_hover_cursor(CursorIcon::PointingHand);
    if !ui.is_rect_visible(rect) {
        return response.clicked();
    }
    let painter = ui.painter();
    painter.rect_filled(rect, 16, if response.hovered() { HOVER } else { CARD });
    let poster = Rect::from_min_size(rect.min + vec2(10.0, 10.0), vec2(38.0, 57.0));
    painter.rect_filled(poster, 8, PANEL);
    if let Some(image) = art.get(network, true, entry.poster.clone()) {
        cover(painter, poster, image, 8);
    }
    let left = poster.right() + 14.0;
    let line = match (entry.season, entry.episode) {
        (Some(season), Some(episode)) => Some(format!("S{season} E{episode}")),
        (None, Some(episode)) => Some(format!("Episode {episode}")),
        _ => None,
    };
    let line = match (line, &entry.time) {
        (Some(line), Some(time)) => format!("{line}  •  {time}"),
        (Some(line), None) => line,
        (None, Some(time)) => time.clone(),
        (None, None) => String::new(),
    };
    let title = fitted_text(
        ui,
        &entry.title,
        strong(16.0),
        TEXT,
        rect.right() - left - 16.0,
        1,
    );
    let title_height = title.size().y;
    let block = title_height + if line.is_empty() { 0.0 } else { 22.0 };
    let top = rect.center().y - block / 2.0;
    ui.painter().galley(pos2(left, top), title, TEXT);
    if !line.is_empty() {
        ui.painter().text(
            pos2(left, top + title_height + 4.0),
            Align2::LEFT_TOP,
            line,
            FontId::proportional(14.0),
            SOFT_TEXT,
        );
    }
    response.clicked()
}

/// A round 40 px icon button.
fn round_icon(ui: &mut Ui, hint: &str, icon: impl FnOnce(&Painter, Pos2)) -> bool {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(40.0), Sense::click());
    let response = response
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(hint);
    ui.painter()
        .rect_filled(rect, 12, if response.hovered() { HOVER } else { PANEL });
    icon(ui.painter(), rect.center());
    response.clicked()
}

/// Material's Refresh: an open circle with an arrow head.
fn refresh_icon(painter: &Painter, center: Pos2, color: Color32) {
    let radius = 7.0;
    let points: Vec<Pos2> = (0..=20)
        .map(|step| {
            let angle = 0.35 + 5.4 * step as f32 / 20.0;
            center + vec2(angle.cos(), angle.sin()) * radius
        })
        .collect();
    let tip = *points.last().expect("points");
    painter.add(Shape::line(points, Stroke::new(1.8_f32, color)));
    painter.add(Shape::convex_polygon(
        vec![
            tip + vec2(-1.0, -4.5),
            tip + vec2(4.5, 1.0),
            tip + vec2(-2.5, 2.5),
        ],
        color,
        Stroke::NONE,
    ));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges_start_on_monday() {
        // Tuesday 8 December 2026.
        let day = Date::from_calendar_date(2026, time::Month::December, 8).unwrap();
        let (start, end) = range(day, false);
        assert_eq!(start.to_string(), "2026-12-07");
        assert_eq!(end.to_string(), "2026-12-13");
        let (start, end) = range(day, true);
        assert_eq!(start.to_string(), "2026-11-30");
        assert_eq!(end.to_string(), "2027-01-03");
    }

    #[test]
    fn formats_times_and_dates() {
        assert_eq!(clock(0), "12:00 AM");
        assert_eq!(clock(19 * 60 + 30), "7:30 PM");
        assert_eq!(clock(12 * 60 + 5), "12:05 PM");
        assert_eq!(
            parse_date("2026-12-08").map(|date| date.to_string()),
            Some("2026-12-08".to_owned())
        );
        assert_eq!(parse_date(""), None);
    }
}
