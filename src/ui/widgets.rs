use eframe::egui::{
    self, Align2, Color32, FontId, Pos2, Rect, RichText, Rounding, Sense, Stroke, Vec2,
};

use crate::models::{AppStatusKind, CorePartition};
use crate::ui::theme;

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
