use std::collections::BTreeMap;

use eframe::egui::{self, Color32, RichText, Rounding, Stroke, Vec2};

use crate::allocator::AllocatorEngine;
use crate::models::{
    normalize_exe_name, AppBudgetRule, AppRuntimeStatus, AppStatusKind, CoreMask,
    CoreRestrictionMode, PriorityClass,
};
use crate::ui::theme;
use crate::ui::widgets::{self, BarMarker, BarSegment};

/// Transient UI state for the Live Allocation Dashboard view.
pub struct DashboardState {
    pub show_how_it_works: bool,
    pub show_add_app_picker: bool,
    pub process_search: String,
    pub custom_app_name: String,
    pub custom_exe_name: String,
    pub custom_ram_pct: f32,
    pub custom_cpu_pct: f32,
}

impl Default for DashboardState {
    fn default() -> Self {
        Self {
            show_how_it_works: true,
            show_add_app_picker: false,
            process_search: String::new(),
            custom_app_name: String::new(),
            custom_exe_name: String::new(),
            custom_ram_pct: 8.0,
            custom_cpu_pct: 10.0,
        }
    }
}

/// Renders the complete Live Allocation Dashboard tab.
pub fn show(ui: &mut egui::Ui, engine: &mut AllocatorEngine, state: &mut DashboardState) {
    let snapshot = engine.snapshot().clone();
    let app_statuses: Vec<AppRuntimeStatus> = engine.app_statuses().to_vec();
    let core_partition = engine.core_partition().clone();
    let enforcement_active = engine.is_enforcement_enabled();
    let auto_activated = engine.is_auto_activated();
    let high_perf_active = engine.is_high_performance_power_active();
    let profile_snapshot = engine.active_profile().clone();

    let total_ram_bytes = snapshot.total_ram_bytes.max(1);
    let total_ram_mb = total_ram_bytes as f64 / (1024.0 * 1024.0);
    let game_display = if profile_snapshot.target_game_display_name.trim().is_empty() {
        profile_snapshot.target_game_exe.clone()
    } else {
        profile_snapshot.target_game_display_name.clone()
    };

    egui::ScrollArea::vertical()
        .id_salt("dashboard_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 12.0;

            // 1. Honest OS Reality Callout Banner (collapsible info strip)
            render_how_it_works_banner(ui, state);

            // 2. Live Telemetry KPI Strip (4 compact tactical tiles)
            let game_status = app_statuses.first();
            let game_running = snapshot.active_game_detected.is_some();
            let game_live_ram_pct = game_status.map(|s| s.current_ram_pct).unwrap_or(0.0);
            let game_live_ram_gb = game_status
                .map(|s| s.current_ram_mb / 1024.0)
                .unwrap_or(0.0);
            let game_target_gb =
                (total_ram_mb * (profile_snapshot.game_ram_target_pct as f64 / 100.0)) / 1024.0;
            let allocated_pct = profile_snapshot.allocated_total_ram_pct();
            let remaining_pool_pct = profile_snapshot.budget_remaining_pct();

            ui.columns(4, |cols| {
                widgets::metric_tile(
                    &mut cols[0],
                    "SYSTEM RAM",
                    &format!("{:.1}%", snapshot.used_ram_pct()),
                    &format!(
                        "{:.1} / {:.1} GB used",
                        snapshot.used_ram_gb(),
                        snapshot.total_ram_gb()
                    ),
                    theme::ACCENT_CYAN,
                );

                let (game_val, game_sub, game_accent) = if game_running {
                    (
                        format!("{:.1}% RAM", game_live_ram_pct),
                        format!(
                            "{} live ({:.2} GB / {:.1} GB target)",
                            game_display, game_live_ram_gb, game_target_gb
                        ),
                        theme::ACCENT_GAME,
                    )
                } else {
                    (
                        "Standby".to_string(),
                        format!(
                            "Waiting for {} ({:.0}% reserved)",
                            profile_snapshot.target_game_exe,
                            profile_snapshot.game_ram_target_pct
                        ),
                        theme::TEXT_MUTED,
                    )
                };
                widgets::metric_tile(
                    &mut cols[1],
                    "TARGET GAME",
                    &game_val,
                    &game_sub,
                    game_accent,
                );

                let pool_accent = if remaining_pool_pct < -0.1 {
                    theme::ACCENT_AMBER
                } else if enforcement_active {
                    theme::STATUS_OK
                } else {
                    theme::ACCENT_DISCORD
                };
                let pool_sub = if remaining_pool_pct < -0.1 {
                    format!(
                        "Over {:.0}% pool by {:.1}%",
                        profile_snapshot.target_ram_total_pct,
                        remaining_pool_pct.abs()
                    )
                } else {
                    format!(
                        "Target pool {:.0}%  |  {:.1}% buffer",
                        profile_snapshot.target_ram_total_pct, remaining_pool_pct
                    )
                };
                widgets::metric_tile(
                    &mut cols[2],
                    "ACTIVE BUDGET POOL",
                    &format!("{:.1}%", allocated_pct),
                    &pool_sub,
                    pool_accent,
                );

                let cpu_sub = format!(
                    "{} game / {} bg cores{}",
                    core_partition.game_cores.len(),
                    core_partition.background_cores.len(),
                    if high_perf_active {
                        "  |  High Perf"
                    } else if auto_activated {
                        "  |  Watchdog"
                    } else {
                        ""
                    }
                );
                widgets::metric_tile(
                    &mut cols[3],
                    "CPU LOAD & SPLIT",
                    &format!("{:.1}%", snapshot.total_cpu_pct),
                    &cpu_sub,
                    if enforcement_active {
                        theme::ACCENT_SPOTIFY
                    } else {
                        theme::ACCENT_CYAN
                    },
                );
            });

            // 3. Stacked Resource Allocation Card (RAM bar + CPU bar + CPU Core Map)
            theme::card_frame().show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 14.0;
                widgets::section_header(
                    ui,
                    "Live Resource Allocation & Core Partition",
                    Some(if enforcement_active {
                        "Enforcement ACTIVE — background apps capped & isolated"
                    } else {
                        "Previewing configured budgets — click ENGAGE BUDGET to enforce"
                    }),
                );

                // Build RAM stacked segments
                let mut ram_segments: Vec<BarSegment> = Vec::new();

                // Target game live usage + optional reserved headroom slice
                let game_budget_pct = profile_snapshot.game_ram_target_pct.max(0.0);
                let game_live_pct = game_live_ram_pct.max(0.0);
                if game_live_pct > 0.05 {
                    ram_segments.push(BarSegment {
                        label: game_display.clone(),
                        pct: game_live_pct,
                        color: theme::ACCENT_GAME,
                        detail: format!(
                            "Live usage: {:.0} MB ({:.1}%)\nReserved headroom target: {:.0} MB ({:.1}%)",
                            game_status.map(|s| s.current_ram_mb).unwrap_or(0.0),
                            game_live_pct,
                            total_ram_mb * (game_budget_pct as f64 / 100.0),
                            game_budget_pct
                        ),
                        is_budget_headroom: false,
                    });
                }
                if game_budget_pct > game_live_pct + 0.2 {
                    let headroom_delta = game_budget_pct - game_live_pct;
                    ram_segments.push(BarSegment {
                        label: format!("{} Headroom", game_display),
                        pct: headroom_delta,
                        color: theme::ACCENT_GAME,
                        detail: format!(
                            "Unclaimed reserved headroom for {}\nTarget: {:.1}% ({:.0} MB) | Live: {:.1}%",
                            game_display,
                            game_budget_pct,
                            total_ram_mb * (game_budget_pct as f64 / 100.0),
                            game_live_pct
                        ),
                        is_budget_headroom: true,
                    });
                }

                // Managed background apps
                let mut bg_live_ram_sum: f32 = 0.0;
                for (idx, rule) in profile_snapshot.background_apps.iter().enumerate() {
                    if !rule.enabled {
                        continue;
                    }
                    let accent = theme::app_accent_color(&rule.app_name, &rule.exe_name, idx);
                    let status = app_statuses.iter().skip(1).find(|s| {
                        s.app_name.eq_ignore_ascii_case(&rule.app_name)
                            || s.exe_name.eq_ignore_ascii_case(&rule.exe_name)
                    });
                    let live_pct = status.map(|s| s.current_ram_pct).unwrap_or(0.0);
                    let live_mb = status.map(|s| s.current_ram_mb).unwrap_or(0.0);
                    let budget_mb = total_ram_mb * (rule.ram_budget_pct as f64 / 100.0);
                    bg_live_ram_sum += live_pct;

                    if live_pct > 0.05 {
                        ram_segments.push(BarSegment {
                            label: rule.app_name.clone(),
                            pct: live_pct,
                            color: accent,
                            detail: format!(
                                "Live RAM: {:.0} MB ({:.1}%)\nConfigured RAM Budget: {:.0} MB ({:.1}%)\nCPU Hard Cap: {:.0}%",
                                live_mb, live_pct, budget_mb, rule.ram_budget_pct, rule.cpu_cap_pct
                            ),
                            is_budget_headroom: false,
                        });
                    } else {
                        // Show faint reserved slice so the user sees the configured budget slot even when app is idle
                        ram_segments.push(BarSegment {
                            label: format!("{} (Cap)", rule.app_name),
                            pct: rule.ram_budget_pct.max(0.0),
                            color: accent,
                            detail: format!(
                                "{} is currently idle / not running\nConfigured RAM Budget: {:.0} MB ({:.1}%)\nCPU Hard Cap: {:.0}%",
                                rule.app_name, budget_mb, rule.ram_budget_pct, rule.cpu_cap_pct
                            ),
                            is_budget_headroom: true,
                        });
                    }
                }

                // Other / OS processes
                let total_used_pct = snapshot.used_ram_pct();
                let managed_live_pct = game_live_pct + bg_live_ram_sum;
                let other_system_pct = (total_used_pct - managed_live_pct).max(0.0);
                if other_system_pct > 0.2 {
                    let other_gb =
                        snapshot.total_ram_gb() * (other_system_pct as f64 / 100.0);
                    ram_segments.push(BarSegment {
                        label: "OS & Other".to_string(),
                        pct: other_system_pct,
                        color: theme::SYSTEM_OTHER,
                        detail: format!(
                            "Windows kernel, drivers & unmanaged apps\nEstimated: {:.2} GB ({:.1}%)",
                            other_gb, other_system_pct
                        ),
                        is_budget_headroom: false,
                    });
                }

                let ram_markers = vec![BarMarker {
                    pct: profile_snapshot.target_ram_total_pct,
                    label: format!(
                        "{:.0}% Active Pool Target",
                        profile_snapshot.target_ram_total_pct
                    ),
                    color: theme::ACCENT_CYAN,
                }];

                let ram_summary = format!(
                    "{:.1} / {:.1} GB used  |  Allocated: {:.1}% / {:.0}% pool",
                    snapshot.used_ram_gb(),
                    snapshot.total_ram_gb(),
                    allocated_pct,
                    profile_snapshot.target_ram_total_pct
                );
                widgets::draw_stacked_allocation_bar(
                    ui,
                    "System RAM Allocation (0% – 100%)",
                    &ram_summary,
                    &ram_segments,
                    &ram_markers,
                );

                ui.add(egui::Separator::default().spacing(4.0));

                // Segmented CPU Load Bar
                let mut cpu_segments: Vec<BarSegment> = Vec::new();
                let mut managed_cpu_sum: f32 = 0.0;

                if let Some(gs) = game_status {
                    if gs.current_cpu_pct > 0.1 {
                        managed_cpu_sum += gs.current_cpu_pct;
                        cpu_segments.push(BarSegment {
                            label: game_display.clone(),
                            pct: gs.current_cpu_pct,
                            color: theme::ACCENT_GAME,
                            detail: format!(
                                "{} live CPU: {:.1}%\nAssigned {} primary logical cores",
                                game_display,
                                gs.current_cpu_pct,
                                core_partition.game_cores.len()
                            ),
                            is_budget_headroom: false,
                        });
                    }
                }

                for (idx, rule) in profile_snapshot.background_apps.iter().enumerate() {
                    if !rule.enabled {
                        continue;
                    }
                    let accent = theme::app_accent_color(&rule.app_name, &rule.exe_name, idx);
                    let status = app_statuses.iter().skip(1).find(|s| {
                        s.app_name.eq_ignore_ascii_case(&rule.app_name)
                            || s.exe_name.eq_ignore_ascii_case(&rule.exe_name)
                    });
                    let cpu_pct = status.map(|s| s.current_cpu_pct).unwrap_or(0.0);
                    if cpu_pct > 0.1 {
                        managed_cpu_sum += cpu_pct;
                        cpu_segments.push(BarSegment {
                            label: rule.app_name.clone(),
                            pct: cpu_pct,
                            color: accent,
                            detail: format!(
                                "{} live CPU: {:.1}%\nHard Job Object Cap: {:.0}%  |  Priority: {}",
                                rule.app_name,
                                cpu_pct,
                                rule.cpu_cap_pct,
                                rule.priority_class.label()
                            ),
                            is_budget_headroom: false,
                        });
                    }
                }

                let other_cpu = (snapshot.total_cpu_pct - managed_cpu_sum).max(0.0);
                if other_cpu > 0.2 {
                    cpu_segments.push(BarSegment {
                        label: "OS & Other".to_string(),
                        pct: other_cpu,
                        color: theme::SYSTEM_OTHER,
                        detail: format!("Other system & background CPU: {:.1}%", other_cpu),
                        is_budget_headroom: false,
                    });
                }

                widgets::draw_stacked_allocation_bar(
                    ui,
                    "Live CPU Utilization (0% – 100%)",
                    &format!(
                        "{:.1}% total CPU across {} logical cores",
                        snapshot.total_cpu_pct, snapshot.logical_cores
                    ),
                    &cpu_segments,
                    &[],
                );

                ui.add(egui::Separator::default().spacing(4.0));

                // Live Visual CPU Core Map
                widgets::draw_cpu_core_map(
                    ui,
                    &core_partition,
                    &game_display,
                    enforcement_active,
                );
            });

            // 4. Per-App Enforcement Cards / Table
            theme::card_frame().show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 10.0;

                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Application Budgets & Enforcement Controls")
                            .size(14.5)
                            .strong()
                            .color(theme::TEXT_PRIMARY),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let btn_label = if state.show_add_app_picker {
                            "Close App Picker"
                        } else {
                            "+ Add Background App"
                        };
                        let btn = egui::Button::new(
                            RichText::new(btn_label)
                                .size(12.5)
                                .strong()
                                .color(theme::ACCENT_CYAN),
                        )
                        .fill(theme::with_alpha(theme::ACCENT_CYAN, 24))
                        .stroke(Stroke::new(1.0_f32, theme::with_alpha(theme::ACCENT_CYAN, 140)))
                        .rounding(Rounding::same(5.0));
                        if ui.add(btn).clicked() {
                            state.show_add_app_picker = !state.show_add_app_picker;
                        }
                    });
                });

                // Optional Add-App Running Process Picker drawer
                if state.show_add_app_picker {
                    render_add_app_picker(ui, engine, &snapshot, state);
                }

                // Target Game Card (Protected / Headroom Target + CPU Set Core Mask Assignment)
                let core_masks: Vec<CoreMask> = engine.core_masks().to_vec();
                let allow_game_cpuset = engine.settings().allow_cpu_set_on_games;
                let game_mask_update = render_target_game_card(
                    ui,
                    &profile_snapshot,
                    game_status,
                    total_ram_mb,
                    &core_partition,
                    &core_masks,
                    allow_game_cpuset,
                );
                if let Some((new_mask_id, new_mode)) = game_mask_update {
                    engine.assign_game_core_mask(new_mask_id, new_mode);
                }

                // Background App Rule Cards
                let mut remove_index: Option<usize> = None;
                let mut any_rule_changed = false;

                {
                    let profile = engine.active_profile_mut();
                    if profile.background_apps.is_empty() {
                        theme::inner_card_frame().show(ui, |ui| {
                            ui.label(
                                RichText::new(
                                    "No background apps configured in this profile. Click \"+ Add Background App\" to cap Spotify, Discord, Chrome, OBS, or any running process.",
                                )
                                .color(theme::TEXT_MUTED),
                            );
                        });
                    }

                    for (idx, rule) in profile.background_apps.iter_mut().enumerate() {
                        let accent =
                            theme::app_accent_color(&rule.app_name, &rule.exe_name, idx);
                        let runtime = app_statuses.iter().skip(1).find(|s| {
                            s.app_name.eq_ignore_ascii_case(&rule.app_name)
                                || s.exe_name.eq_ignore_ascii_case(&rule.exe_name)
                        });

                        let (changed, requested_remove) = render_background_app_card(
                            ui,
                            idx,
                            rule,
                            runtime,
                            total_ram_mb,
                            accent,
                            &core_masks,
                        );
                        if changed {
                            any_rule_changed = true;
                        }
                        if requested_remove {
                            remove_index = Some(idx);
                        }
                    }

                    if let Some(idx) = remove_index {
                        if idx < profile.background_apps.len() {
                            profile.background_apps.remove(idx);
                            any_rule_changed = true;
                        }
                    }
                }

                // Trigger an immediate refresh when the user adjusts sliders/toggles while enforced
                if any_rule_changed && enforcement_active {
                    engine.tick();
                }
            });
        });
}

fn render_how_it_works_banner(ui: &mut egui::Ui, state: &mut DashboardState) {
    theme::callout_frame(theme::ACCENT_CYAN).show(ui, |ui| {
        ui.horizontal(|ui| {
            let toggle_icon = if state.show_how_it_works { "[-]" } else { "[+]" };
            if ui
                .add(
                    egui::Button::new(
                        RichText::new(toggle_icon)
                            .monospace()
                            .size(11.5)
                            .color(theme::ACCENT_CYAN),
                    )
                    .frame(false),
                )
                .clicked()
            {
                state.show_how_it_works = !state.show_how_it_works;
            }
            ui.label(
                RichText::new("How CoreAlloc Works (Honest Windows & Anti-Cheat Model)")
                    .size(12.5)
                    .strong()
                    .color(theme::TEXT_PRIMARY),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    RichText::new("Zero Injection  |  Job Objects + Affinity + EcoQoS + Working-Set Trim")
                        .size(11.0)
                        .color(theme::ACCENT_CYAN),
                );
            });
        });

        if state.show_how_it_works {
            ui.add_space(4.0);
            ui.label(
                RichText::new(
                    "How CoreAlloc Works: Windows apps only claim RAM they request, and Riot Vanguard protects Valorant's process. CoreAlloc guarantees Valorant gets uncontested RAM & CPU headroom by hard-capping CPU %, pinning cores, enabling EcoQoS, and trimming excess working-set RAM on Spotify, Discord, and background apps.",
                )
                .size(12.0)
                .color(theme::TEXT_SECONDARY),
            );
        }
    });
}

fn render_target_game_card(
    ui: &mut egui::Ui,
    profile: &crate::models::ResourceProfile,
    game_status: Option<&AppRuntimeStatus>,
    total_ram_mb: f64,
    core_partition: &crate::models::CorePartition,
    core_masks: &[CoreMask],
    allow_game_cpuset: bool,
) -> Option<(Option<String>, CoreRestrictionMode)> {
    let target_ram_mb = total_ram_mb * (profile.game_ram_target_pct as f64 / 100.0);
    let live_ram_mb = game_status.map(|s| s.current_ram_mb).unwrap_or(0.0);
    let live_ram_pct = game_status.map(|s| s.current_ram_pct).unwrap_or(0.0);
    let live_cpu_pct = game_status.map(|s| s.current_cpu_pct).unwrap_or(0.0);
    let status_kind = game_status.map(|s| s.status).unwrap_or(AppStatusKind::Idle);
    let notes = game_status.map(|s| s.notes.as_str()).unwrap_or("");
    let is_vanguard = profile
        .target_game_exe
        .to_ascii_lowercase()
        .contains("valorant");

    let mut chosen_mask = profile.game_core_mask_id.clone();
    let mut chosen_mode = profile.game_core_mode;
    let mut mask_updated = false;

    let frame_resp = egui::Frame::none()
        .fill(theme::with_alpha(theme::ACCENT_GAME, 16))
        .stroke(Stroke::new(
            1.0_f32,
            theme::with_alpha(theme::ACCENT_GAME, 95),
        ))
        .rounding(Rounding::same(6.0))
        .inner_margin(egui::Margin::symmetric(12.0, 9.0))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 6.0;

            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                let game_title = if profile.target_game_display_name.trim().is_empty() {
                    &profile.target_game_exe
                } else {
                    &profile.target_game_display_name
                };
                ui.label(
                    RichText::new(format!("TARGET GAME  {}", game_title))
                        .size(13.5)
                        .strong()
                        .color(theme::TEXT_PRIMARY),
                );
                ui.label(
                    RichText::new(&profile.target_game_exe)
                        .monospace()
                        .size(11.5)
                        .color(theme::TEXT_MUTED),
                );
                widgets::app_status_badge(ui, status_kind, notes, is_vanguard);

                let applied_label = game_status.and_then(|s| s.applied_core_mask_label.as_deref());
                let applied_mode = game_status
                    .map(|s| s.applied_core_mode)
                    .unwrap_or(profile.game_core_mode);
                widgets::core_mode_badge(ui, applied_mode, applied_label);

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        RichText::new(format!(
                            "Reserved Headroom: {:.1}% ({:.0} MB)  |  Live: {:.0} MB ({:.1}%)  |  CPU: {:.1}%  |  {} Primary Cores",
                            profile.game_ram_target_pct,
                            target_ram_mb,
                            live_ram_mb,
                            live_ram_pct,
                            live_cpu_pct,
                            core_partition.game_cores.len()
                        ))
                        .monospace()
                        .size(11.5)
                        .color(theme::TEXT_SECONDARY),
                    );
                });
            });

            // Second row: Core Mask assignment dropdown + CPU Set / Affinity mode selector
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(10.0, 4.0);
                ui.label(
                    RichText::new("Game Core Mask:")
                        .size(12.0)
                        .color(theme::TEXT_SECONDARY),
                );

                let current_mask_name = chosen_mask
                    .as_deref()
                    .and_then(|id| core_masks.iter().find(|m| m.id == id).map(|m| m.name.as_str()))
                    .unwrap_or("None (OS Default)");

                egui::ComboBox::from_id_salt("dashboard_target_game_core_mask")
                    .selected_text(RichText::new(current_mask_name).size(12.0))
                    .width(175.0)
                    .show_ui(ui, |ui| {
                        if ui
                            .selectable_value(&mut chosen_mask, None, "None (OS Default)")
                            .changed()
                        {
                            mask_updated = true;
                        }
                        for mask in core_masks {
                            if ui
                                .selectable_value(
                                    &mut chosen_mask,
                                    Some(mask.id.clone()),
                                    format!("{} ({}c)", mask.name, mask.core_indices.len()),
                                )
                                .changed()
                            {
                                mask_updated = true;
                            }
                        }
                    });

                ui.label(
                    RichText::new("Mode:")
                        .size(12.0)
                        .color(theme::TEXT_SECONDARY),
                );
                egui::ComboBox::from_id_salt("dashboard_target_game_core_mode")
                    .selected_text(RichText::new(chosen_mode.label()).size(12.0))
                    .width(120.0)
                    .show_ui(ui, |ui| {
                        if ui
                            .selectable_value(
                                &mut chosen_mode,
                                CoreRestrictionMode::CpuSet,
                                "CPU Set (Safe)",
                            )
                            .changed()
                        {
                            mask_updated = true;
                        }
                        if ui
                            .selectable_value(
                                &mut chosen_mode,
                                CoreRestrictionMode::None,
                                "Unrestricted",
                            )
                            .changed()
                        {
                            mask_updated = true;
                        }
                        if !profile.anti_cheat_safe_mode
                            && ui
                                .selectable_value(
                                    &mut chosen_mode,
                                    CoreRestrictionMode::Affinity,
                                    "Hard Affinity",
                                )
                                .changed()
                        {
                            mask_updated = true;
                        }
                    });

                if !allow_game_cpuset {
                    ui.label(
                        RichText::new("(Game CPU Set hints off in Settings — background isolation only)")
                            .size(11.0)
                            .color(theme::TEXT_MUTED),
                    );
                }
            });
        });

    let rect = frame_resp.response.rect;
    ui.painter().rect_filled(
        egui::Rect::from_min_max(
            egui::Pos2::new(rect.left() + 1.0, rect.top() + 5.0),
            egui::Pos2::new(rect.left() + 4.0, rect.bottom() - 5.0),
        ),
        Rounding::same(2.0),
        theme::ACCENT_GAME,
    );

    if mask_updated {
        if chosen_mask.is_some() && chosen_mode == CoreRestrictionMode::None {
            chosen_mode = CoreRestrictionMode::CpuSet;
        }
        Some((chosen_mask, chosen_mode))
    } else {
        None
    }
}

fn render_background_app_card(
    ui: &mut egui::Ui,
    idx: usize,
    rule: &mut AppBudgetRule,
    runtime: Option<&AppRuntimeStatus>,
    total_ram_mb: f64,
    accent: Color32,
    core_masks: &[CoreMask],
) -> (bool, bool) {
    let mut changed = false;
    let mut remove_clicked = false;

    let budget_mb = total_ram_mb * (rule.ram_budget_pct as f64 / 100.0);
    let live_ram_mb = runtime.map(|s| s.current_ram_mb).unwrap_or(0.0);
    let live_ram_pct = runtime.map(|s| s.current_ram_pct).unwrap_or(0.0);
    let live_cpu_pct = runtime.map(|s| s.current_cpu_pct).unwrap_or(0.0);
    let pid_count = runtime.map(|s| s.pids.len()).unwrap_or(0);
    let status_kind = runtime.map(|s| s.status).unwrap_or(AppStatusKind::Idle);
    let notes = runtime.map(|s| s.notes.as_str()).unwrap_or("");

    let frame_resp = theme::inner_card_frame().show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 8.0;

        // Top row: enable toggle, app title, exe, PIDs, status & core-mode badge, live telemetry, remove button
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;

            if widgets::toggle_switch(ui, &mut rule.enabled)
                .on_hover_text("Enable or pause resource limits for this application")
                .changed()
            {
                changed = true;
            }

            ui.label(
                RichText::new(&rule.app_name)
                    .size(14.0)
                    .strong()
                    .color(if rule.enabled {
                        theme::TEXT_PRIMARY
                    } else {
                        theme::TEXT_MUTED
                    }),
            );
            ui.label(
                RichText::new(&rule.exe_name)
                    .monospace()
                    .size(11.5)
                    .color(theme::TEXT_MUTED),
            );
            if pid_count > 0 {
                ui.label(
                    RichText::new(format!("{} proc", pid_count))
                        .size(11.0)
                        .color(theme::TEXT_SECONDARY),
                );
            }

            widgets::app_status_badge(ui, status_kind, notes, false);

            let badge_label = runtime
                .and_then(|s| s.applied_core_mask_label.as_deref())
                .or_else(|| {
                    rule.core_mask_id.as_deref().and_then(|id| {
                        core_masks
                            .iter()
                            .find(|m| m.id == id)
                            .map(|m| m.name.as_str())
                    })
                })
                .or(if rule.pin_to_background_cores {
                    Some("BG Pool")
                } else {
                    None
                });
            let badge_mode = runtime.map(|s| s.applied_core_mode).unwrap_or(rule.core_mode);
            widgets::core_mode_badge(ui, badge_mode, badge_label);

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let del_btn = egui::Button::new(
                    RichText::new("Remove")
                        .size(11.5)
                        .color(theme::STATUS_DANGER),
                )
                .fill(theme::with_alpha(theme::STATUS_DANGER, 18))
                .stroke(Stroke::new(
                    1.0_f32,
                    theme::with_alpha(theme::STATUS_DANGER, 90),
                ))
                .rounding(Rounding::same(4.0));
                if ui.add(del_btn).clicked() {
                    remove_clicked = true;
                }

                let over_ram = live_ram_mb > budget_mb && pid_count > 0;
                let telemetry_color = if over_ram {
                    theme::ACCENT_AMBER
                } else {
                    theme::TEXT_SECONDARY
                };
                ui.label(
                    RichText::new(format!(
                        "RAM: {:.0} MB ({:.1}%) / {:.0} MB  |  CPU: {:.1}% / {:.0}% cap",
                        live_ram_mb, live_ram_pct, budget_mb, live_cpu_pct, rule.cpu_cap_pct
                    ))
                    .monospace()
                    .size(11.5)
                    .color(telemetry_color),
                );
            });
        });

        // Controls row: RAM Budget % slider (with live MB), CPU Hard Cap % slider, Priority dropdown
        ui.add_enabled_ui(rule.enabled, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(12.0, 6.0);

                // RAM Budget slider showing both % and live MB equivalent
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    ui.label(
                        RichText::new("RAM Budget:")
                            .size(12.0)
                            .color(theme::TEXT_SECONDARY),
                    );
                    if ui
                        .add(
                            egui::Slider::new(&mut rule.ram_budget_pct, 1.0..=50.0)
                                .step_by(0.5)
                                .suffix("%"),
                        )
                        .changed()
                    {
                        changed = true;
                    }
                    let updated_mb = total_ram_mb * (rule.ram_budget_pct as f64 / 100.0);
                    ui.label(
                        RichText::new(format!("({:.0} MB)", updated_mb))
                            .monospace()
                            .size(11.5)
                            .color(accent),
                    );
                });

                // CPU Hard Cap % slider
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    ui.label(
                        RichText::new("CPU Cap:")
                            .size(12.0)
                            .color(theme::TEXT_SECONDARY),
                    );
                    if ui
                        .add(
                            egui::Slider::new(&mut rule.cpu_cap_pct, 1.0..=100.0)
                                .step_by(1.0)
                                .suffix("%"),
                        )
                        .on_hover_text(
                            "Hard Windows Job Object CPU rate ceiling (1%–100% of total CPU)",
                        )
                        .changed()
                    {
                        changed = true;
                    }
                });

                // Priority Class dropdown
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    ui.label(
                        RichText::new("Priority:")
                            .size(12.0)
                            .color(theme::TEXT_SECONDARY),
                    );
                    egui::ComboBox::from_id_salt(format!("priority_combo_{}_{}", idx, rule.app_name))
                        .selected_text(rule.priority_class.label())
                        .width(105.0)
                        .show_ui(ui, |ui| {
                            for &prio in PriorityClass::all() {
                                if ui
                                    .selectable_value(
                                        &mut rule.priority_class,
                                        prio,
                                        prio.label(),
                                    )
                                    .changed()
                                {
                                    changed = true;
                                }
                            }
                        });
                });
            });

            // Core Mask dropdown + Mode selector + EcoQoS / Core Pin / Trim Working Set toggles
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(12.0, 5.0);

                // Core Mask dropdown
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    ui.label(
                        RichText::new("Core Mask:")
                            .size(12.0)
                            .color(theme::TEXT_SECONDARY),
                    );
                    let mask_label = rule
                        .core_mask_id
                        .as_deref()
                        .and_then(|id| {
                            core_masks
                                .iter()
                                .find(|m| m.id == id)
                                .map(|m| m.name.as_str())
                        })
                        .unwrap_or("Auto (BG Pool)");
                    egui::ComboBox::from_id_salt(format!("app_mask_combo_{}_{}", idx, rule.app_name))
                        .selected_text(RichText::new(mask_label).size(11.5))
                        .width(145.0)
                        .show_ui(ui, |ui| {
                            if ui
                                .selectable_value(&mut rule.core_mask_id, None, "Auto (BG Pool)")
                                .changed()
                            {
                                changed = true;
                            }
                            for mask in core_masks {
                                if ui
                                    .selectable_value(
                                        &mut rule.core_mask_id,
                                        Some(mask.id.clone()),
                                        format!("{} ({}c)", mask.name, mask.core_indices.len()),
                                    )
                                    .changed()
                                {
                                    if rule.core_mode == CoreRestrictionMode::None {
                                        rule.core_mode = CoreRestrictionMode::CpuSet;
                                    }
                                    changed = true;
                                }
                            }
                        });
                });

                // CPU Set / Affinity Mode dropdown
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    ui.label(
                        RichText::new("Mode:")
                            .size(12.0)
                            .color(theme::TEXT_SECONDARY),
                    );
                    egui::ComboBox::from_id_salt(format!("app_mode_combo_{}_{}", idx, rule.app_name))
                        .selected_text(RichText::new(rule.core_mode.label()).size(11.5))
                        .width(105.0)
                        .show_ui(ui, |ui| {
                            for &mode in CoreRestrictionMode::all() {
                                if ui
                                    .selectable_value(&mut rule.core_mode, mode, mode.label())
                                    .changed()
                                {
                                    changed = true;
                                }
                            }
                        });
                });

                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    if widgets::toggle_switch(ui, &mut rule.efficiency_mode)
                        .on_hover_text(
                            "Windows 11/10 EcoQoS Efficiency Mode (ProcessPowerThrottling) — schedules on efficiency cores / lower clock states",
                        )
                        .changed()
                    {
                        changed = true;
                    }
                    ui.label(
                        RichText::new("EcoQoS")
                            .size(12.0)
                            .color(theme::TEXT_SECONDARY),
                    );
                });

                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    if widgets::toggle_switch(ui, &mut rule.pin_to_background_cores)
                        .on_hover_text(
                            "Pin process to reserved background tail cores when Core Mask is set to Auto",
                        )
                        .changed()
                    {
                        changed = true;
                    }
                    ui.label(
                        RichText::new("Core Pin")
                            .size(12.0)
                            .color(theme::TEXT_SECONDARY),
                    );
                });

                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    if widgets::toggle_switch(ui, &mut rule.trim_working_set)
                        .on_hover_text(
                            "Soft working-set RAM cap + K32EmptyWorkingSet trimming when exceeding RAM budget (never OOM-crashes apps)",
                        )
                        .changed()
                    {
                        changed = true;
                    }
                    ui.label(
                        RichText::new("Trim Working Set")
                            .size(12.0)
                            .color(theme::TEXT_SECONDARY),
                    );
                });
            });
        });
    });

    // Crisp colored left accent strip
    let rect = frame_resp.response.rect;
    let strip_color = if rule.enabled {
        accent
    } else {
        theme::BORDER_STRONG
    };
    ui.painter().rect_filled(
        egui::Rect::from_min_max(
            egui::Pos2::new(rect.left() + 1.0, rect.top() + 6.0),
            egui::Pos2::new(rect.left() + 4.0, rect.bottom() - 6.0),
        ),
        Rounding::same(2.0),
        strip_color,
    );

    (changed, remove_clicked)
}

fn render_add_app_picker(
    ui: &mut egui::Ui,
    engine: &mut AllocatorEngine,
    snapshot: &crate::models::SystemSnapshot,
    state: &mut DashboardState,
) {
    theme::callout_frame(theme::ACCENT_DISCORD).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 8.0;
        ui.label(
            RichText::new("Add Background Application from Running Processes or Custom Executable")
                .size(13.0)
                .strong()
                .color(theme::TEXT_PRIMARY),
        );

        // Manual custom entry row
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new("Name:")
                    .size(12.0)
                    .color(theme::TEXT_SECONDARY),
            );
            ui.add(
                egui::TextEdit::singleline(&mut state.custom_app_name)
                    .hint_text("e.g. OBS Studio")
                    .desired_width(120.0),
            );
            ui.label(
                RichText::new("Exe:")
                    .size(12.0)
                    .color(theme::TEXT_SECONDARY),
            );
            ui.add(
                egui::TextEdit::singleline(&mut state.custom_exe_name)
                    .hint_text("e.g. obs64.exe")
                    .desired_width(135.0),
            );
            ui.label(
                RichText::new("RAM %:")
                    .size(12.0)
                    .color(theme::TEXT_SECONDARY),
            );
            ui.add(
                egui::DragValue::new(&mut state.custom_ram_pct)
                    .range(1.0..=50.0)
                    .speed(0.5)
                    .suffix("%"),
            );
            ui.label(
                RichText::new("CPU %:")
                    .size(12.0)
                    .color(theme::TEXT_SECONDARY),
            );
            ui.add(
                egui::DragValue::new(&mut state.custom_cpu_pct)
                    .range(1.0..=100.0)
                    .speed(1.0)
                    .suffix("%"),
            );

            let can_add = !state.custom_exe_name.trim().is_empty();
            if ui
                .add_enabled(
                    can_add,
                    egui::Button::new(
                        RichText::new("Add Custom App")
                            .strong()
                            .color(theme::TEXT_PRIMARY),
                    )
                    .fill(theme::ACCENT_DISCORD),
                )
                .clicked()
            {
                let exe = state.custom_exe_name.trim().to_string();
                let name = if state.custom_app_name.trim().is_empty() {
                    pretty_name_from_exe(&exe)
                } else {
                    state.custom_app_name.trim().to_string()
                };
                engine
                    .active_profile_mut()
                    .background_apps
                    .push(AppBudgetRule {
                        app_name: name,
                        exe_name: exe,
                        enabled: true,
                        ram_budget_pct: state.custom_ram_pct,
                        cpu_cap_pct: state.custom_cpu_pct,
                        pin_to_background_cores: true,
                        efficiency_mode: true,
                        priority_class: PriorityClass::BelowNormal,
                        trim_working_set: true,
                        core_mask_id: None,
                        core_mode: CoreRestrictionMode::CpuSet,
                    });
                state.custom_app_name.clear();
                state.custom_exe_name.clear();
                state.show_add_app_picker = false;
            }
        });

        ui.add(egui::Separator::default().spacing(2.0));

        // Live running-process picker
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Live Running Processes:")
                    .size(12.0)
                    .strong()
                    .color(theme::TEXT_SECONDARY),
            );
            ui.add(
                egui::TextEdit::singleline(&mut state.process_search)
                    .hint_text("Filter processes (chrome, obs, spotify, steam...)")
                    .desired_width(260.0),
            );
        });

        // Aggregate processes by normalized executable name
        struct AggProc {
            display_exe: String,
            ram_bytes: u64,
            cpu_pct: f32,
            count: usize,
            anti_cheat_protected: bool,
        }

        let mut grouped: BTreeMap<String, AggProc> = BTreeMap::new();
        for p in &snapshot.processes {
            let key = normalize_exe_name(&p.name);
            if key.is_empty() {
                continue;
            }
            let entry = grouped.entry(key).or_insert_with(|| AggProc {
                display_exe: p.name.clone(),
                ram_bytes: 0,
                cpu_pct: 0.0,
                count: 0,
                anti_cheat_protected: false,
            });
            entry.ram_bytes = entry.ram_bytes.saturating_add(p.ram_bytes);
            entry.cpu_pct += p.cpu_pct;
            entry.count += 1;
            if p.is_anti_cheat_protected {
                entry.anti_cheat_protected = true;
            }
        }

        let search_lower = state.process_search.trim().to_ascii_lowercase();
        let existing_rules = engine.active_profile().background_apps.clone();
        let target_game_norm = normalize_exe_name(&engine.active_profile().target_game_exe);

        let mut rows: Vec<(String, AggProc)> = grouped
            .into_iter()
            .filter(|(norm, agg)| {
                search_lower.is_empty()
                    || norm.contains(&search_lower)
                    || agg.display_exe.to_ascii_lowercase().contains(&search_lower)
            })
            .collect();
        rows.sort_by_key(|a| std::cmp::Reverse(a.1.ram_bytes));

        let mut picked_rule: Option<AppBudgetRule> = None;

        egui::ScrollArea::vertical()
            .id_salt("running_process_picker_scroll")
            .max_height(180.0)
            .show(ui, |ui| {
                for (norm, agg) in rows.iter().take(40) {
                    let already_added = existing_rules
                        .iter()
                        .any(|r| r.matches_process_name(&agg.display_exe));
                    let is_target_game = *norm == target_game_norm;
                    let ram_mb = agg.ram_bytes as f64 / (1024.0 * 1024.0);

                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(&agg.display_exe)
                                .monospace()
                                .size(12.0)
                                .color(theme::TEXT_PRIMARY),
                        );
                        ui.label(
                            RichText::new(format!(
                                "{}x  |  {:.0} MB  |  {:.1}% CPU",
                                agg.count, ram_mb, agg.cpu_pct
                            ))
                            .size(11.5)
                            .color(theme::TEXT_MUTED),
                        );

                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if agg.anti_cheat_protected || is_target_game {
                                widgets::status_pill(
                                    ui,
                                    "Protected",
                                    theme::ACCENT_GAME,
                                    Some("Target game or anti-cheat process — cannot be throttled"),
                                );
                            } else if already_added {
                                ui.label(
                                    RichText::new("Already Managed")
                                        .size(11.5)
                                        .color(theme::STATUS_OK),
                                );
                            } else if ui
                                .small_button(
                                    RichText::new("+ Add").color(theme::ACCENT_CYAN).strong(),
                                )
                                .clicked()
                            {
                                picked_rule = Some(AppBudgetRule {
                                    app_name: pretty_name_from_exe(&agg.display_exe),
                                    exe_name: agg.display_exe.clone(),
                                    enabled: true,
                                    ram_budget_pct: state.custom_ram_pct,
                                    cpu_cap_pct: state.custom_cpu_pct,
                                    pin_to_background_cores: true,
                                    efficiency_mode: true,
                                    priority_class: PriorityClass::BelowNormal,
                                    trim_working_set: true,
                                    core_mask_id: None,
                                    core_mode: CoreRestrictionMode::CpuSet,
                                });
                            }
                        });
                    });
                }
            });

        if let Some(new_rule) = picked_rule {
            engine.active_profile_mut().background_apps.push(new_rule);
            state.show_add_app_picker = false;
        }
    });
}

fn pretty_name_from_exe(exe: &str) -> String {
    let base = exe.rsplit(['\\', '/']).next().unwrap_or(exe).trim();
    let stripped = base
        .strip_suffix(".exe")
        .or_else(|| base.strip_suffix(".EXE"))
        .unwrap_or(base);
    let mut chars = stripped.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => "Custom App".to_string(),
    }
}
