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
    /// A picture from the avatar gallery, shown instead of the initial.
    #[serde(default)]
    pub avatar: Option<Avatar>,
}

/// A gallery avatar: its picture and who it is.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Avatar {
    pub url: String,
    pub name: String,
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
            avatar: None,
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

/// Only one screen exists at a time, so the editor's size doesn't matter.
#[allow(clippy::large_enum_variant)]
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
    avatar: Option<Avatar>,
    gallery_open: bool,
    gallery_query: String,
    /// The query the gallery shows, a moment after typing stops.
    gallery_shown: String,
    gallery_typed_at: Option<Instant>,
    gallery_category: Option<avatars::Category>,
    gallery_count: usize,
    /// The keypad dialog for choosing a PIN.
    pin_setup: Option<PinSetup>,
}

/// Choosing a PIN on the keypad: typed once, then again to confirm.
pub struct PinSetup {
    first: Option<String>,
    entry: String,
    error: Option<String>,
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
    /// Back to the app, from the selection screen opened inside it.
    Close,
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
        self.refresh_for_you();
    }

    /// Debug builds: skip the profile screens for scripted player checks.
    #[cfg(debug_assertions)]
    pub fn debug_profile(&mut self) {
        if self.profile.is_none() {
            // Reuse the test profile from an earlier run instead of adding another.
            let id = self
                .profiles
                .profiles
                .iter()
                .find(|profile| profile.name == "Tester" && !profile.locked())
                .map(|profile| profile.id)
                .unwrap_or_else(|| self.profiles.add("Tester", 0, None));
            self.activate_profile(id);
        }
    }

    /// Debug builds: `VORTEX_DEBUG_PROFILES=choose|manage|edit|gallery|pin` opens that
    /// profile screen. Use it with `VORTEX_APP_ID`, as `pin` adds a locked test profile.
    #[cfg(debug_assertions)]
    pub fn debug_profiles(&mut self) {
        let Some(view) = std::env::var("VORTEX_DEBUG_PROFILES")
            .ok()
            .filter(|view| !view.is_empty())
        else {
            return;
        };
        // SAFETY: only read on the UI thread, before anything else reads it.
        unsafe { std::env::remove_var("VORTEX_DEBUG_PROFILES") };
        self.debug_profile();
        let tester = self.profile.unwrap_or(0);
        match view.as_str() {
            "manage" => self.show_profiles(true),
            "edit" | "gallery" => {
                if let Some(mut draft) = self.edit_draft(tester) {
                    draft.gallery_open = view == "gallery";
                    self.profile_screen = Some(ProfileScreen::Edit(draft));
                }
            }
            "pin" => {
                let locked = self
                    .profiles
                    .profiles
                    .iter()
                    .find(|profile| profile.name == "Locked")
                    .map(|profile| profile.id)
                    .unwrap_or_else(|| self.profiles.add("Locked", 4, Some("1234")));
                self.profile_screen = Some(ProfileScreen::Unlock(Unlock::new(locked, false)));
            }
            _ => self.show_profiles(false),
        }
    }

    fn reset_view(&mut self) {
        self.stop_playback();
        self.coming_soon = None;
        self.detail = None;
        self.related_backstack.clear();
        self.page_history.clear();
        self.history_offset = 0.0;
        self.library_filters = crate::library::Filters::default();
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
            avatar: None,
            gallery_open: false,
            gallery_query: String::new(),
            gallery_shown: String::new(),
            gallery_typed_at: None,
            gallery_category: None,
            gallery_count: 12,
            pin_setup: None,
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
            avatar: profile.avatar.clone(),
            gallery_open: false,
            gallery_query: String::new(),
            gallery_shown: String::new(),
            gallery_typed_at: None,
            gallery_category: None,
            gallery_count: 12,
            pin_setup: None,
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
        let (id, color, lock, avatar) = (draft.id, draft.color, draft.lock, draft.avatar.clone());
        match id {
            Some(id) => {
                if let Some(profile) = self.profiles.get_mut(id) {
                    profile.name = name;
                    profile.color = color;
                    profile.avatar = avatar;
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
                if let Some(profile) = self.profiles.get_mut(id) {
                    profile.avatar = avatar;
                }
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
        let mut action = None;
        let can_go_back = self.profile.is_some();
        CentralPanel::default()
            .frame(Frame::NONE.fill(BACKGROUND))
            .show(ctx, |ui| {
                // A soft wash of the active profile's colour from the top, as the app's backdrop.
                let tint = self
                    .profile
                    .and_then(|id| self.profiles.get(id))
                    .or(self.profiles.profiles.first())
                    .map_or(ACCENT, Profile::color);
                let rect = ui.max_rect();
                fade(
                    ui.painter(),
                    Rect::from_min_size(rect.min, vec2(rect.width(), rect.height() * 0.55)),
                    [
                        tint.gamma_multiply(0.16),
                        tint.gamma_multiply(0.16),
                        Color32::TRANSPARENT,
                        Color32::TRANSPARENT,
                    ],
                );
                let choosing = matches!(
                    self.profile_screen,
                    Some(ProfileScreen::Choose { .. } | ProfileScreen::Unlock(_))
                );
                if choosing && can_go_back {
                    let back = Rect::from_min_size(rect.min + vec2(20.0, 16.0), Vec2::splat(40.0));
                    if back_button(ui, back, "Back to Vortex (Esc)") {
                        action = Some(Action::Close);
                    }
                }
                ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let height = ui.available_height();
                        ui.vertical_centered(|ui| {
                            ui.add_space(28.0);
                            let top = ui.cursor().top();
                            let (art, network, gallery) =
                                (&mut self.art, &self.network, &mut self.avatar_gallery);
                            let content = match self.profile_screen.as_mut() {
                                Some(ProfileScreen::Edit(_)) => 760.0,
                                _ => 420.0,
                            };
                            // Near the middle of the window, without moving as the form grows.
                            ui.add_space(((height - top - content) / 2.0).max(20.0));
                            let screen_action = match self.profile_screen.as_mut() {
                                Some(ProfileScreen::Choose { managing }) => {
                                    wordmark(ui, &self.logo, 34.0);
                                    ui.add_space(20.0);
                                    choose_screen(
                                        ui,
                                        &self.profiles,
                                        *managing,
                                        can_go_back,
                                        art,
                                        network,
                                    )
                                }
                                Some(ProfileScreen::Unlock(unlock)) => {
                                    wordmark(ui, &self.logo, 34.0);
                                    ui.add_space(20.0);
                                    let editing = unlock.then_edit;
                                    // The selection screen stays behind the PIN dialog.
                                    let _ = choose_screen(
                                        ui,
                                        &self.profiles,
                                        editing,
                                        false,
                                        art,
                                        network,
                                    );
                                    None
                                }
                                Some(ProfileScreen::Edit(draft)) => {
                                    edit_screen(ui, draft, &self.profiles, art, network, gallery)
                                }
                                None => None,
                            };
                            if action.is_none() {
                                action = screen_action;
                            }
                            ui.add_space(40.0);
                        });
                    });
            });
        if let Some(ProfileScreen::Unlock(unlock)) = self.profile_screen.as_mut()
            && let Some(dialog_action) = unlock_dialog(ctx, unlock, &self.profiles)
        {
            action = Some(dialog_action);
        }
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
            Action::Close => self.profile_screen = None,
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
    /// The profile switcher, above the Profile tab: it opens on a click when `on_click`,
    /// and always on a right-click.
    pub fn profile_menu(&mut self, anchor: &Response, on_click: bool) -> Option<MenuChoice> {
        let profile = self.active_profile()?.clone();
        let mut chosen = None;
        let popup = if on_click {
            Popup::menu(anchor)
        } else {
            Popup::context_menu(anchor)
        };
        popup.gap(14.0).align(RectAlign::TOP).show(|ui| {
            ui.set_min_width(220.0);
            ui.spacing_mut().item_spacing.y = 4.0;
            for other in &self.profiles.profiles {
                let current = other.id == profile.id;
                let row = ui.horizontal(|ui| {
                    let (rect, _) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::hover());
                    draw_avatar(
                        ui.painter(),
                        &mut self.art,
                        &self.network,
                        other,
                        rect.center(),
                        14.0,
                    );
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
                        let (rect, _) = ui.allocate_exact_size(vec2(14.0, 16.0), Sense::hover());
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
                .add(Button::new(RichText::new("Switch profile").font(medium(14.0))).frame(false))
                .clicked()
            {
                chosen = Some(MenuChoice::Choose);
                ui.close();
            }
            if ui
                .add(Button::new(RichText::new("Manage profiles").font(medium(14.0))).frame(false))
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
}

/// What the navigation bar's profile menu asks for.
pub enum MenuChoice {
    Stay,
    Open(u32),
    Choose,
    Manage,
}

/// A profile's round avatar, as the app draws it: the chosen picture on a tinted ring, or
/// the initial in the profile's colour on a faint disc.
pub fn draw_avatar(
    painter: &Painter,
    art: &mut Artwork,
    network: &Network,
    profile: &Profile,
    center: Pos2,
    radius: f32,
) {
    let color = profile.color();
    let picture = profile
        .avatar
        .as_ref()
        .and_then(|avatar| art.get(network, true, Some(avatar.url.clone())));
    match picture {
        Some(image) => {
            painter.circle_filled(center, radius * 1.1, color.gamma_multiply(0.2));
            painter.circle_filled(center, radius, CARD);
            circle_image(painter, image, center, radius);
        }
        None => {
            painter.circle_filled(center, radius, color.gamma_multiply(0.15));
            painter.circle_stroke(
                center,
                radius - 1.0,
                Stroke::new((radius / 25.0).max(1.0), color.gamma_multiply(0.4)),
            );
            painter.text(
                center,
                Align2::CENTER_CENTER,
                profile.initial(),
                strong(radius * 0.76),
                color,
            );
        }
    }
}

/// The app's profile card: a 100 px avatar with its name, and a lock or edit badge.
fn profile_card(
    ui: &mut Ui,
    rect: Rect,
    profile: Option<&Profile>,
    editing: bool,
    art: &mut Artwork,
    network: &Network,
    appear: f32,
) -> bool {
    let id = Id::new(("profile card", profile.map(|profile| profile.id)));
    let response = ui
        .interact(rect, id, Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand);
    // The app's entrance: up and in; and a slight shrink while pressed.
    let pressed = response.is_pointer_button_down_on();
    let scale = (0.85 + 0.15 * appear) * if pressed { 0.95 } else { 1.0 };
    let center = pos2(rect.center().x, rect.top() + 63.0 + (1.0 - appear) * 30.0);
    let radius = 50.0 * scale;
    let painter = ui.painter().clone();
    match profile {
        Some(profile) => {
            draw_avatar(&painter, art, network, profile, center, radius);
            if response.hovered() {
                painter.circle_stroke(center, radius + 5.0, Stroke::new(2.0_f32, TEXT));
            }
            let badge = center + vec2(radius * 0.72, radius * 0.72);
            if editing {
                painter.circle_filled(badge, 17.0, BACKGROUND);
                painter.circle_filled(badge, 15.0, ACCENT);
                pencil_icon(&painter, badge, 7.0, ON_ACCENT);
            } else if profile.locked() {
                painter.circle_filled(badge, 15.0, BACKGROUND);
                painter.circle_filled(badge, 13.0, CARD);
                lock_icon(&painter, badge - vec2(0.0, 1.5), 4.5, SOFT_TEXT);
            }
            let name = painter.layout(profile.name.clone(), semibold(16.0), TEXT, rect.width());
            painter.galley(
                pos2(
                    rect.center().x - name.size().x / 2.0,
                    center.y + 50.0 + 18.0,
                ),
                name,
                TEXT,
            );
        }
        None => {
            painter.circle_filled(
                center,
                radius,
                if response.hovered() { HOVER } else { PANEL },
            );
            painter.circle_stroke(
                center,
                radius - 1.0,
                Stroke::new(2.0_f32, Color32::from_white_alpha(40)),
            );
            let arm = 16.0 * scale;
            let stroke = Stroke::new(2.6_f32, SOFT_TEXT);
            painter.line_segment([center - vec2(arm, 0.0), center + vec2(arm, 0.0)], stroke);
            painter.line_segment([center - vec2(0.0, arm), center + vec2(0.0, arm)], stroke);
            painter.text(
                pos2(rect.center().x, center.y + 50.0 + 18.0),
                Align2::CENTER_TOP,
                "Add Profile",
                semibold(16.0),
                SOFT_TEXT,
            );
        }
    }
    response.clicked()
}

/// "Who's watching?", as the app's selection screen. Returns what was clicked.
fn choose_screen(
    ui: &mut Ui,
    store: &ProfileStore,
    editing: bool,
    can_go_back: bool,
    art: &mut Artwork,
    network: &Network,
) -> Option<Action> {
    let mut action = None;
    let appear = ui
        .ctx()
        .animate_bool_with_time(Id::new("profiles appear"), true, 0.5);
    ui.label(
        RichText::new("Who's watching?")
            .font(display(30.0))
            .color(TEXT.gamma_multiply(appear)),
    );
    ui.add_space(32.0);
    let width = ui.available_width();
    let wide = width >= 768.0;
    let card = vec2(150.0, 160.0);
    let gap = 20.0;
    let cards = store.profiles.len() + usize::from(editing && !store.is_full());
    let per_row = if wide { cards.max(1) } else { 2 };
    let mut index = 0;
    while index < cards {
        let count = per_row.min(cards - index);
        let row_width = count as f32 * card.x + (count - 1) as f32 * gap;
        let (row, _) = ui.allocate_exact_size(vec2(width, card.y), Sense::hover());
        let left = row.center().x - row_width / 2.0;
        for slot in index..index + count {
            let rect = Rect::from_min_size(
                pos2(left + (slot - index) as f32 * (card.x + gap), row.top()),
                card,
            );
            // Each card arrives a moment after the one before, as the app staggers them.
            let shown = (appear * 1.4 - slot as f32 * 0.08).clamp(0.0, 1.0);
            match store.profiles.get(slot) {
                Some(profile) => {
                    if profile_card(ui, rect, Some(profile), editing, art, network, shown) {
                        action = Some(if editing {
                            Action::Edit(profile.id)
                        } else {
                            Action::Open(profile.id)
                        });
                    }
                }
                None => {
                    if profile_card(ui, rect, None, false, art, network, shown) {
                        action = Some(Action::Add);
                    }
                }
            }
        }
        ui.add_space(20.0);
        index += count;
    }
    if appear < 1.0 {
        ui.ctx().request_repaint();
    }
    ui.add_space(14.0);
    // The app's Manage Profiles pill, which turns into Done.
    let text = if editing { "Done" } else { "Manage Profiles" };
    let color = if editing {
        ACCENT
    } else {
        Color32::from_white_alpha(230)
    };
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_owned(), semibold(16.0), color);
    let (rect, response) = ui.allocate_exact_size(galley.size() + vec2(48.0, 20.0), Sense::click());
    let response = response.on_hover_cursor(CursorIcon::PointingHand);
    let painter = ui.painter();
    let (fill, edge) = if editing {
        (ACCENT.gamma_multiply(0.22), ACCENT.gamma_multiply(0.55))
    } else {
        (
            Color32::from_white_alpha(if response.hovered() { 32 } else { 20 }),
            Color32::from_white_alpha(46),
        )
    };
    painter.rect_filled(rect, 24, fill);
    painter.rect_stroke(rect, 24, Stroke::new(1.0_f32, edge), StrokeKind::Inside);
    painter.galley(rect.center() - galley.size() / 2.0, galley, color);
    if response.clicked() {
        action = Some(Action::Manage(!editing));
    }
    ui.add_space(18.0);
    ui.label(
        RichText::new("Profiles stay on this device. There is no account or sign-in.")
            .size(12.5)
            .color(MUTED),
    );
    if can_go_back && ui.input(|input| input.key_pressed(Key::Escape)) {
        action = Some(Action::Close);
    }
    action
}

/// The app's back button: a small rounded square with an arrow.
fn back_button(ui: &mut Ui, rect: Rect, hint: &str) -> bool {
    let response = ui
        .interact(rect, Id::new(("profiles back", hint)), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(hint);
    let painter = ui.painter();
    painter.rect_filled(rect, 12, if response.hovered() { HOVER } else { PANEL });
    draw_icon(painter, Icon::Back, rect.center(), 16.0, TEXT);
    response.clicked()
}

/// A rounded surface card, as the app's NuvioSurfaceCard.
fn surface_card(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    Frame::new()
        .fill(PANEL)
        .corner_radius(20)
        .stroke(Stroke::new(1.0_f32, Color32::from_white_alpha(14)))
        .inner_margin(Margin::same(20))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui);
        });
}

#[derive(Clone, Copy)]
enum ButtonKind {
    Primary,
    Secondary,
    Danger,
}

/// A wide button: white for the main action, outlined in red for deleting.
fn wide_button(ui: &mut Ui, text: &str, kind: ButtonKind) -> bool {
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(vec2(width, 52.0), Sense::click());
    let response = response.on_hover_cursor(CursorIcon::PointingHand);
    let painter = ui.painter();
    let hovered = response.hovered();
    let color = match kind {
        ButtonKind::Primary => {
            painter.rect_filled(
                rect,
                16,
                if hovered {
                    Color32::from_gray(222)
                } else {
                    TEXT
                },
            );
            INK
        }
        ButtonKind::Secondary => {
            painter.rect_filled(rect, 16, if hovered { HOVER } else { CARD });
            TEXT
        }
        ButtonKind::Danger => {
            painter.rect_filled(
                rect,
                16,
                DANGER.gamma_multiply(if hovered { 0.16 } else { 0.06 }),
            );
            painter.rect_stroke(
                rect,
                16,
                Stroke::new(1.0_f32, DANGER.gamma_multiply(0.6)),
                StrokeKind::Inside,
            );
            DANGER
        }
    };
    painter.text(
        rect.center(),
        Align2::CENTER_CENTER,
        text,
        strong(16.0),
        color,
    );
    response.clicked()
}

/// A small pill button inside cards.
fn small_button(ui: &mut Ui, text: &str, danger: bool) -> bool {
    let color = if danger { DANGER } else { TEXT };
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_owned(), semibold(14.0), color);
    let (rect, response) = ui.allocate_exact_size(galley.size() + vec2(28.0, 18.0), Sense::click());
    let response = response.on_hover_cursor(CursorIcon::PointingHand);
    let painter = ui.painter();
    painter.rect_filled(rect, 14, if response.hovered() { HOVER } else { CARD });
    painter.galley(rect.center() - galley.size() / 2.0, galley, color);
    response.clicked()
}

/// The app's profile editor: identity, avatar gallery, security, then save and delete.
fn edit_screen(
    ui: &mut Ui,
    draft: &mut Draft,
    store: &ProfileStore,
    art: &mut Artwork,
    network: &Network,
    gallery: &mut avatars::Gallery,
) -> Option<Action> {
    let mut action = None;
    let onboarding = store.profiles.is_empty();
    let width = ui.available_width().min(560.0);
    ui.allocate_ui_with_layout(vec2(width, 0.0), Layout::top_down(Align::Min), |ui| {
        ui.set_width(width);
        // Back and the title.
        ui.horizontal(|ui| {
            if !onboarding {
                let (rect, _) = ui.allocate_exact_size(Vec2::splat(40.0), Sense::hover());
                if back_button(ui, rect, "Back (Esc)") {
                    action = Some(Action::Back);
                }
                ui.add_space(6.0);
            }
            ui.label(
                RichText::new(match (onboarding, draft.id) {
                    (true, _) => "Create your profile",
                    (false, None) => "Add Profile",
                    (false, Some(_)) => "Edit Profile",
                })
                .font(semibold(28.0))
                .color(TEXT),
            );
        });
        if onboarding {
            ui.add_space(6.0);
            ui.label(
                RichText::new("Set up a profile on this device to get started. No account needed.")
                    .size(14.0)
                    .color(MUTED),
            );
        }
        ui.add_space(18.0);

        // Identity: the avatar, the name and the colour.
        let preview = Profile {
            id: draft.id.unwrap_or(0),
            name: draft.name.clone(),
            color: draft.color,
            pin: None,
            avatar: draft.avatar.clone(),
        };
        surface_card(ui, |ui| {
            ui.vertical_centered(|ui| {
                let (rect, _) = ui.allocate_exact_size(Vec2::splat(124.0), Sense::hover());
                draw_avatar(ui.painter(), art, network, &preview, rect.center(), 56.0);
                if let Some(avatar) = &draft.avatar {
                    ui.add_space(4.0);
                    ui.label(RichText::new(&avatar.name).size(13.0).color(MUTED));
                }
            });
            ui.add_space(14.0);
            ui.label(RichText::new("Name").font(semibold(14.0)).color(SOFT_TEXT));
            ui.add_space(6.0);
            let name = ui.add(
                TextEdit::singleline(&mut draft.name)
                    .hint_text("Who's watching?")
                    .char_limit(20)
                    .font(medium(16.0))
                    .margin(Margin::symmetric(14, 12))
                    .background_color(BACKGROUND)
                    .desired_width(f32::INFINITY),
            );
            if std::mem::take(&mut draft.focus) {
                name.request_focus();
            }
            if name.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter)) {
                action = Some(Action::Save);
            }
            ui.add_space(14.0);
            ui.label(
                RichText::new("Colour")
                    .font(semibold(14.0))
                    .color(SOFT_TEXT),
            );
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
                for (index, color) in COLORS.iter().enumerate() {
                    let (rect, response) =
                        ui.allocate_exact_size(Vec2::splat(32.0), Sense::click());
                    let response = response.on_hover_cursor(CursorIcon::PointingHand);
                    ui.painter().circle_filled(rect.center(), 13.0, *color);
                    if draft.color == index {
                        ui.painter()
                            .circle_stroke(rect.center(), 16.0, Stroke::new(2.5_f32, TEXT));
                    } else if response.hovered() {
                        ui.painter().circle_stroke(
                            rect.center(),
                            16.0,
                            Stroke::new(1.5_f32, Color32::from_white_alpha(90)),
                        );
                    }
                    if response.clicked() {
                        draft.color = index;
                    }
                }
            });
        });
        ui.add_space(14.0);

        // The avatar gallery, folded away until opened.
        surface_card(ui, |ui| {
            let (row, response) =
                ui.allocate_exact_size(vec2(ui.available_width(), 48.0), Sense::click());
            let response = response.on_hover_cursor(CursorIcon::PointingHand);
            let thumb = pos2(row.left() + 22.0, row.center().y);
            draw_avatar(ui.painter(), art, network, &preview, thumb, 22.0);
            ui.painter().text(
                pos2(row.left() + 58.0, row.center().y - 9.0),
                Align2::LEFT_CENTER,
                "Choose avatar",
                semibold(18.0),
                TEXT,
            );
            let subtitle = match (&draft.avatar, draft.gallery_open) {
                (Some(avatar), _) => avatar.name.clone(),
                (None, true) => "Pick a character or search for one".to_owned(),
                (None, false) => "Click to browse avatars".to_owned(),
            };
            ui.painter().text(
                pos2(row.left() + 58.0, row.center().y + 11.0),
                Align2::LEFT_CENTER,
                subtitle,
                FontId::proportional(13.5),
                MUTED,
            );
            let open = ui.ctx().animate_bool_with_time(
                Id::new("gallery chevron"),
                draft.gallery_open,
                0.2,
            );
            let chevron = pos2(row.right() - 14.0, row.center().y);
            let tip = 3.0 - 6.0 * open;
            ui.painter().add(Shape::line(
                vec![
                    chevron + vec2(-5.0, -tip),
                    chevron + vec2(0.0, tip),
                    chevron + vec2(5.0, -tip),
                ],
                Stroke::new(2.0_f32, MUTED),
            ));
            if response.clicked() {
                draft.gallery_open = !draft.gallery_open;
            }
            if draft.gallery_open {
                ui.add_space(14.0);
                if let Some(chosen) = avatar_gallery(ui, draft, art, network, gallery) {
                    draft.avatar = chosen;
                    draft.gallery_open = false;
                }
            }
        });
        ui.add_space(14.0);

        // Security: the PIN lock.
        surface_card(ui, |ui| {
            ui.label(RichText::new("Security").font(semibold(18.0)).color(TEXT));
            ui.add_space(4.0);
            let status = match (draft.lock, draft.pin.is_empty(), draft.had_pin) {
                (false, _, _) => "No PIN lock. Anyone on this device can open this profile.",
                (true, false, _) => "A new 4-digit PIN is set. It's saved with the profile.",
                (true, true, true) => "Locked with a 4-digit PIN.",
                (true, true, false) => "Choose a 4-digit PIN to lock this profile.",
            };
            ui.label(RichText::new(status).size(14.0).color(MUTED));
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if draft.lock {
                    if small_button(ui, "Change PIN", false) {
                        draft.pin_setup = Some(PinSetup::new());
                    }
                    if small_button(ui, "Remove PIN lock", true) {
                        draft.lock = false;
                        draft.pin.clear();
                    }
                } else if small_button(ui, "Set PIN lock", false) {
                    draft.pin_setup = Some(PinSetup::new());
                }
            });
        });

        if let Some(error) = &draft.error {
            ui.add_space(12.0);
            ui.label(RichText::new(error).size(14.0).color(DANGER));
        }
        ui.add_space(18.0);
        let save = if draft.id.is_some() {
            "Save Changes"
        } else {
            "Create Profile"
        };
        if wide_button(ui, save, ButtonKind::Primary) {
            action = Some(Action::Save);
        }
        if draft.id.is_some() {
            ui.add_space(10.0);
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
                if wide_button(ui, "Delete Profile", ButtonKind::Danger) {
                    action = draft.id.map(Action::Delete);
                }
                ui.add_space(8.0);
                if wide_button(ui, "Keep It", ButtonKind::Secondary) {
                    draft.confirm_delete = false;
                }
            } else if wide_button(ui, "Delete Profile", ButtonKind::Danger) {
                draft.confirm_delete = true;
            }
        }
    });
    if !onboarding
        && draft.pin_setup.is_none()
        && ui.input(|input| input.key_pressed(Key::Escape))
        && !ui.ctx().wants_keyboard_input()
    {
        action = Some(Action::Back);
    }
    // The PIN keypad, over everything.
    if let Some(setup) = &mut draft.pin_setup {
        match pin_setup_dialog(ui.ctx(), setup) {
            Some(Some(pin)) => {
                draft.pin = pin;
                draft.lock = true;
                draft.error = None;
                draft.pin_setup = None;
            }
            Some(None) => draft.pin_setup = None,
            None => {}
        }
    }
    action
}

/// The app's avatar gallery: search, All / Anime / Movies & TV, and a grid of round
/// portraits. Returns `Some(choice)` when one was picked (`None` inside for the initial).
fn avatar_gallery(
    ui: &mut Ui,
    draft: &mut Draft,
    art: &mut Artwork,
    network: &Network,
    gallery: &mut avatars::Gallery,
) -> Option<Option<Avatar>> {
    let mut chosen = None;
    let field = ui.add(
        TextEdit::singleline(&mut draft.gallery_query)
            .hint_text("Search characters or actors")
            .font(medium(15.0))
            .margin(Margin::symmetric(14, 11))
            .background_color(BACKGROUND)
            .desired_width(f32::INFINITY),
    );
    if field.changed() {
        draft.gallery_typed_at = Some(Instant::now());
    }
    // Search a moment after typing stops, as the app waits 400 ms.
    if let Some(typed) = draft.gallery_typed_at {
        let wait = Duration::from_millis(400);
        if typed.elapsed() >= wait {
            draft.gallery_typed_at = None;
            draft.gallery_shown = draft.gallery_query.trim().to_owned();
            draft.gallery_count = 12;
        } else {
            ui.ctx().request_repaint_after(wait - typed.elapsed());
        }
    }
    ui.add_space(10.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        for (category, name) in [
            (None, "All"),
            (Some(avatars::Category::Anime), "Anime"),
            (Some(avatars::Category::Movies), "Movies & TV"),
        ] {
            if pill(ui, name, draft.gallery_category == category, 32.0, 13.5).clicked() {
                draft.gallery_category = category;
                draft.gallery_count = 12;
            }
        }
        if draft.avatar.is_some() && pill(ui, "Use initial", false, 32.0, 13.5).clicked() {
            chosen = Some(None);
        }
    });
    ui.add_space(12.0);
    let Some(avatars) = gallery.get(&draft.gallery_shown, ui.ctx()) else {
        ui.horizontal(|ui| {
            ui.add(Spinner::new().size(20.0).color(MUTED));
            ui.label(RichText::new("Loading avatars…").size(13.5).color(MUTED));
        });
        return chosen;
    };
    let matching: Vec<avatars::GalleryAvatar> = avatars
        .iter()
        .filter(|avatar| {
            draft
                .gallery_category
                .is_none_or(|category| avatar.category == category)
        })
        .take(48)
        .cloned()
        .collect();
    if matching.is_empty() {
        let text = if draft.gallery_shown.is_empty() {
            "Couldn't load avatars. Check your connection.".to_owned()
        } else {
            format!("No avatars found for \"{}\".", draft.gallery_shown)
        };
        ui.label(RichText::new(text).size(14.0).color(MUTED));
        return chosen;
    }
    let width = ui.available_width();
    let gap = 12.0;
    let columns = ((width + gap) / (76.0 + gap)).floor().clamp(3.0, 6.0) as usize;
    let cell = (width - gap * (columns - 1) as f32) / columns as f32;
    let selected = draft.avatar.as_ref().map(|avatar| avatar.url.clone());
    let shown: Vec<&avatars::GalleryAvatar> = matching.iter().take(draft.gallery_count).collect();
    for row in shown.chunks(columns) {
        let (area, _) = ui.allocate_exact_size(vec2(width, cell + 24.0), Sense::hover());
        for (index, avatar) in row.iter().enumerate() {
            let rect = Rect::from_min_size(
                pos2(area.left() + index as f32 * (cell + gap), area.top()),
                vec2(cell, cell + 24.0),
            );
            let response = ui
                .interact(
                    rect,
                    Id::new(("gallery avatar", &avatar.image)),
                    Sense::click(),
                )
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text(match &avatar.subtitle {
                    Some(subtitle) => format!("{} · {subtitle}", avatar.name),
                    None => avatar.name.clone(),
                });
            let is_selected = selected.as_deref() == Some(avatar.image.as_str());
            let center = pos2(rect.center().x, rect.top() + cell / 2.0);
            let radius = cell / 2.0 - 2.0;
            let visible = ui.is_rect_visible(rect);
            let painter = ui.painter();
            painter.circle_filled(center, radius, CARD);
            if let Some(image) = art.get(network, visible, Some(avatar.image.clone())) {
                circle_image(painter, image, center, radius);
            }
            let (ring, color) = if is_selected {
                (3.0, ACCENT)
            } else if response.hovered() {
                (2.0, Color32::from_white_alpha(140))
            } else {
                (1.0_f32, Color32::from_white_alpha(30))
            };
            painter.circle_stroke(center, radius, Stroke::new(ring, color));
            let name = fitted_text(
                ui,
                &avatar.name,
                if is_selected {
                    semibold(12.0)
                } else {
                    FontId::proportional(12.0)
                },
                if is_selected { ACCENT } else { TEXT },
                cell,
                1,
            );
            ui.painter().galley(
                pos2(
                    rect.center().x - name.size().x / 2.0,
                    rect.top() + cell + 6.0,
                ),
                name,
                TEXT,
            );
            if response.clicked() {
                chosen = Some(Some(Avatar {
                    url: avatar.image.clone(),
                    name: avatar.name.clone(),
                }));
            }
        }
        ui.add_space(gap);
    }
    if matching.len() > draft.gallery_count && pill(ui, "Show more", false, 32.0, 13.5).clicked() {
        draft.gallery_count += 12;
    }
    chosen
}

impl PinSetup {
    fn new() -> Self {
        Self {
            first: None,
            entry: String::new(),
            error: None,
        }
    }
}

/// The app's keypad dialog for choosing a PIN: typed once, then again to confirm. Returns
/// `Some(Some(pin))` when set, `Some(None)` when cancelled.
fn pin_setup_dialog(ctx: &Context, setup: &mut PinSetup) -> Option<Option<String>> {
    let confirming = setup.first.is_some();
    let title = if confirming {
        "Confirm PIN"
    } else {
        "Choose a PIN"
    };
    let subtitle = if confirming {
        "Enter the same 4 digits again"
    } else {
        "4 digits, asked when this profile is opened"
    };
    let error = setup.error.clone();
    match pin_dialog(
        ctx,
        "pin setup",
        title,
        subtitle,
        &mut setup.entry,
        error.as_deref(),
        None,
    ) {
        PinInput::Cancel => Some(None),
        PinInput::Complete(pin) => match &setup.first {
            None => {
                setup.first = Some(pin);
                setup.error = None;
                None
            }
            Some(first) if *first == pin => Some(Some(pin)),
            Some(_) => {
                setup.first = None;
                setup.error = Some("The PINs didn't match. Start again.".to_owned());
                None
            }
        },
        PinInput::Forgot | PinInput::Typing => None,
    }
}

enum PinInput {
    Typing,
    Complete(String),
    Cancel,
    Forgot,
}

/// The app's PIN dialog: a title, four dots, an error and a round keypad. Digits and
/// Backspace work from the keyboard too. `forgot` adds "Forgot PIN?", and `Some(false)`
/// there also stops input while locked out.
fn pin_dialog(
    ctx: &Context,
    id: &str,
    title: &str,
    subtitle: &str,
    entry: &mut String,
    error: Option<&str>,
    forgot: Option<bool>,
) -> PinInput {
    let mut result = PinInput::Typing;
    let disabled = forgot == Some(false);
    ctx.input(|input| {
        for event in &input.events {
            match event {
                Event::Text(text) if !disabled => {
                    for digit in text.chars().filter(char::is_ascii_digit) {
                        if entry.len() < PIN_LENGTH {
                            entry.push(digit);
                        }
                    }
                }
                Event::Key {
                    key: Key::Backspace,
                    pressed: true,
                    ..
                } => {
                    entry.pop();
                }
                Event::Key {
                    key: Key::Escape,
                    pressed: true,
                    ..
                } => result = PinInput::Cancel,
                _ => {}
            }
        }
    });
    Modal::new(Id::new(id))
        .backdrop_color(Color32::from_black_alpha(170))
        .frame(
            Frame::new()
                .fill(PANEL)
                .corner_radius(28)
                .stroke(Stroke::new(1.0_f32, Color32::from_white_alpha(16)))
                .inner_margin(Margin::symmetric(28, 26)),
        )
        .show(ctx, |ui| {
            ui.set_width(280.0);
            ui.vertical_centered(|ui| {
                ui.label(RichText::new(title).font(display(22.0)).color(TEXT));
                ui.add_space(4.0);
                ui.label(RichText::new(subtitle).size(14.0).color(MUTED));
                ui.add_space(24.0);
                // Four dots: filled as digits come in, red on an error.
                let (row, _) = ui.allocate_exact_size(vec2(112.0, 16.0), Sense::hover());
                let color = if error.is_some() && entry.is_empty() {
                    DANGER
                } else {
                    TEXT
                };
                for index in 0..PIN_LENGTH {
                    let center = pos2(row.left() + 8.0 + index as f32 * 32.0, row.center().y);
                    if index < entry.len() {
                        ui.painter().circle_filled(center, 8.0, color);
                    } else {
                        ui.painter().circle_stroke(
                            center,
                            7.0,
                            Stroke::new(2.0_f32, color.gamma_multiply(0.7)),
                        );
                    }
                }
                ui.add_space(10.0);
                ui.label(RichText::new(error.unwrap_or(" ")).size(13.5).color(DANGER));
                ui.add_space(14.0);
                // The keypad: 1-9, then blank, 0 and delete.
                let keys = ["1", "2", "3", "4", "5", "6", "7", "8", "9", "", "0", "del"];
                for row in keys.chunks(3) {
                    let (area, _) =
                        ui.allocate_exact_size(vec2(3.0 * 64.0 + 2.0 * 20.0, 64.0), Sense::hover());
                    for (index, key) in row.iter().enumerate() {
                        if key.is_empty() {
                            continue;
                        }
                        let center =
                            pos2(area.left() + 32.0 + index as f32 * 84.0, area.center().y);
                        let rect = Rect::from_center_size(center, Vec2::splat(64.0));
                        let response = ui
                            .interact(rect, Id::new((id, "key", *key)), Sense::click())
                            .on_hover_cursor(CursorIcon::PointingHand);
                        let fill = if response.is_pointer_button_down_on() {
                            Color32::from_white_alpha(40)
                        } else if response.hovered() {
                            Color32::from_white_alpha(26)
                        } else {
                            Color32::from_white_alpha(14)
                        };
                        ui.painter().circle_filled(center, 32.0, fill);
                        if *key == "del" {
                            backspace_icon(ui.painter(), center, TEXT);
                        } else {
                            ui.painter().text(
                                center,
                                Align2::CENTER_CENTER,
                                *key,
                                medium(24.0),
                                TEXT,
                            );
                        }
                        if response.clicked() && !disabled {
                            if *key == "del" {
                                entry.pop();
                            } else if entry.len() < PIN_LENGTH {
                                entry.push_str(key);
                            }
                        }
                    }
                    ui.add_space(12.0);
                }
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    let width = if forgot.is_some() { 200.0 } else { 70.0 };
                    ui.add_space(((ui.available_width() - width) / 2.0).max(0.0));
                    if ui
                        .add(
                            Button::new(
                                RichText::new("Cancel")
                                    .font(semibold(14.0))
                                    .color(SOFT_TEXT),
                            )
                            .frame(false),
                        )
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .clicked()
                    {
                        result = PinInput::Cancel;
                    }
                    if forgot.is_some()
                        && ui
                            .add(
                                Button::new(
                                    RichText::new("Forgot PIN?")
                                        .font(semibold(14.0))
                                        .color(ACCENT),
                                )
                                .frame(false),
                            )
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .clicked()
                    {
                        result = PinInput::Forgot;
                    }
                });
            });
        });
    if matches!(result, PinInput::Typing) && entry.len() == PIN_LENGTH {
        result = PinInput::Complete(std::mem::take(entry));
    }
    result
}

fn backspace_icon(painter: &Painter, center: Pos2, color: Color32) {
    let stroke = Stroke::new(1.8_f32, color);
    let body = vec![
        center + vec2(-12.0, 0.0),
        center + vec2(-5.0, -8.0),
        center + vec2(11.0, -8.0),
        center + vec2(11.0, 8.0),
        center + vec2(-5.0, 8.0),
    ];
    painter.add(Shape::closed_line(body, stroke));
    painter.line_segment([center + vec2(-1.0, -3.5), center + vec2(6.0, 3.5)], stroke);
    painter.line_segment([center + vec2(-1.0, 3.5), center + vec2(6.0, -3.5)], stroke);
}

/// The app's PIN entry over the selection screen, with the lockout and Forgot PIN.
fn unlock_dialog(ctx: &Context, unlock: &mut Unlock, store: &ProfileStore) -> Option<Action> {
    let Some(profile) = store.get(unlock.id) else {
        return Some(Action::Manage(false));
    };
    if unlock.forgot {
        let mut action = None;
        Modal::new(Id::new("forgot pin"))
            .backdrop_color(Color32::from_black_alpha(170))
            .frame(
                Frame::new()
                    .fill(PANEL)
                    .corner_radius(28)
                    .inner_margin(Margin::symmetric(28, 26)),
            )
            .show(ctx, |ui| {
                ui.set_width(360.0);
                ui.label(RichText::new("Forgot PIN?").font(display(22.0)).color(TEXT));
                ui.add_space(8.0);
                ui.label(
                    RichText::new(
                        "Profiles stay on this device, so a forgotten PIN can't be recovered. \
                         You can delete the profile, which removes its library, watch history \
                         and recent searches.",
                    )
                    .size(14.0)
                    .color(SOFT_TEXT),
                );
                ui.add_space(18.0);
                if wide_button(ui, "Delete Profile", ButtonKind::Danger) {
                    action = Some(Action::Delete(unlock.id));
                }
                ui.add_space(8.0);
                if wide_button(ui, "Cancel", ButtonKind::Secondary) {
                    unlock.forgot = false;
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
    }
    let error = match waiting {
        Some(left) => Some(format!(
            "Too many attempts. Try again in {}s.",
            left.as_secs() + 1
        )),
        None => unlock.error.clone(),
    };
    let subtitle = if unlock.then_edit {
        format!("{} · to change this profile", profile.name)
    } else {
        profile.name.clone()
    };
    match pin_dialog(
        ctx,
        "pin entry",
        "Enter PIN",
        &subtitle,
        &mut unlock.pin,
        error.as_deref(),
        Some(waiting.is_none()),
    ) {
        PinInput::Cancel => Some(Action::Manage(unlock.then_edit)),
        PinInput::Forgot => {
            unlock.forgot = true;
            None
        }
        PinInput::Complete(pin) => {
            if profile
                .pin
                .as_ref()
                .is_none_or(|stored| stored.matches(profile.id, &pin))
            {
                return Some(Action::Unlock(unlock.id, unlock.then_edit));
            }
            unlock.failures += 1;
            if unlock.failures >= MAX_ATTEMPTS {
                unlock.locked_until = Some(Instant::now() + LOCKOUT);
            } else {
                unlock.error = Some("Incorrect PIN. Try again.".to_owned());
            }
            None
        }
        PinInput::Typing => None,
    }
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
    fn profiles_from_before_avatars_still_load() {
        let saved = r#"{"profiles":[{"id":1,"name":"Rajat","color":0,"pin":null}],"last":1}"#;
        let store: ProfileStore = serde_json::from_str(saved).expect("old store");
        assert_eq!(store.profiles[0].avatar, None);
        let mut profile = store.profiles[0].clone();
        profile.avatar = Some(Avatar {
            url: "https://example.com/a.png".to_owned(),
            name: "Spike".to_owned(),
        });
        let again: Profile =
            serde_json::from_str(&serde_json::to_string(&profile).unwrap()).unwrap();
        assert_eq!(again.avatar, profile.avatar);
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
            avatar: None,
        };
        assert_eq!(profile("ravi").initial(), "R");
        assert_eq!(profile("  ").initial(), "?");
        assert_eq!(profile("éclair").initial(), "É");
    }
}
