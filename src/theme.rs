//! The SoundMixir look: brand colours, Windows fonts and the icon glyphs, applied to
//! egui's light and dark styles. See `docs/brand.md`.

use std::sync::Arc;

use eframe::egui::{
    self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Shadow, Stroke,
    TextStyle, Theme, Visuals,
    epaint::text::{FontTweak, VariationCoords},
};

/// The mark, shown in the header and used as the window icon.
pub const MARK_PNG: &[u8] = include_bytes!("../assets/brand/soundmixir-mark-256.png");

pub const SIGNAL_CYAN: Color32 = Color32::from_rgb(0x22, 0xD3, 0xEE);
pub const MIX_VIOLET: Color32 = Color32::from_rgb(0x8B, 0x5C, 0xF6);
pub const ON_AIR_MAGENTA: Color32 = Color32::from_rgb(0xF0, 0x47, 0x9B);
const PAPER: Color32 = Color32::from_rgb(0xF5, 0xF3, 0xFF);

/// Cyan → violet → magenta, with violet at 55% as in the brand kit.
pub const ELIXIR_GRADIENT: [(f32, Color32); 3] = [
    (0.0, SIGNAL_CYAN),
    (0.55, MIX_VIOLET),
    (1.0, ON_AIR_MAGENTA),
];
pub const ON_AIR_GRADIENT: [(f32, Color32); 2] = [(0.0, ON_AIR_MAGENTA), (1.0, MIX_VIOLET)];
pub const IDLE_GRADIENT: [(f32, Color32); 2] = [(0.0, SIGNAL_CYAN), (1.0, MIX_VIOLET)];

pub const CARD_RADIUS: u8 = 14;
pub const CONTROL_RADIUS: u8 = 8;

/// Glyphs from Segoe Fluent Icons (Windows 11) or Segoe MDL2 Assets (Windows 10), which
/// share code points.
pub mod icon {
    pub const REFRESH: &str = "\u{E72C}";
    pub const MICROPHONE: &str = "\u{E720}";
    pub const MICROPHONE_OFF: &str = "\u{EC54}";
    pub const VOLUME: &str = "\u{E767}";
    pub const SETTINGS: &str = "\u{E713}";
    pub const SUN: &str = "\u{E706}";
    pub const MOON: &str = "\u{E708}";
    pub const MONITOR: &str = "\u{E7F4}";
    pub const CLOSE: &str = "\u{E711}";
    pub const CHEVRON_DOWN: &str = "\u{E70D}";
    pub const WARNING: &str = "\u{E7BA}";
    pub const SHIELD: &str = "\u{EA18}";
}

/// Colours that depend on light or dark mode, beyond what egui's [`Visuals`] holds.
pub struct Palette {
    pub page: Color32,
    pub card: Color32,
    pub card_stroke: Color32,
    /// Sunken areas inside a card: the visualizer and the meter track.
    pub inset: Color32,
    pub text: Color32,
    pub weak_text: Color32,
    pub accent: Color32,
    pub live: Color32,
    pub waiting: Color32,
    pub error: Color32,
    /// The ON AIR button while off air.
    pub idle_button: Color32,
    pub shadow: Color32,
}

const DARK: Palette = Palette {
    page: Color32::from_rgb(0x0B, 0x0A, 0x1F),
    card: Color32::from_rgb(0x15, 0x12, 0x33),
    card_stroke: Color32::from_rgb(0x26, 0x20, 0x52),
    inset: Color32::from_rgb(0x0D, 0x0B, 0x24),
    text: PAPER,
    weak_text: Color32::from_rgb(0xA3, 0x9E, 0xC9),
    accent: Color32::from_rgb(0xA7, 0x85, 0xFA),
    live: Color32::from_rgb(0x34, 0xD3, 0x99),
    waiting: Color32::from_rgb(0xFB, 0xBF, 0x24),
    error: Color32::from_rgb(0xFB, 0x71, 0x85),
    idle_button: Color32::from_rgb(0x1F, 0x1A, 0x48),
    shadow: Color32::from_black_alpha(90),
};

const LIGHT: Palette = Palette {
    page: PAPER,
    card: Color32::WHITE,
    card_stroke: Color32::from_rgb(0xE5, 0xE0, 0xF8),
    inset: Color32::from_rgb(0xF3, 0xF0, 0xFD),
    text: Color32::from_rgb(0x1A, 0x16, 0x40),
    weak_text: Color32::from_rgb(0x6B, 0x67, 0x90),
    accent: Color32::from_rgb(0x6D, 0x28, 0xD9),
    live: Color32::from_rgb(0x05, 0x96, 0x69),
    waiting: Color32::from_rgb(0xB4, 0x53, 0x09),
    error: Color32::from_rgb(0xE1, 0x1D, 0x48),
    idle_button: Color32::from_rgb(0xEF, 0xEB, 0xFE),
    shadow: Color32::from_rgba_unmultiplied_const(0x3B, 0x2A, 0x8C, 18),
};

impl Palette {
    pub fn of(ui: &egui::Ui) -> &'static Palette {
        Self::for_dark_mode(ui.visuals().dark_mode)
    }

    pub fn for_dark_mode(dark_mode: bool) -> &'static Palette {
        if dark_mode { &DARK } else { &LIGHT }
    }
}

/// The colour `along` (0..1) a gradient given as `(position, colour)` stops.
pub fn gradient_color(stops: &[(f32, Color32)], along: f32) -> Color32 {
    let along = along.clamp(0.0, 1.0);
    let Some(&(_, first)) = stops.first() else {
        return Color32::TRANSPARENT;
    };
    stops
        .windows(2)
        .find(|pair| along <= pair[1].0)
        .map_or_else(
            || stops.last().map_or(first, |&(_, last)| last),
            |pair| {
                let [(start, from), (end, to)] = [pair[0], pair[1]];
                let span = (end - start).max(f32::EPSILON);
                from.lerp_to_gamma(to, (along - start) / span)
            },
        )
}

pub fn display_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(DISPLAY_FAMILY.into()))
}

pub fn semibold_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(SEMIBOLD_FAMILY.into()))
}

pub fn install(context: &egui::Context) {
    context.set_fonts(font_definitions());
    for theme in [Theme::Dark, Theme::Light] {
        context.set_visuals_of(theme, brand_visuals(theme));
        context.style_mut_of(theme, apply_spacing_and_text);
    }
}

const DISPLAY_FAMILY: &str = "display";
const SEMIBOLD_FAMILY: &str = "semibold";
const FONT_FOLDER: &str = r"C:\Windows\Fonts";

/// Segoe UI for text and Bahnschrift Bold for the wordmark, as the brand kit specifies.
/// They ship with Windows, so they are read from the system rather than bundled; any that
/// is missing falls back to egui's built-in font.
fn font_definitions() -> FontDefinitions {
    let mut definitions = FontDefinitions::default();
    let builtin_proportional = definitions.families[&FontFamily::Proportional].clone();
    let chain_for = |primary: Option<String>| -> Vec<String> {
        primary
            .into_iter()
            .chain(builtin_proportional.iter().cloned())
            .collect()
    };
    let regular = load_font(&mut definitions, "segoe-ui", &["segoeui.ttf"], None);
    let semibold = load_font(
        &mut definitions,
        "segoe-ui-semibold",
        &["seguisb.ttf"],
        None,
    );
    let bold_weight = VariationCoords::new([("wght", 700.0)]);
    let display = load_font(
        &mut definitions,
        "bahnschrift-bold",
        &["bahnschrift.ttf"],
        Some(bold_weight),
    );
    let icons = load_font(
        &mut definitions,
        "segoe-icons",
        &["SegoeIcons.ttf", "segmdl2.ttf"],
        None,
    );

    let mut proportional = chain_for(regular.clone());
    let mut semibold_chain = chain_for(semibold.or(regular.clone()));
    let mut display_chain = chain_for(display.or(regular));
    for chain in [&mut proportional, &mut semibold_chain, &mut display_chain] {
        chain.extend(icons.clone());
    }
    definitions
        .families
        .insert(FontFamily::Proportional, proportional);
    definitions
        .families
        .insert(FontFamily::Name(SEMIBOLD_FAMILY.into()), semibold_chain);
    definitions
        .families
        .insert(FontFamily::Name(DISPLAY_FAMILY.into()), display_chain);
    definitions
}

/// Adds the first of `file_names` that exists, and returns the name it was added under.
fn load_font(
    definitions: &mut FontDefinitions,
    name: &str,
    file_names: &[&str],
    coords: Option<VariationCoords>,
) -> Option<String> {
    let bytes = file_names
        .iter()
        .find_map(|file| std::fs::read(std::path::Path::new(FONT_FOLDER).join(file)).ok());
    let Some(bytes) = bytes else {
        log::warn!("none of {file_names:?} found; using the built-in font instead");
        return None;
    };
    let mut data = FontData::from_owned(bytes);
    if let Some(coords) = coords {
        data = data.tweak(FontTweak {
            coords,
            ..FontTweak::default()
        });
    }
    definitions
        .font_data
        .insert(name.to_owned(), Arc::new(data));
    Some(name.to_owned())
}

fn brand_visuals(theme: Theme) -> Visuals {
    let dark_mode = theme == Theme::Dark;
    let palette = Palette::for_dark_mode(dark_mode);
    let mut visuals = if dark_mode {
        Visuals::dark()
    } else {
        Visuals::light()
    };
    visuals.panel_fill = palette.page;
    visuals.window_fill = palette.card;
    visuals.faint_bg_color = palette.inset;
    visuals.extreme_bg_color = palette.inset;
    visuals.text_edit_bg_color = Some(palette.inset);
    visuals.window_stroke = Stroke::new(1.0, palette.card_stroke);
    visuals.window_corner_radius = CornerRadius::same(CARD_RADIUS);
    visuals.menu_corner_radius = CornerRadius::same(10);
    visuals.popup_shadow = Shadow {
        offset: [0, 6],
        blur: 18,
        spread: 0,
        color: palette.shadow,
    };
    visuals.hyperlink_color = palette.accent;
    visuals.warn_fg_color = palette.waiting;
    visuals.error_fg_color = palette.error;
    visuals.selection.bg_fill = MIX_VIOLET;
    visuals.selection.stroke = Stroke::new(1.5, PAPER);
    visuals.slider_trailing_fill = true;
    visuals.collapsing_header_frame = false;
    visuals.indent_has_left_vline = false;

    let control = if dark_mode {
        [
            Color32::from_rgb(0x22, 0x1D, 0x4D),
            Color32::from_rgb(0x2D, 0x26, 0x63),
            Color32::from_rgb(0x37, 0x2E, 0x78),
        ]
    } else {
        [
            Color32::from_rgb(0xEF, 0xEB, 0xFE),
            Color32::from_rgb(0xE4, 0xDD, 0xFD),
            Color32::from_rgb(0xD7, 0xCD, 0xFB),
        ]
    };
    let widgets = &mut visuals.widgets;
    widgets.noninteractive.bg_stroke = Stroke::new(1.0, palette.card_stroke);
    widgets.noninteractive.fg_stroke = Stroke::new(1.0, palette.text);
    widgets.noninteractive.bg_fill = palette.card;
    let states = [
        (&mut widgets.inactive, control[0]),
        (&mut widgets.hovered, control[1]),
        (&mut widgets.active, control[2]),
        (&mut widgets.open, control[1]),
    ];
    for (state, fill) in states {
        state.weak_bg_fill = fill;
        state.bg_fill = fill;
        state.bg_stroke = Stroke::NONE;
        state.fg_stroke = Stroke::new(1.5, palette.text);
        state.corner_radius = CornerRadius::same(CONTROL_RADIUS);
        state.expansion = 0.0;
    }
    widgets.hovered.bg_stroke = Stroke::new(1.0, MIX_VIOLET.gamma_multiply(0.5));
    widgets.active.bg_stroke = Stroke::new(1.0, MIX_VIOLET);
    // Unfilled slider track and the empty half of checkboxes.
    widgets.inactive.bg_fill = if dark_mode {
        Color32::from_rgb(0x2D, 0x26, 0x63)
    } else {
        Color32::from_rgb(0xDD, 0xD5, 0xFA)
    };
    visuals.weak_text_color = Some(palette.weak_text);
    visuals
}

fn apply_spacing_and_text(style: &mut egui::Style) {
    style.spacing.item_spacing = egui::vec2(8.0, 8.0);
    style.spacing.button_padding = egui::vec2(12.0, 6.0);
    style.spacing.interact_size.y = 32.0;
    style.spacing.combo_height = 420.0;
    style.spacing.indent = 0.0;
    style.text_styles = [
        (TextStyle::Heading, FontId::proportional(20.0)),
        (TextStyle::Body, FontId::proportional(14.5)),
        (TextStyle::Button, FontId::proportional(14.5)),
        (TextStyle::Monospace, FontId::monospace(13.0)),
        (TextStyle::Small, FontId::proportional(12.0)),
    ]
    .into();
}

#[cfg(test)]
mod tests {
    use super::*;

    const BLACK_TO_WHITE: [(f32, Color32); 2] = [(0.0, Color32::BLACK), (1.0, Color32::WHITE)];

    #[test]
    fn gradient_color_returns_the_end_stops_at_the_ends() {
        assert_eq!(gradient_color(&BLACK_TO_WHITE, 0.0), Color32::BLACK);
        assert_eq!(gradient_color(&BLACK_TO_WHITE, 1.0), Color32::WHITE);
    }

    #[test]
    fn gradient_color_clamps_outside_the_range() {
        assert_eq!(gradient_color(&BLACK_TO_WHITE, -1.0), Color32::BLACK);
        assert_eq!(gradient_color(&BLACK_TO_WHITE, 2.0), Color32::WHITE);
    }

    #[test]
    fn gradient_color_hits_a_middle_stop_exactly() {
        assert_eq!(gradient_color(&ELIXIR_GRADIENT, 0.55), MIX_VIOLET);
    }
}
