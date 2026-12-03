//! The painted pieces of the window: cards, the ON AIR button, status pills and the level
//! meter. The source visualizer has its own module, [`crate::visualizer`].

use eframe::egui::{
    self, Color32, Rect, RichText, Sense, Shadow, Shape, Stroke,
    epaint::{Mesh, RectShape, TessellationOptions, Tessellator},
};

use crate::audio::gain_to_decibels;
use crate::theme::{self, CARD_RADIUS, ELIXIR_GRADIENT, ON_AIR_GRADIENT, Palette, gradient_color};

const METER_FLOOR_DB: f32 = -60.0;
const METER_HEIGHT: f32 = 4.0;
/// The LIVE button and the visualizer beside it share this height.
pub const LIVE_ROW_HEIGHT: f32 = 72.0;
const CARD_PADDING: i8 = 16;

/// A rounded panel that groups one part of the window.
pub fn card<R>(ui: &mut egui::Ui, add_contents: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let palette = Palette::of(ui);
    egui::Frame::new()
        .fill(palette.card)
        .stroke(Stroke::new(1.0, palette.card_stroke))
        .corner_radius(CARD_RADIUS)
        .inner_margin(CARD_PADDING)
        .shadow(Shadow {
            offset: [0, 2],
            blur: 10,
            spread: 0,
            color: palette.shadow,
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add_contents(ui)
        })
        .inner
}

/// The frame of a modal dialog: a card raised over the dimmed window.
pub fn modal_frame(dark_mode: bool) -> egui::Frame {
    let palette = Palette::for_dark_mode(dark_mode);
    egui::Frame::new()
        .fill(palette.card)
        .stroke(Stroke::new(1.0, palette.card_stroke))
        .corner_radius(CARD_RADIUS)
        .inner_margin(20)
        .shadow(Shadow {
            offset: [0, 10],
            blur: 32,
            spread: 0,
            color: Color32::from_black_alpha(80),
        })
}

/// A card's small upper-case title, with room on the right for the card's own status or
/// buttons.
pub fn card_title(ui: &mut egui::Ui, title: &str, add_right: impl FnOnce(&mut egui::Ui)) {
    ui.horizontal(|ui| {
        let palette = Palette::of(ui);
        ui.label(
            RichText::new(title.to_uppercase())
                .font(theme::semibold_font(11.5))
                .color(palette.weak_text)
                .extra_letter_spacing(1.2),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), add_right);
    });
}

/// The mark and the wordmark: *Sound* in the text colour, *Mixir* in the Elixir gradient.
pub fn brand_header(ui: &mut egui::Ui, mark: Option<&egui::TextureHandle>) {
    if let Some(mark) = mark {
        ui.add(egui::Image::new(mark).fit_to_exact_size(egui::Vec2::splat(34.0)));
    }
    let palette = Palette::of(ui);
    let font = theme::display_font(24.0);
    let mut job = egui::text::LayoutJob::default();
    job.append("Sound", 0.0, text_format(font.clone(), palette.text));
    let mixir = "Mixir";
    let last = (mixir.chars().count() - 1) as f32;
    for (index, letter) in mixir.chars().enumerate() {
        let color = gradient_color(&ELIXIR_GRADIENT, index as f32 / last);
        job.append(&letter.to_string(), 0.0, text_format(font.clone(), color));
    }
    ui.label(job);
}

fn text_format(font_id: egui::FontId, color: Color32) -> egui::TextFormat {
    egui::TextFormat {
        font_id,
        color,
        ..Default::default()
    }
}

/// A rounded chip with a coloured dot, e.g. "● Live". Painted at its exact size, so it
/// looks the same in any layout direction.
pub fn status_pill(ui: &mut egui::Ui, color: Color32, text: &str) -> egui::Response {
    const PADDING_X: f32 = 10.0;
    const DOT_RADIUS: f32 = 3.5;
    const DOT_GAP: f32 = 6.0;
    const HEIGHT: f32 = 24.0;
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_owned(), theme::semibold_font(12.5), color);
    let width = PADDING_X + 2.0 * DOT_RADIUS + DOT_GAP + galley.size().x + PADDING_X;
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, HEIGHT), Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, HEIGHT / 2.0, color.gamma_multiply(0.14));
    let dot_center = egui::pos2(rect.left() + PADDING_X + DOT_RADIUS, rect.center().y);
    painter.circle_filled(dot_center, DOT_RADIUS, color);
    let text_left = dot_center.x + DOT_RADIUS + DOT_GAP;
    let text_top = rect.center().y - galley.size().y / 2.0;
    painter.galley(egui::pos2(text_left, text_top), galley, color);
    response
}

/// How serious a [`callout`] is.
#[derive(Clone, Copy)]
pub enum CalloutKind {
    Warning,
    Error,
}

/// A tinted banner for something that needs attention.
pub fn callout(ui: &mut egui::Ui, kind: CalloutKind, text: &str) {
    let palette = Palette::of(ui);
    let color = match kind {
        CalloutKind::Warning => palette.waiting,
        CalloutKind::Error => palette.error,
    };
    egui::Frame::new()
        .fill(color.gamma_multiply(0.1))
        .stroke(Stroke::new(1.0, color.gamma_multiply(0.35)))
        .corner_radius(10)
        .inner_margin(egui::Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_top(|ui| {
                ui.label(RichText::new(theme::icon::WARNING).color(color));
                ui.add(egui::Label::new(RichText::new(text).color(palette.text)).wrap());
            });
        });
}

/// A drop-down's chevron, matching the source picker's, in place of egui's triangle.
pub fn paint_chevron(
    ui: &egui::Ui,
    rect: Rect,
    visuals: &egui::style::WidgetVisuals,
    _is_open: bool,
) {
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        theme::icon::CHEVRON_DOWN,
        egui::FontId::proportional(11.0),
        visuals.fg_stroke.color,
    );
}

/// A frameless icon button, for secondary actions beside a card title.
pub fn quiet_icon_button(ui: &mut egui::Ui, icon: &str) -> egui::Response {
    let button = egui::Button::new(RichText::new(icon).size(13.0)).frame_when_inactive(false);
    add_square_button(ui, button, 26.0)
}

/// Adds an icon button as a square of `side` points. Icon glyphs are wide for their
/// size, so the usual button padding would stretch the square.
pub fn add_square_button(ui: &mut egui::Ui, button: egui::Button<'_>, side: f32) -> egui::Response {
    ui.scope(|ui| {
        ui.spacing_mut().button_padding = egui::vec2(4.0, 4.0);
        ui.add_sized(egui::Vec2::splat(side), button)
    })
    .inner
}

/// What the ON AIR button shows.
pub struct OnAirLook<'a> {
    pub on_air: bool,
    /// Whether the source is being captured, so pressing the button is heard.
    pub capturing: bool,
    pub caption: &'a str,
}

/// The one control people use mid-conversation, so it is the largest thing on screen.
pub fn on_air_button(ui: &mut egui::Ui, look: &OnAirLook<'_>) -> egui::Response {
    let palette = Palette::of(ui);
    let size = egui::vec2(ui.available_width(), LIVE_ROW_HEIGHT);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let painter = ui.painter();
    let radius = 12.0;
    let hover = if response.hovered() { 1.0 } else { 0.0 };
    let hover = ui.ctx().animate_value_with_time(response.id, hover, 0.12);

    let (title, title_color, caption_color) = if look.on_air {
        let glow = Shadow {
            offset: [0, 4],
            blur: 24,
            spread: 0,
            color: theme::ON_AIR_MAGENTA.gamma_multiply(0.35 + 0.15 * hover),
        };
        painter.add(glow.as_shape(rect, radius));
        paint_gradient(painter, rect, radius, &ON_AIR_GRADIENT);
        if hover > 0.0 {
            painter.rect_filled(rect, radius, Color32::WHITE.gamma_multiply(0.08 * hover));
        }
        ("LIVE", Color32::WHITE, Color32::WHITE.gamma_multiply(0.85))
    } else {
        let border = theme::MIX_VIOLET.gamma_multiply(0.35 + 0.4 * hover);
        painter.rect(
            rect,
            radius,
            palette.idle_button,
            Stroke::new(1.5, border),
            egui::StrokeKind::Inside,
        );
        let title_color = if look.capturing {
            palette.text
        } else {
            palette.weak_text
        };
        ("Go live", title_color, palette.weak_text)
    };

    let title_center = rect.center() - egui::vec2(0.0, 9.0);
    if look.on_air {
        paint_pulsing_dot(ui, title_center, title);
    }
    painter.text(
        title_center,
        egui::Align2::CENTER_CENTER,
        title,
        theme::display_font(26.0),
        title_color,
    );
    painter.text(
        rect.center() + egui::vec2(0.0, 17.0),
        egui::Align2::CENTER_CENTER,
        look.caption,
        egui::FontId::proportional(12.5),
        caption_color,
    );
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A white dot that breathes to the left of the title while on air.
fn paint_pulsing_dot(ui: &egui::Ui, title_center: egui::Pos2, title: &str) {
    let title_width = ui
        .painter()
        .layout_no_wrap(title.to_owned(), theme::display_font(26.0), Color32::WHITE)
        .size()
        .x;
    let time = ui.input(|input| input.time) as f32;
    let breath = 0.5 + 0.5 * (time * 3.0).sin();
    let center = title_center - egui::vec2(title_width / 2.0 + 16.0, 0.0);
    let painter = ui.painter();
    painter.circle_filled(
        center,
        5.0 + 3.0 * breath,
        Color32::WHITE.gamma_multiply(0.25),
    );
    painter.circle_filled(center, 5.0, Color32::WHITE);
}

/// Fills a rounded rectangle with a left-to-right gradient. egui has no gradient fill,
/// so this tessellates the shape in white and recolours each vertex by its position.
fn paint_gradient(painter: &egui::Painter, rect: Rect, radius: f32, stops: &[(f32, Color32)]) {
    let mut mesh = Mesh::default();
    let mut tessellator = Tessellator::new(
        painter.pixels_per_point(),
        TessellationOptions::default(),
        [1, 1],
        Vec::new(),
    );
    tessellator.tessellate_rect(&RectShape::filled(rect, radius, Color32::WHITE), &mut mesh);
    for vertex in &mut mesh.vertices {
        let along = (vertex.pos.x - rect.left()) / rect.width().max(1.0);
        // Anti-aliased edges are white with partial alpha: keep that coverage.
        let coverage = f32::from(vertex.color.a()) / 255.0;
        vertex.color = gradient_color(stops, along).gamma_multiply(coverage);
    }
    painter.add(Shape::mesh(mesh));
}

/// Maps a peak to 0..1 on a decibel scale, so quiet sound is still visible.
fn loudness_fraction(peak: f32) -> f32 {
    let decibels = gain_to_decibels(peak).max(METER_FLOOR_DB);
    (1.0 - decibels / METER_FLOOR_DB).clamp(0.0, 1.0)
}

/// A slim level meter in the Elixir gradient: the louder, the further it reaches toward
/// magenta. It turns the error colour near clipping.
pub fn level_meter(ui: &mut egui::Ui, peak: f32) {
    let palette = Palette::of(ui);
    let size = egui::vec2(ui.available_width(), METER_HEIGHT);
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    let radius = METER_HEIGHT / 2.0;
    let painter = ui.painter();
    painter.rect_filled(rect, radius, palette.inset);
    let decibels = gain_to_decibels(peak).max(METER_FLOOR_DB);
    let fraction = loudness_fraction(peak);
    if fraction > 0.0 {
        let mut filled = rect;
        filled.set_width(rect.width() * fraction);
        if decibels > -3.0 {
            painter.rect_filled(filled, radius, palette.error);
        } else {
            let reached = &[
                (0.0, ELIXIR_GRADIENT[0].1),
                (1.0, gradient_color(&ELIXIR_GRADIENT, fraction)),
            ];
            paint_gradient(painter, filled, radius, reached);
        }
    }
    let hint = if peak > 0.0 {
        format!("Source level: {decibels:.0} dB")
    } else {
        "Source level: silent".to_owned()
    };
    response.on_hover_text(hint);
}
