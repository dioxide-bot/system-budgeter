use eframe::egui::{
    self, Align2, Color32, FontId, Pos2, Rect, RichText, Rounding, Sense, Stroke, Vec2,
};

use crate::branding;
use crate::models::{AppStatusKind, CorePartition, CoreRestrictionMode, CpuTopology};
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

/// Renders an application runtime status badge (`Vanguard Protected`, `Enforced`, `Trimmed`, `Idle`, `Access Denied`).
pub fn app_status_badge(
    ui: &mut egui::Ui,
    status: AppStatusKind,
    notes: &str,
    is_vanguard_game: bool,
) {
    let (label, color) = match status {
        AppStatusKind::ProtectedGame => {
            if is_vanguard_game {
                ("Vanguard Protected", theme::ACCENT_GAME)
            } else {
                ("Protected (Safe)", theme::ACCENT_CYAN)
            }
        }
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

/// Visual CPU Core Map showing logical cores partitioned into Game-Reserved Cores (crimson/cyan)
/// and Background-Pinned Cores (blurple/emerald).
pub fn draw_cpu_core_map(
    ui: &mut egui::Ui,
    partition: &CorePartition,
    game_name: &str,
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
                        "{} logical cores  |  Game: {} (0x{:X})  |  BG: {} (0x{:X})",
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
                    "Background-Pinned Core: Spotify, Discord, and capped background apps are pinned here.",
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
                    "GAME",
                    "Game-Reserved Core: Kept clear of pinned background apps so the game has clean L2/L3 cache.",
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
                            game_name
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
                    RichText::new(format!("{} Reserved Cores", game_name))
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
                    RichText::new("Background-Pinned Cores (Affinity Isolated)")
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
            "Windows CPU Set (Soft Hint): Steers the OS scheduler toward the chosen cores without hard-locking threads or injecting memory. Anti-cheat friendly."
        }
        CoreRestrictionMode::Affinity => {
            "Hard Process Affinity: Strictly pins process threads to the selected logical core bitmask (ideal for keeping background apps off gaming cores)."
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
            let usage = per_core_usage
                .get(idx)
                .copied()
                .or_else(|| core_info.map(|c| c.usage_pct))
                .unwrap_or(0.0)
                .clamp(0.0, 100.0);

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
                hovered_tip = Some(format_core_tooltip(idx, core_info, topology, usage, None));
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

/// Computes a balanced grid column count for `total_cores` within `avail_w`.
fn compute_grid_columns(total_cores: usize, avail_w: f32, min_cell_w: f32, cell_gap: f32) -> usize {
    let total = total_cores.max(1);
    let max_cols = ((avail_w + cell_gap) / (min_cell_w + cell_gap))
        .floor()
        .clamp(1.0, 16.0) as usize;
    if total <= max_cols {
        return total;
    }
    let rows = total.div_ceil(max_cols);
    total.div_ceil(rows).clamp(1, max_cols)
}

/// Ensures `selected` is strictly sorted and deduplicated.
fn normalize_core_indices(selected: &mut Vec<usize>) {
    selected.sort_unstable();
    selected.dedup();
}

/// CPU Set Setter-style interactive logical core picker with quick selection presets,
/// checkbox-style core tiles (`C0..CN`, P/E, CCD, SMT tags, mini live load bar),
/// click-toggle and left-mouse drag-painting, and a compact selection summary.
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
                        && quick_chip_button(ui, "P-cores", theme::ACCENT_GAME, Some(theme::ACCENT_GAME))
                            .on_hover_text("Select all Performance cores (ideal for games)")
                            .clicked()
                        && apply_preset(selected, p_cores)
                    {
                        changed = true;
                    }

                    let e_cores = topology.e_core_indices();
                    if !e_cores.is_empty()
                        && quick_chip_button(ui, "E-cores", theme::ACCENT_TEAL, Some(theme::ACCENT_TEAL))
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

            // 2. Click-and-drag checkbox core grid with per-picker transient drag state
            let drag_state_id = ui.id().with("drag_paint_state");
            let mut drag_paint_state: Option<bool> = ui
                .ctx()
                .data(|d| d.get_temp(drag_state_id))
                .unwrap_or(None);

            if draw_core_picker_grid(
                ui,
                topology,
                &all_indices,
                per_core_usage,
                selected,
                &mut drag_paint_state,
                theme::ACCENT_CYAN,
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
                format!("{}/{} cores ({})", selected_count, total_cores, summary_ranges)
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
                    RichText::new("Click or drag across tiles to paint")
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

fn draw_core_picker_grid(
    ui: &mut egui::Ui,
    topology: &CpuTopology,
    all_indices: &[usize],
    per_core_usage: &[f32],
    selected_cores: &mut Vec<usize>,
    drag_paint_state: &mut Option<bool>,
    accent: Color32,
) -> bool {
    let mut changed = false;
    let total_cores = all_indices.len().max(1);
    let avail_w = ui.available_width().max(200.0);
    let cell_gap = 5.0;
    let min_cell_w = 54.0;
    let cols = compute_grid_columns(total_cores, avail_w, min_cell_w, cell_gap);
    let rows = total_cores.div_ceil(cols);
    let cell_w =
        ((avail_w - cell_gap * (cols.saturating_sub(1) as f32)) / cols as f32).clamp(44.0, 88.0);
    let cell_h = 48.0;

    let grid_w = (cols as f32 * cell_w + (cols.saturating_sub(1) as f32) * cell_gap).min(avail_w);
    let grid_h = rows as f32 * cell_h + (rows.saturating_sub(1) as f32) * cell_gap;
    let (grid_rect, response) =
        ui.allocate_exact_size(Vec2::new(grid_w, grid_h), Sense::click_and_drag());

    let (primary_pressed, primary_down, primary_released, pointer_pos) = ui.input(|i| {
        (
            i.pointer.primary_pressed(),
            i.pointer.primary_down(),
            i.pointer.primary_released(),
            i.pointer.interact_pos().or_else(|| i.pointer.hover_pos()),
        )
    });

    let hit_core = pointer_pos.and_then(|pos| {
        if !grid_rect.contains(pos) {
            return None;
        }
        for (slot, &core_idx) in all_indices.iter().enumerate() {
            let row = slot / cols;
            let col = slot % cols;
            let x = grid_rect.left() + col as f32 * (cell_w + cell_gap);
            let y = grid_rect.top() + row as f32 * (cell_h + cell_gap);
            let rect = Rect::from_min_size(Pos2::new(x, y), Vec2::new(cell_w, cell_h));
            if rect.contains(pos) {
                return Some(core_idx);
            }
        }
        None
    });

    // Start a drag-paint stroke only when this widget is directly interacted with (not occluded by a popup)
    let pointer_targets_grid = response.hovered() || response.is_pointer_button_down_on();
    if primary_pressed && pointer_targets_grid {
        if let Some(core_idx) = hit_core {
            let next_state = !selected_cores.contains(&core_idx);
            *drag_paint_state = Some(next_state);
            set_core_selected(selected_cores, core_idx, next_state);
            changed = true;
        }
    } else if primary_down {
        if let (Some(paint_on), Some(core_idx)) = (*drag_paint_state, hit_core) {
            if selected_cores.contains(&core_idx) != paint_on {
                set_core_selected(selected_cores, core_idx, paint_on);
                changed = true;
            }
        }
    }

    if primary_released || !primary_down {
        *drag_paint_state = None;
    }

    let painter = ui.painter();
    let mut hovered_tip: Option<String> = None;

    for (slot, &core_idx) in all_indices.iter().enumerate() {
        let row = slot / cols;
        let col = slot % cols;
        let x = grid_rect.left() + col as f32 * (cell_w + cell_gap);
        let y = grid_rect.top() + row as f32 * (cell_h + cell_gap);
        let rect = Rect::from_min_size(Pos2::new(x, y), Vec2::new(cell_w, cell_h));

        let core_info = topology.cores.iter().find(|c| c.logical_index == core_idx);
        let usage = per_core_usage
            .get(core_idx)
            .copied()
            .or_else(|| core_info.map(|c| c.usage_pct))
            .unwrap_or(0.0)
            .clamp(0.0, 100.0);

        let is_selected = selected_cores.contains(&core_idx);
        let is_hovered = pointer_targets_grid && hit_core == Some(core_idx);
        let rounding = Rounding::same(5.0);

        let fill = if is_selected {
            if is_hovered {
                theme::with_alpha(accent, 84)
            } else {
                theme::with_alpha(accent, 52)
            }
        } else if is_hovered {
            theme::BG_ELEVATED
        } else {
            theme::BG_INPUT
        };

        let border = if is_selected {
            Stroke::new(if is_hovered { 2.0_f32 } else { 1.5_f32 }, accent)
        } else if is_hovered {
            Stroke::new(1.2_f32, theme::BORDER_STRONG)
        } else {
            Stroke::new(1.0_f32, theme::BORDER_SUBTLE)
        };

        painter.rect_filled(rect, rounding, fill);
        painter.rect_stroke(rect, rounding, border);

        // Top-left: crisp checkbox square + core label C0..CN
        let cb_rect = Rect::from_min_size(
            Pos2::new(rect.left() + 5.0, rect.top() + 5.5),
            Vec2::splat(10.0),
        );
        if is_selected {
            painter.rect_filled(cb_rect, Rounding::same(2.0), accent);
            let p1 = Pos2::new(cb_rect.left() + 2.2, cb_rect.center().y + 0.3);
            let p2 = Pos2::new(cb_rect.center().x - 0.6, cb_rect.bottom() - 2.3);
            let p3 = Pos2::new(cb_rect.right() - 2.0, cb_rect.top() + 2.4);
            let check_stroke = Stroke::new(1.6_f32, theme::BG_BASE);
            painter.line_segment([p1, p2], check_stroke);
            painter.line_segment([p2, p3], check_stroke);
        } else {
            painter.rect_filled(cb_rect, Rounding::same(2.0), theme::BG_BASE);
            painter.rect_stroke(
                cb_rect,
                Rounding::same(2.0),
                Stroke::new(1.0_f32, theme::BORDER_STRONG),
            );
        }

        painter.text(
            Pos2::new(cb_rect.right() + 3.5, rect.top() + 5.0),
            Align2::LEFT_TOP,
            format!("C{}", core_idx),
            FontId::monospace(10.5),
            if is_selected {
                theme::TEXT_PRIMARY
            } else {
                theme::TEXT_SECONDARY
            },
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
                    Pos2::new(rect.right() - 4.5, rect.top() + 5.0),
                    Align2::RIGHT_TOP,
                    tag_text,
                    FontId::monospace(9.0),
                    if is_selected {
                        tag_color
                    } else {
                        theme::with_alpha(tag_color, 175)
                    },
                );
            }
        }

        // Middle row: live usage % (left) + SMT / secondary CCD badge (right)
        let mid_y = rect.top() + 26.5;
        painter.text(
            Pos2::new(rect.left() + 5.0, mid_y),
            Align2::LEFT_CENTER,
            format!("{:.0}%", usage),
            FontId::monospace(9.5),
            if is_selected {
                theme::TEXT_PRIMARY
            } else {
                theme::TEXT_MUTED
            },
        );

        if let Some(info) = core_info {
            let secondary_tag = match (
                topology.has_hybrid_cores && topology.ccd_count > 1,
                info.is_smt_sibling,
            ) {
                (true, true) if cell_w >= 68.0 => {
                    Some((format!("D{}·S", info.ccd_index), theme::TEXT_SECONDARY))
                }
                (_, true) => Some(("SMT".to_string(), theme::TEXT_MUTED)),
                (true, false) => {
                    let c = if info.ccd_index == 0 {
                        theme::ACCENT_CYAN
                    } else {
                        theme::ACCENT_VIOLET
                    };
                    Some((format!("D{}", info.ccd_index), theme::with_alpha(c, 190)))
                }
                (false, false) => None,
            };
            if let Some((tag, color)) = secondary_tag {
                painter.text(
                    Pos2::new(rect.right() - 4.5, mid_y),
                    Align2::RIGHT_CENTER,
                    tag,
                    FontId::proportional(8.5),
                    color,
                );
            }
        }

        // Bottom: mini live CPU utilization bar
        let bar_margin = 5.0;
        let bar_h = 4.0;
        let bar_bg = Rect::from_min_max(
            Pos2::new(rect.left() + bar_margin, rect.bottom() - bar_h - 4.5),
            Pos2::new(rect.right() - bar_margin, rect.bottom() - 4.5),
        );
        painter.rect_filled(bar_bg, Rounding::same(2.0), theme::BG_BASE);

        let load_w = bar_bg.width() * (usage / 100.0);
        if load_w >= 1.5 {
            let load_rect =
                Rect::from_min_max(bar_bg.min, Pos2::new(bar_bg.left() + load_w, bar_bg.max.y));
            painter.rect_filled(
                load_rect,
                Rounding::same(2.0),
                theme::core_usage_color(usage),
            );
        }

        if is_hovered {
            hovered_tip = Some(format_core_tooltip(
                core_idx,
                core_info,
                topology,
                usage,
                Some(is_selected),
            ));
        }
    }

    if let Some(tip) = hovered_tip {
        response.on_hover_text(tip);
    }

    changed
}

/// Interactive CPU Set Setter-style click-and-drag logical core selector grid.
///
/// Clicking any core tile toggles its inclusion and dragging across neighboring tiles
/// paints that same selected/unselected state smoothly in a single sweep.
/// Returns `true` if `selected_cores` was modified on this frame.
pub fn draw_interactive_core_grid(
    ui: &mut egui::Ui,
    topology: &CpuTopology,
    per_core_usage: &[f32],
    selected_cores: &mut Vec<usize>,
    drag_paint_state: &mut Option<bool>,
    mode: CoreRestrictionMode,
) -> bool {
    let all_indices: Vec<usize> = if topology.cores.is_empty() {
        (0..topology.logical_count.max(1)).collect()
    } else {
        let mut v = topology.all_core_indices();
        v.sort_unstable();
        v.dedup();
        v
    };
    let accent = match mode {
        CoreRestrictionMode::CpuSet => theme::ACCENT_CYAN,
        CoreRestrictionMode::Affinity => theme::ACCENT_AMBER,
        CoreRestrictionMode::None => theme::ACCENT_DISCORD,
    };
    draw_core_picker_grid(
        ui,
        topology,
        &all_indices,
        per_core_usage,
        selected_cores,
        drag_paint_state,
        accent,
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
    info: Option<&crate::models::CpuCoreInfo>,
    topology: &CpuTopology,
    usage: f32,
    selected: Option<bool>,
) -> String {
    let mut lines = vec![format!("Logical Core C{} — {:.1}% load", idx, usage)];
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

    #[test]
    fn format_core_summary_compresses_ranges() {
        assert_eq!(format_core_summary(&[]), "None");
        assert_eq!(format_core_summary(&[0]), "C0");
        assert_eq!(format_core_summary(&[0, 1, 2, 3, 4, 5, 8]), "C0-C5, C8");
        assert_eq!(format_core_summary(&[8, 2, 1, 0, 2, 9]), "C0-C2, C8-C9");
        assert_eq!(format_core_summary(&[0, 2, 4, 6]), "C0, C2, C4, C6");
    }

    #[test]
    fn grid_columns_wrap_cleanly_for_4_to_64_cores() {
        assert_eq!(compute_grid_columns(4, 500.0, 54.0, 5.0), 4);
        assert_eq!(compute_grid_columns(8, 500.0, 54.0, 5.0), 8);
        assert_eq!(compute_grid_columns(16, 600.0, 54.0, 5.0), 8);
        assert_eq!(compute_grid_columns(32, 600.0, 54.0, 5.0), 8);
        assert_eq!(compute_grid_columns(64, 1000.0, 54.0, 5.0), 16);
        assert!(compute_grid_columns(64, 300.0, 54.0, 5.0) <= 5);
    }

    #[test]
    fn normalize_core_indices_sorts_and_dedups() {
        let mut v = vec![5, 2, 5, 0, 3, 2];
        normalize_core_indices(&mut v);
        assert_eq!(v, vec![0, 2, 3, 5]);
    }

    #[test]
    fn core_picker_renders_cleanly_for_4_16_and_64_cores() {
        let ctx = egui::Context::default();
        for core_count in [4usize, 16, 64] {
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
    }
}
