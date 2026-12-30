use eframe::egui::{
    self, Align2, Color32, FontId, Pos2, Rect, RichText, Rounding, Sense, Stroke, Vec2,
};

use crate::models::{AppStatusKind, CorePartition, CoreRestrictionMode, CpuTopology};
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
    let mut changed = false;
    let total_cores = topology.cores.len().max(topology.logical_count).max(1);
    let avail_w = ui.available_width().max(220.0);
    let cell_gap = 6.0;
    let min_cell_w = 56.0;
    let max_cols = ((avail_w + cell_gap) / (min_cell_w + cell_gap))
        .floor()
        .max(4.0) as usize;
    let cols = total_cores.min(max_cols).clamp(1, 16);
    let rows = total_cores.div_ceil(cols);
    let cell_w =
        ((avail_w - cell_gap * (cols.saturating_sub(1) as f32)) / cols as f32).clamp(48.0, 96.0);
    let cell_h = 56.0;

    let grid_h = rows as f32 * cell_h + (rows.saturating_sub(1) as f32) * cell_gap;
    let (grid_rect, response) =
        ui.allocate_exact_size(Vec2::new(avail_w, grid_h), Sense::click_and_drag());

    let (primary_pressed, primary_down, primary_released, pointer_pos) = ui.input(|i| {
        (
            i.pointer.primary_pressed(),
            i.pointer.primary_down(),
            i.pointer.primary_released(),
            i.pointer.interact_pos().or_else(|| i.pointer.hover_pos()),
        )
    });

    // Determine if pointer is inside one of our tiles
    let hit_core = pointer_pos.and_then(|pos| {
        if !grid_rect.contains(pos) {
            return None;
        }
        for idx in 0..total_cores {
            let row = idx / cols;
            let col = idx % cols;
            let x = grid_rect.left() + col as f32 * (cell_w + cell_gap);
            let y = grid_rect.top() + row as f32 * (cell_h + cell_gap);
            let rect = Rect::from_min_size(Pos2::new(x, y), Vec2::new(cell_w, cell_h));
            if rect.contains(pos) {
                return Some(idx);
            }
        }
        None
    });

    // Click starts a drag-paint stroke; holding LMB paints every hovered tile with the same state
    if primary_pressed {
        if let Some(idx) = hit_core {
            let currently_selected = selected_cores.contains(&idx);
            let next_state = !currently_selected;
            *drag_paint_state = Some(next_state);
            set_core_selected(selected_cores, idx, next_state);
            changed = true;
        }
    } else if primary_down {
        if let (Some(paint_on), Some(idx)) = (*drag_paint_state, hit_core) {
            if selected_cores.contains(&idx) != paint_on {
                set_core_selected(selected_cores, idx, paint_on);
                changed = true;
            }
        }
    }

    if primary_released || !primary_down {
        *drag_paint_state = None;
    }

    let accent = match mode {
        CoreRestrictionMode::CpuSet => theme::ACCENT_CYAN,
        CoreRestrictionMode::Affinity => theme::ACCENT_AMBER,
        CoreRestrictionMode::None => theme::ACCENT_DISCORD,
    };

    let painter = ui.painter();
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

        let is_selected = selected_cores.contains(&idx);
        let is_hovered = hit_core == Some(idx);
        let rounding = Rounding::same(6.0);

        let fill = if is_selected {
            if is_hovered {
                theme::with_alpha(accent, 78)
            } else {
                theme::with_alpha(accent, 48)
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

        // Top-left: Core #
        painter.text(
            Pos2::new(rect.left() + 6.0, rect.top() + 5.0),
            Align2::LEFT_TOP,
            format!("C{}", idx),
            FontId::monospace(11.0),
            if is_selected {
                theme::TEXT_PRIMARY
            } else {
                theme::TEXT_SECONDARY
            },
        );

        // Top-right: P/E or CCD badge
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
                (format!("CCD{}", info.ccd_index), c)
            } else {
                (String::new(), theme::TEXT_MUTED)
            };

            if !tag_text.is_empty() {
                painter.text(
                    Pos2::new(rect.right() - 5.0, rect.top() + 5.0),
                    Align2::RIGHT_TOP,
                    tag_text,
                    FontId::monospace(9.0),
                    if is_selected {
                        tag_color
                    } else {
                        theme::with_alpha(tag_color, 160)
                    },
                );
            }
        }

        // Middle: ON/OFF indicator + optional SMT label
        let smt_suffix = core_info
            .filter(|c| c.is_smt_sibling)
            .map(|_| " · SMT")
            .unwrap_or("");
        let state_text = if is_selected {
            format!("ON{}", smt_suffix)
        } else {
            format!("OFF{}", smt_suffix)
        };
        painter.text(
            Pos2::new(rect.center().x, rect.center().y + 1.0),
            Align2::CENTER_CENTER,
            state_text,
            FontId::proportional(9.5),
            if is_selected {
                accent
            } else {
                theme::TEXT_MUTED
            },
        );

        // Mini live CPU load bar along the bottom of the tile
        let bar_margin = 6.0;
        let bar_h = 5.0;
        let bar_bg = Rect::from_min_max(
            Pos2::new(rect.left() + bar_margin, rect.bottom() - bar_h - 5.0),
            Pos2::new(rect.right() - bar_margin, rect.bottom() - 5.0),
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
                idx,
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
            "Selected in mask (click or drag to unselect)".to_string()
        } else {
            "Excluded from mask (click or drag to select)".to_string()
        });
    }
    lines.join("\n")
}
