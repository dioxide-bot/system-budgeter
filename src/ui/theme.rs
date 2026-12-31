use eframe::egui::{
    self, Color32, FontFamily, FontId, Margin, Rounding, Stroke, TextStyle, Visuals,
};

// Core esports-grade dark obsidian & slate palette
pub const BG_BASE: Color32 = Color32::from_rgb(14, 17, 23); // #0E1117
pub const BG_SURFACE: Color32 = Color32::from_rgb(22, 27, 34); // #161B22
pub const BG_ELEVATED: Color32 = Color32::from_rgb(28, 34, 45); // #1C222D
pub const BG_INPUT: Color32 = Color32::from_rgb(11, 14, 20); // #0B0E14

pub const BORDER_SUBTLE: Color32 = Color32::from_rgb(38, 45, 58); // #262D3A
pub const BORDER_STRONG: Color32 = Color32::from_rgb(56, 67, 86); // #384356
/// Contrasting unfilled track color for sliders/checkboxes on both `BG_SURFACE` and `BG_ELEVATED`.
pub const SLIDER_RAIL_BG: Color32 = Color32::from_rgb(66, 80, 106); // #42506A

pub const TEXT_PRIMARY: Color32 = Color32::from_rgb(240, 244, 248); // #F0F4F8
pub const TEXT_SECONDARY: Color32 = Color32::from_rgb(148, 163, 184); // #94A3B8
pub const TEXT_MUTED: Color32 = Color32::from_rgb(100, 116, 139); // #64748B

// Tactical accents
pub const ACCENT_GAME: Color32 = Color32::from_rgb(255, 70, 85); // #FF4655 Valorant crimson-red
pub const ACCENT_SPOTIFY: Color32 = Color32::from_rgb(29, 185, 84); // #1DB954 Emerald
pub const ACCENT_DISCORD: Color32 = Color32::from_rgb(88, 101, 242); // #5865F2 Blurple
pub const ACCENT_AMBER: Color32 = Color32::from_rgb(245, 158, 11); // #F59E0B Warnings / System
pub const ACCENT_CYAN: Color32 = Color32::from_rgb(56, 189, 248); // #38BDF8 Free headroom
pub const ACCENT_VIOLET: Color32 = Color32::from_rgb(167, 139, 250); // #A78BFA Secondary app
pub const ACCENT_TEAL: Color32 = Color32::from_rgb(45, 212, 191); // #2DD4BF Tertiary app
pub const ACCENT_CORAL: Color32 = Color32::from_rgb(251, 146, 60); // #FB923C Quaternary app

pub const STATUS_OK: Color32 = Color32::from_rgb(34, 197, 94); // #22C55E
pub const STATUS_DANGER: Color32 = Color32::from_rgb(239, 68, 68); // #EF4444
pub const SYSTEM_OTHER: Color32 = Color32::from_rgb(71, 85, 105); // #475569

/// Returns a consistent tactical accent color for a managed background app.
pub fn app_accent_color(app_name: &str, exe_name: &str, fallback_index: usize) -> Color32 {
    let lower_name = app_name.to_ascii_lowercase();
    let lower_exe = exe_name.to_ascii_lowercase();

    if lower_name.contains("spotify") || lower_exe.contains("spotify") {
        return ACCENT_SPOTIFY;
    }
    if lower_name.contains("discord") || lower_exe.contains("discord") {
        return ACCENT_DISCORD;
    }
    if lower_name.contains("chrome")
        || lower_name.contains("browser")
        || lower_name.contains("edge")
        || lower_name.contains("firefox")
        || lower_exe.contains("chrome")
        || lower_exe.contains("msedge")
        || lower_exe.contains("firefox")
    {
        return ACCENT_AMBER;
    }
    if lower_name.contains("obs") || lower_exe.contains("obs") {
        return ACCENT_VIOLET;
    }

    const PALETTE: [Color32; 5] = [
        ACCENT_TEAL,
        ACCENT_VIOLET,
        ACCENT_CORAL,
        ACCENT_CYAN,
        ACCENT_SPOTIFY,
    ];
    PALETTE[fallback_index % PALETTE.len()]
}

/// Returns a tinted fill color with the given alpha channel (`0..=255`).
pub fn with_alpha(color: Color32, alpha: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), alpha)
}

/// Maps per-core CPU utilization (`0.0..=100.0`) to a heatmap accent:
/// cool slate (<20%) -> cyan (20–55%) -> amber (55–82%) -> crimson (82–100%).
pub fn core_usage_color(usage_pct: f32) -> Color32 {
    let pct = usage_pct.clamp(0.0, 100.0);
    if pct < 20.0 {
        lerp_color(SYSTEM_OTHER, ACCENT_CYAN, pct / 20.0 * 0.55)
    } else if pct < 55.0 {
        lerp_color(ACCENT_CYAN, ACCENT_TEAL, ((pct - 20.0) / 35.0) * 0.45)
    } else if pct < 82.0 {
        lerp_color(ACCENT_CYAN, ACCENT_AMBER, (pct - 55.0) / 27.0)
    } else {
        lerp_color(ACCENT_AMBER, ACCENT_GAME, (pct - 82.0) / 18.0)
    }
}

/// Returns the accent color associated with a `CoreRestrictionMode`.
pub fn mode_accent_color(mode: crate::models::CoreRestrictionMode) -> Color32 {
    match mode {
        crate::models::CoreRestrictionMode::CpuSet => ACCENT_CYAN,
        crate::models::CoreRestrictionMode::Affinity => ACCENT_AMBER,
        crate::models::CoreRestrictionMode::None => TEXT_MUTED,
    }
}

fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let r = (a.r() as f32 + (b.r() as f32 - a.r() as f32) * t).round() as u8;
    let g = (a.g() as f32 + (b.g() as f32 - a.g() as f32) * t).round() as u8;
    let bl = (a.b() as f32 + (b.b() as f32 - a.b() as f32) * t).round() as u8;
    Color32::from_rgb(r, g, bl)
}

/// Configures the global dark esports-grade egui theme once on startup.
pub fn apply_theme(ctx: &egui::Context) {
    let mut visuals = Visuals::dark();

    visuals.dark_mode = true;
    visuals.override_text_color = Some(TEXT_PRIMARY);
    visuals.panel_fill = BG_BASE;
    visuals.window_fill = BG_SURFACE;
    visuals.extreme_bg_color = BG_INPUT;
    visuals.faint_bg_color = BG_ELEVATED;
    visuals.code_bg_color = BG_INPUT;
    visuals.hyperlink_color = ACCENT_CYAN;
    visuals.warn_fg_color = ACCENT_AMBER;
    visuals.error_fg_color = STATUS_DANGER;

    visuals.window_rounding = Rounding::same(8.0);
    visuals.window_stroke = Stroke::new(1.0_f32, BORDER_STRONG);
    visuals.menu_rounding = Rounding::same(6.0);

    // Enable filled slider rails globally with a high-contrast tactical accent.
    visuals.slider_trailing_fill = true;
    visuals.handle_shape = egui::style::HandleShape::Circle;
    visuals.selection.bg_fill = Color32::from_rgb(36, 138, 196);
    visuals.selection.stroke = Stroke::new(1.0_f32, ACCENT_CYAN);

    // Widget states: keep `bg_fill` (slider rails, handles, checkboxes) clearly brighter than
    // both `BG_SURFACE` and `BG_ELEVATED`, while `weak_bg_fill` styles buttons & DragValue boxes.
    visuals.widgets.noninteractive.bg_fill = BG_SURFACE;
    visuals.widgets.noninteractive.weak_bg_fill = BG_SURFACE;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, BORDER_SUBTLE);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
    visuals.widgets.noninteractive.rounding = Rounding::same(6.0);

    visuals.widgets.inactive.bg_fill = SLIDER_RAIL_BG;
    visuals.widgets.inactive.weak_bg_fill = Color32::from_rgb(36, 44, 58);
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, BORDER_STRONG);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.75_f32, TEXT_PRIMARY);
    visuals.widgets.inactive.rounding = Rounding::same(5.0);

    visuals.widgets.hovered.bg_fill = Color32::from_rgb(84, 102, 134);
    visuals.widgets.hovered.weak_bg_fill = Color32::from_rgb(46, 56, 74);
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, ACCENT_CYAN);
    visuals.widgets.hovered.fg_stroke = Stroke::new(2.0_f32, Color32::WHITE);
    visuals.widgets.hovered.rounding = Rounding::same(5.0);

    visuals.widgets.active.bg_fill = ACCENT_CYAN;
    visuals.widgets.active.weak_bg_fill = Color32::from_rgb(54, 66, 88);
    visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, ACCENT_CYAN);
    visuals.widgets.active.fg_stroke = Stroke::new(2.0_f32, Color32::WHITE);
    visuals.widgets.active.rounding = Rounding::same(5.0);

    visuals.widgets.open.bg_fill = Color32::from_rgb(44, 54, 72);
    visuals.widgets.open.weak_bg_fill = Color32::from_rgb(44, 54, 72);
    visuals.widgets.open.bg_stroke = Stroke::new(1.0_f32, ACCENT_CYAN);
    visuals.widgets.open.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
    visuals.widgets.open.rounding = Rounding::same(5.0);

    ctx.set_visuals(visuals);

    let mut style = (*ctx.style()).clone();
    style.spacing.item_spacing = egui::vec2(8.0, 7.0);
    style.spacing.button_padding = egui::vec2(10.0, 5.0);
    style.spacing.window_margin = Margin::same(12.0);
    style.spacing.slider_width = 160.0;
    style.spacing.slider_rail_height = 8.0;
    style.spacing.combo_width = 140.0;
    style.spacing.scroll = egui::style::ScrollStyle::thin();

    style.text_styles = [
        (
            TextStyle::Heading,
            FontId::new(18.0, FontFamily::Proportional),
        ),
        (TextStyle::Body, FontId::new(13.5, FontFamily::Proportional)),
        (
            TextStyle::Monospace,
            FontId::new(12.0, FontFamily::Monospace),
        ),
        (
            TextStyle::Button,
            FontId::new(13.0, FontFamily::Proportional),
        ),
        (
            TextStyle::Small,
            FontId::new(11.5, FontFamily::Proportional),
        ),
    ]
    .into();

    ctx.set_style(style);
}

/// Renders an `egui::Slider` with guaranteed high-contrast rail, accent trailing fill,
/// crisp circular handle, and explicit track width so it is never hidden or clipped.
pub fn add_accent_slider(
    ui: &mut egui::Ui,
    slider: egui::Slider<'_>,
    accent: Color32,
    slider_width: f32,
) -> egui::Response {
    ui.scope(|ui| {
        ui.spacing_mut().slider_width = slider_width.max(100.0);
        ui.spacing_mut().slider_rail_height = 8.0;
        let visuals = ui.visuals_mut();
        visuals.slider_trailing_fill = true;
        visuals.selection.bg_fill = accent;
        visuals.widgets.inactive.bg_fill = SLIDER_RAIL_BG;
        visuals.widgets.inactive.fg_stroke = Stroke::new(1.75_f32, TEXT_PRIMARY);
        visuals.widgets.hovered.bg_fill = accent;
        visuals.widgets.hovered.fg_stroke = Stroke::new(2.0_f32, Color32::WHITE);
        visuals.widgets.active.bg_fill = Color32::WHITE;
        visuals.widgets.active.fg_stroke = Stroke::new(2.0_f32, accent);
        ui.add(
            slider
                .trailing_fill(true)
                .handle_shape(egui::style::HandleShape::Circle),
        )
    })
    .inner
}

/// Primary elevated slate card container (`#161B22` with crisp 1px `#262D3A` border).
pub fn card_frame() -> egui::Frame {
    egui::Frame::none()
        .fill(BG_SURFACE)
        .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
        .rounding(Rounding::same(8.0))
        .inner_margin(Margin::symmetric(14.0, 12.0))
}

/// Nested card/row container inside a primary card.
pub fn inner_card_frame() -> egui::Frame {
    egui::Frame::none()
        .fill(BG_ELEVATED)
        .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
        .rounding(Rounding::same(6.0))
        .inner_margin(Margin::symmetric(12.0, 10.0))
}

/// Subtle tinted banner frame for informational or warning callouts.
pub fn callout_frame(accent: Color32) -> egui::Frame {
    egui::Frame::none()
        .fill(with_alpha(accent, 18))
        .stroke(Stroke::new(1.0_f32, with_alpha(accent, 90)))
        .rounding(Rounding::same(7.0))
        .inner_margin(Margin::symmetric(12.0, 9.0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::CoreRestrictionMode;

    #[test]
    fn app_accent_colors_match_known_apps() {
        assert_eq!(
            app_accent_color("Spotify", "Spotify.exe", 0),
            ACCENT_SPOTIFY
        );
        assert_eq!(
            app_accent_color("Discord", "Discord.exe", 1),
            ACCENT_DISCORD
        );
        assert_eq!(app_accent_color("Browser", "chrome.exe", 2), ACCENT_AMBER);
        assert_eq!(
            app_accent_color("OBS Studio", "obs64.exe", 3),
            ACCENT_VIOLET
        );
    }

    #[test]
    fn with_alpha_applies_premultiplied_transparency() {
        let tinted = with_alpha(ACCENT_GAME, 42);
        assert_eq!(tinted.a(), 42);
        assert!(tinted.r() > 0 && tinted.r() < ACCENT_GAME.r());
    }

    #[test]
    fn core_usage_color_ramps_from_cool_to_hot() {
        let idle = core_usage_color(0.0);
        let peak = core_usage_color(100.0);
        assert_eq!(idle, SYSTEM_OTHER);
        assert_eq!(peak, ACCENT_GAME);
    }

    #[test]
    fn mode_accent_colors_distinguish_modes() {
        assert_eq!(mode_accent_color(CoreRestrictionMode::CpuSet), ACCENT_CYAN);
        assert_eq!(
            mode_accent_color(CoreRestrictionMode::Affinity),
            ACCENT_AMBER
        );
        assert_eq!(mode_accent_color(CoreRestrictionMode::None), TEXT_MUTED);
    }

    #[test]
    fn slider_theme_visuals_contrast_against_card_backgrounds() {
        let ctx = egui::Context::default();
        apply_theme(&ctx);
        let style = ctx.style();
        assert!(style.visuals.slider_trailing_fill);
        assert_ne!(style.visuals.widgets.inactive.bg_fill, BG_ELEVATED);
        assert_ne!(style.visuals.widgets.inactive.bg_fill, BG_SURFACE);
        assert!(style.spacing.slider_width >= 140.0);
        assert!(style.spacing.slider_rail_height >= 6.0);
    }
}
