// SPDX-License-Identifier: GPL-3.0-only
//! The installer window: a brand panel on the left (the logo over a cinema glow, with a film
//! strip running past) and the steps on the right, in the app's near-black and white.

use std::{
    f32::consts::TAU,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use eframe::egui::*;

use crate::install::{self, Options, Progress, Shared};

const LOGO: &[u8] = include_bytes!("../../assets/vortex-icon.png");

const WIDTH: f32 = 820.0;
const HEIGHT: f32 = 520.0;
const SIDE: f32 = 300.0;

const PAGE: Color32 = Color32::from_rgb(0x0D, 0x0D, 0x0D);
const FIELD: Color32 = Color32::from_rgb(0x1A, 0x1A, 0x1A);
const FIELD_HOVER: Color32 = Color32::from_rgb(0x24, 0x24, 0x24);
const BORDER: Color32 = Color32::from_rgb(0x2A, 0x2D, 0x2F);
const TEXT: Color32 = Color32::from_rgb(0xF5, 0xF7, 0xF8);
const SOFT: Color32 = Color32::from_rgb(0xB8, 0xBE, 0xC5);
const MUTED: Color32 = Color32::from_rgb(0x8A, 0x90, 0x97);
const INK: Color32 = Color32::from_rgb(0x11, 0x11, 0x11);
const DANGER: Color32 = Color32::from_rgb(0xE3, 0x6A, 0x8A);
/// The logo's violet and amber.
const VIOLET: Color32 = Color32::from_rgb(0x8B, 0x45, 0xF0);
const AMBER: Color32 = Color32::from_rgb(0xF6, 0xA6, 0x2E);

pub fn run() -> eframe::Result {
    let icon = eframe::icon_data::from_png_bytes(LOGO).expect("bundled logo");
    let uninstalling = install::PAYLOAD_SIZE == 0;
    if uninstalling {
        // Leave the install folder so it can be removed.
        let _ = std::env::set_current_dir(std::env::temp_dir());
        if std::env::args().any(|arg| arg == "--quiet") {
            let dir = own_dir();
            if install::app_running(&dir) {
                install::close_app(&dir);
            }
            let progress = Shared::default();
            let _ = install::uninstall(&dir, false, &progress);
            return Ok(());
        }
    }
    let options = eframe::NativeOptions {
        viewport: ViewportBuilder::default()
            .with_title(if uninstalling {
                "Uninstall Vortex"
            } else {
                "Vortex Setup"
            })
            .with_inner_size([WIDTH, HEIGHT])
            .with_resizable(false)
            .with_maximize_button(false)
            .with_decorations(false)
            .with_icon(icon),
        centered: true,
        ..Default::default()
    };
    eframe::run_native(
        "Vortex Setup",
        options,
        Box::new(|cc| Ok(Box::new(Setup::new(&cc.egui_ctx)))),
    )
}

/// Where the uninstaller lives, which is where Vortex is installed.
fn own_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
        .or_else(install::installed_dir)
        .unwrap_or_else(install::default_dir)
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Install,
    Update,
    Uninstall,
}

enum Screen {
    Choose,
    Working(Shared),
    Done,
    Failed(String),
}

struct Setup {
    mode: Mode,
    screen: Screen,
    logo: TextureHandle,
    location: String,
    desktop: bool,
    start_menu: bool,
    at_login: bool,
    remove_data: bool,
    /// Vortex is open in the install folder.
    busy: bool,
}

impl Setup {
    fn new(ctx: &Context) -> Self {
        fonts(ctx);
        let image = image::load_from_memory(LOGO)
            .expect("bundled logo")
            .to_rgba8();
        let size = [image.width() as usize, image.height() as usize];
        let logo = ctx.load_texture(
            "logo",
            ColorImage::from_rgba_unmultiplied(size, image.as_raw()),
            TextureOptions::LINEAR,
        );
        let installed = install::installed_dir();
        let mode = if install::PAYLOAD_SIZE == 0 {
            Mode::Uninstall
        } else if installed.is_some() {
            Mode::Update
        } else {
            Mode::Install
        };
        let dir = if mode == Mode::Uninstall {
            own_dir()
        } else {
            install::default_dir()
        };
        Self {
            mode,
            screen: Screen::Choose,
            logo,
            location: dir.display().to_string(),
            desktop: if installed.is_some() {
                install::has_desktop_link()
            } else {
                true
            },
            start_menu: installed.is_none() || install::has_start_menu_link(),
            at_login: install::starts_at_login(),
            remove_data: false,
            busy: false,
        }
    }

    fn dir(&self) -> PathBuf {
        PathBuf::from(self.location.trim())
    }

    fn start(&mut self, ctx: &Context) {
        let dir = self.dir();
        if install::app_running(&dir) {
            self.busy = true;
            return;
        }
        self.busy = false;
        let progress: Shared = Arc::new(Mutex::new(Progress::default()));
        let job = progress.clone();
        let ctx = ctx.clone();
        let mode = self.mode;
        let remove_data = self.remove_data;
        let options = Options {
            dir,
            desktop: self.desktop,
            start_menu: self.start_menu,
            at_login: self.at_login,
        };
        std::thread::spawn(move || {
            let result = if mode == Mode::Uninstall {
                install::uninstall(&options.dir, remove_data, &job)
            } else {
                install::install(&options, &job)
            };
            job.lock().unwrap().result = Some(result);
            ctx.request_repaint();
        });
        self.screen = Screen::Working(progress);
    }
}

impl eframe::App for Setup {
    fn clear_color(&self, _visuals: &Visuals) -> [f32; 4] {
        Rgba::from(PAGE).to_array()
    }

    fn update(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        // A finished job moves the window on.
        if let Screen::Working(progress) = &self.screen {
            let result = progress.lock().unwrap().result.clone();
            match result {
                Some(Ok(())) => self.screen = Screen::Done,
                Some(Err(error)) => self.screen = Screen::Failed(error),
                None => {}
            }
        }
        CentralPanel::default()
            .frame(Frame::NONE.fill(PAGE))
            .show(ctx, |ui| {
                let full = ui.max_rect();
                // Drag the window by any empty part of it.
                let drag = ui.interact(full, Id::new("drag"), Sense::click_and_drag());
                if drag.drag_started() {
                    ctx.send_viewport_cmd(ViewportCommand::StartDrag);
                }
                let side = Rect::from_min_size(full.min, vec2(SIDE, full.height()));
                self.brand(ui, side);
                let main = Rect::from_min_max(pos2(side.right(), full.top()), full.max);
                self.window_buttons(ui, main);
                let content = main.shrink2(vec2(44.0, 0.0));
                let content = Rect::from_min_max(
                    pos2(content.left(), full.top() + 56.0),
                    pos2(content.right(), full.bottom() - 36.0),
                );
                match &self.screen {
                    Screen::Choose if self.mode == Mode::Uninstall => {
                        self.choose_uninstall(ui, content)
                    }
                    Screen::Choose => self.choose(ui, content),
                    Screen::Working(progress) => {
                        let progress = progress.clone();
                        self.working(ui, content, &progress)
                    }
                    Screen::Done => self.done(ui, content),
                    Screen::Failed(error) => {
                        let error = error.clone();
                        self.failed(ui, content, &error)
                    }
                }
                // Hairline between the panels.
                ui.painter().vline(
                    side.right(),
                    full.y_range(),
                    Stroke::new(1.0_f32, Color32::from_black_alpha(120)),
                );
            });
    }
}

// --- The brand panel ---------------------------------------------------------------------

impl Setup {
    fn brand(&self, ui: &mut Ui, rect: Rect) {
        let painter = ui.painter_at(rect);
        let time = ui.input(|input| input.time) as f32;
        // Deep violet at the top, almost black at the bottom: the room before the film starts.
        gradient(
            &painter,
            rect,
            [
                Color32::from_rgb(0x2B, 0x12, 0x5C),
                Color32::from_rgb(0x1B, 0x0D, 0x3A),
                Color32::from_rgb(0x0B, 0x08, 0x14),
                Color32::from_rgb(0x12, 0x09, 0x1E),
            ],
        );
        // The projector's light: a soft violet glow behind the logo and an amber one below.
        let logo_center = pos2(rect.center().x, rect.top() + 170.0);
        let pulse = 1.0 + 0.04 * (time * 1.3).sin();
        glow(
            &painter,
            logo_center,
            150.0 * pulse,
            VIOLET.gamma_multiply(0.55),
        );
        glow(
            &painter,
            pos2(rect.left() + 40.0, rect.bottom() - 60.0),
            220.0,
            AMBER.gamma_multiply(0.22),
        );
        // A beam from the top corner, as if from a projector booth.
        beam(&painter, rect, logo_center, time);

        let size = 112.0;
        painter.circle_filled(logo_center, size * 0.5 + 6.0, Color32::from_black_alpha(90));
        painter.image(
            self.logo.id(),
            Rect::from_center_size(logo_center, vec2(size, size)),
            Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
            Color32::WHITE,
        );
        painter.text(
            pos2(rect.center().x, logo_center.y + 92.0),
            Align2::CENTER_CENTER,
            "Vortex",
            FontId::new(32.0, family("ExtraBold")),
            TEXT,
        );
        painter.text(
            pos2(rect.center().x, logo_center.y + 124.0),
            Align2::CENTER_CENTER,
            "Movies and shows for Windows",
            FontId::new(14.0, family("Medium")),
            SOFT,
        );

        let speed = match self.screen {
            Screen::Working(_) => 60.0,
            _ => 16.0,
        };
        film_strip(&painter, rect, rect.top() + 368.0, time * speed);

        painter.text(
            pos2(rect.center().x, rect.bottom() - 34.0),
            Align2::CENTER_CENTER,
            format!("Version {}", install::VERSION),
            FontId::new(12.5, family("Medium")),
            MUTED,
        );
        ui.ctx().request_repaint();
    }

    fn window_buttons(&self, ui: &mut Ui, main: Rect) {
        let size = vec2(44.0, 34.0);
        let close = Rect::from_min_size(pos2(main.right() - size.x, main.top()), size);
        let minimize = close.translate(vec2(-size.x, 0.0));
        let working = matches!(self.screen, Screen::Working(_));
        for (rect, is_close) in [(minimize, false), (close, true)] {
            if is_close && working {
                continue;
            }
            let response = ui.interact(rect, Id::new(("window", is_close)), Sense::click());
            let painter = ui.painter();
            if response.hovered() {
                painter.rect_filled(
                    rect,
                    0.0,
                    if is_close {
                        Color32::from_rgb(0xC4, 0x2B, 0x1C)
                    } else {
                        Color32::from_white_alpha(18)
                    },
                );
            }
            let c = rect.center();
            let stroke = Stroke::new(1.2_f32, if response.hovered() { TEXT } else { SOFT });
            if is_close {
                painter.line_segment([c - vec2(5.0, 5.0), c + vec2(5.0, 5.0)], stroke);
                painter.line_segment([c + vec2(-5.0, 5.0), c + vec2(5.0, -5.0)], stroke);
            } else {
                painter.hline(c.x - 5.0..=c.x + 5.0, c.y, stroke);
            }
            if response.clicked() {
                ui.ctx().send_viewport_cmd(if is_close {
                    ViewportCommand::Close
                } else {
                    ViewportCommand::Minimized(true)
                });
            }
        }
    }
}

// --- The screens -------------------------------------------------------------------------

impl Setup {
    fn heading(&self, ui: &Ui, rect: Rect, title: &str, subtitle: &str) -> f32 {
        let painter = ui.painter();
        painter.text(
            rect.left_top(),
            Align2::LEFT_TOP,
            title,
            FontId::new(26.0, family("Bold")),
            TEXT,
        );
        let galley = painter.layout(
            subtitle.to_owned(),
            FontId::new(13.5, family("Regular")),
            SOFT,
            rect.width(),
        );
        let height = galley.size().y;
        painter.galley(rect.left_top() + vec2(0.0, 40.0), galley, SOFT);
        rect.top() + 40.0 + height
    }

    fn choose(&mut self, ui: &mut Ui, rect: Rect) {
        let (title, subtitle, action) = if self.mode == Mode::Update {
            let from = install::installed_version()
                .filter(|version| version != install::VERSION)
                .map(|version| format!(" from {version}"))
                .unwrap_or_default();
            (
                "Update Vortex",
                format!(
                    "Updates Vortex{from} to {}. Your profiles, history and downloads stay.",
                    install::VERSION
                ),
                "Update",
            )
        } else {
            (
                "Install Vortex",
                "Everything is included, even the video player. No administrator rights needed."
                    .to_owned(),
                "Install",
            )
        };
        let mut y = self.heading(ui, rect, title, &subtitle) + 22.0;

        if self.busy {
            self.busy_notice(ui, rect, y);
            y += 84.0;
        }
        for feature in [
            "Movies, TV shows and anime in one place",
            "A built-in player with subtitles, quality and speed",
            "Downloads to watch offline, and profiles for everyone",
        ]
        .into_iter()
        .filter(|_| !self.busy)
        {
            let center = pos2(rect.left() + 9.0, y + 9.0);
            tick_badge(ui.painter(), center);
            ui.painter().text(
                pos2(rect.left() + 28.0, center.y),
                Align2::LEFT_CENTER,
                feature,
                FontId::new(13.5, family("Medium")),
                TEXT,
            );
            y += 28.0;
        }

        y += 18.0;
        caption(ui.painter(), pos2(rect.left(), y), "INSTALL LOCATION");
        y += 20.0;
        let browse_width = 96.0;
        let field = Rect::from_min_size(
            pos2(rect.left(), y),
            vec2(rect.width() - browse_width - 10.0, 40.0),
        );
        ui.painter().rect(
            field,
            10.0,
            FIELD,
            Stroke::new(1.0_f32, BORDER),
            StrokeKind::Inside,
        );
        ui.put(
            field.shrink2(vec2(12.0, 0.0)),
            TextEdit::singleline(&mut self.location)
                .frame(false)
                .font(FontId::new(13.0, family("Regular")))
                .text_color(TEXT)
                .vertical_align(Align::Center),
        );
        let browse = Rect::from_min_size(pos2(field.right() + 10.0, y), vec2(browse_width, 40.0));
        if pill(ui, browse, "Browse…", false, true) {
            let start = self.dir();
            let start = if start.exists() {
                start
            } else {
                start.parent().map(Path::to_path_buf).unwrap_or(start)
            };
            if let Some(folder) = rfd::FileDialog::new()
                .set_title("Choose where to install Vortex")
                .set_directory(&start)
                .pick_folder()
            {
                let folder = if folder.file_name().is_some_and(|name| name == "Vortex") {
                    folder
                } else {
                    folder.join("Vortex")
                };
                self.location = folder.display().to_string();
            }
        }
        y += 48.0;
        let needs = format!("Needs about {}", size(install::PAYLOAD_SIZE));
        let free = install::free_space(&self.dir())
            .map(|free| format!("  ·  {} free on this drive", size(free)))
            .unwrap_or_default();
        ui.painter().text(
            pos2(rect.left(), y),
            Align2::LEFT_TOP,
            format!("{needs}{free}"),
            FontId::new(12.0, family("Regular")),
            MUTED,
        );

        y += 30.0;
        for (label, value, id) in [
            (
                "Add a shortcut to the desktop",
                &mut self.desktop,
                "desktop",
            ),
            (
                "Add Vortex to the Start menu",
                &mut self.start_menu,
                "start",
            ),
            (
                "Open Vortex when Windows starts",
                &mut self.at_login,
                "login",
            ),
        ] {
            check(ui, pos2(rect.left(), y), label, value, id);
            y += 30.0;
        }

        if self.footer(ui, rect, "Cancel", action, false) {
            self.start(ui.ctx());
        }
    }

    fn choose_uninstall(&mut self, ui: &mut Ui, rect: Rect) {
        let subtitle = format!("Removes Vortex from {}.", self.location);
        let mut y = self.heading(ui, rect, "Uninstall Vortex", &subtitle) + 26.0;
        for line in [
            "The app, its shortcuts and its Apps & features entry go.",
            "Videos you downloaded stay in your Videos folder.",
        ] {
            ui.painter()
                .circle_filled(pos2(rect.left() + 4.0, y + 8.0), 2.5, MUTED);
            ui.painter().text(
                pos2(rect.left() + 16.0, y + 8.0),
                Align2::LEFT_CENTER,
                line,
                FontId::new(13.5, family("Medium")),
                TEXT,
            );
            y += 28.0;
        }
        y += 24.0;
        check(
            ui,
            pos2(rect.left(), y),
            "Also delete my profiles, watch history and settings",
            &mut self.remove_data,
            "data",
        );
        if self.busy {
            self.busy_notice(ui, rect, y + 48.0);
        }
        if self.footer(ui, rect, "Cancel", "Uninstall", true) {
            self.start(ui.ctx());
        }
    }

    fn busy_notice(&mut self, ui: &mut Ui, rect: Rect, top: f32) {
        let notice = Rect::from_min_size(pos2(rect.left(), top), vec2(rect.width(), 46.0));
        ui.painter().rect(
            notice,
            10.0,
            DANGER.gamma_multiply(0.14),
            Stroke::new(1.0_f32, DANGER.gamma_multiply(0.5)),
            StrokeKind::Inside,
        );
        ui.painter().text(
            pos2(notice.left() + 14.0, notice.center().y),
            Align2::LEFT_CENTER,
            "Vortex is open. Close it to continue.",
            FontId::new(13.0, family("Medium")),
            TEXT,
        );
        let button = Rect::from_min_size(
            pos2(notice.right() - 128.0, notice.top() + 7.0),
            vec2(120.0, 32.0),
        );
        if pill(ui, button, "Close Vortex", false, true) {
            install::close_app(&self.dir());
            self.busy = install::app_running(&self.dir());
        }
    }

    /// The Cancel and main buttons; true when the main one is clicked.
    fn footer(&self, ui: &mut Ui, rect: Rect, cancel: &str, action: &str, danger: bool) -> bool {
        let height = 46.0;
        let main = Rect::from_min_size(
            pos2(rect.right() - 168.0, rect.bottom() - height),
            vec2(168.0, height),
        );
        let secondary = Rect::from_min_size(
            pos2(main.left() - 12.0 - 104.0, main.top()),
            vec2(104.0, height),
        );
        if pill(ui, secondary, cancel, false, true) {
            ui.ctx().send_viewport_cmd(ViewportCommand::Close);
        }
        if danger {
            danger_pill(ui, main, action)
        } else {
            pill(ui, main, action, true, true)
        }
    }

    fn working(&self, ui: &mut Ui, rect: Rect, progress: &Shared) {
        let (fraction, step) = {
            let progress = progress.lock().unwrap();
            (progress.fraction, progress.step.clone())
        };
        let title = match self.mode {
            Mode::Install => "Installing Vortex",
            Mode::Update => "Updating Vortex",
            Mode::Uninstall => "Removing Vortex",
        };
        self.heading(ui, rect, title, "This only takes a few seconds.");
        let painter = ui.painter();
        let percent = format!("{}%", (fraction * 100.0).round() as u32);
        painter.text(
            pos2(rect.left() - 3.0, rect.top() + 150.0),
            Align2::LEFT_CENTER,
            percent,
            FontId::new(64.0, family("Bold")),
            TEXT,
        );
        let bar = Rect::from_min_size(
            pos2(rect.left(), rect.top() + 214.0),
            vec2(rect.width(), 8.0),
        );
        painter.rect_filled(bar, 4.0, FIELD_HOVER);
        let filled = Rect::from_min_size(
            bar.min,
            vec2(bar.width() * fraction.clamp(0.0, 1.0), bar.height()),
        );
        if filled.width() > 1.0 {
            horizontal_gradient(painter, filled, VIOLET, AMBER, 4.0);
        }
        painter.text(
            pos2(rect.left(), bar.bottom() + 18.0),
            Align2::LEFT_TOP,
            step,
            FontId::new(12.5, family("Regular")),
            MUTED,
        );
        ui.ctx().request_repaint();
    }

    fn done(&self, ui: &mut Ui, rect: Rect) {
        let dir = self.dir();
        let (title, subtitle) = match self.mode {
            Mode::Uninstall => (
                "Vortex is uninstalled",
                "Thanks for watching with Vortex.".to_owned(),
            ),
            mode => {
                let mut places = Vec::new();
                if self.start_menu {
                    places.push("the Start menu");
                }
                if self.desktop {
                    places.push("your desktop");
                }
                let found = if places.is_empty() {
                    format!("It's in {}.", dir.display())
                } else {
                    format!("Find it in {}.", places.join(" and on "))
                };
                (
                    if mode == Mode::Update {
                        "Vortex is up to date"
                    } else {
                        "Vortex is ready"
                    },
                    found,
                )
            }
        };
        self.heading(ui, rect, title, &subtitle);
        let center = pos2(rect.left() + 44.0, rect.top() + 170.0);
        glow(ui.painter(), center, 70.0, VIOLET.gamma_multiply(0.35));
        ui.painter().circle_filled(center, 34.0, TEXT);
        tick(ui.painter(), center, 15.0, Stroke::new(4.0_f32, INK));

        if self.mode == Mode::Uninstall {
            let main = Rect::from_min_size(
                pos2(rect.right() - 168.0, rect.bottom() - 46.0),
                vec2(168.0, 46.0),
            );
            if pill(ui, main, "Close", true, true) {
                ui.ctx().send_viewport_cmd(ViewportCommand::Close);
            }
        } else if self.footer(ui, rect, "Close", "Open Vortex", false) {
            install::launch(&dir);
            ui.ctx().send_viewport_cmd(ViewportCommand::Close);
        }
    }

    fn failed(&mut self, ui: &mut Ui, rect: Rect, error: &str) {
        let y = self.heading(
            ui,
            rect,
            "Something went wrong",
            "Nothing you had is lost. You can try again.",
        );
        let box_rect = Rect::from_min_size(pos2(rect.left(), y + 24.0), vec2(rect.width(), 96.0));
        ui.painter().rect(
            box_rect,
            10.0,
            FIELD,
            Stroke::new(1.0_f32, DANGER.gamma_multiply(0.5)),
            StrokeKind::Inside,
        );
        let galley = ui.painter().layout(
            error.to_owned(),
            FontId::new(13.0, family("Regular")),
            TEXT,
            box_rect.width() - 28.0,
        );
        ui.painter()
            .galley(box_rect.min + vec2(14.0, 14.0), galley, TEXT);
        if self.footer(ui, rect, "Close", "Try again", false) {
            self.screen = Screen::Choose;
            self.start(ui.ctx());
        }
    }
}

// --- Drawing helpers ---------------------------------------------------------------------

fn family(weight: &str) -> FontFamily {
    FontFamily::Name(format!("Inter {weight}").into())
}

fn fonts(ctx: &Context) {
    let mut fonts = FontDefinitions::default();
    for (weight, bytes) in [
        (
            "Regular",
            &include_bytes!("../../assets/Inter-Regular.ttf")[..],
        ),
        (
            "Medium",
            &include_bytes!("../../assets/Inter-Medium.ttf")[..],
        ),
        (
            "SemiBold",
            &include_bytes!("../../assets/Inter-SemiBold.ttf")[..],
        ),
        ("Bold", &include_bytes!("../../assets/Inter-Bold.ttf")[..]),
        (
            "ExtraBold",
            &include_bytes!("../../assets/Inter-ExtraBold.ttf")[..],
        ),
    ] {
        let name = format!("Inter {weight}");
        fonts
            .font_data
            .insert(name.clone(), FontData::from_static(bytes).into());
        let mut chain = vec![name.clone()];
        chain.extend(fonts.families[&FontFamily::Proportional].iter().cloned());
        fonts.families.insert(FontFamily::Name(name.into()), chain);
    }
    fonts
        .families
        .get_mut(&FontFamily::Proportional)
        .unwrap()
        .insert(0, "Inter Regular".into());
    ctx.set_fonts(fonts);
    ctx.style_mut(|style| {
        style.visuals = Visuals::dark();
        style.visuals.selection.bg_fill = VIOLET.gamma_multiply(0.6);
        style.visuals.text_cursor.stroke = Stroke::new(1.5_f32, TEXT);
        style.visuals.extreme_bg_color = FIELD;
    });
}

fn size(bytes: u64) -> String {
    let gb = bytes as f64 / 1_073_741_824.0;
    if gb >= 1.0 {
        format!("{gb:.1} GB")
    } else {
        format!("{} MB", (bytes as f64 / 1_048_576.0).ceil() as u64)
    }
}

fn caption(painter: &Painter, at: Pos2, text: &str) {
    painter.text(
        at,
        Align2::LEFT_TOP,
        text,
        FontId::new(11.0, family("SemiBold")),
        MUTED,
    );
}

/// A rounded button: white with dark text when `primary`, otherwise a quiet outline.
fn pill(ui: &mut Ui, rect: Rect, text: &str, primary: bool, enabled: bool) -> bool {
    let response = ui.interact(rect, Id::new(("pill", text)), Sense::click());
    let hovered = response.hovered() && enabled;
    let painter = ui.painter();
    let radius = rect.height() / 2.0;
    if primary {
        painter.rect_filled(
            rect,
            radius,
            if hovered {
                Color32::WHITE
            } else {
                TEXT.gamma_multiply(0.94)
            },
        );
    } else {
        painter.rect(
            rect,
            radius,
            if hovered { FIELD_HOVER } else { FIELD },
            Stroke::new(1.0_f32, BORDER),
            StrokeKind::Inside,
        );
    }
    painter.text(
        rect.center(),
        Align2::CENTER_CENTER,
        text,
        FontId::new(14.0, family("SemiBold")),
        if primary { INK } else { TEXT },
    );
    if hovered {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    response.clicked() && enabled
}

fn danger_pill(ui: &mut Ui, rect: Rect, text: &str) -> bool {
    let response = ui.interact(rect, Id::new(("danger", text)), Sense::click());
    let painter = ui.painter();
    painter.rect_filled(
        rect,
        rect.height() / 2.0,
        if response.hovered() {
            DANGER
        } else {
            DANGER.gamma_multiply(0.88)
        },
    );
    painter.text(
        rect.center(),
        Align2::CENTER_CENTER,
        text,
        FontId::new(14.0, family("SemiBold")),
        INK,
    );
    if response.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    response.clicked()
}

fn check(ui: &mut Ui, at: Pos2, label: &str, value: &mut bool, id: &str) {
    let galley =
        ui.painter()
            .layout_no_wrap(label.to_owned(), FontId::new(13.5, family("Medium")), TEXT);
    let rect = Rect::from_min_size(at, vec2(30.0 + galley.size().x, 22.0));
    let response = ui.interact(rect, Id::new(("check", id)), Sense::click());
    if response.clicked() {
        *value = !*value;
    }
    let box_rect = Rect::from_min_size(at + vec2(0.0, 1.0), vec2(20.0, 20.0));
    let painter = ui.painter();
    if *value {
        painter.rect_filled(box_rect, 6.0, TEXT);
        tick(painter, box_rect.center(), 5.5, Stroke::new(2.0_f32, INK));
    } else {
        painter.rect(
            box_rect,
            6.0,
            if response.hovered() {
                FIELD_HOVER
            } else {
                Color32::TRANSPARENT
            },
            Stroke::new(1.5_f32, if response.hovered() { SOFT } else { MUTED }),
            StrokeKind::Inside,
        );
    }
    painter.galley(
        pos2(at.x + 30.0, rect.center().y - galley.size().y / 2.0),
        galley,
        TEXT,
    );
    if response.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
}

fn tick(painter: &Painter, center: Pos2, size: f32, stroke: Stroke) {
    painter.line(
        vec![
            center + vec2(-size, 0.0),
            center + vec2(-size * 0.3, size * 0.7),
            center + vec2(size, -size * 0.75),
        ],
        stroke,
    );
}

fn tick_badge(painter: &Painter, center: Pos2) {
    painter.circle_filled(center, 9.0, Color32::from_white_alpha(22));
    tick(painter, center, 4.2, Stroke::new(1.8_f32, TEXT));
}

/// Fills `rect` with a four-corner gradient: top left, top right, bottom right, bottom left.
fn gradient(painter: &Painter, rect: Rect, colors: [Color32; 4]) {
    let mut mesh = Mesh::default();
    for (corner, color) in [
        rect.left_top(),
        rect.right_top(),
        rect.right_bottom(),
        rect.left_bottom(),
    ]
    .into_iter()
    .zip(colors)
    {
        mesh.colored_vertex(corner, color);
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    painter.add(mesh);
}

fn horizontal_gradient(painter: &Painter, rect: Rect, left: Color32, right: Color32, radius: f32) {
    // Round ends in the end colours, a gradient in between.
    let radius = radius.min(rect.width() / 2.0);
    painter.circle_filled(pos2(rect.left() + radius, rect.center().y), radius, left);
    painter.circle_filled(pos2(rect.right() - radius, rect.center().y), radius, right);
    let middle = Rect::from_min_max(
        pos2(rect.left() + radius, rect.top()),
        pos2(rect.right() - radius, rect.bottom()),
    );
    if middle.width() > 0.0 {
        gradient(painter, middle, [left, right, right, left]);
    }
}

/// A soft radial glow: `color` at the center fading to nothing at `radius`.
fn glow(painter: &Painter, center: Pos2, radius: f32, color: Color32) {
    let mut mesh = Mesh::default();
    mesh.colored_vertex(center, color);
    let steps = 64;
    for step in 0..=steps {
        let angle = step as f32 / steps as f32 * TAU;
        mesh.colored_vertex(
            center + radius * vec2(angle.cos(), angle.sin()),
            Color32::TRANSPARENT,
        );
    }
    for step in 0..steps {
        mesh.add_triangle(0, step + 1, step + 2);
    }
    painter.add(mesh);
}

/// A faint, slowly breathing light beam from the top-left corner towards the logo.
fn beam(painter: &Painter, rect: Rect, target: Pos2, time: f32) {
    let source = rect.left_top() + vec2(-30.0, -40.0);
    let direction = (target - source).normalized();
    let normal = vec2(-direction.y, direction.x);
    let reach = (target - source).length() + 140.0;
    let alpha = (14.0 + 6.0 * (time * 0.7).sin()) as u8;
    let mut mesh = Mesh::default();
    mesh.colored_vertex(source, Color32::from_white_alpha(alpha));
    mesh.colored_vertex(
        source + direction * reach + normal * 110.0,
        Color32::TRANSPARENT,
    );
    mesh.colored_vertex(
        source + direction * reach - normal * 110.0,
        Color32::TRANSPARENT,
    );
    mesh.add_triangle(0, 1, 2);
    painter.add(mesh);
}

/// A strip of film running sideways, its frames lit in the logo's colours.
fn film_strip(painter: &Painter, panel: Rect, top: f32, offset: f32) {
    let height = 62.0;
    let strip = Rect::from_min_size(
        pos2(panel.left() - 20.0, top),
        vec2(panel.width() + 40.0, height),
    );
    painter.rect_filled(strip, 0.0, Color32::from_rgba_unmultiplied(8, 6, 14, 200));
    let hole_pitch = 18.0;
    let shift = offset % hole_pitch;
    let mut x = strip.left() - shift;
    while x < strip.right() {
        for y in [strip.top() + 6.0, strip.bottom() - 12.0] {
            painter.rect_filled(
                Rect::from_min_size(pos2(x, y), vec2(9.0, 6.0)),
                1.5,
                Color32::from_white_alpha(34),
            );
        }
        x += hole_pitch;
    }
    let frame_pitch = 72.0;
    let shift = offset % frame_pitch;
    let index_base = (offset / frame_pitch).floor() as i32;
    let tints = [
        VIOLET,
        AMBER,
        Color32::from_rgb(0x5B, 0x6C, 0xF0),
        Color32::from_rgb(0xE0, 0x5A, 0x9A),
    ];
    let mut i = 0;
    let mut x = strip.left() - shift;
    while x < strip.right() {
        let frame = Rect::from_min_size(
            pos2(x + 4.0, strip.top() + 17.0),
            vec2(frame_pitch - 8.0, height - 34.0),
        );
        let tint = tints[(index_base + i).rem_euclid(tints.len() as i32) as usize];
        gradient(
            painter,
            frame,
            [
                tint.gamma_multiply(0.55),
                tint.gamma_multiply(0.25),
                Color32::from_black_alpha(80),
                tint.gamma_multiply(0.15),
            ],
        );
        // A tiny play mark in every other frame.
        if (index_base + i).rem_euclid(2) == 0 {
            let c = frame.center();
            painter.add(Shape::convex_polygon(
                vec![
                    c + vec2(-3.5, -5.0),
                    c + vec2(5.5, 0.0),
                    c + vec2(-3.5, 5.0),
                ],
                Color32::from_white_alpha(70),
                Stroke::NONE,
            ));
        }
        x += frame_pitch;
        i += 1;
    }
    // Fade the strip into the panel at both ends.
    let fade = 70.0;
    let bg = Color32::from_rgb(0x14, 0x0B, 0x26);
    gradient(
        painter,
        Rect::from_min_size(pos2(panel.left(), top), vec2(fade, height)),
        [bg, Color32::TRANSPARENT, Color32::TRANSPARENT, bg],
    );
    gradient(
        painter,
        Rect::from_min_size(pos2(panel.right() - fade, top), vec2(fade, height)),
        [Color32::TRANSPARENT, bg, bg, Color32::TRANSPARENT],
    );
}
