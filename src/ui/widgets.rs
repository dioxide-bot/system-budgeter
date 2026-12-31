use std::collections::{BTreeMap, HashMap};

use eframe::egui::{
    self, Align2, Color32, FontId, Key, Pos2, Rect, RichText, Rounding, Sense, Stroke, Vec2,
};

use crate::branding;
use crate::models::{AppStatusKind, CorePartition, CoreRestrictionMode, CpuCoreInfo, CpuTopology};
use crate::ui::theme;

/// Renders the crisp vector **System Budgeter** logo mark at `size x size` points:
/// rounded dark obsidian tile with slate border, 3 recessed meter tracks, 3 colored
/// resource budget bars (crimson, emerald, blurple), and the tactical cyan accent dot.
/// Coordinates match the canonical 256×256 SVG specification in `crate::branding`.
pub fn draw_brand_logo(ui: &mut egui::Ui, size: f32) {
    let side = size.max(8.0);
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(side), Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }

    let painter = ui.painter();
    let s = side / 256.0;
    let rgb = |c: [u8; 3]| Color32::from_rgb(c[0], c[1], c[2]);
    let uv_rect = |x0: f32, y0: f32, x1: f32, y1: f32| {
        Rect::from_min_max(
            Pos2::new(rect.left() + x0 * s, rect.top() + y0 * s),
            Pos2::new(rect.left() + x1 * s, rect.top() + y1 * s),
        )
    };

    // Outer rounded dark obsidian tile + slate border (14..242, rx=48, stroke=8).
    let tile_rect = uv_rect(14.0, 14.0, 242.0, 242.0);
    let tile_rounding = Rounding::same(48.0 * s);
    painter.rect_filled(tile_rect, tile_rounding, rgb(branding::COLOR_TILE_BG));
    painter.rect_stroke(
        tile_rect,
        tile_rounding,
        Stroke::new((8.0 * s).max(1.0), rgb(branding::COLOR_TILE_BORDER)),
    );

    // 3 recessed horizontal meter tracks (x=38..218, h=36, rx=18).
    let bar_rounding = Rounding::same(18.0 * s);
    let track_color = rgb(branding::COLOR_TRACK);
    for (y0, y1) in [(50.0, 86.0), (110.0, 146.0), (170.0, 206.0)] {
        painter.rect_filled(uv_rect(38.0, y0, 218.0, y1), bar_rounding, track_color);
    }

    // Row 1: Crimson game budget bar (38..168, 50..86) + cyan indicator dot (cx=200, cy=68, r=16).
    painter.rect_filled(
        uv_rect(38.0, 50.0, 168.0, 86.0),
        bar_rounding,
        rgb(branding::COLOR_BAR_GAME),
    );
    painter.circle_filled(
        Pos2::new(rect.left() + 200.0 * s, rect.top() + 68.0 * s),
        (16.0 * s).max(1.0),
        rgb(branding::COLOR_ACCENT_DOT),
    );

    // Row 2: Emerald media budget bar (38..126, 110..146).
    painter.rect_filled(
        uv_rect(38.0, 110.0, 126.0, 146.0),
        bar_rounding,
        rgb(branding::COLOR_BAR_MEDIA),
    );

    // Row 3: Blurple comms budget bar (38..110, 170..206).
    painter.rect_filled(
        uv_rect(38.0, 170.0, 110.0, 206.0),
        bar_rounding,
        rgb(branding::COLOR_BAR_COMMS),
    );
}

/// Segment specification for the custom stacked resource allocation bar.
#[derive(Clone, Debug)]
pub struct BarSegment {
    pub label: String,
    pub pct: f32,
    pub color: Color32,
    pub detail: String,
    pub is_budget_headroom: bool,
}

/// Optional vertical target marker drawn across a stacked bar (e.g. 45% active budget cap).
#[derive(Clone, Debug)]
pub struct BarMarker {
    pub pct: f32,
    pub label: String,
    pub color: Color32,
}

/// Compact pill badge with subtle tinted fill and crisp 1px border.
pub fn status_pill(ui: &mut egui::Ui, text: &str, accent: Color32, tooltip: Option<&str>) {
    let response = egui::Frame::none()
        .fill(theme::with_alpha(accent, 28))
        .stroke(Stroke::new(1.0_f32, theme::with_alpha(accent, 130)))
        .rounding(Rounding::same(12.0))
        .inner_margin(egui::Margin::symmetric(9.0, 3.0))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 5.0;
                let (dot_rect, _) = ui.allocate_exact_size(Vec2::splat(6.0), Sense::hover());
                ui.painter().circle_filled(dot_rect.center(), 3.0, accent);
                ui.label(RichText::new(text).size(11.5).strong().color(accent));
            });
        })
        .response;

    if let Some(tip) = tooltip {
        response.on_hover_text(tip);
    }
}

/// Normalizes `-0.0`, negative values, and `NaN` to `+0.0` so UI readouts never display `-0.0%`.
pub fn sanitize_non_negative_f32(val: f32) -> f32 {
    if !val.is_finite() || val <= 0.0 {
        0.0
    } else {
        val
    }
}

/// Clamps a percentage to `[0.0, 100.0]` and normalizes `-0.0` / `NaN` to `+0.0`.
pub fn sanitize_pct(val: f32) -> f32 {
    if !val.is_finite() || val <= 0.0 {
        0.0
    } else if val >= 100.0 {
        100.0
    } else {
        val
    }
}

/// Renders an application runtime status badge (`Active`, `Enforced`, `Trimmed / Capped`, `Idle`, `Access Denied`).
pub fn app_status_badge(ui: &mut egui::Ui, status: AppStatusKind, notes: &str) {
    let (label, color) = match status {
        AppStatusKind::ProtectedGame => ("Active", theme::ACCENT_CYAN),
        AppStatusKind::Enforced => ("Enforced", theme::STATUS_OK),
        AppStatusKind::Throttled => ("Trimmed / Capped", theme::ACCENT_AMBER),
        AppStatusKind::Idle => ("Idle", theme::TEXT_MUTED),
        AppStatusKind::AccessDenied => ("Access Denied", theme::STATUS_DANGER),
    };

    let tooltip = if notes.trim().is_empty() {
        None
    } else {
        Some(notes)
    };
    status_pill(ui, label, color, tooltip);
}

/// Clean tactical section header with optional right-aligned hint text.
pub fn section_header(ui: &mut egui::Ui, title: &str, right_hint: Option<&str>) {
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(title)
                .size(14.5)
                .strong()
                .color(theme::TEXT_PRIMARY),
        );
        if let Some(hint) = right_hint {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(RichText::new(hint).size(11.5).color(theme::TEXT_MUTED));
            });
        }
    });
}

/// Compact KPI metric tile with a sharp left accent strip.
pub fn metric_tile(ui: &mut egui::Ui, label: &str, value: &str, subtext: &str, accent: Color32) {
    let frame_resp = theme::inner_card_frame().show(ui, |ui| {
        ui.set_min_height(56.0);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.label(
                RichText::new(label)
                    .size(11.0)
                    .strong()
                    .color(theme::TEXT_MUTED),
            );
            ui.label(
                RichText::new(value)
                    .size(18.0)
                    .strong()
                    .color(theme::TEXT_PRIMARY),
            );
            ui.label(
                RichText::new(subtext)
                    .size(11.5)
                    .color(theme::TEXT_SECONDARY),
            );
        });
    });

    // Draw crisp 3px left accent strip inside the tile border
    let rect = frame_resp.response.rect;
    let strip = Rect::from_min_max(
        Pos2::new(rect.left() + 1.0, rect.top() + 6.0),
        Pos2::new(rect.left() + 4.0, rect.bottom() - 6.0),
    );
    ui.painter().rect_filled(strip, Rounding::same(2.0), accent);
}

/// Custom egui Painter toggle switch for boolean controls (EcoQoS, Core Pin, Trim WS, etc.).
pub fn toggle_switch(ui: &mut egui::Ui, on: &mut bool) -> egui::Response {
    let desired_size = Vec2::new(34.0, 18.0);
    let (rect, mut response) = ui.allocate_exact_size(desired_size, Sense::click());
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }

    if ui.is_rect_visible(rect) {
        let how_on = ui.ctx().animate_bool_responsive(response.id, *on);
        let radius = rect.height() * 0.5;
        let bg_color = if *on {
            theme::with_alpha(theme::ACCENT_CYAN, 190)
        } else {
            theme::BG_INPUT
        };
        let border_color = if response.hovered() || *on {
            theme::ACCENT_CYAN
        } else {
            theme::BORDER_STRONG
        };

        ui.painter()
            .rect_filled(rect, Rounding::same(radius), bg_color);
        ui.painter().rect_stroke(
            rect,
            Rounding::same(radius),
            Stroke::new(1.0_f32, border_color),
        );

        let circle_x = egui::lerp((rect.left() + radius)..=(rect.right() - radius), how_on);
        let center = Pos2::new(circle_x, rect.center().y);
        let knob_color = if *on {
            theme::BG_BASE
        } else {
            theme::TEXT_SECONDARY
        };
        ui.painter().circle_filled(center, radius - 3.0, knob_color);
    }

    response
}

/// Custom egui Painter horizontal stacked allocation bar (0%..=100%) with segment labels,
/// hover tooltips, target boundary markers, and a clean legend strip.
pub fn draw_stacked_allocation_bar(
    ui: &mut egui::Ui,
    title: &str,
    right_summary: &str,
    segments: &[BarSegment],
    markers: &[BarMarker],
) {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 6.0;

        ui.horizontal(|ui| {
            ui.label(
                RichText::new(title)
                    .size(13.0)
                    .strong()
                    .color(theme::TEXT_PRIMARY),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    RichText::new(right_summary)
                        .size(12.0)
                        .monospace()
                        .color(theme::TEXT_SECONDARY),
                );
            });
        });

        let bar_height = 28.0;
        let marker_headroom = if markers.is_empty() { 0.0 } else { 14.0 };
        let available_width = ui.available_width().max(200.0);
        let (outer_rect, response) = ui.allocate_exact_size(
            Vec2::new(available_width, bar_height + marker_headroom),
            Sense::hover(),
        );

        let bar_rect = Rect::from_min_max(
            Pos2::new(outer_rect.left(), outer_rect.top() + marker_headroom),
            outer_rect.max,
        );

        let painter = ui.painter();
        let rounding = Rounding::same(6.0);

        // Track background (represents Free Headroom)
        painter.rect_filled(bar_rect, rounding, theme::BG_INPUT);

        // Subtle cyan-tinted grid ticks at 25%, 50%, 75%
        for tick in [25.0_f32, 50.0, 75.0] {
            let x = bar_rect.left() + bar_rect.width() * (tick / 100.0);
            painter.line_segment(
                [
                    Pos2::new(x, bar_rect.top() + 2.0),
                    Pos2::new(x, bar_rect.bottom() - 2.0),
                ],
                Stroke::new(1.0_f32, theme::with_alpha(theme::BORDER_SUBTLE, 140)),
            );
        }

        // Draw each segment in order, clamping cumulative width to 100%
        let mut cursor_pct: f32 = 0.0;
        let mut hovered_tooltip: Option<String> = None;
        let pointer_pos = response.hover_pos();

        for (idx, seg) in segments.iter().enumerate() {
            let clamped_pct = seg.pct.clamp(0.0, (100.0 - cursor_pct).max(0.0));
            if clamped_pct <= 0.05 {
                continue;
            }

            let x0 = bar_rect.left() + bar_rect.width() * (cursor_pct / 100.0);
            let x1 = bar_rect.left() + bar_rect.width() * ((cursor_pct + clamped_pct) / 100.0);
            let seg_rect = Rect::from_min_max(
                Pos2::new(x0, bar_rect.top() + 1.0),
                Pos2::new(x1, bar_rect.bottom() - 1.0),
            );

            let seg_rounding = Rounding {
                nw: if idx == 0 { 5.0 } else { 0.0 },
                sw: if idx == 0 { 5.0 } else { 0.0 },
                ne: if cursor_pct + clamped_pct >= 99.5 {
                    5.0
                } else {
                    0.0
                },
                se: if cursor_pct + clamped_pct >= 99.5 {
                    5.0
                } else {
                    0.0
                },
            };

            let fill = if seg.is_budget_headroom {
                theme::with_alpha(seg.color, 60)
            } else {
                seg.color
            };
            painter.rect_filled(seg_rect, seg_rounding, fill);

            // Subtle diagonal/top highlight border for reserved headroom segments
            if seg.is_budget_headroom {
                painter.rect_stroke(
                    seg_rect.shrink(0.5),
                    seg_rounding,
                    Stroke::new(1.0_f32, theme::with_alpha(seg.color, 150)),
                );
            }

            // Crisp separator hairline between segments
            if idx > 0 {
                painter.line_segment(
                    [
                        Pos2::new(x0, bar_rect.top() + 1.0),
                        Pos2::new(x0, bar_rect.bottom() - 1.0),
                    ],
                    Stroke::new(1.0_f32, theme::BG_BASE),
                );
            }

            // Inline percentage label if the segment is wide enough
            if seg_rect.width() >= 48.0 {
                let text_color = if seg.is_budget_headroom {
                    theme::TEXT_PRIMARY
                } else {
                    theme::BG_BASE
                };
                let short_text = if seg_rect.width() >= 115.0 {
                    format!("{} {:.0}%", seg.label, seg.pct)
                } else {
                    format!("{:.0}%", seg.pct)
                };
                painter.text(
                    seg_rect.center(),
                    Align2::CENTER_CENTER,
                    short_text,
                    FontId::proportional(11.0),
                    text_color,
                );
            }

            if let Some(pos) = pointer_pos {
                if seg_rect.contains(pos) {
                    hovered_tooltip = Some(format!("{}\n{}", seg.label, seg.detail));
                }
            }

            cursor_pct += clamped_pct;
        }

        // Hover tooltip for the free headroom portion if pointer is to the right of filled segments
        if hovered_tooltip.is_none() {
            if let Some(pos) = pointer_pos {
                if bar_rect.contains(pos) {
                    let free_pct = (100.0 - cursor_pct).max(0.0);
                    hovered_tooltip = Some(format!(
                        "Available Free Headroom\n{:.1}% unallocated system capacity",
                        free_pct
                    ));
                }
            }
        }

        // Outer crisp 1px border
        painter.rect_stroke(
            bar_rect,
            rounding,
            Stroke::new(1.0_f32, theme::BORDER_STRONG),
        );

        // Draw target budget markers above & across the bar
        for marker in markers {
            let pct = marker.pct.clamp(1.0, 99.0);
            let x = bar_rect.left() + bar_rect.width() * (pct / 100.0);
            painter.line_segment(
                [
                    Pos2::new(x, bar_rect.top() - 2.0),
                    Pos2::new(x, bar_rect.bottom() + 1.0),
                ],
                Stroke::new(1.5_f32, marker.color),
            );
            let align = if pct > 82.0 {
                Align2::RIGHT_BOTTOM
            } else if pct < 18.0 {
                Align2::LEFT_BOTTOM
            } else {
                Align2::CENTER_BOTTOM
            };
            painter.text(
                Pos2::new(x, bar_rect.top() - 3.0),
                align,
                &marker.label,
                FontId::proportional(10.5),
                marker.color,
            );
        }

        if let Some(tip) = hovered_tooltip {
            response.on_hover_text(tip);
        }

        // Compact legend row
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(12.0, 4.0);
            for seg in segments {
                if seg.pct <= 0.05 && !seg.is_budget_headroom {
                    continue;
                }
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 5.0;
                    let (swatch, _) = ui.allocate_exact_size(Vec2::splat(9.0), Sense::hover());
                    let swatch_fill = if seg.is_budget_headroom {
                        theme::with_alpha(seg.color, 85)
                    } else {
                        seg.color
                    };
                    ui.painter()
                        .rect_filled(swatch, Rounding::same(2.0), swatch_fill);
                    if seg.is_budget_headroom {
                        ui.painter().rect_stroke(
                            swatch,
                            Rounding::same(2.0),
                            Stroke::new(1.0_f32, seg.color),
                        );
                    }
                    ui.label(
                        RichText::new(format!("{}: {:.1}%", seg.label, seg.pct))
                            .size(11.5)
                            .color(theme::TEXT_SECONDARY),
                    )
                    .on_hover_text(&seg.detail);
                });
            }
            let free_pct = (100.0 - cursor_pct).max(0.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 5.0;
                let (swatch, _) = ui.allocate_exact_size(Vec2::splat(9.0), Sense::hover());
                ui.painter()
                    .rect_filled(swatch, Rounding::same(2.0), theme::BG_INPUT);
                ui.painter().rect_stroke(
                    swatch,
                    Rounding::same(2.0),
                    Stroke::new(1.0_f32, theme::ACCENT_CYAN),
                );
                ui.label(
                    RichText::new(format!("Free Headroom: {:.1}%", free_pct))
                        .size(11.5)
                        .color(theme::ACCENT_CYAN),
                );
            });
        });
    });
}

/// Visual CPU Core Map showing logical cores partitioned into Primary Cores (crimson/cyan)
/// and Background-Pinned Cores (blurple/emerald).
pub fn draw_cpu_core_map(
    ui: &mut egui::Ui,
    partition: &CorePartition,
    primary_label: &str,
    enforcement_active: bool,
) {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 6.0;

        ui.horizontal(|ui| {
            ui.label(
                RichText::new("CPU Core Partition Map")
                    .size(13.0)
                    .strong()
                    .color(theme::TEXT_PRIMARY),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    RichText::new(format!(
                        "{} logical cores  |  Primary: {} (0x{:X})  |  BG: {} (0x{:X})",
                        partition.logical_cores,
                        partition.game_cores.len(),
                        partition.game_core_mask,
                        partition.background_cores.len(),
                        partition.background_core_mask,
                    ))
                    .size(11.0)
                    .monospace()
                    .color(theme::TEXT_MUTED),
                );
            });
        });

        let total_cores = partition.logical_cores.max(1);
        let avail_w = ui.available_width().max(200.0);
        let cell_gap = 5.0;
        let min_cell_w = 40.0;
        let max_cols = ((avail_w + cell_gap) / (min_cell_w + cell_gap))
            .floor()
            .max(4.0) as usize;
        let cols = total_cores.min(max_cols).clamp(1, 16);
        let rows = total_cores.div_ceil(cols);
        let cell_w = ((avail_w - cell_gap * (cols.saturating_sub(1) as f32)) / cols as f32)
            .clamp(34.0, 68.0);
        let cell_h = 30.0;

        let grid_h = rows as f32 * cell_h + (rows.saturating_sub(1) as f32) * cell_gap;
        let (grid_rect, response) =
            ui.allocate_exact_size(Vec2::new(avail_w, grid_h), Sense::hover());

        let painter = ui.painter();
        let pointer_pos = response.hover_pos();
        let mut hovered_tip: Option<String> = None;

        for core_idx in 0..total_cores {
            let row = core_idx / cols;
            let col = core_idx % cols;
            let x = grid_rect.left() + col as f32 * (cell_w + cell_gap);
            let y = grid_rect.top() + row as f32 * (cell_h + cell_gap);
            let cell_rect = Rect::from_min_size(Pos2::new(x, y), Vec2::new(cell_w, cell_h));

            let is_bg = partition.background_cores.contains(&core_idx);
            let is_game = partition.game_cores.contains(&core_idx);

            let (accent, role_tag, role_desc) = if is_bg && !is_game {
                (
                    theme::ACCENT_DISCORD,
                    "BG",
                    "Background-Pinned Core: Apps set to Auto (BG Pool) are pinned here.",
                )
            } else if is_game && is_bg {
                (
                    theme::ACCENT_AMBER,
                    "SH",
                    "Shared Core: Single/low-core CPU shares primary and background threads.",
                )
            } else {
                let c = if enforcement_active {
                    theme::ACCENT_GAME
                } else {
                    theme::ACCENT_CYAN
                };
                (
                    c,
                    "PRI",
                    "Primary Core: Kept clear of Auto (BG Pool) pinned background apps for clean L2/L3 cache.",
                )
            };

            let fill_alpha = if enforcement_active { 46 } else { 22 };
            let stroke_alpha = if enforcement_active { 190 } else { 110 };

            painter.rect_filled(
                cell_rect,
                Rounding::same(5.0),
                theme::with_alpha(accent, fill_alpha),
            );
            painter.rect_stroke(
                cell_rect,
                Rounding::same(5.0),
                Stroke::new(1.0_f32, theme::with_alpha(accent, stroke_alpha)),
            );

            painter.text(
                Pos2::new(cell_rect.center().x, cell_rect.top() + 9.0),
                Align2::CENTER_CENTER,
                format!("C{}", core_idx),
                FontId::monospace(10.5),
                theme::TEXT_PRIMARY,
            );
            painter.text(
                Pos2::new(cell_rect.center().x, cell_rect.bottom() - 8.5),
                Align2::CENTER_CENTER,
                role_tag,
                FontId::proportional(9.0),
                accent,
            );

            if let Some(pos) = pointer_pos {
                if cell_rect.contains(pos) {
                    hovered_tip = Some(format!(
                        "Logical Core C{} ({})\n{}",
                        core_idx,
                        if is_bg && !is_game {
                            "Background Pool"
                        } else {
                            primary_label
                        },
                        role_desc
                    ));
                }
            }
        }

        if let Some(tip) = hovered_tip {
            response.on_hover_text(tip);
        }

        // Compact legend
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 14.0;
            let game_color = if enforcement_active {
                theme::ACCENT_GAME
            } else {
                theme::ACCENT_CYAN
            };
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 5.0;
                let (r, _) = ui.allocate_exact_size(Vec2::splat(9.0), Sense::hover());
                ui.painter()
                    .rect_filled(r, Rounding::same(2.0), theme::with_alpha(game_color, 70));
                ui.painter()
                    .rect_stroke(r, Rounding::same(2.0), Stroke::new(1.0_f32, game_color));
                ui.label(
                    RichText::new(format!("{} Cores", primary_label))
                        .size(11.0)
                        .color(theme::TEXT_SECONDARY),
                );
            });
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 5.0;
                let (r, _) = ui.allocate_exact_size(Vec2::splat(9.0), Sense::hover());
                ui.painter().rect_filled(
                    r,
                    Rounding::same(2.0),
                    theme::with_alpha(theme::ACCENT_DISCORD, 70),
                );
                ui.painter().rect_stroke(
                    r,
                    Rounding::same(2.0),
                    Stroke::new(1.0_f32, theme::ACCENT_DISCORD),
                );
                ui.label(
                    RichText::new("Background-Pinned Cores (Auto BG Pool)")
                        .size(11.0)
                        .color(theme::TEXT_SECONDARY),
                );
            });
        });
    });
}

/// Compact pill badge displaying the active `CoreRestrictionMode` (`CPU Set`, `Affinity`, `None`)
/// and optional mask name with an informative hover tooltip.
pub fn core_mode_badge(ui: &mut egui::Ui, mode: CoreRestrictionMode, mask_label: Option<&str>) {
    let accent = theme::mode_accent_color(mode);
    let label = match (mode, mask_label) {
        (CoreRestrictionMode::None, _) => "Unrestricted".to_string(),
        (_, Some(mask)) if !mask.trim().is_empty() => format!("{}: {}", mode.short_label(), mask),
        _ => mode.label().to_string(),
    };
    let tooltip = match mode {
        CoreRestrictionMode::CpuSet => {
            "Windows CPU Set (Soft Hint): Steers the OS scheduler toward the chosen cores without hard-locking threads."
        }
        CoreRestrictionMode::Affinity => {
            "Hard Process Affinity: Strictly pins process threads to the selected logical core bitmask."
        }
        CoreRestrictionMode::None => {
            "No CPU Set or Affinity restriction — Windows schedules threads across all logical cores."
        }
    };
    status_pill(ui, &label, accent, Some(tooltip));
}

/// Live per-logical-core CPU utilization heatmap grid color-coded from cool slate -> cyan -> amber -> crimson,
/// tagged with `C0..CN`, P/E hybrid markers, CCD index, SMT sibling tag, and rich hover tooltips.
pub fn draw_per_core_heatmap(ui: &mut egui::Ui, topology: &CpuTopology, per_core_usage: &[f32]) {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 6.0;

        let total_cores = topology.cores.len().max(per_core_usage.len()).max(1);
        let avail_w = ui.available_width().max(220.0);
        let cell_gap = 6.0;
        let min_cell_w = 52.0;
        let max_cols = ((avail_w + cell_gap) / (min_cell_w + cell_gap))
            .floor()
            .max(4.0) as usize;
        let cols = total_cores.min(max_cols).clamp(1, 16);
        let rows = total_cores.div_ceil(cols);
        let cell_w = ((avail_w - cell_gap * (cols.saturating_sub(1) as f32)) / cols as f32)
            .clamp(46.0, 92.0);
        let cell_h = 54.0;

        let grid_h = rows as f32 * cell_h + (rows.saturating_sub(1) as f32) * cell_gap;
        let (grid_rect, response) =
            ui.allocate_exact_size(Vec2::new(avail_w, grid_h), Sense::hover());

        let painter = ui.painter();
        let pointer_pos = response.hover_pos();
        let mut hovered_tip: Option<String> = None;

        for idx in 0..total_cores {
            let row = idx / cols;
            let col = idx % cols;
            let x = grid_rect.left() + col as f32 * (cell_w + cell_gap);
            let y = grid_rect.top() + row as f32 * (cell_h + cell_gap);
            let rect = Rect::from_min_size(Pos2::new(x, y), Vec2::new(cell_w, cell_h));

            let core_info = topology.cores.get(idx);
            let usage = sanitize_pct(
                per_core_usage
                    .get(idx)
                    .copied()
                    .or_else(|| core_info.map(|c| c.usage_pct))
                    .unwrap_or(0.0),
            );

            let heat_color = theme::core_usage_color(usage);
            let rounding = Rounding::same(6.0);

            // Base cell card
            painter.rect_filled(rect, rounding, theme::BG_INPUT);

            // Bottom-up utilization fill bar inside the tile
            let fill_frac = (usage / 100.0).clamp(0.0, 1.0);
            let fill_h = (rect.height() - 2.0) * fill_frac;
            if fill_h >= 1.5 {
                let fill_rect = Rect::from_min_max(
                    Pos2::new(rect.left() + 1.0, rect.bottom() - 1.0 - fill_h),
                    Pos2::new(rect.right() - 1.0, rect.bottom() - 1.0),
                );
                painter.rect_filled(
                    fill_rect,
                    Rounding {
                        nw: 2.0,
                        ne: 2.0,
                        sw: 5.0,
                        se: 5.0,
                    },
                    theme::with_alpha(heat_color, 72),
                );
                // Bright top waterline on the load bar
                painter.line_segment(
                    [
                        Pos2::new(fill_rect.left() + 1.0, fill_rect.top()),
                        Pos2::new(fill_rect.right() - 1.0, fill_rect.top()),
                    ],
                    Stroke::new(1.5_f32, heat_color),
                );
            }

            let is_hovered = pointer_pos.map(|p| rect.contains(p)).unwrap_or(false);
            let border_color = if is_hovered {
                heat_color
            } else {
                theme::with_alpha(heat_color, 110)
            };
            painter.rect_stroke(rect, rounding, Stroke::new(1.0_f32, border_color));

            // Top-left: Core index C0..CN
            painter.text(
                Pos2::new(rect.left() + 5.0, rect.top() + 5.0),
                Align2::LEFT_TOP,
                format!("C{}", idx),
                FontId::monospace(10.5),
                theme::TEXT_PRIMARY,
            );

            // Top-right: P/E or CCD tag
            if let Some(info) = core_info {
                let (tag_text, tag_color) = if topology.has_hybrid_cores {
                    if info.is_p_core {
                        ("P".to_string(), theme::ACCENT_GAME)
                    } else {
                        ("E".to_string(), theme::ACCENT_TEAL)
                    }
                } else if topology.ccd_count > 1 {
                    let c = if info.ccd_index == 0 {
                        theme::ACCENT_CYAN
                    } else {
                        theme::ACCENT_VIOLET
                    };
                    (format!("D{}", info.ccd_index), c)
                } else {
                    (String::new(), theme::TEXT_MUTED)
                };

                if !tag_text.is_empty() {
                    painter.text(
                        Pos2::new(rect.right() - 5.0, rect.top() + 5.0),
                        Align2::RIGHT_TOP,
                        tag_text,
                        FontId::monospace(9.5),
                        tag_color,
                    );
                }

                // Bottom-right SMT tag when secondary sibling thread
                if info.is_smt_sibling {
                    painter.text(
                        Pos2::new(rect.right() - 4.0, rect.bottom() - 4.0),
                        Align2::RIGHT_BOTTOM,
                        "SMT",
                        FontId::proportional(8.5),
                        theme::TEXT_MUTED,
                    );
                }
            }

            // Center-bottom utilization percentage
            painter.text(
                Pos2::new(rect.center().x, rect.center().y + 5.0),
                Align2::CENTER_CENTER,
                format!("{:.0}%", usage),
                FontId::monospace(11.5),
                theme::TEXT_PRIMARY,
            );

            if is_hovered {
                hovered_tip = Some(format_core_tooltip(
                    idx, None, core_info, topology, usage, None,
                ));
            }
        }

        if let Some(tip) = hovered_tip {
            response.on_hover_text(tip);
        }

        // Compact heatmap scale legend
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            for (label, color) in [
                ("Idle (<20%)", theme::SYSTEM_OTHER),
                ("Active (20–55%)", theme::ACCENT_CYAN),
                ("Heavy (55–82%)", theme::ACCENT_AMBER),
                ("Peak (82%+)", theme::ACCENT_GAME),
            ] {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    let (sw, _) = ui.allocate_exact_size(Vec2::splat(8.0), Sense::hover());
                    ui.painter().rect_filled(sw, Rounding::same(2.0), color);
                    ui.label(RichText::new(label).size(10.5).color(theme::TEXT_MUTED));
                });
            }
            if topology.has_hybrid_cores {
                ui.label(
                    RichText::new("P = Performance Core  |  E = Efficiency Core")
                        .size(10.5)
                        .color(theme::TEXT_MUTED),
                );
            }
            if topology.ccd_count > 1 {
                ui.label(
                    RichText::new("D0/D1 = CCD / L3 Cache Group")
                        .size(10.5)
                        .color(theme::TEXT_MUTED),
                );
            }
        });
    });
}

/// Formats a set of logical core indices into a compact human-readable range summary
/// such as `"C0-C5, C8"`, `"C0-C15"`, or `"None"`.
pub fn format_core_summary(cores: &[usize]) -> String {
    if cores.is_empty() {
        return "None".to_string();
    }
    let mut sorted: Vec<usize> = cores.to_vec();
    sorted.sort_unstable();
    sorted.dedup();

    let mut parts: Vec<String> = Vec::new();
    let mut start = sorted[0];
    let mut prev = sorted[0];

    for &idx in sorted.iter().skip(1) {
        if idx == prev + 1 {
            prev = idx;
        } else {
            if start == prev {
                parts.push(format!("C{}", start));
            } else {
                parts.push(format!("C{}-C{}", start, prev));
            }
            start = idx;
            prev = idx;
        }
    }

    if start == prev {
        parts.push(format!("C{}", start));
    } else {
        parts.push(format!("C{}-C{}", start, prev));
    }

    parts.join(", ")
}

/// Maximum vertical rows per column before splitting into an additional column.
const PICKER_MAX_ROWS_PER_COL: usize = 16;
const PICKER_ROW_HEIGHT: f32 = 24.0;
const PICKER_ROW_GAP: f32 = 2.0;
const PICKER_COL_WIDTH: f32 = 156.0;
const PICKER_COL_GAP: f32 = 14.0;
const PICKER_HEADER_HEIGHT: f32 = 20.0;
const PICKER_CHECKBOX_SIZE: f32 = 18.0;

/// Single logical processor row inside a vertical column of the CPU Set Setter core picker.
#[derive(Clone, Debug, PartialEq, Eq)]
struct CorePickerItem {
    logical_index: usize,
    label: String,
    physical_number: usize,
}

/// Vertical column of core checkboxes (e.g. P-Cores, E-Cores, CCD 0 / CCD 1, or balanced columns).
#[derive(Clone, Debug, PartialEq, Eq)]
struct CorePickerColumn {
    header: Option<String>,
    items: Vec<CorePickerItem>,
}

fn format_core_row_label(
    prefix: &str,
    phys_num: usize,
    thread_idx: usize,
    threads_on_phys: usize,
) -> String {
    if threads_on_phys > 1 {
        format!("{} {} T{}", prefix, phys_num, thread_idx)
    } else {
        format!("{} {}", prefix, phys_num)
    }
}

/// Splits `items` into vertical columns of at most `PICKER_MAX_ROWS_PER_COL` rows each,
/// keeping SMT sibling threads of the same physical core together whenever possible.
fn split_into_columns(
    items: Vec<CorePickerItem>,
    min_cols: usize,
    header: Option<&str>,
) -> Vec<CorePickerColumn> {
    if items.is_empty() {
        return Vec::new();
    }

    let cols_needed = items
        .len()
        .div_ceil(PICKER_MAX_ROWS_PER_COL)
        .max(min_cols.max(1))
        .min(items.len());

    if cols_needed <= 1 {
        return vec![CorePickerColumn {
            header: header.map(ToOwned::to_owned),
            items,
        }];
    }

    let mut columns = Vec::with_capacity(cols_needed);
    let mut start = 0usize;
    let total = items.len();

    for col_idx in 0..cols_needed {
        let remaining_items = total - start;
        if remaining_items == 0 {
            break;
        }
        let remaining_cols = cols_needed - col_idx;
        if remaining_cols == 1 {
            columns.push(CorePickerColumn {
                header: header.map(ToOwned::to_owned),
                items: items[start..].to_vec(),
            });
            break;
        }

        let mut count = remaining_items
            .div_ceil(remaining_cols)
            .min(PICKER_MAX_ROWS_PER_COL);

        // Keep SMT siblings of the same physical core in the same column when possible.
        let split_at = start + count;
        if split_at < total
            && items[split_at].physical_number == items[split_at - 1].physical_number
        {
            if count < PICKER_MAX_ROWS_PER_COL && remaining_items > count + 1 {
                count += 1;
            } else if count > 1
                && (remaining_items - (count - 1)) <= (remaining_cols - 1) * PICKER_MAX_ROWS_PER_COL
            {
                count -= 1;
            }
        }

        columns.push(CorePickerColumn {
            header: header.map(ToOwned::to_owned),
            items: items[start..start + count].to_vec(),
        });
        start += count;
    }

    columns
}

/// Builds the CPU Set Setter-style vertical multi-column checkbox layout from `topology`:
///
/// - **Intel Hybrid (`has_hybrid_cores`)**: P-Cores on the left (`P-Core <phys> T0/T1` or `P-Core <phys>`),
///   E-Cores on the right (`E-Core <phys>` or `E-Core <phys> T0/T1`), with sequential physical core numbers
///   assigned in ascending `logical_index` order of first appearance.
/// - **AMD Dual-CCD (`!has_hybrid_cores && ccd_count > 1`)**: one vertical column per CCD (`CCD 0`, `CCD 1`, ...),
///   rows labeled `Core <phys> T0/T1` (or `Core <phys>` if single-threaded).
/// - **Standard CPUs**: 1 column if `<= 8` logical cores, 2 columns up to 32 cores, or additional columns
///   of up to 16 rows for 32+ cores, laid out top-to-bottom column-major.
fn build_core_picker_columns(topology: &CpuTopology) -> Vec<CorePickerColumn> {
    let fallback;
    let cores: Vec<&CpuCoreInfo> = if topology.cores.is_empty() {
        fallback =
            CpuTopology::flat_fallback(topology.logical_count.max(1), topology.cpu_brand.clone());
        fallback.cores.iter().collect()
    } else {
        let mut sorted: Vec<&CpuCoreInfo> = topology.cores.iter().collect();
        sorted.sort_by_key(|c| c.logical_index);
        sorted.dedup_by_key(|c| c.logical_index);
        sorted
    };

    // Assign sequential physical core numbers 0, 1, 2, ... grouped by `physical_core_index`
    // in order of first appearance (lowest `logical_index`).
    let mut phys_map: HashMap<u16, usize> = HashMap::new();
    let mut phys_thread_totals: HashMap<u16, usize> = HashMap::new();
    for core in &cores {
        let next_num = phys_map.len();
        phys_map.entry(core.physical_core_index).or_insert(next_num);
        *phys_thread_totals
            .entry(core.physical_core_index)
            .or_insert(0) += 1;
    }

    let mut phys_thread_seen: HashMap<u16, usize> = HashMap::new();
    struct ResolvedCore<'a> {
        info: &'a CpuCoreInfo,
        phys_num: usize,
        thread_idx: usize,
        threads_on_phys: usize,
    }

    let resolved: Vec<ResolvedCore<'_>> = cores
        .iter()
        .map(|&core| {
            let phys_num = phys_map[&core.physical_core_index];
            let threads_on_phys = phys_thread_totals[&core.physical_core_index];
            let seen = phys_thread_seen
                .entry(core.physical_core_index)
                .or_insert(0);
            let thread_idx = *seen;
            *seen += 1;
            ResolvedCore {
                info: core,
                phys_num,
                thread_idx,
                threads_on_phys,
            }
        })
        .collect();

    if topology.has_hybrid_cores {
        let mut p_items = Vec::new();
        let mut e_items = Vec::new();

        for rc in resolved {
            let is_p = rc.info.is_p_core && !rc.info.is_e_core;
            let prefix = if is_p { "P-Core" } else { "E-Core" };
            let item = CorePickerItem {
                logical_index: rc.info.logical_index,
                label: format_core_row_label(
                    prefix,
                    rc.phys_num,
                    rc.thread_idx,
                    rc.threads_on_phys,
                ),
                physical_number: rc.phys_num,
            };
            if is_p {
                p_items.push(item);
            } else {
                e_items.push(item);
            }
        }

        let mut cols = split_into_columns(p_items, 1, None);
        cols.extend(split_into_columns(e_items, 1, None));
        return cols;
    }

    if topology.ccd_count > 1 {
        let mut ccd_groups: BTreeMap<u8, Vec<CorePickerItem>> = BTreeMap::new();
        for rc in resolved {
            ccd_groups
                .entry(rc.info.ccd_index)
                .or_default()
                .push(CorePickerItem {
                    logical_index: rc.info.logical_index,
                    label: format_core_row_label(
                        "Core",
                        rc.phys_num,
                        rc.thread_idx,
                        rc.threads_on_phys,
                    ),
                    physical_number: rc.phys_num,
                });
        }

        let mut cols = Vec::new();
        for (ccd_idx, items) in ccd_groups {
            let header = format!("CCD {}", ccd_idx);
            cols.extend(split_into_columns(items, 1, Some(&header)));
        }
        return cols;
    }

    let items: Vec<CorePickerItem> = resolved
        .into_iter()
        .map(|rc| CorePickerItem {
            logical_index: rc.info.logical_index,
            label: format_core_row_label("Core", rc.phys_num, rc.thread_idx, rc.threads_on_phys),
            physical_number: rc.phys_num,
        })
        .collect();

    let min_cols = if items.len() <= 8 { 1 } else { 2 };
    split_into_columns(items, min_cols, None)
}

/// Ensures `selected` is strictly sorted and deduplicated.
fn normalize_core_indices(selected: &mut Vec<usize>) {
    selected.sort_unstable();
    selected.dedup();
}

/// CPU Set Setter-style interactive vertical multi-column logical core picker with
/// quick selection presets, crisp dark checkboxes (`P-Core 0 T0`, `E-Core 8`, etc.),
/// hover/focus blue row outline, rich hover tooltips, click-to-toggle and left-mouse
/// drag-to-paint across any row/column, and a compact selection summary footer.
///
/// Always keeps `selected` sorted and deduplicated. Returns `true` if `selected` changed.
pub fn core_picker(
    ui: &mut egui::Ui,
    id_salt: impl std::hash::Hash,
    topology: &CpuTopology,
    per_core_usage: &[f32],
    selected: &mut Vec<usize>,
) -> bool {
    normalize_core_indices(selected);

    ui.push_id(id_salt, |ui| {
        let mut changed = false;

        let all_indices: Vec<usize> = if topology.cores.is_empty() {
            (0..topology.logical_count.max(1)).collect()
        } else {
            let mut v = topology.all_core_indices();
            v.sort_unstable();
            v.dedup();
            v
        };
        let total_cores = all_indices.len().max(1);

        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 7.0;

            // 1. Topology-aware quick selection buttons
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(5.0, 5.0);

                let apply_preset = |selected: &mut Vec<usize>, mut next: Vec<usize>| -> bool {
                    normalize_core_indices(&mut next);
                    if *selected != next {
                        *selected = next;
                        true
                    } else {
                        false
                    }
                };

                if quick_chip_button(ui, "All", theme::TEXT_PRIMARY, None)
                    .on_hover_text("Select all logical cores")
                    .clicked()
                    && apply_preset(selected, all_indices.clone())
                {
                    changed = true;
                }

                if quick_chip_button(ui, "None", theme::TEXT_SECONDARY, None)
                    .on_hover_text("Clear all selected cores")
                    .clicked()
                    && apply_preset(selected, Vec::new())
                {
                    changed = true;
                }

                if total_cores >= 2 {
                    let even_label = if topology.has_smt {
                        "Even (no-SMT)"
                    } else {
                        "Even"
                    };
                    if quick_chip_button(ui, even_label, theme::ACCENT_CYAN, None)
                        .on_hover_text(if topology.has_smt {
                            "Select primary threads only (one thread per physical core, no SMT siblings)"
                        } else {
                            "Select even-numbered logical cores"
                        })
                        .clicked()
                    {
                        let next = if topology.has_smt && !topology.cores.is_empty() {
                            topology.no_smt_core_indices()
                        } else {
                            all_indices
                                .iter()
                                .copied()
                                .filter(|c| c % 2 == 0)
                                .collect()
                        };
                        if apply_preset(selected, next) {
                            changed = true;
                        }
                    }

                    if quick_chip_button(ui, "Odd", theme::TEXT_SECONDARY, None)
                        .on_hover_text("Select odd-numbered logical cores")
                        .clicked()
                    {
                        let next: Vec<usize> = all_indices
                            .iter()
                            .copied()
                            .filter(|c| c % 2 == 1)
                            .collect();
                        if apply_preset(selected, next) {
                            changed = true;
                        }
                    }
                }

                if topology.has_hybrid_cores {
                    let p_cores = topology.p_core_indices();
                    if !p_cores.is_empty()
                        && quick_chip_button(
                            ui,
                            "P-cores",
                            theme::ACCENT_GAME,
                            Some(theme::ACCENT_GAME),
                        )
                        .on_hover_text("Select all Performance cores (ideal for games)")
                        .clicked()
                        && apply_preset(selected, p_cores)
                    {
                        changed = true;
                    }

                    let e_cores = topology.e_core_indices();
                    if !e_cores.is_empty()
                        && quick_chip_button(
                            ui,
                            "E-cores",
                            theme::ACCENT_TEAL,
                            Some(theme::ACCENT_TEAL),
                        )
                        .on_hover_text("Select all Efficiency cores (ideal for background apps)")
                        .clicked()
                        && apply_preset(selected, e_cores)
                    {
                        changed = true;
                    }
                }

                if topology.ccd_count > 1 {
                    for ccd in 0..topology.ccd_count {
                        let ccd_cores = topology.ccd_core_indices(ccd as u8);
                        if ccd_cores.is_empty() {
                            continue;
                        }
                        let accent = if ccd == 0 {
                            theme::ACCENT_CYAN
                        } else {
                            theme::ACCENT_VIOLET
                        };
                        let label = format!("CCD{}", ccd);
                        if quick_chip_button(ui, &label, accent, Some(accent))
                            .on_hover_text(format!(
                                "Select all logical cores in CCD{} / LLC group {}",
                                ccd, ccd
                            ))
                            .clicked()
                            && apply_preset(selected, ccd_cores)
                        {
                            changed = true;
                        }
                    }
                }

                if quick_chip_button(ui, "Invert", theme::TEXT_SECONDARY, None)
                    .on_hover_text("Flip selected and unselected cores")
                    .clicked()
                {
                    let next: Vec<usize> = all_indices
                        .iter()
                        .copied()
                        .filter(|c| !selected.contains(c))
                        .collect();
                    if apply_preset(selected, next) {
                        changed = true;
                    }
                }
            });

            // 2. Vertical multi-column checkbox core list with click & drag-to-paint
            let drag_state_id = ui.id().with("drag_paint_state");
            let mut drag_paint_state: Option<bool> = ui
                .ctx()
                .data(|d| d.get_temp(drag_state_id))
                .unwrap_or(None);

            if draw_core_picker_columns(
                ui,
                topology,
                per_core_usage,
                selected,
                &mut drag_paint_state,
            ) {
                changed = true;
            }

            ui.ctx()
                .data_mut(|d| d.insert_temp(drag_state_id, drag_paint_state));

            // 3. Selected count & range summary footer
            let selected_count = selected.len();
            let selected_physical: std::collections::HashSet<u16> = selected
                .iter()
                .filter_map(|&idx| topology.cores.iter().find(|c| c.logical_index == idx))
                .map(|c| c.physical_core_index)
                .collect();
            let summary_ranges = format_core_summary(selected);
            let summary_text = if !topology.cores.is_empty() {
                format!(
                    "{}/{} cores ({})  |  {} phys",
                    selected_count,
                    total_cores,
                    summary_ranges,
                    selected_physical.len(),
                )
            } else {
                format!(
                    "{}/{} cores ({})",
                    selected_count, total_cores, summary_ranges
                )
            };

            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(8.0, 2.0);
                ui.label(
                    RichText::new(summary_text)
                        .monospace()
                        .size(11.0)
                        .color(if selected_count == 0 {
                            theme::ACCENT_AMBER
                        } else {
                            theme::TEXT_SECONDARY
                        }),
                );
                ui.label(
                    RichText::new("Click or drag across rows to toggle")
                        .size(10.5)
                        .color(theme::TEXT_MUTED),
                );
            });
        });

        normalize_core_indices(selected);
        changed
    })
    .inner
}

fn quick_chip_button(
    ui: &mut egui::Ui,
    label: &str,
    text_color: Color32,
    border_accent: Option<Color32>,
) -> egui::Response {
    let fill = border_accent
        .map(|c| theme::with_alpha(c, 22))
        .unwrap_or(theme::BG_ELEVATED);
    let stroke = border_accent
        .map(|c| Stroke::new(1.0_f32, theme::with_alpha(c, 120)))
        .unwrap_or_else(|| Stroke::new(1.0_f32, theme::BORDER_STRONG));
    let btn = egui::Button::new(RichText::new(label).size(11.0).strong().color(text_color))
        .fill(fill)
        .stroke(stroke)
        .rounding(Rounding::same(4.0))
        .small();
    ui.add(btn)
}

fn draw_core_picker_columns(
    ui: &mut egui::Ui,
    topology: &CpuTopology,
    per_core_usage: &[f32],
    selected_cores: &mut Vec<usize>,
    drag_paint_state: &mut Option<bool>,
) -> bool {
    let columns = build_core_picker_columns(topology);
    if columns.is_empty() {
        return false;
    }

    let has_headers = columns.iter().any(|c| c.header.is_some());
    let header_offset = if has_headers {
        PICKER_HEADER_HEIGHT
    } else {
        0.0
    };
    let max_rows = columns
        .iter()
        .map(|c| c.items.len())
        .max()
        .unwrap_or(1)
        .max(1);

    let list_w = columns.len() as f32 * PICKER_COL_WIDTH
        + (columns.len().saturating_sub(1) as f32) * PICKER_COL_GAP;
    let rows_h =
        max_rows as f32 * PICKER_ROW_HEIGHT + (max_rows.saturating_sub(1) as f32) * PICKER_ROW_GAP;
    let list_h = header_offset + rows_h;

    let mut changed = false;

    egui::Frame::none()
        .fill(Color32::from_rgb(19, 22, 28))
        .stroke(Stroke::new(1.0_f32, theme::BORDER_SUBTLE))
        .rounding(Rounding::same(6.0))
        .inner_margin(egui::Margin::symmetric(10.0, 8.0))
        .show(ui, |ui| {
            let needs_h_scroll = list_w > ui.available_width();
            if needs_h_scroll {
                egui::ScrollArea::horizontal()
                    .id_salt(ui.id().with("core_picker_hscroll"))
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        changed = draw_core_picker_columns_inner(
                            ui,
                            topology,
                            &columns,
                            header_offset,
                            Vec2::new(list_w, list_h),
                            per_core_usage,
                            selected_cores,
                            drag_paint_state,
                        );
                    });
            } else {
                changed = draw_core_picker_columns_inner(
                    ui,
                    topology,
                    &columns,
                    header_offset,
                    Vec2::new(list_w, list_h),
                    per_core_usage,
                    selected_cores,
                    drag_paint_state,
                );
            }
        });

    changed
}

#[allow(clippy::too_many_arguments)]
fn draw_core_picker_columns_inner(
    ui: &mut egui::Ui,
    topology: &CpuTopology,
    columns: &[CorePickerColumn],
    header_offset: f32,
    list_size: Vec2,
    per_core_usage: &[f32],
    selected_cores: &mut Vec<usize>,
    drag_paint_state: &mut Option<bool>,
) -> bool {
    let mut changed = false;
    let (list_rect, response) = ui.allocate_exact_size(list_size, Sense::click_and_drag());

    let row_rect_for = |col_idx: usize, row_idx: usize| -> Rect {
        let x = list_rect.left() + col_idx as f32 * (PICKER_COL_WIDTH + PICKER_COL_GAP);
        let y =
            list_rect.top() + header_offset + row_idx as f32 * (PICKER_ROW_HEIGHT + PICKER_ROW_GAP);
        Rect::from_min_size(
            Pos2::new(x, y),
            Vec2::new(PICKER_COL_WIDTH, PICKER_ROW_HEIGHT),
        )
    };

    let focus_id = response.id.with("focused_cell");
    let mut focused_cell: Option<(usize, usize)> =
        ui.ctx().data(|d| d.get_temp(focus_id)).unwrap_or(None);

    let (primary_pressed, primary_down, primary_released, pointer_pos) = ui.input(|i| {
        (
            i.pointer.primary_pressed(),
            i.pointer.primary_down(),
            i.pointer.primary_released(),
            i.pointer.interact_pos().or_else(|| i.pointer.hover_pos()),
        )
    });

    let hit_slot: Option<(usize, usize, usize)> = pointer_pos.and_then(|pos| {
        if !list_rect.contains(pos) {
            return None;
        }
        for (col_idx, col) in columns.iter().enumerate() {
            for (row_idx, item) in col.items.iter().enumerate() {
                if row_rect_for(col_idx, row_idx).contains(pos) {
                    return Some((col_idx, row_idx, item.logical_index));
                }
            }
        }
        None
    });

    // Start a drag-paint stroke only when this widget is directly interacted with (not occluded by a popup)
    let pointer_targets_list = response.hovered() || response.is_pointer_button_down_on();
    if pointer_targets_list && hit_slot.is_some() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }

    if primary_pressed && pointer_targets_list {
        if let Some((col_idx, row_idx, core_idx)) = hit_slot {
            response.request_focus();
            focused_cell = Some((col_idx, row_idx));
            let next_state = !selected_cores.contains(&core_idx);
            *drag_paint_state = Some(next_state);
            set_core_selected(selected_cores, core_idx, next_state);
            changed = true;
        }
    } else if primary_down {
        if let (Some(paint_on), Some((col_idx, row_idx, core_idx))) = (*drag_paint_state, hit_slot)
        {
            focused_cell = Some((col_idx, row_idx));
            if selected_cores.contains(&core_idx) != paint_on {
                set_core_selected(selected_cores, core_idx, paint_on);
                changed = true;
            }
        }
    }

    if primary_released || !primary_down {
        *drag_paint_state = None;
    }

    // Keyboard navigation and Space/Enter toggle when the list has keyboard focus
    if response.has_focus() && !columns.is_empty() {
        let (col_idx, row_idx) = focused_cell.unwrap_or((0, 0));
        let mut ci = col_idx.min(columns.len().saturating_sub(1));
        let mut ri = row_idx.min(columns[ci].items.len().saturating_sub(1));

        let (up, down, left, right, toggle_key) = ui.input(|i| {
            (
                i.key_pressed(Key::ArrowUp),
                i.key_pressed(Key::ArrowDown),
                i.key_pressed(Key::ArrowLeft),
                i.key_pressed(Key::ArrowRight),
                i.key_pressed(Key::Space) || i.key_pressed(Key::Enter),
            )
        });

        if up && ri > 0 {
            ri -= 1;
        }
        if down && ri + 1 < columns[ci].items.len() {
            ri += 1;
        }
        if left && ci > 0 {
            ci -= 1;
            ri = ri.min(columns[ci].items.len().saturating_sub(1));
        }
        if right && ci + 1 < columns.len() {
            ci += 1;
            ri = ri.min(columns[ci].items.len().saturating_sub(1));
        }

        focused_cell = Some((ci, ri));
        if toggle_key {
            if let Some(item) = columns.get(ci).and_then(|c| c.items.get(ri)) {
                let next_state = !selected_cores.contains(&item.logical_index);
                set_core_selected(selected_cores, item.logical_index, next_state);
                changed = true;
            }
        }
    } else if !response.has_focus() {
        focused_cell = None;
    }

    ui.ctx().data_mut(|d| d.insert_temp(focus_id, focused_cell));

    // Palette matching the clean dark CPU Set Setter vertical checkbox list
    let hover_outline_blue = Color32::from_rgb(74, 158, 255); // #4A9EFF
    let cb_unchecked_bg = Color32::from_rgb(24, 28, 35);
    let cb_unchecked_hover_bg = Color32::from_rgb(31, 36, 45);
    let cb_unchecked_border = Color32::from_rgb(75, 85, 99); // #4B5563
    let cb_unchecked_hover_border = Color32::from_rgb(107, 114, 128);
    let cb_checked_bg = Color32::from_rgb(41, 47, 57);
    let cb_checked_hover_bg = Color32::from_rgb(49, 57, 70);
    let cb_checked_border = Color32::from_rgb(98, 109, 125);
    let cb_checked_hover_border = Color32::from_rgb(130, 143, 162);
    let checkmark_color = Color32::from_rgb(248, 250, 252);
    let label_color = Color32::from_rgb(226, 232, 240); // #E2E8F0
    let label_active_color = Color32::from_rgb(241, 245, 249);

    let painter = ui.painter();
    let mut hovered_tip: Option<String> = None;

    for (col_idx, col) in columns.iter().enumerate() {
        let col_x = list_rect.left() + col_idx as f32 * (PICKER_COL_WIDTH + PICKER_COL_GAP);

        if let Some(ref header) = col.header {
            let header_color = if col_idx % 2 == 0 {
                theme::ACCENT_CYAN
            } else {
                theme::ACCENT_VIOLET
            };
            painter.text(
                Pos2::new(col_x + 4.0, list_rect.top() + 7.5),
                Align2::LEFT_CENTER,
                header,
                FontId::proportional(11.0),
                header_color,
            );
            let rule_y = list_rect.top() + header_offset - 4.0;
            painter.line_segment(
                [
                    Pos2::new(col_x + 4.0, rule_y),
                    Pos2::new(col_x + PICKER_COL_WIDTH - 4.0, rule_y),
                ],
                Stroke::new(1.0_f32, theme::with_alpha(header_color, 75)),
            );
        }

        for (row_idx, item) in col.items.iter().enumerate() {
            let row_rect = row_rect_for(col_idx, row_idx);
            let core_idx = item.logical_index;
            let is_selected = selected_cores.contains(&core_idx);
            let is_hovered =
                pointer_targets_list && hit_slot.map(|(_, _, idx)| idx) == Some(core_idx);
            let is_kb_focused = response.has_focus() && focused_cell == Some((col_idx, row_idx));
            let highlight_row = is_hovered || is_kb_focused;

            // Crisp blue row outline on hover or keyboard focus (like `P-Core 5 T1` in reference UI)
            if highlight_row {
                painter.rect_filled(
                    row_rect,
                    Rounding::same(2.0),
                    theme::with_alpha(hover_outline_blue, 14),
                );
                painter.rect_stroke(
                    row_rect,
                    Rounding::same(2.0),
                    Stroke::new(1.0_f32, hover_outline_blue),
                );
            }

            // Crisp 18x18 dark square checkbox with 3px rounding
            let cb_rect = Rect::from_min_size(
                Pos2::new(
                    row_rect.left() + 4.0,
                    row_rect.center().y - PICKER_CHECKBOX_SIZE * 0.5,
                ),
                Vec2::splat(PICKER_CHECKBOX_SIZE),
            );
            let cb_rounding = Rounding::same(3.0);

            if is_selected {
                painter.rect_filled(
                    cb_rect,
                    cb_rounding,
                    if highlight_row {
                        cb_checked_hover_bg
                    } else {
                        cb_checked_bg
                    },
                );
                painter.rect_stroke(
                    cb_rect,
                    cb_rounding,
                    Stroke::new(
                        1.2_f32,
                        if highlight_row {
                            cb_checked_hover_border
                        } else {
                            cb_checked_border
                        },
                    ),
                );

                // Crisp bright white vector checkmark painted via line_segment (never relies on Unicode glyphs)
                let p1 = Pos2::new(cb_rect.left() + 4.0, cb_rect.center().y + 0.4);
                let p2 = Pos2::new(cb_rect.left() + 7.5, cb_rect.bottom() - 4.4);
                let p3 = Pos2::new(cb_rect.right() - 3.6, cb_rect.top() + 4.6);
                let check_stroke = Stroke::new(2.0_f32, checkmark_color);
                painter.line_segment([p1, p2], check_stroke);
                painter.circle_filled(p2, 0.9, checkmark_color);
                painter.line_segment([p2, p3], check_stroke);
            } else {
                painter.rect_filled(
                    cb_rect,
                    cb_rounding,
                    if highlight_row {
                        cb_unchecked_hover_bg
                    } else {
                        cb_unchecked_bg
                    },
                );
                painter.rect_stroke(
                    cb_rect,
                    cb_rounding,
                    Stroke::new(
                        1.2_f32,
                        if highlight_row {
                            cb_unchecked_hover_border
                        } else {
                            cb_unchecked_border
                        },
                    ),
                );
            }

            // Clean off-white row label directly to the right of the checkbox
            painter.text(
                Pos2::new(cb_rect.right() + 9.0, row_rect.center().y),
                Align2::LEFT_CENTER,
                &item.label,
                FontId::proportional(13.0),
                if highlight_row || is_selected {
                    label_active_color
                } else {
                    label_color
                },
            );

            if is_hovered {
                let core_info = topology.cores.iter().find(|c| c.logical_index == core_idx);
                let usage = sanitize_pct(
                    per_core_usage
                        .get(core_idx)
                        .copied()
                        .or_else(|| core_info.map(|c| c.usage_pct))
                        .unwrap_or(0.0),
                );
                hovered_tip = Some(format_core_tooltip(
                    core_idx,
                    Some(&item.label),
                    core_info,
                    topology,
                    usage,
                    Some(is_selected),
                ));
            }
        }
    }

    if let Some(tip) = hovered_tip {
        response.on_hover_text(tip);
    }

    changed
}

/// Interactive CPU Set Setter-style click-and-drag logical core selector list.
///
/// Clicking any core row toggles its inclusion and dragging across rows or columns
/// paints that same selected/unselected state smoothly in a single sweep.
/// Returns `true` if `selected_cores` was modified on this frame.
pub fn draw_interactive_core_grid(
    ui: &mut egui::Ui,
    topology: &CpuTopology,
    per_core_usage: &[f32],
    selected_cores: &mut Vec<usize>,
    drag_paint_state: &mut Option<bool>,
    _mode: CoreRestrictionMode,
) -> bool {
    draw_core_picker_columns(
        ui,
        topology,
        per_core_usage,
        selected_cores,
        drag_paint_state,
    )
}

fn set_core_selected(selected: &mut Vec<usize>, core_idx: usize, enable: bool) {
    if enable {
        if !selected.contains(&core_idx) {
            selected.push(core_idx);
            selected.sort_unstable();
        }
    } else {
        selected.retain(|&c| c != core_idx);
    }
}

fn format_core_tooltip(
    idx: usize,
    display_label: Option<&str>,
    info: Option<&CpuCoreInfo>,
    topology: &CpuTopology,
    usage: f32,
    selected: Option<bool>,
) -> String {
    let header = match display_label {
        Some(label) => format!("{} (Logical CPU C{}) — {:.1}% load", label, idx, usage),
        None => format!("Logical Core C{} — {:.1}% load", idx, usage),
    };
    let mut lines = vec![header];
    if let Some(c) = info {
        let mut attrs = Vec::new();
        attrs.push(format!("Physical Core #{}", c.physical_core_index));
        if topology.has_hybrid_cores {
            attrs.push(if c.is_p_core {
                "Performance (P-Core)".to_string()
            } else {
                "Efficiency (E-Core)".to_string()
            });
        }
        if topology.ccd_count > 1 {
            attrs.push(format!("CCD {} (LLC Group)", c.ccd_index));
        }
        if c.is_smt_sibling {
            attrs.push("SMT / Hyper-Thread Sibling".to_string());
        } else if topology.has_smt {
            attrs.push("Primary Thread".to_string());
        }
        lines.push(attrs.join("  |  "));
        lines.push(format!(
            "Windows CPU Set ID: {}  |  Bitmask: 0x{:X}",
            c.cpu_set_id,
            1usize.checked_shl(idx as u32).unwrap_or(0)
        ));
    }
    if let Some(sel) = selected {
        lines.push(if sel {
            "Selected (click or drag to unselect)".to_string()
        } else {
            "Excluded (click or drag to select)".to_string()
        });
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_intel_hybrid_topology(p_phys_count: usize, e_phys_count: usize) -> CpuTopology {
        let mut cores = Vec::with_capacity(p_phys_count * 2 + e_phys_count);
        for p in 0..p_phys_count {
            for t in 0..2 {
                let logical = p * 2 + t;
                cores.push(CpuCoreInfo {
                    logical_index: logical,
                    cpu_set_id: 256 + logical as u32,
                    physical_core_index: p as u16,
                    efficiency_class: 1,
                    is_p_core: true,
                    is_e_core: false,
                    ccd_index: 0,
                    is_smt_sibling: t == 1,
                    usage_pct: 0.0,
                });
            }
        }
        let e_start = p_phys_count * 2;
        for e in 0..e_phys_count {
            let logical = e_start + e;
            cores.push(CpuCoreInfo {
                logical_index: logical,
                cpu_set_id: 256 + logical as u32,
                physical_core_index: (p_phys_count + e) as u16,
                efficiency_class: 0,
                is_p_core: false,
                is_e_core: true,
                ccd_index: 1,
                is_smt_sibling: false,
                usage_pct: 0.0,
            });
        }
        CpuTopology {
            logical_count: cores.len(),
            physical_count: p_phys_count + e_phys_count,
            has_hybrid_cores: true,
            ccd_count: 2,
            has_smt: true,
            cpu_brand: format!("Intel Hybrid {}P+{}E", p_phys_count, e_phys_count),
            cores,
        }
    }

    fn make_amd_dual_ccd_topology(cores_per_ccd: usize) -> CpuTopology {
        let total_phys = cores_per_ccd * 2;
        let mut cores = Vec::with_capacity(total_phys * 2);
        for phys in 0..total_phys {
            let ccd = (phys / cores_per_ccd) as u8;
            for t in 0..2 {
                let logical = phys * 2 + t;
                cores.push(CpuCoreInfo {
                    logical_index: logical,
                    cpu_set_id: 256 + logical as u32,
                    physical_core_index: phys as u16,
                    efficiency_class: 0,
                    is_p_core: true,
                    is_e_core: false,
                    ccd_index: ccd,
                    is_smt_sibling: t == 1,
                    usage_pct: 0.0,
                });
            }
        }
        CpuTopology {
            logical_count: cores.len(),
            physical_count: total_phys,
            has_hybrid_cores: false,
            ccd_count: 2,
            has_smt: true,
            cpu_brand: format!("AMD Ryzen {}C/{}T Dual-CCD", total_phys, total_phys * 2),
            cores,
        }
    }

    #[test]
    fn format_core_summary_compresses_ranges() {
        assert_eq!(format_core_summary(&[]), "None");
        assert_eq!(format_core_summary(&[0]), "C0");
        assert_eq!(format_core_summary(&[0, 1, 2, 3, 4, 5, 8]), "C0-C5, C8");
        assert_eq!(format_core_summary(&[8, 2, 1, 0, 2, 9]), "C0-C2, C8-C9");
        assert_eq!(format_core_summary(&[0, 2, 4, 6]), "C0, C2, C4, C6");
    }

    #[test]
    fn normalize_core_indices_sorts_and_dedups() {
        let mut v = vec![5, 2, 5, 0, 3, 2];
        normalize_core_indices(&mut v);
        assert_eq!(v, vec![0, 2, 3, 5]);
    }

    #[test]
    fn intel_hybrid_8p16t_16e_matches_reference_columns_and_labels() {
        let topo = make_intel_hybrid_topology(8, 16);
        let cols = build_core_picker_columns(&topo);
        assert_eq!(cols.len(), 2);
        assert_eq!(cols[0].header, None);
        assert_eq!(cols[1].header, None);

        let expected_p: Vec<String> = (0..8)
            .flat_map(|p| [format!("P-Core {} T0", p), format!("P-Core {} T1", p)])
            .collect();
        let actual_p: Vec<String> = cols[0].items.iter().map(|i| i.label.clone()).collect();
        assert_eq!(actual_p, expected_p);
        assert_eq!(
            cols[0]
                .items
                .iter()
                .map(|i| i.logical_index)
                .collect::<Vec<_>>(),
            (0..16).collect::<Vec<_>>()
        );

        let expected_e: Vec<String> = (8..24).map(|e| format!("E-Core {}", e)).collect();
        let actual_e: Vec<String> = cols[1].items.iter().map(|i| i.label.clone()).collect();
        assert_eq!(actual_e, expected_e);
        assert_eq!(
            cols[1]
                .items
                .iter()
                .map(|i| i.logical_index)
                .collect::<Vec<_>>(),
            (16..32).collect::<Vec<_>>()
        );
    }

    #[test]
    fn intel_hybrid_4p8t_8e_demo_simulator_labels() {
        let topo = make_intel_hybrid_topology(4, 8);
        let cols = build_core_picker_columns(&topo);
        assert_eq!(cols.len(), 2);

        let actual_p: Vec<&str> = cols[0].items.iter().map(|i| i.label.as_str()).collect();
        assert_eq!(
            actual_p,
            vec![
                "P-Core 0 T0",
                "P-Core 0 T1",
                "P-Core 1 T0",
                "P-Core 1 T1",
                "P-Core 2 T0",
                "P-Core 2 T1",
                "P-Core 3 T0",
                "P-Core 3 T1",
            ]
        );

        let actual_e: Vec<&str> = cols[1].items.iter().map(|i| i.label.as_str()).collect();
        assert_eq!(
            actual_e,
            vec![
                "E-Core 4",
                "E-Core 5",
                "E-Core 6",
                "E-Core 7",
                "E-Core 8",
                "E-Core 9",
                "E-Core 10",
                "E-Core 11",
            ]
        );
    }

    #[test]
    fn amd_dual_ccd_16c32t_builds_two_ccd_columns() {
        let topo = make_amd_dual_ccd_topology(8);
        let cols = build_core_picker_columns(&topo);
        assert_eq!(cols.len(), 2);
        assert_eq!(cols[0].header.as_deref(), Some("CCD 0"));
        assert_eq!(cols[1].header.as_deref(), Some("CCD 1"));

        let expected_ccd0: Vec<String> = (0..8)
            .flat_map(|p| [format!("Core {} T0", p), format!("Core {} T1", p)])
            .collect();
        let expected_ccd1: Vec<String> = (8..16)
            .flat_map(|p| [format!("Core {} T0", p), format!("Core {} T1", p)])
            .collect();

        assert_eq!(
            cols[0]
                .items
                .iter()
                .map(|i| i.label.clone())
                .collect::<Vec<_>>(),
            expected_ccd0
        );
        assert_eq!(
            cols[1]
                .items
                .iter()
                .map(|i| i.label.clone())
                .collect::<Vec<_>>(),
            expected_ccd1
        );
    }

    #[test]
    fn non_smt_8c8t_omits_thread_suffix_and_uses_single_column() {
        let topo = CpuTopology::flat_fallback(8, "8C/8T CPU".to_string());
        let cols = build_core_picker_columns(&topo);
        assert_eq!(cols.len(), 1);
        assert_eq!(cols[0].header, None);
        let labels: Vec<String> = cols[0].items.iter().map(|i| i.label.clone()).collect();
        let expected: Vec<String> = (0..8).map(|i| format!("Core {}", i)).collect();
        assert_eq!(labels, expected);
    }

    #[test]
    fn standard_64_core_splits_into_four_columns_of_sixteen_rows() {
        let topo = CpuTopology::flat_fallback(64, "64-Core CPU".to_string());
        let cols = build_core_picker_columns(&topo);
        assert_eq!(cols.len(), 4);
        for col in &cols {
            assert!(col.items.len() <= PICKER_MAX_ROWS_PER_COL);
            assert_eq!(col.items.len(), 16);
        }
        assert_eq!(cols[0].items[0].label, "Core 0");
        assert_eq!(cols[3].items[15].label, "Core 63");
    }

    #[test]
    fn core_picker_renders_cleanly_for_4_16_24_and_64_cores() {
        let ctx = egui::Context::default();
        for core_count in [4usize, 16, 24, 64] {
            let topo = CpuTopology::flat_fallback(core_count, format!("{}-Core CPU", core_count));
            let usage = vec![35.0_f32; core_count];
            let mut selected = vec![3, 1, 3, 0];
            let _ = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let changed = core_picker(
                        ui,
                        ("test_picker", core_count),
                        &topo,
                        &usage,
                        &mut selected,
                    );
                    assert!(!changed);
                });
            });
            assert_eq!(selected, vec![0, 1, 3]);
        }

        // Also render Intel Hybrid 8P(16T) + 16E and AMD Dual-CCD 16C/32T topologies
        for (tag, topo) in [
            ("hybrid_32t", make_intel_hybrid_topology(8, 16)),
            ("amd_dual_ccd_32t", make_amd_dual_ccd_topology(8)),
        ] {
            let usage = vec![25.0_f32; topo.logical_count];
            let mut selected = vec![2, 4, 6, 8, 10, 12, 14];
            let output = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let changed =
                        core_picker(ui, ("test_picker_topo", tag), &topo, &usage, &mut selected);
                    assert!(!changed);
                });
            });
            assert!(!output.shapes.is_empty());
        }
    }
}
