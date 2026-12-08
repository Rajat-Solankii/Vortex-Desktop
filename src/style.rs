//! The Vortex app's look (its White theme): a near-black page, raised #1A1A1A surfaces,
//! #222222 cards, white primary buttons and accents.

use eframe::egui::{self, *};

/// The page (`#0D0D0D`), the app's background.
pub const BACKGROUND: Color32 = Color32::from_rgb(0x0D, 0x0D, 0x0D);
/// Raised surfaces such as sheets and cards (`#1A1A1A`).
pub const PANEL: Color32 = Color32::from_rgb(0x1A, 0x1A, 0x1A);
/// Posters and tiles before their artwork arrives (`#222222`).
pub const CARD: Color32 = Color32::from_rgb(0x22, 0x22, 0x22);
/// Hovered surfaces (`#2A2A2A`).
pub const HOVER: Color32 = Color32::from_rgb(0x2A, 0x2A, 0x2A);
/// Hairlines, the app's outline colour (`#252A2A`).
pub const BORDER: Color32 = Color32::from_rgb(0x25, 0x2A, 0x2A);
/// Body text (`#F5F7F8`).
pub const TEXT: Color32 = Color32::from_rgb(0xF5, 0xF7, 0xF8);
/// Muted text (`#969CA3`).
pub const MUTED: Color32 = Color32::from_rgb(0x96, 0x9C, 0xA3);
/// Secondary text (`#B8BEC5`).
pub const SOFT_TEXT: Color32 = Color32::from_rgb(0xB8, 0xBE, 0xC5);
/// Errors and destructive actions, the app's error colour (`#E36A8A`).
pub const DANGER: Color32 = Color32::from_rgb(0xE3, 0x6A, 0x8A);
/// IMDb yellow, which the app uses for ratings.
pub const RATING: Color32 = Color32::from_rgb(0xF5, 0xC5, 0x18);
/// The app's accent (its White theme): the play button and the timeline.
pub const ACCENT: Color32 = Color32::from_rgb(0xF5, 0xF5, 0xF5);
/// Text and icons on the accent.
pub const ON_ACCENT: Color32 = Color32::from_rgb(0x11, 0x11, 0x11);
/// Text on white buttons (`#111111`).
pub const INK: Color32 = Color32::from_rgb(0x11, 0x11, 0x11);
/// Secondary buttons: white at 10%.
pub const SECONDARY: Color32 = Color32::from_rgba_premultiplied(26, 26, 26, 26);
pub const SECONDARY_HOVER: Color32 = Color32::from_rgba_premultiplied(41, 41, 41, 41);

const REGULAR: &str = "Plus Jakarta Sans";
const MEDIUM: &str = "Plus Jakarta Sans Medium";
const SEMIBOLD: &str = "Plus Jakarta Sans SemiBold";
const BOLD: &str = "Plus Jakarta Sans Bold";
const EXTRABOLD: &str = "Plus Jakarta Sans ExtraBold";

pub fn medium(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(MEDIUM.into()))
}

pub fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(SEMIBOLD.into()))
}

pub fn strong(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(BOLD.into()))
}

pub fn display(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(EXTRABOLD.into()))
}

pub fn label(text: impl Into<String>, size: f32) -> RichText {
    RichText::new(text).font(strong(size)).color(TEXT)
}

pub fn muted(text: impl Into<String>) -> RichText {
    RichText::new(text).size(13.0).color(MUTED)
}

pub fn setup(ctx: &Context) {
    let mut fonts = FontDefinitions::default();
    for (name, bytes) in [
        (
            REGULAR,
            &include_bytes!("../assets/PlusJakartaSans-Regular.ttf")[..],
        ),
        (
            MEDIUM,
            &include_bytes!("../assets/PlusJakartaSans-Medium.ttf")[..],
        ),
        (
            SEMIBOLD,
            &include_bytes!("../assets/PlusJakartaSans-SemiBold.ttf")[..],
        ),
        (
            BOLD,
            &include_bytes!("../assets/PlusJakartaSans-Bold.ttf")[..],
        ),
        (
            EXTRABOLD,
            &include_bytes!("../assets/PlusJakartaSans-ExtraBold.ttf")[..],
        ),
    ] {
        fonts
            .font_data
            .insert(name.into(), FontData::from_static(bytes).into());
    }
    let proportional = fonts.families.entry(FontFamily::Proportional).or_default();
    proportional.insert(0, REGULAR.into());
    let fallback = proportional.clone();
    for name in [MEDIUM, SEMIBOLD, BOLD, EXTRABOLD] {
        let mut family = fallback.clone();
        family[0] = name.into();
        fonts.families.insert(FontFamily::Name(name.into()), family);
    }
    if let Some(bytes) = system_cjk_font() {
        fonts
            .font_data
            .insert("System CJK".into(), FontData::from_owned(bytes).into());
        for family in fonts.families.values_mut() {
            family.push("System CJK".into());
        }
    }
    ctx.set_fonts(fonts);

    let mut style = Style {
        visuals: Visuals::dark(),
        ..Default::default()
    };
    style.visuals.panel_fill = BACKGROUND;
    style.visuals.window_fill = PANEL;
    style.visuals.window_stroke = Stroke::new(1.0_f32, BORDER);
    style.visuals.window_corner_radius = CornerRadius::same(16);
    style.visuals.menu_corner_radius = CornerRadius::same(12);
    // Text fields: the page colour with a faint outline, as the website's inputs.
    style.visuals.extreme_bg_color = BACKGROUND;
    style.visuals.text_edit_bg_color = Some(BACKGROUND);
    style.visuals.faint_bg_color = PANEL;
    style.visuals.override_text_color = None;
    style.visuals.weak_text_color = Some(MUTED);
    style.visuals.hyperlink_color = TEXT;
    style.visuals.selection.bg_fill = Color32::from_rgb(0x40, 0x40, 0x40);
    style.visuals.selection.stroke = Stroke::new(1.0_f32, TEXT);
    for widget in [
        &mut style.visuals.widgets.noninteractive,
        &mut style.visuals.widgets.inactive,
        &mut style.visuals.widgets.hovered,
        &mut style.visuals.widgets.active,
        &mut style.visuals.widgets.open,
    ] {
        widget.corner_radius = CornerRadius::same(12);
        widget.bg_stroke = Stroke::NONE;
        widget.fg_stroke = Stroke::new(1.0_f32, TEXT);
        widget.expansion = 0.0;
    }
    style.visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, BORDER);
    style.visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, Color32::from_white_alpha(22));
    style.visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, Color32::from_white_alpha(60));
    style.visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, Color32::from_white_alpha(140));
    style.visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, TEXT);
    style.visuals.widgets.inactive.weak_bg_fill = SECONDARY;
    style.visuals.widgets.inactive.bg_fill = Color32::from_rgb(0x37, 0x37, 0x37);
    style.visuals.widgets.hovered.weak_bg_fill = SECONDARY_HOVER;
    style.visuals.widgets.hovered.bg_fill = Color32::from_rgb(0x50, 0x50, 0x50);
    style.visuals.widgets.active.weak_bg_fill = Color32::from_white_alpha(56);
    style.visuals.widgets.active.bg_fill = TEXT;
    style.visuals.widgets.open.weak_bg_fill = SECONDARY_HOVER;
    style.spacing.item_spacing = vec2(10.0, 9.0);
    style.spacing.button_padding = vec2(14.0, 8.0);
    style.spacing.interact_size.y = 34.0;
    style.spacing.scroll.bar_width = 7.0;
    style.spacing.scroll.floating_width = 7.0;
    style.spacing.scroll.dormant_handle_opacity = 0.6;
    style.text_styles.insert(TextStyle::Button, medium(14.0));
    style
        .text_styles
        .insert(TextStyle::Body, FontId::proportional(14.0));
    ctx.set_style(style);
}

/// A font for Chinese, Japanese and Korean titles from the system, where one is installed;
/// the website gets these from the browser's fonts.
fn system_cjk_font() -> Option<Vec<u8>> {
    const CANDIDATES: &[&str] = &[
        "/System/Library/Fonts/PingFang.ttc",
        "/System/Library/Fonts/Hiragino Sans GB.ttc",
        "/System/Library/Fonts/STHeiti Medium.ttc",
        "C:\\Windows\\Fonts\\msyh.ttc",
        "C:\\Windows\\Fonts\\YuGothM.ttc",
        "C:\\Windows\\Fonts\\malgun.ttf",
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/google-noto-cjk/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/truetype/droid/DroidSansFallbackFull.ttf",
        "/usr/share/fonts/truetype/wqy/wqy-microhei.ttc",
        "/usr/share/fonts/opentype/ipafont-gothic/ipag.ttf",
        "/usr/share/fonts/wenquanyi/wqy-microhei/wqy-microhei.ttc",
    ];
    CANDIDATES.iter().find_map(|path| std::fs::read(path).ok())
}

/// The website's large call-to-action button: white with dark text, or translucent white.
pub fn button(ui: &mut Ui, text: &str, primary: bool) -> Response {
    sized_button(ui, text, primary, vec2(0.0, 46.0), 16.0)
}

pub fn sized_button(ui: &mut Ui, text: &str, primary: bool, size: Vec2, font: f32) -> Response {
    let text = RichText::new(text)
        .font(semibold(font))
        .color(if primary { INK } else { TEXT });
    let response = ui.add(
        Button::new(text)
            .min_size(size)
            .corner_radius(12)
            .fill(if primary { TEXT } else { SECONDARY })
            .stroke(Stroke::NONE),
    );
    if response.hovered() {
        ui.painter().rect_filled(
            response.rect,
            12,
            if primary {
                Color32::from_black_alpha(18)
            } else {
                Color32::from_white_alpha(10)
            },
        );
    }
    response.on_hover_cursor(CursorIcon::PointingHand)
}

/// A rounded pill: white when active, translucent otherwise.
pub fn pill(ui: &mut Ui, text: &str, active: bool, height: f32, font: f32) -> Response {
    let text = RichText::new(text)
        .font(if active { semibold(font) } else { medium(font) })
        .color(if active { INK } else { SOFT_TEXT });
    ui.add(
        Button::new(text)
            .min_size(vec2(0.0, height))
            .corner_radius(CornerRadius::same((height / 2.0) as u8))
            .fill(if active { TEXT } else { SECONDARY })
            .stroke(Stroke::NONE),
    )
    .on_hover_cursor(CursorIcon::PointingHand)
}

/// Horizontal page padding, matching the website's `px-4 sm:px-6 lg:px-10`.
pub fn gutter(width: f32) -> i8 {
    if width >= 1000.0 {
        40
    } else if width >= 640.0 {
        24
    } else {
        16
    }
}

pub fn section_heading(ui: &mut Ui, text: &str, size: f32) {
    ui.label(
        RichText::new(text)
            .font(strong(size))
            .color(TEXT)
            .extra_letter_spacing(-0.3),
    );
}

/// A rounded `#16161d` card, as used for page headers and panels.
pub fn surface(radius: u8, padding: i8) -> Frame {
    Frame::new()
        .fill(PANEL)
        .stroke(Stroke::new(1.0_f32, Color32::from_white_alpha(10)))
        .corner_radius(radius)
        .inner_margin(padding)
}

pub fn cover(painter: &Painter, rect: Rect, image: &TextureHandle, radius: u8) {
    let source = image.size_vec2();
    let image_ratio = source.x / source.y;
    let target_ratio = rect.width() / rect.height();
    let uv_size = if image_ratio > target_ratio {
        vec2(target_ratio / image_ratio, 1.0)
    } else {
        vec2(1.0, image_ratio / target_ratio)
    };
    painter.add(
        egui::epaint::RectShape::filled(rect, radius, Color32::WHITE)
            .with_texture(image.id(), Rect::from_center_size(pos2(0.5, 0.5), uv_size)),
    );
}

/// A vertical or horizontal gradient: colors run clockwise from the top-left corner.
pub fn fade(painter: &Painter, rect: Rect, colors: [Color32; 4]) {
    let mut mesh = egui::Mesh::default();
    for (pos, color) in [
        rect.left_top(),
        rect.right_top(),
        rect.right_bottom(),
        rect.left_bottom(),
    ]
    .into_iter()
    .zip(colors)
    {
        mesh.colored_vertex(pos, color);
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    painter.add(Shape::mesh(mesh));
}

fn page_alpha(alpha: f32) -> Color32 {
    let [r, g, b, _] = BACKGROUND.to_array();
    Color32::from_rgba_unmultiplied(r, g, b, (alpha * 255.0) as u8)
}

/// The website hero's artwork treatment: dimmed artwork that fades into the page at the bottom.
pub fn backdrop(painter: &Painter, rect: Rect, art: Option<&TextureHandle>) {
    painter.rect_filled(rect, 0, BACKGROUND);
    if let Some(art) = art {
        cover(painter, rect, art, 0);
    }
    painter.rect_filled(rect, 0, Color32::from_black_alpha(56));
    let split = rect.top() + rect.height() * 0.45;
    fade(
        painter,
        Rect::from_min_max(rect.min, pos2(rect.right(), split)),
        [
            page_alpha(0.55),
            page_alpha(0.55),
            page_alpha(0.1),
            page_alpha(0.1),
        ],
    );
    fade(
        painter,
        Rect::from_min_max(pos2(rect.left(), split), rect.max),
        [page_alpha(0.1), page_alpha(0.1), BACKGROUND, BACKGROUND],
    );
}

/// A round translucent button with a chevron, like the website's carousel arrows.
pub fn round_arrow(ui: &mut Ui, size: f32, left: bool, enabled: bool, hint: &str) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(size, size), Sense::click());
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, enabled, hint));
    let hovered = enabled && (response.hovered() || response.has_focus());
    let painter = ui.painter();
    painter.circle(
        rect.center(),
        size / 2.0,
        if hovered { SECONDARY_HOVER } else { SECONDARY },
        Stroke::new(1.0_f32, Color32::from_white_alpha(14)),
    );
    chevron(
        painter,
        rect.center(),
        size * 0.13,
        left,
        if enabled {
            TEXT
        } else {
            Color32::from_white_alpha(70)
        },
    );
    enabled
        && response
            .on_hover_text(hint)
            .on_hover_cursor(CursorIcon::PointingHand)
            .clicked()
}

pub fn chevron(painter: &Painter, center: Pos2, size: f32, left: bool, color: Color32) {
    let direction = if left { 1.0 } else { -1.0 };
    let stroke = Stroke::new(1.8_f32, color);
    let tip = center - vec2(direction * size * 0.6, 0.0);
    painter.line_segment(
        [tip, tip + vec2(direction * size * 1.2, -size * 1.2)],
        stroke,
    );
    painter.line_segment(
        [tip, tip + vec2(direction * size * 1.2, size * 1.2)],
        stroke,
    );
}

/// A filled play triangle centred in `rect`.
pub fn play_icon(painter: &Painter, center: Pos2, size: f32, color: Color32) {
    painter.add(Shape::convex_polygon(
        vec![
            center + vec2(-size * 0.42, -size * 0.55),
            center + vec2(size * 0.58, 0.0),
            center + vec2(-size * 0.42, size * 0.55),
        ],
        color,
        Stroke::NONE,
    ));
}
