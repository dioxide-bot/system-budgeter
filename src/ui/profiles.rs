use eframe::egui::{self, RichText, Rounding, Stroke, Vec2};

use crate::allocator::AllocatorEngine;
use crate::models::{
    AppBudgetRule, CoreRestrictionMode, LogSeverity, PriorityClass, ResourceProfile,
    MASK_ID_GAME_CORES,
};
use crate::ui::theme;
use crate::ui::widgets;

/// Transient UI state for the Profiles & Settings tab.
#[derive(Default)]
pub struct ProfilesState {
    pub json_buffer: String,
    pub show_json_drawer: bool,
    pub feedback_banner: Option<(String, bool)>,
    pub log_filter: Option<LogSeverity>,
    pub new_profile_name: String,
}

/// Renders the Profiles Manager, Budget Editor, Background & System Tray Settings,
/// JSON Export/Import, and Live Enforcement Log.
///
/// Returns `true` if the user explicitly clicked **"Quit System Budgeter & Restore All"**.
pub fn show(ui: &mut egui::Ui, engine: &mut AllocatorEngine, state: &mut ProfilesState) -> bool {
    let total_ram_bytes = engine.snapshot().total_ram_bytes.max(1);
    let total_ram_mb = total_ram_bytes as f64 / (1024.0 * 1024.0);
    let logical_cores = engine.snapshot().logical_cores.max(2);
    let mut request_quit = false;

    egui::ScrollArea::vertical()
        .id_salt("profiles_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 12.0;

            if let Some((msg, is_ok)) = &state.feedback_banner {
                let accent = if *is_ok {
                    theme::STATUS_OK
                } else {
                    theme::STATUS_DANGER
                };
                let mut dismiss = false;
                theme::callout_frame(accent).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(msg).size(12.5).color(theme::TEXT_PRIMARY));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.small_button("Dismiss").clicked() {
                                dismiss = true;
                            }
                        });
                    });
                });
                if dismiss {
                    state.feedback_banner = None;
                }
            }

            // Two-column split on wide windows:
            // Left = Presets & Profile Editor, Right = Background & Tray Settings + Activity Log
            let wide_layout = ui.available_width() >= 1040.0;
            if wide_layout {
                ui.columns(2, |cols| {
                    render_profiles_editor(
                        &mut cols[0],
                        engine,
                        state,
                        total_ram_mb,
                        logical_cores,
                    );
                    if render_background_settings_card(&mut cols[1], engine, state) {
                        request_quit = true;
                    }
                    cols[1].add_space(10.0);
                    render_activity_log(&mut cols[1], engine, state);
                });
            } else {
                render_profiles_editor(ui, engine, state, total_ram_mb, logical_cores);
                if render_background_settings_card(ui, engine, state) {
                    request_quit = true;
                }
                render_activity_log(ui, engine, state);
            }
        });

    request_quit
}

fn render_profiles_editor(
    ui: &mut egui::Ui,
    engine: &mut AllocatorEngine,
    state: &mut ProfilesState,
    total_ram_mb: f64,
    logical_cores: usize,
) {
    // Card 1: Preset Switcher & Profile Creation
    theme::card_frame().show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 10.0;
        widgets::section_header(
            ui,
            "Resource Profiles & Presets",
            Some("Switch, duplicate, or reset built-in gaming profiles"),
        );

        let profiles_meta: Vec<(usize, String, String, f32, f32, usize)> = engine
            .profiles()
            .iter()
            .enumerate()
            .map(|(i, p)| {
                (
                    i,
                    p.name.clone(),
                    p.target_game_exe.clone(),
                    p.game_ram_target_pct,
                    p.target_ram_total_pct,
                    p.background_apps.len(),
                )
            })
            .collect();
        let active_idx = engine.active_profile_index();
        let total_profiles = profiles_meta.len();

        let mut select_idx: Option<usize> = None;
        let mut delete_idx: Option<usize> = None;

        for (idx, name, exe, game_pct, pool_pct, app_count) in profiles_meta {
            let is_active = idx == active_idx;
            let border = if is_active {
                theme::ACCENT_GAME
            } else {
                theme::BORDER_SUBTLE
            };
            let fill = if is_active {
                theme::with_alpha(theme::ACCENT_GAME, 22)
            } else {
                theme::BG_ELEVATED
            };

            egui::Frame::none()
                .fill(fill)
                .stroke(Stroke::new(1.0_f32, border))
                .rounding(Rounding::same(6.0))
                .inner_margin(egui::Margin::symmetric(10.0, 8.0))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(&name)
                                        .size(13.5)
                                        .strong()
                                        .color(theme::TEXT_PRIMARY),
                                );
                                if is_active {
                                    widgets::status_pill(ui, "Active", theme::ACCENT_GAME, None);
                                }
                            });
                            ui.label(
                                RichText::new(format!(
                                    "{}  |  Game {:.0}% / Pool {:.0}%  |  {} bg apps",
                                    exe, game_pct, pool_pct, app_count
                                ))
                                .monospace()
                                .size(11.0)
                                .color(theme::TEXT_MUTED),
                            );
                        });

                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if total_profiles > 1 && ui.small_button("Delete").clicked() {
                                delete_idx = Some(idx);
                            }
                            if !is_active && ui.small_button("Activate").clicked() {
                                select_idx = Some(idx);
                            }
                        });
                    });
                });
        }

        if let Some(i) = select_idx {
            engine.select_profile(i);
        }
        if let Some(i) = delete_idx {
            match engine.delete_profile(i) {
                Ok(()) => {
                    engine.tick();
                    state.feedback_banner = Some(("Profile removed.".to_string(), true));
                }
                Err(err) => {
                    state.feedback_banner =
                        Some((format!("Could not remove profile: {}", err), false));
                }
            }
        }

        // Create new custom profile row
        ui.horizontal_wrapped(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut state.new_profile_name)
                    .hint_text("New profile name...")
                    .desired_width(175.0),
            );
            if ui
                .button(RichText::new("+ New Profile").color(theme::ACCENT_CYAN))
                .clicked()
            {
                let name = if state.new_profile_name.trim().is_empty() {
                    format!("Custom Profile {}", engine.profiles().len() + 1)
                } else {
                    state.new_profile_name.trim().to_string()
                };
                let id = name
                    .to_ascii_lowercase()
                    .chars()
                    .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
                    .collect::<String>();
                engine.add_profile(ResourceProfile {
                    id,
                    name,
                    description: "Custom user gaming budget profile.".to_string(),
                    target_game_exe: "game.exe".to_string(),
                    target_game_display_name: "My Game".to_string(),
                    target_ram_total_pct: 50.0,
                    game_ram_target_pct: 32.0,
                    anti_cheat_safe_mode: true,
                    auto_activate_on_game: true,
                    enable_high_performance_power: true,
                    reserved_game_cores: 0,
                    game_core_mask_id: Some(MASK_ID_GAME_CORES.to_string()),
                    game_core_mode: CoreRestrictionMode::CpuSet,
                    game_custom_core_indices: Vec::new(),
                    background_apps: vec![
                        AppBudgetRule {
                            app_name: "Spotify".to_string(),
                            exe_name: "Spotify.exe".to_string(),
                            enabled: true,
                            ram_budget_pct: 9.0,
                            cpu_cap_pct: 8.0,
                            pin_to_background_cores: true,
                            efficiency_mode: true,
                            priority_class: PriorityClass::BelowNormal,
                            trim_working_set: true,
                            core_mask_id: None,
                            core_mode: CoreRestrictionMode::CpuSet,
                            custom_core_indices: Vec::new(),
                        },
                        AppBudgetRule {
                            app_name: "Discord".to_string(),
                            exe_name: "Discord.exe".to_string(),
                            enabled: true,
                            ram_budget_pct: 9.0,
                            cpu_cap_pct: 10.0,
                            pin_to_background_cores: true,
                            efficiency_mode: true,
                            priority_class: PriorityClass::BelowNormal,
                            trim_working_set: true,
                            core_mask_id: None,
                            core_mode: CoreRestrictionMode::CpuSet,
                            custom_core_indices: Vec::new(),
                        },
                    ],
                });
                state.new_profile_name.clear();
                state.feedback_banner =
                    Some(("Created and activated new profile.".to_string(), true));
            }
            if ui.button("Reset Presets").clicked() {
                engine.reset_presets();
                engine.tick();
                state.feedback_banner = Some((
                    "Restored built-in System Budgeter presets.".to_string(),
                    true,
                ));
            }
        });
    });

    ui.add_space(10.0);

    // Card 2: Active Profile Configuration & JSON Export/Import
    theme::card_frame().show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 10.0;
        widgets::section_header(
            ui,
            "Active Profile Configuration",
            Some("Tune target game, RAM pool headroom, cores & safety"),
        );

        let (allocated_pct, remaining_pct, total_pool_pct) = {
            let profile = engine.active_profile_mut();

            egui::Grid::new("active_profile_grid")
                .num_columns(2)
                .spacing([12.0, 8.0])
                .show(ui, |ui| {
                    ui.label(
                        RichText::new("Profile Name")
                            .size(12.5)
                            .color(theme::TEXT_SECONDARY),
                    );
                    ui.add(
                        egui::TextEdit::singleline(&mut profile.name)
                            .desired_width(ui.available_width().min(280.0)),
                    );
                    ui.end_row();

                    ui.label(
                        RichText::new("Game Display Name")
                            .size(12.5)
                            .color(theme::TEXT_SECONDARY),
                    );
                    ui.add(
                        egui::TextEdit::singleline(&mut profile.target_game_display_name)
                            .hint_text("e.g. Valorant")
                            .desired_width(ui.available_width().min(280.0)),
                    );
                    ui.end_row();

                    ui.label(
                        RichText::new("Target Game .exe")
                            .size(12.5)
                            .color(theme::TEXT_SECONDARY),
                    );
                    ui.add(
                        egui::TextEdit::singleline(&mut profile.target_game_exe)
                            .hint_text("e.g. VALORANT-Win64-Shipping.exe")
                            .desired_width(ui.available_width().min(280.0)),
                    );
                    ui.end_row();

                    ui.label(
                        RichText::new("Target Total Pool %")
                            .size(12.5)
                            .color(theme::TEXT_SECONDARY),
                    );
                    ui.horizontal(|ui| {
                        let slider_w = (ui.available_width() - 140.0).clamp(120.0, 190.0);
                        theme::add_accent_slider(
                            ui,
                            egui::Slider::new(&mut profile.target_ram_total_pct, 15.0..=95.0)
                                .step_by(1.0)
                                .suffix("%"),
                            theme::ACCENT_CYAN,
                            slider_w,
                        );
                        let mb = total_ram_mb * (profile.target_ram_total_pct as f64 / 100.0);
                        ui.label(
                            RichText::new(format!("({:.1} GB)", mb / 1024.0))
                                .monospace()
                                .size(11.5)
                                .color(theme::ACCENT_CYAN),
                        );
                    });
                    ui.end_row();

                    ui.label(
                        RichText::new("Game Headroom %")
                            .size(12.5)
                            .color(theme::TEXT_SECONDARY),
                    );
                    ui.horizontal(|ui| {
                        let slider_w = (ui.available_width() - 140.0).clamp(120.0, 190.0);
                        theme::add_accent_slider(
                            ui,
                            egui::Slider::new(&mut profile.game_ram_target_pct, 10.0..=85.0)
                                .step_by(1.0)
                                .suffix("%"),
                            theme::ACCENT_GAME,
                            slider_w,
                        );
                        let mb = total_ram_mb * (profile.game_ram_target_pct as f64 / 100.0);
                        ui.label(
                            RichText::new(format!("({:.1} GB)", mb / 1024.0))
                                .monospace()
                                .size(11.5)
                                .color(theme::ACCENT_GAME),
                        );
                    });
                    ui.end_row();

                    ui.label(
                        RichText::new("Reserved Game Cores")
                            .size(12.5)
                            .color(theme::TEXT_SECONDARY),
                    );
                    ui.horizontal(|ui| {
                        let max_game_cores = logical_cores.saturating_sub(1).max(1);
                        let slider_w = (ui.available_width() - 155.0).clamp(120.0, 190.0);
                        theme::add_accent_slider(
                            ui,
                            egui::Slider::new(&mut profile.reserved_game_cores, 0..=max_game_cores),
                            theme::ACCENT_SPOTIFY,
                            slider_w,
                        );
                        let label = if profile.reserved_game_cores == 0 {
                            "Auto (~75%)".to_string()
                        } else {
                            format!("{} / {} cores", profile.reserved_game_cores, logical_cores)
                        };
                        ui.label(
                            RichText::new(label)
                                .monospace()
                                .size(11.5)
                                .color(theme::TEXT_MUTED),
                        );
                    });
                    ui.end_row();
                });

            ui.add_space(4.0);

            // Profile switches
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(16.0, 6.0);
                ui.horizontal(|ui| {
                    widgets::toggle_switch(ui, &mut profile.anti_cheat_safe_mode);
                    ui.label(
                        RichText::new("Anti-Cheat Safe Mode")
                            .size(12.5)
                            .strong()
                            .color(if profile.anti_cheat_safe_mode {
                                theme::STATUS_OK
                            } else {
                                theme::ACCENT_AMBER
                            }),
                    )
                    .on_hover_text(
                        "Recommended ON: System Budgeter never opens process handles on Valorant, Vanguard, EAC, or BattlEye.",
                    );
                });

                ui.horizontal(|ui| {
                    widgets::toggle_switch(ui, &mut profile.auto_activate_on_game);
                    ui.label(
                        RichText::new("Auto-Watchdog")
                            .size(12.5)
                            .color(theme::TEXT_SECONDARY),
                    )
                    .on_hover_text("Automatically engage budget when target game launches and restore when it exits.");
                });

                ui.horizontal(|ui| {
                    widgets::toggle_switch(ui, &mut profile.enable_high_performance_power);
                    ui.label(
                        RichText::new("High Perf Power Plan")
                            .size(12.5)
                            .color(theme::TEXT_SECONDARY),
                    )
                    .on_hover_text("Switch Windows power plan to High Performance while enforced, then restore automatically.");
                });
            });

            (
                profile.allocated_total_ram_pct(),
                profile.budget_remaining_pct(),
                profile.target_ram_total_pct,
            )
        };

        if remaining_pct < -0.1 {
            theme::callout_frame(theme::ACCENT_AMBER).show(ui, |ui| {
                ui.label(
                    RichText::new(format!(
                        "Budget Note: Game + background budgets total {:.1}%, exceeding the {:.0}% active pool target by {:.1}%.",
                        allocated_pct,
                        total_pool_pct,
                        remaining_pct.abs()
                    ))
                    .size(11.5)
                    .color(theme::ACCENT_AMBER),
                );
            });
        }

        ui.add(egui::Separator::default().spacing(4.0));

        // Save, Export JSON, Import JSON action buttons
        ui.horizontal_wrapped(|ui| {
            let save_btn = egui::Button::new(
                RichText::new("Save Profiles")
                    .strong()
                    .color(theme::BG_BASE),
            )
            .fill(theme::ACCENT_CYAN)
            .rounding(Rounding::same(5.0));
            if ui.add(save_btn).clicked() {
                match engine.save_profiles() {
                    Ok(path) => {
                        state.feedback_banner = Some((
                            format!("Saved profiles to {}", path.display()),
                            true,
                        ));
                    }
                    Err(err) => {
                        state.feedback_banner = Some((format!("Save failed: {}", err), false));
                    }
                }
            }

            if ui.button("Export JSON").clicked() {
                match engine.export_active_profile_json() {
                    Ok(json) => {
                        state.json_buffer = json;
                        state.show_json_drawer = true;
                        state.feedback_banner = Some((
                            "Exported active profile JSON below — copy or edit to share."
                                .to_string(),
                            true,
                        ));
                    }
                    Err(err) => {
                        state.feedback_banner = Some((format!("Export failed: {}", err), false));
                    }
                }
            }

            if ui.button("Import JSON").clicked() {
                state.show_json_drawer = !state.show_json_drawer;
            }
        });

        if state.show_json_drawer {
            ui.add_space(4.0);
            theme::inner_card_frame().show(ui, |ui| {
                ui.label(
                    RichText::new("Profile JSON (Export / Paste to Import)")
                        .size(12.0)
                        .strong()
                        .color(theme::TEXT_SECONDARY),
                );
                egui::ScrollArea::vertical()
                    .id_salt("json_drawer_scroll")
                    .max_height(150.0)
                    .show(ui, |ui| {
                        ui.add(
                            egui::TextEdit::multiline(&mut state.json_buffer)
                                .code_editor()
                                .desired_width(f32::INFINITY)
                                .desired_rows(7),
                        );
                    });
                ui.horizontal(|ui| {
                    if ui
                        .button(RichText::new("Apply Imported JSON").color(theme::STATUS_OK))
                        .clicked()
                    {
                        match engine.import_profile_json(&state.json_buffer) {
                            Ok(_) => {
                                state.feedback_banner = Some((
                                    "Imported and activated profile from JSON.".to_string(),
                                    true,
                                ));
                                state.show_json_drawer = false;
                            }
                            Err(err) => {
                                state.feedback_banner =
                                    Some((format!("Invalid JSON profile: {}", err), false));
                            }
                        }
                    }
                    if ui.button("Copy to Clipboard").clicked() {
                        ui.ctx().copy_text(state.json_buffer.clone());
                        state.feedback_banner =
                            Some(("Copied profile JSON to clipboard.".to_string(), true));
                    }
                    if ui.button("Close").clicked() {
                        state.show_json_drawer = false;
                    }
                });
            });
        }
    });
}

fn render_background_settings_card(
    ui: &mut egui::Ui,
    engine: &mut AllocatorEngine,
    state: &mut ProfilesState,
) -> bool {
    let mut request_quit = false;

    theme::card_frame().show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 9.0;

        widgets::section_header(
            ui,
            "Background & System Tray Settings",
            Some("Silent watchdog & Windows tray integration"),
        );

        let mut settings = engine.settings().clone();
        let mut settings_changed = false;

        // Toggle 1: Run in Background (Minimize to System Tray on Close)
        ui.horizontal(|ui| {
            if widgets::toggle_switch(ui, &mut settings.minimize_to_tray_on_close).changed() {
                settings_changed = true;
            }
            ui.label(
                RichText::new("Run in Background (Minimize to System Tray on Close)")
                    .size(12.5)
                    .strong()
                    .color(theme::TEXT_PRIMARY),
            )
            .on_hover_text(
                "Clicking the window Close (X) button hides System Budgeter to the Windows System Tray while the background watchdog thread continues monitoring games.",
            );
        });

        // Toggle 2: Start Minimized to Tray
        ui.horizontal(|ui| {
            if widgets::toggle_switch(ui, &mut settings.start_minimized).changed() {
                settings_changed = true;
            }
            ui.label(
                RichText::new("Start Minimized to Tray")
                    .size(12.5)
                    .color(theme::TEXT_SECONDARY),
            )
            .on_hover_text(
                "Start System Budgeter hidden in the System Tray (equivalent to launching with --minimized). Click the tray icon anytime to open.",
            );
        });

        // Toggle 3: Start with Windows (Auto-Launch in Background)
        ui.horizontal(|ui| {
            if widgets::toggle_switch(ui, &mut settings.start_with_windows).changed() {
                settings_changed = true;
            }
            ui.label(
                RichText::new("Start with Windows (Auto-Launch in Background)")
                    .size(12.5)
                    .color(theme::TEXT_SECONDARY),
            )
            .on_hover_text(
                "Registers System Budgeter under HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Run with --minimized so it launches silently at Windows sign-in.",
            );
        });

        // Toggle 4: Restore / Clear Masks on Exit
        ui.horizontal(|ui| {
            if widgets::toggle_switch(ui, &mut settings.clear_masks_on_exit).changed() {
                settings_changed = true;
            }
            ui.label(
                RichText::new("Restore / Clear Masks on Exit")
                    .size(12.5)
                    .color(theme::TEXT_SECONDARY),
            )
            .on_hover_text(
                "Automatically release all Job Objects and restore CPU Sets, affinities, priorities, EcoQoS, and power plan when quitting System Budgeter.",
            );
        });

        // Toggle 5: Apply CPU Set Hint to Target Game
        ui.horizontal(|ui| {
            if widgets::toggle_switch(ui, &mut settings.allow_cpu_set_on_games).changed() {
                settings_changed = true;
            }
            ui.label(
                RichText::new("Apply CPU Set Hint to Target Game")
                    .size(12.5)
                    .strong()
                    .color(if settings.allow_cpu_set_on_games {
                        theme::ACCENT_CYAN
                    } else {
                        theme::TEXT_SECONDARY
                    }),
            )
            .on_hover_text(
                "Uses low-privilege Windows CPU Sets (SetProcessDefaultCpuSets / SetThreadSelectedCpuSets) with zero memory injection.\nIf Riot Vanguard or another kernel anti-cheat restricts the game handle, System Budgeter silently skips it and gracefully falls back to isolating background apps.",
            );
        });

        if settings_changed {
            match engine.update_settings(settings) {
                Ok(()) => {
                    let _ = engine.save_all();
                    state.feedback_banner = Some((
                        "Updated and saved Background & System Tray settings.".to_string(),
                        true,
                    ));
                }
                Err(err) => {
                    state.feedback_banner = Some((format!("Settings update error: {}", err), false));
                }
            }
        }

        ui.add(egui::Separator::default().spacing(4.0));

        // Explicit Exit button for users who want to fully quit instead of minimizing to tray
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new("Want to shut down the background watchdog completely?")
                    .size(11.5)
                    .color(theme::TEXT_MUTED),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let quit_btn = egui::Button::new(
                    RichText::new("Quit System Budgeter & Restore All")
                        .size(12.0)
                        .strong()
                        .color(theme::STATUS_DANGER),
                )
                .fill(theme::with_alpha(theme::STATUS_DANGER, 24))
                .stroke(Stroke::new(
                    1.0_f32,
                    theme::with_alpha(theme::STATUS_DANGER, 130),
                ))
                .rounding(Rounding::same(5.0));

                if ui
                    .add(quit_btn)
                    .on_hover_text(
                        "Restores all modified processes, clears CPU Sets/affinities, removes the system tray icon, and fully exits System Budgeter.",
                    )
                    .clicked()
                {
                    request_quit = true;
                }
            });
        });
    });

    request_quit
}

fn render_activity_log(ui: &mut egui::Ui, engine: &mut AllocatorEngine, state: &mut ProfilesState) {
    theme::card_frame().show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 10.0;

        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Live Enforcement & Activity Log")
                    .size(14.5)
                    .strong()
                    .color(theme::TEXT_PRIMARY),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.small_button("Clear Log").clicked() {
                    engine.clear_logs();
                }
                ui.label(
                    RichText::new(format!("{} entries", engine.logs().len()))
                        .size(11.5)
                        .color(theme::TEXT_MUTED),
                );
            });
        });

        // Severity filter bar
        ui.horizontal_wrapped(|ui| {
            let filters: [(&str, Option<LogSeverity>); 5] = [
                ("All", None),
                ("Success", Some(LogSeverity::Success)),
                ("Info", Some(LogSeverity::Info)),
                ("Warning", Some(LogSeverity::Warning)),
                ("Error", Some(LogSeverity::Error)),
            ];
            for (label, sev) in filters {
                let selected = state.log_filter == sev;
                if ui.selectable_label(selected, label).clicked() {
                    state.log_filter = sev;
                }
            }
        });

        ui.add(egui::Separator::default().spacing(2.0));

        // Scrollable timestamped log list (newest first)
        let logs: Vec<_> = engine
            .logs()
            .iter()
            .rev()
            .filter(|entry| {
                state
                    .log_filter
                    .map(|f| f == entry.severity)
                    .unwrap_or(true)
            })
            .cloned()
            .collect();

        if logs.is_empty() {
            theme::inner_card_frame().show(ui, |ui| {
                ui.label(
                    RichText::new(
                        "No enforcement events recorded yet. Click ENGAGE BUDGET in the top bar to enforce rules and inspect live OS actions.",
                    )
                    .color(theme::TEXT_MUTED),
                );
            });
        } else {
            egui::ScrollArea::vertical()
                .id_salt("activity_log_scroll")
                .max_height(520.0)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 5.0;
                    for entry in &logs {
                        let (sev_tag, sev_color) = match entry.severity {
                            LogSeverity::Success => ("OK", theme::STATUS_OK),
                            LogSeverity::Info => ("INFO", theme::ACCENT_CYAN),
                            LogSeverity::Warning => ("WARN", theme::ACCENT_AMBER),
                            LogSeverity::Error => ("ERR", theme::STATUS_DANGER),
                        };

                        egui::Frame::none()
                            .fill(theme::BG_INPUT)
                            .stroke(Stroke::new(1.0_f32, theme::BORDER_SUBTLE))
                            .rounding(Rounding::same(5.0))
                            .inner_margin(egui::Margin::symmetric(9.0, 6.0))
                            .show(ui, |ui| {
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing.x = 7.0;
                                    ui.label(
                                        RichText::new(entry.timestamp.format("%H:%M:%S").to_string())
                                            .monospace()
                                            .size(11.0)
                                            .color(theme::TEXT_MUTED),
                                    );
                                    ui.label(
                                        RichText::new(format!("[{}]", sev_tag))
                                            .monospace()
                                            .size(11.0)
                                            .strong()
                                            .color(sev_color),
                                    );
                                    if !entry.app_name.is_empty() {
                                        ui.label(
                                            RichText::new(&entry.app_name)
                                                .size(11.5)
                                                .strong()
                                                .color(theme::TEXT_PRIMARY),
                                        );
                                    }
                                    ui.label(
                                        RichText::new(&entry.message)
                                            .size(11.5)
                                            .color(theme::TEXT_SECONDARY),
                                    );
                                });
                            });
                    }
                });
        }
    });
}
