//! Local profiles, as in the Vortex app's no-account mode: there is no login, and
//! every profile, with its library, watch history and recent searches, stays on
//! this device. A profile can be locked with a 4-digit PIN, which is stored only
//! as a salted SHA-256 hash.

use super::*;
use sha2::{Digest, Sha256};
use std::hash::{BuildHasher, RandomState};

pub const MAX_PROFILES: usize = 6;
pub const PROFILES: &str = "profiles";
const PIN_LENGTH: usize = 4;
const MAX_ATTEMPTS: u32 = 5;
const LOCKOUT: Duration = Duration::from_secs(30);

/// Avatar colours, from the app's profile palette.
pub const COLORS: [Color32; 12] = [
    Color32::from_rgb(0x1E, 0x88, 0xE5),
    Color32::from_rgb(0xE5, 0x39, 0x35),
    Color32::from_rgb(0x43, 0xA0, 0x47),
    Color32::from_rgb(0xFB, 0x8C, 0x00),
    Color32::from_rgb(0x8E, 0x24, 0xAA),
    Color32::from_rgb(0x00, 0xAC, 0xC1),
    Color32::from_rgb(0xF4, 0x51, 0x1E),
    Color32::from_rgb(0x39, 0x49, 0xAB),
    Color32::from_rgb(0xD8, 0x1B, 0x60),
    Color32::from_rgb(0x00, 0x89, 0x7B),
    Color32::from_rgb(0x5E, 0x35, 0xB1),
    Color32::from_rgb(0x6D, 0x4C, 0x41),
];

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Profile {
    pub id: u32,
    pub name: String,
    #[serde(default)]
    pub color: usize,
    #[serde(default)]
    pub pin: Option<Pin>,
}

impl Profile {
    pub fn color(&self) -> Color32 {
        COLORS[self.color % COLORS.len()]
    }

    pub fn initial(&self) -> String {
        self.name
            .trim()
            .chars()
            .next()
            .map(|letter| letter.to_uppercase().collect())
            .unwrap_or_else(|| "?".to_owned())
    }

    pub fn locked(&self) -> bool {
        self.pin.is_some()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Pin {
    salt: String,
    hash: String,
}

impl Pin {
    pub fn new(profile: u32, pin: &str) -> Self {
        let salt = new_salt();
        let hash = pin_digest(&salt, profile, pin);
        Self { salt, hash }
    }

    pub fn matches(&self, profile: u32, pin: &str) -> bool {
        pin_digest(&self.salt, profile, pin) == self.hash
    }
}

fn pin_digest(salt: &str, profile: u32, pin: &str) -> String {
    Sha256::digest(format!("{salt}:{profile}:{pin}"))
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn new_salt() -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let first = RandomState::new().hash_one((now, std::process::id()));
    let second = RandomState::new().hash_one((first, now));
    format!("{first:016x}{second:016x}")
}

pub fn valid_pin(pin: &str) -> bool {
    pin.len() == PIN_LENGTH && pin.chars().all(|digit| digit.is_ascii_digit())
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ProfileStore {
    pub profiles: Vec<Profile>,
    /// The profile used last.
    pub last: Option<u32>,
    /// Open the last profile at launch instead of asking who's watching.
    pub remember_last: bool,
    next_id: u32,
}

impl ProfileStore {
    pub fn get(&self, id: u32) -> Option<&Profile> {
        self.profiles.iter().find(|profile| profile.id == id)
    }

    fn get_mut(&mut self, id: u32) -> Option<&mut Profile> {
        self.profiles.iter_mut().find(|profile| profile.id == id)
    }

    pub fn is_full(&self) -> bool {
        self.profiles.len() >= MAX_PROFILES
    }

    pub fn add(&mut self, name: &str, color: usize, pin: Option<&str>) -> u32 {
        self.next_id = self.next_id.max(
            self.profiles
                .iter()
                .map(|profile| profile.id)
                .max()
                .unwrap_or(0),
        ) + 1;
        let id = self.next_id;
        self.profiles.push(Profile {
            id,
            name: name.trim().to_owned(),
            color: color % COLORS.len(),
            pin: pin.map(|pin| Pin::new(id, pin)),
        });
        id
    }

    pub fn remove(&mut self, id: u32) {
        self.profiles.retain(|profile| profile.id != id);
        if self.last == Some(id) {
            self.last = None;
        }
    }

    /// The profile to open without asking: the last one, when remembered and not locked.
    pub fn startup_profile(&self) -> Option<u32> {
        let last = self.get(self.last?)?;
        (self.remember_last && !last.locked()).then_some(last.id)
    }

    /// The next colour not yet taken, for a new profile.
    pub fn free_color(&self) -> usize {
        (0..COLORS.len())
            .find(|color| !self.profiles.iter().any(|profile| profile.color == *color))
            .unwrap_or(self.profiles.len() % COLORS.len())
    }
}

/// What each profile keeps to itself.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ProfileData {
    pub library: Vec<Title>,
    pub history: Vec<HistoryEntry>,
    pub search_history: Vec<String>,
}

pub fn data_key(id: u32) -> String {
    format!("profile-{id}")
}

pub enum ProfileScreen {
    Choose { managing: bool },
    Edit(Draft),
    Unlock(Unlock),
}

pub struct Draft {
    /// `None` while adding a profile.
    id: Option<u32>,
    name: String,
    color: usize,
    lock: bool,
    had_pin: bool,
    pin: String,
    error: Option<String>,
    confirm_delete: bool,
    focus: bool,
}

pub struct Unlock {
    id: u32,
    /// Open the profile's editor instead of the profile itself.
    then_edit: bool,
    pin: String,
    error: Option<String>,
    failures: u32,
    locked_until: Option<Instant>,
    forgot: bool,
    focus: bool,
}

impl Unlock {
    fn new(id: u32, then_edit: bool) -> Self {
        Self {
            id,
            then_edit,
            pin: String::new(),
            error: None,
            failures: 0,
            locked_until: None,
            forgot: false,
            focus: true,
        }
    }
}

enum Action {
    Open(u32),
    Edit(u32),
    Add,
    Manage(bool),
    Unlock(u32, bool),
    Save,
    Delete(u32),
    Back,
}

impl Vortex {
    /// Reads the profiles and every profile's data, and picks the profile to start with.
    pub fn load_profiles(&mut self, storage: Option<&dyn eframe::Storage>) {
        let Some(storage) = storage else {
            self.profile_screen = Some(ProfileScreen::Edit(self.new_draft()));
            return;
        };
        self.profiles = eframe::get_value(storage, PROFILES).unwrap_or_default();
        for profile in &self.profiles.profiles {
            let data = eframe::get_value(storage, &data_key(profile.id)).unwrap_or_default();
            self.profile_data.insert(profile.id, data);
        }
        if self.profiles.profiles.is_empty() {
            // The first profile takes over what was saved before profiles existed.
            self.profile_screen = Some(ProfileScreen::Edit(self.new_draft()));
        } else {
            self.library.clear();
            self.history.clear();
            self.search_history.clear();
            match self.profiles.startup_profile() {
                Some(id) => self.activate_profile(id),
                None => self.profile_screen = Some(ProfileScreen::Choose { managing: false }),
            }
        }
    }

    pub fn save_profiles(&self, storage: &mut dyn eframe::Storage) {
        if self.profiles.profiles.is_empty() {
            eframe::set_value(storage, LIBRARY, &self.library);
            eframe::set_value(storage, HISTORY, &self.history);
            eframe::set_value(storage, SEARCH_HISTORY, &self.search_history);
            return;
        }
        eframe::set_value(storage, PROFILES, &self.profiles);
        for (id, data) in &self.profile_data {
            eframe::set_value(storage, &data_key(*id), data);
        }
        if let Some(id) = self.profile {
            eframe::set_value(
                storage,
                &data_key(id),
                &ProfileData {
                    library: self.library.clone(),
                    history: self.history.clone(),
                    search_history: self.search_history.clone(),
                },
            );
        }
        for id in &self.removed_profiles {
            eframe::set_value(storage, &data_key(*id), &ProfileData::default());
        }
        // Data from before profiles now lives in the first profile.
        eframe::set_value(storage, LIBRARY, &Vec::<Title>::new());
        eframe::set_value(storage, HISTORY, &Vec::<HistoryEntry>::new());
        eframe::set_value(storage, SEARCH_HISTORY, &Vec::<String>::new());
    }

    pub fn active_profile(&self) -> Option<&Profile> {
        self.profiles.get(self.profile?)
    }

    /// Puts the current profile's data aside, so another profile can be opened.
    fn stash_profile(&mut self) {
        if let Some(id) = self.profile.take() {
            self.profile_data.insert(
                id,
                ProfileData {
                    library: std::mem::take(&mut self.library),
                    history: std::mem::take(&mut self.history),
                    search_history: std::mem::take(&mut self.search_history),
                },
            );
        }
    }

    fn activate_profile(&mut self, id: u32) {
        self.stash_profile();
        let data = self.profile_data.remove(&id).unwrap_or_default();
        self.library = data.library;
        self.history = data.history;
        self.search_history = data.search_history;
        self.profile = Some(id);
        self.profiles.last = Some(id);
        self.profile_screen = None;
        self.reset_view();
    }

    /// Debug builds: skip the profile screens for scripted player checks.
    #[cfg(debug_assertions)]
    pub fn debug_profile(&mut self) {
        if self.profile.is_none() {
            let id = self.profiles.add("Tester", 0, None);
            self.activate_profile(id);
        }
    }

    fn reset_view(&mut self) {
        self.stop_playback();
        self.coming_soon = None;
        self.detail = None;
        self.related_backstack.clear();
        self.page_history.clear();
        self.history_offset = 0.0;
        self.library_history = false;
        self.open_page(Page::Home);
    }

    /// Shows "Who's watching?", or the profile manager.
    pub fn show_profiles(&mut self, managing: bool) {
        self.stop_playback();
        self.coming_soon = None;
        self.profile_screen = Some(ProfileScreen::Choose { managing });
    }

    fn new_draft(&self) -> Draft {
        Draft {
            id: None,
            name: if self.profiles.profiles.is_empty() {
                String::new()
            } else {
                format!("Profile {}", self.profiles.profiles.len() + 1)
            },
            color: self.profiles.free_color(),
            lock: false,
            had_pin: false,
            pin: String::new(),
            error: None,
            confirm_delete: false,
            focus: true,
        }
    }

    fn edit_draft(&self, id: u32) -> Option<Draft> {
        let profile = self.profiles.get(id)?;
        Some(Draft {
            id: Some(id),
            name: profile.name.clone(),
            color: profile.color,
            lock: profile.locked(),
            had_pin: profile.locked(),
            pin: String::new(),
            error: None,
            confirm_delete: false,
            focus: false,
        })
    }

    fn delete_profile(&mut self, id: u32) {
        if self.profile == Some(id) {
            self.profile = None;
            self.library.clear();
            self.history.clear();
            self.search_history.clear();
        }
        self.profile_data.remove(&id);
        self.removed_profiles.push(id);
        self.profiles.remove(id);
        self.profile_screen = Some(if self.profiles.profiles.is_empty() {
            ProfileScreen::Edit(self.new_draft())
        } else {
            ProfileScreen::Choose { managing: false }
        });
    }

    /// Checks and stores the draft, or shows why it can't be saved.
    fn save_draft(&mut self) {
        let Some(ProfileScreen::Edit(draft)) = &mut self.profile_screen else {
            return;
        };
        let name = draft.name.trim().to_owned();
        let pin = draft.pin.trim().to_owned();
        let error = if name.is_empty() {
            Some("Give this profile a name.")
        } else if draft.lock && !pin.is_empty() && !valid_pin(&pin) {
            Some("The PIN must be 4 digits.")
        } else if draft.lock && !draft.had_pin && pin.is_empty() {
            Some("Choose a 4-digit PIN to lock this profile.")
        } else {
            None
        };
        if let Some(error) = error {
            draft.error = Some(error.to_owned());
            return;
        }
        let (id, color, lock) = (draft.id, draft.color, draft.lock);
        match id {
            Some(id) => {
                if let Some(profile) = self.profiles.get_mut(id) {
                    profile.name = name;
                    profile.color = color;
                    if !lock {
                        profile.pin = None;
                    } else if !pin.is_empty() {
                        profile.pin = Some(Pin::new(id, &pin));
                    }
                }
                self.profile_screen = Some(ProfileScreen::Choose { managing: true });
            }
            None => {
                let first = self.profiles.profiles.is_empty();
                let id = self
                    .profiles
                    .add(&name, color, lock.then_some(pin.as_str()));
                if first {
                    // Keep what was watched before profiles existed.
                    self.profile_data.insert(
                        id,
                        ProfileData {
                            library: std::mem::take(&mut self.library),
                            history: std::mem::take(&mut self.history),
                            search_history: std::mem::take(&mut self.search_history),
                        },
                    );
                    self.activate_profile(id);
                } else {
                    self.profile_screen = Some(ProfileScreen::Choose { managing: false });
                }
            }
        }
    }

    /// Draws the profile screens over the whole window. Returns false when none is open.
    pub fn profile_gate(&mut self, ctx: &Context) -> bool {
        if self.profile_screen.is_none() {
            return false;
        }
        self.stop_playback();
        self.nav_rect = None;
        let mut action = None;
        CentralPanel::default()
            .frame(Frame::NONE.fill(BACKGROUND))
            .show(ctx, |ui| {
                ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let height = ui.available_height();
                        ui.vertical_centered(|ui| {
                            ui.add_space(28.0);
                            wordmark(ui, &self.logo, 26.0);
                            let top = ui.cursor().top();
                            let mut content = |ui: &mut Ui| match self.profile_screen.as_mut() {
                                Some(ProfileScreen::Choose { managing }) => {
                                    choose_screen(ui, &self.profiles, self.profile, *managing)
                                }
                                Some(ProfileScreen::Edit(draft)) => {
                                    edit_screen(ui, draft, &self.profiles)
                                }
                                Some(ProfileScreen::Unlock(unlock)) => {
                                    unlock_screen(ui, unlock, &self.profiles)
                                }
                                None => None,
                            };
                            // Near the middle of the window, without moving as the form grows.
                            ui.add_space(((height - top - 640.0) / 2.0).max(36.0));
                            action = content(ui);
                            ui.add_space(40.0);
                        });
                    });
            });
        if let Some(action) = action {
            self.profile_action(action);
        }
        if matches!(
            self.profile_screen,
            Some(ProfileScreen::Unlock(Unlock {
                locked_until: Some(_),
                ..
            }))
        ) {
            ctx.request_repaint_after(Duration::from_millis(500));
        }
        true
    }

    fn profile_action(&mut self, action: Action) {
        match action {
            Action::Open(id) => match self.profiles.get(id) {
                Some(profile) if profile.locked() => {
                    self.profile_screen = Some(ProfileScreen::Unlock(Unlock::new(id, false)));
                }
                Some(_) => self.activate_profile(id),
                None => {}
            },
            Action::Edit(id) => match self.profiles.get(id) {
                Some(profile) if profile.locked() => {
                    self.profile_screen = Some(ProfileScreen::Unlock(Unlock::new(id, true)));
                }
                Some(_) => self.profile_screen = self.edit_draft(id).map(ProfileScreen::Edit),
                None => {}
            },
            Action::Unlock(id, then_edit) => {
                if then_edit {
                    self.profile_screen = self.edit_draft(id).map(ProfileScreen::Edit);
                } else {
                    self.activate_profile(id);
                }
            }
            Action::Add => {
                if !self.profiles.is_full() {
                    self.profile_screen = Some(ProfileScreen::Edit(self.new_draft()));
                }
            }
            Action::Manage(managing) => {
                self.profile_screen = Some(ProfileScreen::Choose { managing });
            }
            Action::Save => self.save_draft(),
            Action::Delete(id) => self.delete_profile(id),
            Action::Back => {
                let managing = matches!(
                    &self.profile_screen,
                    Some(ProfileScreen::Edit(Draft { id: Some(_), .. }))
                        | Some(ProfileScreen::Unlock(Unlock {
                            then_edit: true,
                            ..
                        }))
                );
                self.profile_screen = Some(ProfileScreen::Choose { managing });
            }
        }
    }

    /// The avatar at the end of the navigation bar, with the profile menu.
    pub fn profile_menu(&self, ui: &mut Ui) -> Option<MenuChoice> {
        let profile = self.active_profile()?.clone();
        let response = avatar(ui, &profile, 34.0, 10)
            .on_hover_text(format!("{} · switch profile", profile.name));
        let mut chosen = None;
        Popup::menu(&response)
            .gap(14.0)
            .align(RectAlign::BOTTOM_END)
            .show(|ui| {
                ui.set_min_width(220.0);
                ui.spacing_mut().item_spacing.y = 4.0;
                for other in &self.profiles.profiles {
                    let current = other.id == profile.id;
                    let row = ui.horizontal(|ui| {
                        avatar(ui, other, 28.0, 8);
                        ui.label(
                            RichText::new(&other.name)
                                .font(if current {
                                    semibold(14.5)
                                } else {
                                    medium(14.5)
                                })
                                .color(if current { TEXT } else { SOFT_TEXT }),
                        );
                        if other.locked() {
                            let (rect, _) =
                                ui.allocate_exact_size(vec2(14.0, 16.0), Sense::hover());
                            lock_icon(ui.painter(), rect.center(), 6.0, MUTED);
                        }
                    });
                    let row = ui
                        .interact(
                            row.response.rect,
                            Id::new(("profile row", other.id)),
                            Sense::click(),
                        )
                        .on_hover_cursor(CursorIcon::PointingHand);
                    if row.hovered() {
                        ui.painter().rect_filled(
                            row.rect.expand(3.0),
                            8,
                            Color32::from_white_alpha(10),
                        );
                    }
                    if row.clicked() {
                        chosen = Some(if current {
                            MenuChoice::Stay
                        } else {
                            MenuChoice::Open(other.id)
                        });
                        ui.close();
                    }
                }
                ui.separator();
                if ui
                    .add(
                        Button::new(RichText::new("Switch profile").font(medium(14.0)))
                            .frame(false),
                    )
                    .clicked()
                {
                    chosen = Some(MenuChoice::Choose);
                    ui.close();
                }
                if ui
                    .add(
                        Button::new(RichText::new("Manage profiles").font(medium(14.0)))
                            .frame(false),
                    )
                    .clicked()
                {
                    chosen = Some(MenuChoice::Manage);
                    ui.close();
                }
            });
        chosen
    }

    pub fn profile_menu_action(&mut self, action: MenuChoice) {
        match action {
            MenuChoice::Stay => {}
            MenuChoice::Open(id) => {
                self.show_profiles(false);
                self.profile_action(Action::Open(id));
            }
            MenuChoice::Choose => self.show_profiles(false),
            MenuChoice::Manage => self.show_profiles(true),
        }
    }

    /// The Profiles card on the Settings page.
    pub fn profile_settings(&mut self, ui: &mut Ui) {
        surface(16, 22).show(ui, |ui| {
            ui.set_width(ui.available_width().min(640.0));
            ui.label(label("Profiles", 19.0));
            ui.add_space(8.0);
            if let Some(profile) = self.active_profile().cloned() {
                ui.horizontal(|ui| {
                    avatar(ui, &profile, 36.0, 10);
                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new(&profile.name)
                                .font(semibold(15.0))
                                .color(TEXT),
                        );
                        ui.label(
                            RichText::new(if profile.locked() {
                                "Watching now · locked with a PIN"
                            } else {
                                "Watching now"
                            })
                            .size(12.5)
                            .color(MUTED),
                        );
                    });
                });
                ui.add_space(6.0);
            }
            ui.checkbox(
                &mut self.profiles.remember_last,
                "Open the last profile when Vortex starts",
            )
            .on_hover_text("Locked profiles always ask for their PIN.");
            ui.label(
                RichText::new(
                    "Profiles stay on this device. Each one has its own library, watch \
                     history and recent searches. There is no account or sign-in.",
                )
                .size(12.5)
                .color(MUTED),
            );
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if pill(ui, "Switch profile", false, 32.0, 13.0).clicked() {
                    self.show_profiles(false);
                }
                if pill(ui, "Manage profiles", false, 32.0, 13.0).clicked() {
                    self.show_profiles(true);
                }
            });
        });
        ui.add_space(16.0);
    }
}

/// What the navigation bar's profile menu asks for.
pub enum MenuChoice {
    Stay,
    Open(u32),
    Choose,
    Manage,
}

fn heading(ui: &mut Ui, title: &str, subtitle: &str) {
    ui.label(
        RichText::new(title)
            .font(strong(38.0))
            .color(TEXT)
            .extra_letter_spacing(-0.8),
    );
    if !subtitle.is_empty() {
        ui.add_space(6.0);
        ui.label(RichText::new(subtitle).size(15.0).color(MUTED));
    }
}

fn choose_screen(
    ui: &mut Ui,
    store: &ProfileStore,
    current: Option<u32>,
    managing: bool,
) -> Option<Action> {
    let mut action = None;
    heading(
        ui,
        if managing {
            "Manage profiles"
        } else {
            "Who's watching?"
        },
        if managing {
            "Choose a profile to rename, recolour, lock or delete."
        } else {
            ""
        },
    );
    ui.add_space(36.0);
    let available = ui.available_width() - 32.0;
    let tile = if available < 560.0 { 104.0 } else { 136.0 };
    let gap = if available < 560.0 { 18.0 } else { 28.0 };
    let tiles = store.profiles.len() + usize::from(!managing && !store.is_full());
    let per_row = (((available + gap) / (tile + gap)).floor() as usize).clamp(1, 6);
    let mut index = 0;
    while index < tiles {
        let count = per_row.min(tiles - index);
        let width = count as f32 * tile + (count - 1) as f32 * gap;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            ui.add_space(((ui.available_width() - width) / 2.0).max(0.0) - gap.min(0.0));
            for slot in index..index + count {
                match store.profiles.get(slot) {
                    Some(profile) => {
                        let response = profile_tile(
                            ui,
                            Some(profile),
                            tile,
                            managing,
                            current == Some(profile.id),
                        );
                        if response.clicked() {
                            action = Some(if managing {
                                Action::Edit(profile.id)
                            } else {
                                Action::Open(profile.id)
                            });
                        }
                    }
                    None => {
                        if profile_tile(ui, None, tile, false, false).clicked() {
                            action = Some(Action::Add);
                        }
                    }
                }
            }
        });
        ui.add_space(18.0);
        index += count;
    }
    ui.add_space(22.0);
    let label = if managing { "Done" } else { "Manage profiles" };
    if sized_button(ui, label, managing, vec2(180.0, 44.0), 15.0).clicked() {
        action = Some(Action::Manage(!managing));
    }
    if managing && !store.is_full() {
        ui.add_space(10.0);
        if sized_button(ui, "Add profile", false, vec2(180.0, 44.0), 15.0).clicked() {
            action = Some(Action::Add);
        }
    }
    ui.add_space(18.0);
    ui.label(
        RichText::new("Profiles stay on this device. There is no account or sign-in.")
            .size(12.5)
            .color(MUTED),
    );
    action
}

fn profile_tile(
    ui: &mut Ui,
    profile: Option<&Profile>,
    size: f32,
    managing: bool,
    current: bool,
) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(size, size + 44.0), Sense::click());
    let response = response.on_hover_cursor(CursorIcon::PointingHand);
    let hovered = response.hovered();
    let square = Rect::from_min_size(rect.min, Vec2::splat(size));
    let painter = ui.painter();
    let radius = (size * 0.16) as u8;
    match profile {
        Some(profile) => {
            painter.rect_filled(square, radius, profile.color());
            fade(
                painter,
                square,
                [
                    Color32::TRANSPARENT,
                    Color32::TRANSPARENT,
                    Color32::from_black_alpha(60),
                    Color32::from_black_alpha(60),
                ],
            );
            if managing {
                painter.rect_filled(square, radius, Color32::from_black_alpha(110));
                pencil_icon(
                    painter,
                    square.center() - vec2(0.0, size * 0.08),
                    size * 0.15,
                    Color32::WHITE,
                );
                painter.text(
                    square.center() + vec2(0.0, size * 0.2),
                    Align2::CENTER_CENTER,
                    "Edit",
                    semibold(size * 0.11),
                    Color32::WHITE,
                );
            } else {
                painter.text(
                    square.center(),
                    Align2::CENTER_CENTER,
                    profile.initial(),
                    strong(size * 0.42),
                    Color32::WHITE,
                );
            }
            if hovered || current && !managing {
                painter.rect_stroke(
                    square.expand(4.0),
                    radius + 4,
                    Stroke::new(
                        if hovered { 3.0_f32 } else { 2.0 },
                        if hovered {
                            TEXT
                        } else {
                            Color32::from_white_alpha(70)
                        },
                    ),
                    StrokeKind::Inside,
                );
            }
            let name_color = if hovered { TEXT } else { SOFT_TEXT };
            let galley =
                painter.layout(profile.name.clone(), medium(15.0), name_color, size + 10.0);
            let mut name_width = galley.size().x;
            if profile.locked() {
                name_width += 18.0;
            }
            let left = square.center().x - name_width / 2.0;
            let top = square.bottom() + 14.0;
            if profile.locked() {
                lock_icon(painter, pos2(left + 6.0, top + 9.0), 5.5, MUTED);
                painter.galley(pos2(left + 18.0, top), galley, name_color);
            } else {
                painter.galley(pos2(left, top), galley, name_color);
            }
        }
        None => {
            painter.rect_filled(square, radius, if hovered { HOVER } else { PANEL });
            painter.rect_stroke(
                square,
                radius,
                Stroke::new(1.5_f32, if hovered { TEXT } else { BORDER }),
                StrokeKind::Inside,
            );
            let center = square.center();
            let arm = size * 0.14;
            let stroke = Stroke::new(3.0_f32, if hovered { TEXT } else { MUTED });
            painter.line_segment([center - vec2(arm, 0.0), center + vec2(arm, 0.0)], stroke);
            painter.line_segment([center - vec2(0.0, arm), center + vec2(0.0, arm)], stroke);
            painter.text(
                pos2(square.center().x, square.bottom() + 14.0),
                Align2::CENTER_TOP,
                "Add profile",
                medium(15.0),
                if hovered { TEXT } else { MUTED },
            );
        }
    }
    response
}

/// A profile's square avatar with its initial.
pub fn avatar(ui: &mut Ui, profile: &Profile, size: f32, radius: u8) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    let painter = ui.painter();
    painter.rect_filled(rect, radius, profile.color());
    painter.text(
        rect.center(),
        Align2::CENTER_CENTER,
        profile.initial(),
        strong(size * 0.45),
        Color32::WHITE,
    );
    if response.hovered() {
        painter.rect_stroke(
            rect.expand(2.0),
            radius + 2,
            Stroke::new(2.0_f32, TEXT),
            StrokeKind::Inside,
        );
    }
    response.on_hover_cursor(CursorIcon::PointingHand)
}

fn lock_icon(painter: &Painter, center: Pos2, size: f32, color: Color32) {
    let body = Rect::from_center_size(
        center + vec2(0.0, size * 0.35),
        vec2(size * 1.6, size * 1.2),
    );
    painter.rect_filled(body, 2, color);
    let shackle = Stroke::new(size * 0.28, color);
    let radius = size * 0.5;
    let top = body.top() - radius * 0.2;
    let points: Vec<Pos2> = (0..=12)
        .map(|step| {
            let angle = std::f32::consts::PI * step as f32 / 12.0;
            pos2(center.x - radius * angle.cos(), top - radius * angle.sin())
        })
        .collect();
    painter.add(egui::Shape::line(points, shackle));
}

fn pencil_icon(painter: &Painter, center: Pos2, size: f32, color: Color32) {
    let along = vec2(1.0, -1.0).normalized() * size;
    let across = vec2(1.0, 1.0).normalized() * size * 0.28;
    let tip = center - along;
    let end = center + along;
    painter.add(egui::Shape::convex_polygon(
        vec![
            tip,
            tip + along * 0.35 + across,
            end + across,
            end - across,
            tip + along * 0.35 - across,
        ],
        color,
        Stroke::NONE,
    ));
}

fn edit_screen(ui: &mut Ui, draft: &mut Draft, store: &ProfileStore) -> Option<Action> {
    let mut action = None;
    let onboarding = store.profiles.is_empty();
    heading(
        ui,
        match (onboarding, draft.id) {
            (true, _) => "Create your profile",
            (false, None) => "Add profile",
            (false, Some(_)) => "Edit profile",
        },
        if onboarding {
            "Set up a profile on this device to get started. No account needed."
        } else {
            ""
        },
    );
    ui.add_space(28.0);
    let width = ui.available_width().min(520.0);
    surface(20, 26).show(ui, |ui| {
        ui.set_width(width - 52.0);
        ui.with_layout(Layout::top_down(Align::Min), |ui| {
            ui.vertical_centered(|ui| {
                let preview = Profile {
                    id: 0,
                    name: draft.name.clone(),
                    color: draft.color,
                    pin: None,
                };
                let (rect, _) = ui.allocate_exact_size(Vec2::splat(96.0), Sense::hover());
                ui.painter().rect_filled(rect, 16, preview.color());
                ui.painter().text(
                    rect.center(),
                    Align2::CENTER_CENTER,
                    preview.initial(),
                    strong(44.0),
                    Color32::WHITE,
                );
            });
            ui.add_space(20.0);
            ui.label(RichText::new("Name").font(semibold(14.0)).color(SOFT_TEXT));
            ui.add_space(4.0);
            let name = ui.add(
                TextEdit::singleline(&mut draft.name)
                    .hint_text("Who's watching?")
                    .char_limit(20)
                    .font(medium(16.0))
                    .margin(Margin::symmetric(12, 10))
                    .desired_width(f32::INFINITY),
            );
            if std::mem::take(&mut draft.focus) {
                name.request_focus();
            }
            if name.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter)) {
                action = Some(Action::Save);
            }
            ui.add_space(16.0);
            ui.label(
                RichText::new("Colour")
                    .font(semibold(14.0))
                    .color(SOFT_TEXT),
            );
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(7.0, 8.0);
                for (index, color) in COLORS.iter().enumerate() {
                    let (rect, response) =
                        ui.allocate_exact_size(Vec2::splat(31.0), Sense::click());
                    let response = response.on_hover_cursor(CursorIcon::PointingHand);
                    ui.painter().circle_filled(rect.center(), 13.0, *color);
                    if draft.color == index {
                        ui.painter()
                            .circle_stroke(rect.center(), 15.5, Stroke::new(2.5_f32, TEXT));
                    } else if response.hovered() {
                        ui.painter().circle_stroke(
                            rect.center(),
                            15.5,
                            Stroke::new(1.5_f32, Color32::from_white_alpha(90)),
                        );
                    }
                    if response.clicked() {
                        draft.color = index;
                    }
                }
            });
            ui.add_space(18.0);
            let toggled = ui
                .checkbox(&mut draft.lock, "Lock this profile with a 4-digit PIN")
                .changed();
            if draft.lock {
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    let field = ui.add(
                        TextEdit::singleline(&mut draft.pin)
                            .hint_text(if draft.had_pin { "New PIN" } else { "PIN" })
                            .password(true)
                            .char_limit(PIN_LENGTH)
                            .font(medium(16.0))
                            .margin(Margin::symmetric(12, 10))
                            .desired_width(120.0),
                    );
                    if toggled {
                        field.request_focus();
                    }
                    if field.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter)) {
                        action = Some(Action::Save);
                    }
                    draft.pin.retain(|digit| digit.is_ascii_digit());
                    if draft.had_pin {
                        ui.label(
                            RichText::new("Leave empty to keep the current PIN.")
                                .size(12.5)
                                .color(MUTED),
                        );
                    }
                });
            }
            if let Some(error) = &draft.error {
                ui.add_space(10.0);
                ui.label(
                    RichText::new(error)
                        .size(13.5)
                        .color(Color32::from_rgb(248, 113, 113)),
                );
            }
            ui.add_space(22.0);
            if draft.confirm_delete {
                ui.label(
                    RichText::new(format!(
                        "Delete {}? Its library, watch history and recent searches are removed \
                     from this device.",
                        draft.name.trim()
                    ))
                    .size(14.0)
                    .color(SOFT_TEXT),
                );
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if sized_button(ui, "Delete profile", true, vec2(150.0, 42.0), 14.5).clicked() {
                        action = draft.id.map(Action::Delete);
                    }
                    if sized_button(ui, "Keep it", false, vec2(110.0, 42.0), 14.5).clicked() {
                        draft.confirm_delete = false;
                    }
                });
            } else {
                ui.horizontal(|ui| {
                    if sized_button(
                        ui,
                        if draft.id.is_some() {
                            "Save"
                        } else {
                            "Create profile"
                        },
                        true,
                        vec2(if draft.id.is_some() { 110.0 } else { 150.0 }, 42.0),
                        14.5,
                    )
                    .clicked()
                    {
                        action = Some(Action::Save);
                    }
                    if !onboarding
                        && sized_button(ui, "Cancel", false, vec2(100.0, 42.0), 14.5).clicked()
                    {
                        action = Some(Action::Back);
                    }
                    if draft.id.is_some() {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui
                                .add(
                                    Button::new(
                                        RichText::new("Delete")
                                            .font(medium(14.0))
                                            .color(Color32::from_rgb(248, 113, 113)),
                                    )
                                    .frame(false),
                                )
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .clicked()
                            {
                                draft.confirm_delete = true;
                            }
                        });
                    }
                });
            }
        });
    });
    action
}

fn unlock_screen(ui: &mut Ui, unlock: &mut Unlock, store: &ProfileStore) -> Option<Action> {
    let Some(profile) = store.get(unlock.id) else {
        return Some(Action::Back);
    };
    let mut action = None;
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(104.0), Sense::hover());
    ui.painter().rect_filled(rect, 17, profile.color());
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        profile.initial(),
        strong(46.0),
        Color32::WHITE,
    );
    ui.add_space(18.0);
    heading(
        ui,
        &profile.name,
        if unlock.then_edit {
            "Enter this profile's PIN to change it."
        } else {
            "This profile is locked. Enter its PIN."
        },
    );
    ui.add_space(24.0);
    if unlock.forgot {
        ui.label(
            RichText::new(
                "Profiles stay on this device, so a forgotten PIN can't be recovered. \
                 You can delete the profile, which removes its library, watch history \
                 and recent searches.",
            )
            .size(14.0)
            .color(SOFT_TEXT),
        );
        ui.add_space(16.0);
        ui.horizontal(|ui| {
            ui.add_space((ui.available_width() - 270.0) / 2.0);
            if sized_button(ui, "Delete profile", true, vec2(150.0, 42.0), 14.5).clicked() {
                action = Some(Action::Delete(unlock.id));
            }
            if sized_button(ui, "Cancel", false, vec2(110.0, 42.0), 14.5).clicked() {
                unlock.forgot = false;
                unlock.focus = true;
            }
        });
        return action;
    }
    let waiting = unlock
        .locked_until
        .map(|until| until.saturating_duration_since(Instant::now()))
        .filter(|left| !left.is_zero());
    if waiting.is_none() && unlock.locked_until.take().is_some() {
        unlock.failures = 0;
        unlock.error = None;
        unlock.focus = true;
    }
    let field = ui.add_enabled(
        waiting.is_none(),
        TextEdit::singleline(&mut unlock.pin)
            .password(true)
            .char_limit(PIN_LENGTH)
            .hint_text("PIN")
            .font(strong(28.0))
            .horizontal_align(Align::Center)
            .margin(Margin::symmetric(12, 10))
            .desired_width(180.0),
    );
    if std::mem::take(&mut unlock.focus) {
        field.request_focus();
    }
    unlock.pin.retain(|digit| digit.is_ascii_digit());
    if unlock.pin.len() == PIN_LENGTH {
        let pin = std::mem::take(&mut unlock.pin);
        if profile
            .pin
            .as_ref()
            .is_none_or(|stored| stored.matches(profile.id, &pin))
        {
            return Some(Action::Unlock(unlock.id, unlock.then_edit));
        }
        unlock.failures += 1;
        unlock.focus = true;
        if unlock.failures >= MAX_ATTEMPTS {
            unlock.locked_until = Some(Instant::now() + LOCKOUT);
        } else {
            unlock.error = Some("Incorrect PIN. Try again.".to_owned());
        }
    }
    ui.add_space(12.0);
    if let Some(left) = waiting {
        ui.label(
            RichText::new(format!(
                "Too many attempts. Try again in {}s.",
                left.as_secs() + 1
            ))
            .size(13.5)
            .color(Color32::from_rgb(248, 113, 113)),
        );
    } else if let Some(error) = &unlock.error {
        ui.label(
            RichText::new(error)
                .size(13.5)
                .color(Color32::from_rgb(248, 113, 113)),
        );
    }
    ui.add_space(20.0);
    ui.horizontal(|ui| {
        ui.add_space((ui.available_width() - 250.0) / 2.0);
        if sized_button(ui, "Back", false, vec2(110.0, 42.0), 14.5).clicked() {
            action = Some(Action::Back);
        }
        if sized_button(ui, "Forgot PIN?", false, vec2(130.0, 42.0), 14.5).clicked() {
            unlock.forgot = true;
        }
    });
    action
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pins_are_salted_hashes() {
        let first = Pin::new(1, "1234");
        let second = Pin::new(1, "1234");
        assert!(first.matches(1, "1234"));
        assert!(!first.matches(1, "4321"));
        assert!(!first.matches(2, "1234"), "a hash is tied to its profile");
        assert_ne!(first.hash, second.hash, "every PIN gets its own salt");
        assert!(!first.hash.contains("1234"));
    }

    #[test]
    fn pins_are_four_digits() {
        assert!(valid_pin("0042"));
        assert!(!valid_pin("042"));
        assert!(!valid_pin("12345"));
        assert!(!valid_pin("12a4"));
    }

    #[test]
    fn store_ids_colours_and_startup() {
        let mut store = ProfileStore::default();
        let first = store.add(" Rajat ", 0, None);
        let second = store.add("Kids", store.free_color(), Some("1111"));
        assert_ne!(first, second);
        assert_eq!(store.get(first).unwrap().name, "Rajat");
        assert_ne!(
            store.get(first).unwrap().color,
            store.get(second).unwrap().color
        );
        assert_eq!(store.startup_profile(), None, "not remembered yet");
        store.remember_last = true;
        store.last = Some(first);
        assert_eq!(store.startup_profile(), Some(first));
        store.last = Some(second);
        assert_eq!(
            store.startup_profile(),
            None,
            "a locked profile asks for its PIN"
        );
        store.remove(first);
        let third = store.add("New", 1, None);
        assert!(third > second, "ids are never reused");
        let json = serde_json::to_string(&store).unwrap();
        let back: ProfileStore = serde_json::from_str(&json).unwrap();
        assert!(
            back.get(second)
                .unwrap()
                .pin
                .as_ref()
                .unwrap()
                .matches(second, "1111")
        );
    }

    #[test]
    fn initials() {
        let profile = |name: &str| Profile {
            id: 1,
            name: name.to_owned(),
            color: 0,
            pin: None,
        };
        assert_eq!(profile("ravi").initial(), "R");
        assert_eq!(profile("  ").initial(), "?");
        assert_eq!(profile("éclair").initial(), "É");
    }
}
