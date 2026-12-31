use std::collections::BTreeMap;

use eframe::egui::{self, RichText, Rounding, Stroke, Vec2};

use crate::allocator::{is_anti_cheat_protected_process, is_anti_cheat_service, AllocatorEngine};
use crate::models::{
    normalize_exe_name, CoreMask, CoreRestrictionMode, CpuTopology, ProcessCoreRule,
};
use crate::ui::theme;
use crate::ui::widgets;

/// Transient UI state for the CPU Cores (CPU Set Setter-style) tab.
#[derive(Default)]
pub struct CoresState {
    pub process_search: String,
    pub selected_exe: Option<String>,
    pub selected_display_name: String,
    pub picker_cores: Vec<usize>,
    pub picker_mode: CoreRestrictionMode,
    pub new_rule_exe: String,
    pub new_preset_name: String,
    pub show_presets_manager: bool,
    pub feedback_banner: Option<(String, bool)>,
}

impl CoresState {
    fn select_process(
        &mut self,
        exe_name: String,
        display_name: String,
        cores: Vec<usize>,
        mode: CoreRestrictionMode,
        is_game: bool,
    ) {
        self.selected_exe = Some(exe_name);
        self.selected_display_name = display_name;
        self.picker_cores = cores;
        self.picker_cores.sort_unstable();
        self.picker_cores.dedup();
        self.picker_mode = if is_game {
            CoreRestrictionMode::CpuSet
        } else {
            match mode {
                CoreRestrictionMode::None => CoreRestrictionMode::CpuSet,
                other => other,
            }
        };
    }
}

/// Aggregated running process entry displayed in the left-hand CPU Set Setter process list.
struct ProcessEntry {
    norm_key: String,
    display_name: String,
    exe_name: String,
    ram_mb: f64,
    cpu_pct: f32,
    pid_count: usize,
    is_target_game: bool,
    is_managed_bg: bool,
    is_hard_blocked_ac: bool,
    has_rule: bool,
    rule_enabled: bool,
    effective_cores: Option<Vec<usize>>,
    effective_mode: CoreRestrictionMode,
}

/// Renders the CPU Cores tab (topology & heatmap, running processes + interactive core picker,
/// persistent CPU Set Setter-style process rules, and named mask presets).
pub fn show(ui: &mut egui::Ui, engine: &mut AllocatorEngine, state: &mut CoresState) {
    let topology = engine.cpu_topology().clone();
    let snapshot = engine.snapshot().clone();
    let masks: Vec<CoreMask> = engine.core_masks().to_vec();
    let process_entries = build_process_entries(engine, &snapshot);

    // Auto-select the top non-blocked process on first visit so the core picker is immediately visible
    if state.selected_exe.is_none() {
        if let Some(first) = process_entries
            .iter()
            .find(|p| !p.is_hard_blocked_ac)
            .or_else(|| process_entries.first())
        {
            load_entry_into_state(engine, &topology, first, state);
        }
    }

    egui::ScrollArea::vertical()
        .id_salt("cores_tab_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 12.0;

            // Optional feedback banner (dismissible)
            if let Some((msg, is_ok)) = state.feedback_banner.clone() {
                let accent = if is_ok {
                    theme::STATUS_OK
                } else {
                    theme::STATUS_DANGER
                };
                let mut dismiss = false;
                theme::callout_frame(accent).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(&msg).size(12.5).color(theme::TEXT_PRIMARY));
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

            // 1. Detected CPU Topology Card + Live Per-Core Usage Heatmap
            render_topology_and_heatmap_card(ui, &topology, &snapshot.per_core_usage);

            // 2. CPU Set Setter Workspace: Running Processes (Left) + Core Picker Inspector (Right)
            let wide_layout = ui.available_width() >= 900.0;
            if wide_layout {
                ui.columns(2, |cols| {
                    render_processes_panel(
                        &mut cols[0],
                        engine,
                        &topology,
                        &process_entries,
                        state,
                    );
                    render_process_inspector_panel(
                        &mut cols[1],
                        engine,
                        &topology,
                        &snapshot.per_core_usage,
                        &masks,
                        &process_entries,
                        state,
                    );
                });
            } else {
                render_processes_panel(ui, engine, &topology, &process_entries, state);
                render_process_inspector_panel(
                    ui,
                    engine,
                    &topology,
                    &snapshot.per_core_usage,
                    &masks,
                    &process_entries,
                    state,
                );
            }

            // 3. Persistent Process Core Rules Table (backed by engine.process_core_rules())
            render_rules_panel(ui, engine, &topology, &snapshot, state);

            // 4. Named Mask Presets (load into picker, save current picker as preset, manage custom masks)
            render_named_presets_panel(ui, engine, &topology, &masks, state);
        });
}

fn build_process_entries(
    engine: &AllocatorEngine,
    snapshot: &crate::models::SystemSnapshot,
) -> Vec<ProcessEntry> {
    let profile = engine.active_profile();
    let rules = engine.process_core_rules();
    let target_game_norm = normalize_exe_name(&profile.target_game_exe);

    let find_rule = |exe: &str| -> Option<&ProcessCoreRule> {
        let norm = normalize_exe_name(exe);
        rules
            .iter()
            .find(|r| normalize_exe_name(&r.exe_name) == norm || r.matches_process_name(exe))
    };

    let mut agg_map: BTreeMap<String, (String, u64, f32, usize)> = BTreeMap::new();
    for p in &snapshot.processes {
        let norm = normalize_exe_name(&p.name);
        if norm.is_empty() {
            continue;
        }
        let entry = agg_map
            .entry(norm)
            .or_insert_with(|| (p.name.clone(), 0, 0.0, 0));
        entry.1 = entry.1.saturating_add(p.ram_bytes);
        entry.2 += p.cpu_pct;
        entry.3 += 1;
    }

    let mut rows: Vec<ProcessEntry> = Vec::new();

    // 1. Target Game pinned at the top
    let game_agg = agg_map.remove(&target_game_norm);
    let game_display = if profile.target_game_display_name.trim().is_empty() {
        profile.target_game_exe.clone()
    } else {
        profile.target_game_display_name.clone()
    };
    let game_rule = find_rule(&profile.target_game_exe);
    let game_effective = engine.effective_core_indices_for(&profile.target_game_exe);
    let game_mode = game_rule
        .filter(|r| r.enabled)
        .map(|r| r.mode)
        .unwrap_or(profile.game_core_mode);
    rows.push(ProcessEntry {
        norm_key: target_game_norm,
        display_name: game_display,
        exe_name: profile.target_game_exe.clone(),
        ram_mb: game_agg
            .as_ref()
            .map(|a| a.1 as f64 / (1024.0 * 1024.0))
            .unwrap_or(0.0),
        cpu_pct: game_agg.as_ref().map(|a| a.2).unwrap_or(0.0),
        pid_count: game_agg.as_ref().map(|a| a.3).unwrap_or(0),
        is_target_game: true,
        is_managed_bg: false,
        is_hard_blocked_ac: is_anti_cheat_service(&profile.target_game_exe),
        has_rule: game_rule.is_some(),
        rule_enabled: game_rule.map(|r| r.enabled).unwrap_or(false),
        effective_cores: game_effective,
        effective_mode: game_mode,
    });

    // 2. Managed Background Apps from active profile
    for app in &profile.background_apps {
        let mut sum_ram = 0u64;
        let mut sum_cpu = 0.0f32;
        let mut sum_pids = 0usize;
        for alias in app.exe_name.split(',') {
            let norm = normalize_exe_name(alias);
            if let Some((_, ram, cpu, cnt)) = agg_map.remove(&norm) {
                sum_ram = sum_ram.saturating_add(ram);
                sum_cpu += cpu;
                sum_pids += cnt;
            }
        }
        let primary_exe = app
            .exe_name
            .split(',')
            .next()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&app.exe_name)
            .to_string();
        let app_rule = find_rule(&primary_exe);
        let eff_cores = engine.effective_core_indices_for(&primary_exe);
        let eff_mode = app_rule
            .filter(|r| r.enabled)
            .map(|r| r.mode)
            .unwrap_or(app.core_mode);
        rows.push(ProcessEntry {
            norm_key: normalize_exe_name(&primary_exe),
            display_name: app.app_name.clone(),
            exe_name: primary_exe.clone(),
            ram_mb: sum_ram as f64 / (1024.0 * 1024.0),
            cpu_pct: sum_cpu,
            pid_count: sum_pids,
            is_target_game: false,
            is_managed_bg: true,
            is_hard_blocked_ac: is_anti_cheat_service(&primary_exe),
            has_rule: app_rule.is_some(),
            rule_enabled: app_rule.map(|r| r.enabled).unwrap_or(false),
            effective_cores: eff_cores,
            effective_mode: eff_mode,
        });
    }

    // 3. All remaining running processes sorted by RAM descending
    let mut others: Vec<ProcessEntry> = agg_map
        .into_iter()
        .map(|(norm, (exe, ram, cpu, cnt))| {
            let rule = find_rule(&exe);
            let blocked = is_anti_cheat_service(&exe);
            let eff_cores = if blocked {
                None
            } else {
                engine.effective_core_indices_for(&exe)
            };
            let eff_mode = rule
                .filter(|r| r.enabled)
                .map(|r| r.mode)
                .unwrap_or(CoreRestrictionMode::None);
            ProcessEntry {
                norm_key: norm,
                display_name: exe.clone(),
                exe_name: exe,
                ram_mb: ram as f64 / (1024.0 * 1024.0),
                cpu_pct: cpu,
                pid_count: cnt,
                is_target_game: false,
                is_managed_bg: false,
                is_hard_blocked_ac: blocked,
                has_rule: rule.is_some(),
                rule_enabled: rule.map(|r| r.enabled).unwrap_or(false),
                effective_cores: eff_cores,
                effective_mode: eff_mode,
            }
        })
        .collect();

    others.sort_by(|a, b| {
        b.ram_mb
            .partial_cmp(&a.ram_mb)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.exe_name.cmp(&b.exe_name))
    });
    rows.extend(others);
    rows
}

fn load_entry_into_state(
    engine: &AllocatorEngine,
    topology: &CpuTopology,
    entry: &ProcessEntry,
    state: &mut CoresState,
) {
    let norm = normalize_exe_name(&entry.exe_name);
    let existing_rule = engine.process_core_rules().iter().find(|r| {
        normalize_exe_name(&r.exe_name) == norm || r.matches_process_name(&entry.exe_name)
    });

    let is_game = is_game_process(engine, &entry.exe_name);

    let (cores, mode) = if let Some(rule) = existing_rule {
        let c = if rule.core_indices.is_empty() {
            topology.all_core_indices()
        } else {
            rule.core_indices.clone()
        };
        (c, rule.mode)
    } else if let Some(eff) = engine.effective_core_indices_for(&entry.exe_name) {
        let c = if eff.is_empty() {
            topology.all_core_indices()
        } else {
            eff
        };
        (c, entry.effective_mode)
    } else {
        (topology.all_core_indices(), CoreRestrictionMode::CpuSet)
    };

    state.select_process(
        entry.exe_name.clone(),
        entry.display_name.clone(),
        cores,
        mode,
        is_game,
    );
}

fn is_game_process(engine: &AllocatorEngine, exe_name: &str) -> bool {
    !is_anti_cheat_service(exe_name)
        && (engine.active_profile().matches_game_name(exe_name)
            || is_anti_cheat_protected_process(exe_name))
}

fn is_managed_background_app(engine: &AllocatorEngine, exe_name: &str) -> bool {
    let target_norm = normalize_exe_name(exe_name);
    engine
        .active_profile()
        .background_apps
        .iter()
        .any(|r| r.matches_process_name(exe_name) || normalize_exe_name(&r.exe_name) == target_norm)
}

fn render_topology_and_heatmap_card(
    ui: &mut egui::Ui,
    topology: &CpuTopology,
    per_core_usage: &[f32],
) {
    theme::card_frame().show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 8.0;

        let brand = if topology.cpu_brand.trim().is_empty() {
            "Detected CPU Topology".to_string()
        } else {
            topology.cpu_brand.clone()
        };

        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(8.0, 4.0);
            ui.label(
                RichText::new(&brand)
                    .size(14.5)
                    .strong()
                    .color(theme::TEXT_PRIMARY),
            );

            widgets::status_pill(
                ui,
                &format!(
                    "{} Logical / {} Physical",
                    topology.logical_count.max(topology.cores.len()),
                    topology.physical_count.max(1)
                ),
                theme::ACCENT_CYAN,
                Some("Detected hardware core and thread counts via OS CPU Set topology."),
            );

            if topology.has_hybrid_cores {
                let p_cnt = topology.p_core_indices().len();
                let e_cnt = topology.e_core_indices().len();
                widgets::status_pill(
                    ui,
                    &format!("Hybrid ({}P / {}E)", p_cnt, e_cnt),
                    theme::ACCENT_GAME,
                    Some("Hybrid P-Core / E-Core efficiency classes detected. Pin games to P-Cores and background apps to E-Cores."),
                );
            }

            if topology.ccd_count > 1 {
                widgets::status_pill(
                    ui,
                    &format!("{} CCDs", topology.ccd_count),
                    theme::ACCENT_VIOLET,
                    Some("Multiple Last-Level Cache groups (CCD0/CCD1) detected. Keeping games on a single CCD avoids cross-CCD L3 cache latency."),
                );
            }

            if topology.has_smt {
                widgets::status_pill(
                    ui,
                    "SMT / HT",
                    theme::ACCENT_TEAL,
                    Some("Simultaneous Multithreading / Hyper-Threading active. Use Even (no-SMT) to isolate primary physical threads."),
                );
            }
        });

        widgets::section_header(
            ui,
            "Live Per-Core CPU Utilization Heatmap",
            Some("Hover any core for P/E, CCD, SMT & Windows CPU Set ID"),
        );

        widgets::draw_per_core_heatmap(ui, topology, per_core_usage);
    });
}

fn render_processes_panel(
    ui: &mut egui::Ui,
    engine: &AllocatorEngine,
    topology: &CpuTopology,
    entries: &[ProcessEntry],
    state: &mut CoresState,
) {
    theme::card_frame().show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 8.0;

        let running_count = entries.iter().filter(|e| e.pid_count > 0).count();
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Running Processes")
                    .size(14.5)
                    .strong()
                    .color(theme::TEXT_PRIMARY),
            );
            widgets::status_pill(
                ui,
                &format!("{} active", running_count),
                theme::ACCENT_CYAN,
                Some("Select any process to assign exact logical cores on the right."),
            );
        });

        ui.horizontal(|ui| {
            let search_w = (ui.available_width() - if state.process_search.is_empty() { 0.0 } else { 54.0 }).max(140.0);
            ui.add(
                egui::TextEdit::singleline(&mut state.process_search)
                    .hint_text("Search all running processes (valorant, spotify, discord, obs...)")
                    .desired_width(search_w),
            );
            if !state.process_search.is_empty() && ui.small_button("Clear").clicked() {
                state.process_search.clear();
            }
        });

        let search_lower = state.process_search.trim().to_ascii_lowercase();
        let selected_norm = state
            .selected_exe
            .as_deref()
            .map(normalize_exe_name)
            .unwrap_or_default();

        let mut clicked_index: Option<usize> = None;
        let mut shown_count = 0usize;

        egui::ScrollArea::vertical()
            .id_salt("cores_processes_list_scroll")
            .max_height(440.0)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 5.0;

                for (idx, row) in entries.iter().enumerate() {
                    if !search_lower.is_empty()
                        && !row.display_name.to_ascii_lowercase().contains(&search_lower)
                        && !row.exe_name.to_ascii_lowercase().contains(&search_lower)
                    {
                        continue;
                    }
                    shown_count += 1;

                    let is_selected = !selected_norm.is_empty() && row.norm_key == selected_norm;
                    let fill = if is_selected {
                        if row.is_hard_blocked_ac {
                            theme::with_alpha(theme::STATUS_DANGER, 28)
                        } else {
                            theme::with_alpha(theme::ACCENT_CYAN, 26)
                        }
                    } else if row.is_hard_blocked_ac {
                        theme::with_alpha(theme::STATUS_DANGER, 10)
                    } else if row.is_target_game {
                        theme::with_alpha(theme::ACCENT_GAME, 14)
                    } else {
                        theme::BG_ELEVATED
                    };

                    let border = if is_selected {
                        if row.is_hard_blocked_ac {
                            Stroke::new(1.5_f32, theme::STATUS_DANGER)
                        } else {
                            Stroke::new(1.5_f32, theme::ACCENT_CYAN)
                        }
                    } else if row.is_hard_blocked_ac {
                        Stroke::new(1.0_f32, theme::with_alpha(theme::STATUS_DANGER, 95))
                    } else if row.is_target_game {
                        Stroke::new(1.0_f32, theme::with_alpha(theme::ACCENT_GAME, 85))
                    } else {
                        Stroke::new(1.0_f32, theme::BORDER_SUBTLE)
                    };

                    let frame_resp = egui::Frame::none()
                        .fill(fill)
                        .stroke(border)
                        .rounding(Rounding::same(6.0))
                        .inner_margin(egui::Margin::symmetric(9.0, 6.0))
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 3.0;

                                // Top line: process name + role badge + right-aligned core summary
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing = Vec2::new(6.0, 2.0);
                                    ui.label(
                                        RichText::new(&row.display_name)
                                            .size(12.5)
                                            .strong()
                                            .color(if row.is_hard_blocked_ac {
                                                theme::STATUS_DANGER
                                            } else {
                                                theme::TEXT_PRIMARY
                                            }),
                                    );

                                    if !row.display_name.eq_ignore_ascii_case(&row.exe_name) {
                                        ui.label(
                                            RichText::new(&row.exe_name)
                                                .monospace()
                                                .size(10.5)
                                                .color(theme::TEXT_MUTED),
                                        );
                                    }

                                    if row.is_hard_blocked_ac {
                                        widgets::status_pill(
                                            ui,
                                            "BLOCKED (Anti-Cheat)",
                                            theme::STATUS_DANGER,
                                            Some("Kernel anti-cheat services are strictly never touched."),
                                        );
                                    } else if row.is_target_game {
                                        widgets::status_pill(
                                            ui,
                                            "GAME",
                                            theme::ACCENT_GAME,
                                            Some("Target game — CPU Set (soft hint) only."),
                                        );
                                    } else if row.is_managed_bg {
                                        widgets::status_pill(
                                            ui,
                                            "Managed",
                                            theme::ACCENT_DISCORD,
                                            None,
                                        );
                                    }

                                    if row.has_rule {
                                        widgets::status_pill(
                                            ui,
                                            if row.rule_enabled {
                                                "Rule"
                                            } else {
                                                "Rule (Off)"
                                            },
                                            if row.rule_enabled {
                                                theme::ACCENT_TEAL
                                            } else {
                                                theme::TEXT_MUTED
                                            },
                                            Some("Has a persistent Process Core Rule."),
                                        );
                                    }
                                });

                                // Bottom line: live metrics + effective core summary
                                ui.horizontal(|ui| {
                                    if row.pid_count > 0 {
                                        ui.label(
                                            RichText::new(format!(
                                                "{}x  |  {:.0} MB  |  {:.1}% CPU",
                                                row.pid_count, row.ram_mb, row.cpu_pct
                                            ))
                                            .monospace()
                                            .size(10.5)
                                            .color(theme::TEXT_SECONDARY),
                                        );
                                    } else {
                                        ui.label(
                                            RichText::new("Idle (not running)")
                                                .size(10.5)
                                                .color(theme::TEXT_MUTED),
                                        );
                                    }

                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if row.is_hard_blocked_ac {
                                                ui.label(
                                                    RichText::new("Protected")
                                                        .size(10.5)
                                                        .color(theme::STATUS_DANGER),
                                                );
                                            } else if let Some(ref cores) = row.effective_cores {
                                                let summary = widgets::format_core_summary(cores);
                                                let mode_color =
                                                    theme::mode_accent_color(row.effective_mode);
                                                ui.label(
                                                    RichText::new(format!(
                                                        "{} · {}",
                                                        row.effective_mode.short_label(),
                                                        summary
                                                    ))
                                                    .monospace()
                                                    .size(10.5)
                                                    .color(mode_color),
                                                );
                                            } else {
                                                ui.label(
                                                    RichText::new("All cores")
                                                        .monospace()
                                                        .size(10.5)
                                                        .color(theme::TEXT_MUTED),
                                                );
                                            }
                                        },
                                    );
                                });
                            });
                        })
                        .response;

                    let row_click = ui.interact(
                        frame_resp.rect,
                        ui.id().with(("proc_row", idx, &row.norm_key)),
                        egui::Sense::click(),
                    );
                    if row_click.hovered() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    if row_click.clicked() {
                        clicked_index = Some(idx);
                    }
                }

                if shown_count == 0 {
                    ui.add_space(12.0);
                    ui.label(
                        RichText::new("No running processes match your search.")
                            .size(12.0)
                            .color(theme::TEXT_MUTED),
                    );
                }
            });

        if let Some(idx) = clicked_index {
            if let Some(entry) = entries.get(idx) {
                load_entry_into_state(engine, topology, entry, state);
            }
        }
    });
}

fn render_process_inspector_panel(
    ui: &mut egui::Ui,
    engine: &mut AllocatorEngine,
    topology: &CpuTopology,
    per_core_usage: &[f32],
    masks: &[CoreMask],
    entries: &[ProcessEntry],
    state: &mut CoresState,
) {
    theme::card_frame().show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 9.0;

        let Some(selected_exe) = state.selected_exe.clone() else {
            widgets::section_header(
                ui,
                "Process Core Assignment",
                Some("Select a process from the list to assign logical cores"),
            );
            ui.label(
                RichText::new(
                    "Click any running process on the left (or Edit a saved rule below) to pick exact logical cores with click & drag.",
                )
                .size(12.0)
                .color(theme::TEXT_SECONDARY),
            );
            return;
        };

        let selected_norm = normalize_exe_name(&selected_exe);
        let matching_entry = entries.iter().find(|e| e.norm_key == selected_norm);
        let display_name = if state.selected_display_name.trim().is_empty() {
            selected_exe.clone()
        } else {
            state.selected_display_name.clone()
        };

        let is_blocked_ac = is_anti_cheat_service(&selected_exe);
        let is_game = is_game_process(engine, &selected_exe);
        let is_managed_bg = is_managed_background_app(engine, &selected_exe);
        let running_pids = matching_entry.map(|e| e.pid_count).unwrap_or(0);
        let has_saved_rule = engine.process_core_rules().iter().any(|r| {
            normalize_exe_name(&r.exe_name) == selected_norm || r.matches_process_name(&selected_exe)
        });

        // Header: Selected process identity & status pills
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(7.0, 4.0);
            ui.label(
                RichText::new(&display_name)
                    .size(15.0)
                    .strong()
                    .color(theme::TEXT_PRIMARY),
            );
            if !display_name.eq_ignore_ascii_case(&selected_exe) {
                ui.label(
                    RichText::new(&selected_exe)
                        .monospace()
                        .size(11.5)
                        .color(theme::TEXT_MUTED),
                );
            }
            if is_blocked_ac {
                widgets::status_pill(
                    ui,
                    "ANTI-CHEAT BLOCKED",
                    theme::STATUS_DANGER,
                    Some("Kernel anti-cheat services are strictly protected and cannot be modified."),
                );
            } else if is_game {
                widgets::status_pill(
                    ui,
                    "TARGET GAME · CPU Set Only",
                    theme::ACCENT_GAME,
                    Some("Games only allow low-privilege Windows CPU Sets (anti-cheat friendly soft hints)."),
                );
            } else if is_managed_bg {
                widgets::status_pill(ui, "Managed App", theme::ACCENT_DISCORD, None);
            }

            if running_pids > 0 {
                widgets::status_pill(
                    ui,
                    &format!("Running ({}x)", running_pids),
                    theme::STATUS_OK,
                    None,
                );
            } else {
                widgets::status_pill(ui, "Not Running", theme::TEXT_MUTED, None);
            }

            if has_saved_rule {
                widgets::status_pill(
                    ui,
                    "Saved Rule",
                    theme::ACCENT_TEAL,
                    Some("Automatically re-applied whenever this executable launches."),
                );
            }
        });

        // Hard-blocked anti-cheat service view
        if is_blocked_ac {
            theme::callout_frame(theme::STATUS_DANGER).show(ui, |ui| {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 4.0;
                    ui.label(
                        RichText::new("Kernel Anti-Cheat Service — Core Assignment Blocked")
                            .size(13.0)
                            .strong()
                            .color(theme::STATUS_DANGER),
                    );
                    ui.label(
                        RichText::new(
                            "System Budgeter strictly refuses to open handles, change CPU Sets, or modify Hard Affinity on kernel anti-cheat services (Riot Vanguard, Easy Anti-Cheat, BattlEye, FACEIT). Select a game or background app instead.",
                        )
                        .size(12.0)
                        .color(theme::TEXT_SECONDARY),
                    );
                });
            });
            return;
        }

        // Enforce CpuSet mode for games
        if is_game && state.picker_mode != CoreRestrictionMode::CpuSet {
            state.picker_mode = CoreRestrictionMode::CpuSet;
        }

        // Effective live assignment strip + Load Named Mask Preset dropdown
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(8.0, 4.0);
            let effective_summary = engine
                .effective_core_indices_for(&selected_exe)
                .map(|c| widgets::format_core_summary(&c))
                .unwrap_or_else(|| "Unrestricted (All Cores)".to_string());
            ui.label(
                RichText::new(format!("Active: {}", effective_summary))
                    .monospace()
                    .size(11.0)
                    .color(theme::TEXT_SECONDARY),
            );

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let mut chosen_preset: Option<CoreMask> = None;
                egui::ComboBox::from_id_salt("cores_inspector_preset_loader")
                    .selected_text(RichText::new("Load Preset...").size(11.5))
                    .width(155.0)
                    .show_ui(ui, |ui| {
                        for m in masks {
                            let label = format!(
                                "{} ({})",
                                m.name,
                                widgets::format_core_summary(&m.core_indices)
                            );
                            if ui.selectable_label(false, label).clicked() {
                                chosen_preset = Some(m.clone());
                            }
                        }
                    });
                if let Some(preset) = chosen_preset {
                    state.picker_cores = preset.core_indices.clone();
                    state.picker_cores.sort_unstable();
                    state.picker_cores.dedup();
                    if !is_game && preset.mode != CoreRestrictionMode::None {
                        state.picker_mode = preset.mode;
                    }
                    state.feedback_banner = Some((
                        format!(
                            "Loaded preset '{}' ({}) into core picker.",
                            preset.name,
                            widgets::format_core_summary(&state.picker_cores)
                        ),
                        true,
                    ));
                }
            });
        });

        // Interactive CPU Set Setter Core Picker (contract widget)
        widgets::core_picker(
            ui,
            ("cores_tab_inspector_picker", &selected_norm),
            topology,
            per_core_usage,
            &mut state.picker_cores,
        );

        // Mask type toggle row directly below the core checkbox list (matches CPU Set Setter layout)
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(8.0, 5.0);
            ui.label(
                RichText::new("Mask type:")
                    .size(12.0)
                    .strong()
                    .color(theme::TEXT_SECONDARY),
            );

            let cpuset_selected = state.picker_mode == CoreRestrictionMode::CpuSet;
            let cpuset_btn = egui::Button::new(
                RichText::new("CPU Set (Soft Hint)")
                    .size(12.0)
                    .strong()
                    .color(if cpuset_selected {
                        theme::BG_BASE
                    } else {
                        theme::ACCENT_CYAN
                    }),
            )
            .fill(if cpuset_selected {
                theme::ACCENT_CYAN
            } else {
                theme::with_alpha(theme::ACCENT_CYAN, 20)
            })
            .stroke(Stroke::new(1.0_f32, theme::ACCENT_CYAN))
            .rounding(Rounding::same(5.0));

            if ui
                .add(cpuset_btn)
                .on_hover_text(
                    "Windows CPU Set (SetProcessDefaultCpuSets): soft scheduler hint, zero memory injection, anti-cheat safe.",
                )
                .clicked()
            {
                state.picker_mode = CoreRestrictionMode::CpuSet;
            }

            let affinity_selected = !is_game && state.picker_mode == CoreRestrictionMode::Affinity;
            let affinity_btn = egui::Button::new(
                RichText::new("Hard Affinity (Strict)")
                    .size(12.0)
                    .strong()
                    .color(if is_game {
                        theme::TEXT_MUTED
                    } else if affinity_selected {
                        theme::BG_BASE
                    } else {
                        theme::ACCENT_AMBER
                    }),
            )
            .fill(if affinity_selected {
                theme::ACCENT_AMBER
            } else if is_game {
                theme::BG_INPUT
            } else {
                theme::with_alpha(theme::ACCENT_AMBER, 20)
            })
            .stroke(Stroke::new(
                1.0_f32,
                if is_game {
                    theme::BORDER_SUBTLE
                } else {
                    theme::ACCENT_AMBER
                },
            ))
            .rounding(Rounding::same(5.0));

            let affinity_tip = if is_game {
                "Disabled for games: only Windows CPU Set (soft hint) is allowed on games for anti-cheat safety."
            } else {
                "Windows Hard Affinity (SetProcessAffinityMask): strictly pins threads to the ticked cores."
            };
            if ui
                .add_enabled(!is_game, affinity_btn)
                .on_hover_text(affinity_tip)
                .clicked()
            {
                state.picker_mode = CoreRestrictionMode::Affinity;
            }

            if is_game && !engine.settings().allow_cpu_set_on_games {
                ui.label(
                    RichText::new("Enable 'Game CPU Sets' in Settings for auto-apply")
                        .size(11.0)
                        .color(theme::ACCENT_AMBER),
                );
            }
        });

        // Action Buttons Row: Apply Now | Save as Rule | Clear
        let has_cores = !state.picker_cores.is_empty();
        let effective_mode = if is_game {
            CoreRestrictionMode::CpuSet
        } else {
            state.picker_mode
        };

        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);

            // Apply Now (one-shot apply to running PIDs + sync active profile if game/managed app)
            let apply_btn = egui::Button::new(
                RichText::new("Apply Now")
                    .size(12.5)
                    .strong()
                    .color(if has_cores {
                        theme::BG_BASE
                    } else {
                        theme::TEXT_MUTED
                    }),
            )
            .fill(if has_cores {
                theme::ACCENT_CYAN
            } else {
                theme::BG_ELEVATED
            })
            .stroke(Stroke::new(
                1.0_f32,
                if has_cores {
                    theme::ACCENT_CYAN
                } else {
                    theme::BORDER_SUBTLE
                },
            ))
            .rounding(Rounding::same(5.0));

            if ui
                .add_enabled(has_cores, apply_btn)
                .on_hover_text(
                    "Apply the selected cores immediately to currently running instances of this process.",
                )
                .clicked()
            {
                let cores = state.picker_cores.clone();
                if is_game {
                    engine.set_game_custom_cores(cores.clone(), CoreRestrictionMode::CpuSet);
                    let _ = engine.save_all();
                } else if is_managed_bg {
                    engine.set_app_custom_cores(&selected_exe, cores.clone(), effective_mode);
                    let _ = engine.save_all();
                }
                match engine.apply_process_cores_now(&selected_exe, cores.clone(), effective_mode) {
                    Ok(msg) => {
                        state.feedback_banner = Some((msg, true));
                    }
                    Err(err) => {
                        if is_game || is_managed_bg {
                            state.feedback_banner = Some((
                                format!(
                                    "Updated profile custom cores for '{}' ({}) — {}",
                                    display_name,
                                    widgets::format_core_summary(&cores),
                                    err
                                ),
                                true,
                            ));
                        } else {
                            state.feedback_banner = Some((err, false));
                        }
                    }
                }
            }

            // Save as Rule (persists ProcessCoreRule + re-applies automatically on every launch)
            let save_rule_btn = egui::Button::new(
                RichText::new("Save as Rule")
                    .size(12.5)
                    .strong()
                    .color(if has_cores {
                        theme::BG_BASE
                    } else {
                        theme::TEXT_MUTED
                    }),
            )
            .fill(if has_cores {
                theme::ACCENT_TEAL
            } else {
                theme::BG_ELEVATED
            })
            .stroke(Stroke::new(
                1.0_f32,
                if has_cores {
                    theme::ACCENT_TEAL
                } else {
                    theme::BORDER_SUBTLE
                },
            ))
            .rounding(Rounding::same(5.0));

            if ui
                .add_enabled(has_cores, save_rule_btn)
                .on_hover_text(
                    "Save a persistent CPU Set Setter rule: applies now and automatically re-applies whenever this executable launches.",
                )
                .clicked()
            {
                let cores = state.picker_cores.clone();
                let summary = widgets::format_core_summary(&cores);
                engine.upsert_process_core_rule(ProcessCoreRule {
                    exe_name: selected_exe.clone(),
                    core_indices: cores.clone(),
                    mode: effective_mode,
                    enabled: true,
                });
                if is_game {
                    engine.set_game_custom_cores(cores, CoreRestrictionMode::CpuSet);
                } else if is_managed_bg {
                    engine.set_app_custom_cores(&selected_exe, cores, effective_mode);
                }
                let _ = engine.save_all();
                state.feedback_banner = Some((
                    format!(
                        "Saved persistent core rule for '{}' -> {} ({}).",
                        selected_exe,
                        summary,
                        effective_mode.label()
                    ),
                    true,
                ));
            }

            // Clear button (removes rule, clears profile custom cores if applicable, and resets live PIDs)
            let clear_btn = egui::Button::new(
                RichText::new("Clear")
                    .size(12.5)
                    .color(theme::TEXT_SECONDARY),
            )
            .fill(theme::BG_ELEVATED)
            .stroke(Stroke::new(1.0_f32, theme::BORDER_STRONG))
            .rounding(Rounding::same(5.0));

            if ui
                .add(clear_btn)
                .on_hover_text(
                    "Remove any saved rule and restore unrestricted CPU scheduling for this process.",
                )
                .clicked()
            {
                engine.remove_process_core_rule(&selected_exe);
                if is_game {
                    engine.set_game_custom_cores(Vec::new(), CoreRestrictionMode::None);
                } else if is_managed_bg {
                    engine.set_app_custom_cores(
                        &selected_exe,
                        Vec::new(),
                        CoreRestrictionMode::None,
                    );
                }
                let _ = engine.clear_process_cores_now(&selected_exe);
                let _ = engine.save_all();
                state.picker_cores = topology.all_core_indices();
                state.feedback_banner = Some((
                    format!("Cleared core restriction and rule for '{}'.", selected_exe),
                    true,
                ));
            }
        });
    });
}

fn render_rules_panel(
    ui: &mut egui::Ui,
    engine: &mut AllocatorEngine,
    topology: &CpuTopology,
    snapshot: &crate::models::SystemSnapshot,
    state: &mut CoresState,
) {
    let rules: Vec<ProcessCoreRule> = engine.process_core_rules().to_vec();
    let total_logical = topology.logical_count.max(topology.cores.len()).max(1);

    theme::card_frame().show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 8.0;

        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(8.0, 5.0);
            ui.label(
                RichText::new("Persistent Process Core Rules")
                    .size(14.5)
                    .strong()
                    .color(theme::TEXT_PRIMARY),
            );
            widgets::status_pill(
                ui,
                &format!("{} saved", rules.len()),
                theme::ACCENT_TEAL,
                Some("Automatically applied to new PIDs whenever a matching executable launches, even when budget enforcement is idle."),
            );

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let add_btn = egui::Button::new(
                    RichText::new("+ Add Rule")
                        .size(11.5)
                        .strong()
                        .color(theme::ACCENT_CYAN),
                )
                .fill(theme::with_alpha(theme::ACCENT_CYAN, 20))
                .stroke(Stroke::new(
                    1.0_f32,
                    theme::with_alpha(theme::ACCENT_CYAN, 130),
                ))
                .rounding(Rounding::same(5.0))
                .small();

                let can_add = !state.new_rule_exe.trim().is_empty();
                if ui.add_enabled(can_add, add_btn).clicked() {
                    let exe = state.new_rule_exe.trim().to_string();
                    if is_anti_cheat_service(&exe) {
                        state.feedback_banner = Some((
                            format!(
                                "Blocked: '{}' is a protected kernel anti-cheat service.",
                                exe
                            ),
                            false,
                        ));
                    } else {
                        let is_game = is_game_process(engine, &exe);
                        let initial_cores = if state.picker_cores.is_empty() {
                            topology.all_core_indices()
                        } else {
                            state.picker_cores.clone()
                        };
                        let mode = if is_game {
                            CoreRestrictionMode::CpuSet
                        } else {
                            match state.picker_mode {
                                CoreRestrictionMode::None => CoreRestrictionMode::CpuSet,
                                other => other,
                            }
                        };
                        engine.upsert_process_core_rule(ProcessCoreRule {
                            exe_name: exe.clone(),
                            core_indices: initial_cores.clone(),
                            mode,
                            enabled: true,
                        });
                        let _ = engine.save_all();
                        state.select_process(exe.clone(), exe.clone(), initial_cores, mode, is_game);
                        state.new_rule_exe.clear();
                        state.feedback_banner = Some((
                            format!("Added persistent core rule for '{}'.", exe),
                            true,
                        ));
                    }
                }

                ui.add(
                    egui::TextEdit::singleline(&mut state.new_rule_exe)
                        .hint_text("Add exe (e.g. obs64.exe)")
                        .desired_width(175.0),
                );
            });
        });

        if rules.is_empty() {
            theme::callout_frame(theme::ACCENT_CYAN).show(ui, |ui| {
                ui.label(
                    RichText::new(
                        "No persistent rules yet. Select a process above, tick its logical cores, and click 'Save as Rule' — System Budgeter will automatically enforce it whenever that app launches.",
                    )
                    .size(12.0)
                    .color(theme::TEXT_SECONDARY),
                );
            });
            return;
        }

        let mut toggle_rule: Option<ProcessCoreRule> = None;
        let mut edit_rule: Option<ProcessCoreRule> = None;
        let mut delete_exe: Option<String> = None;

        egui::ScrollArea::vertical()
            .id_salt("cores_rules_list_scroll")
            .max_height(260.0)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 6.0;

                for rule in &rules {
                    let rule_norm = normalize_exe_name(&rule.exe_name);
                    let is_running = snapshot
                        .processes
                        .iter()
                        .any(|p| normalize_exe_name(&p.name) == rule_norm);
                    let is_game = is_game_process(engine, &rule.exe_name);
                    let is_editing = state
                        .selected_exe
                        .as_deref()
                        .map(normalize_exe_name)
                        .as_deref()
                        == Some(rule_norm.as_str());

                    let border = if is_editing {
                        Stroke::new(1.5_f32, theme::ACCENT_CYAN)
                    } else if rule.enabled {
                        Stroke::new(1.0_f32, theme::BORDER_STRONG)
                    } else {
                        Stroke::new(1.0_f32, theme::BORDER_SUBTLE)
                    };

                    let fill = if is_editing {
                        theme::with_alpha(theme::ACCENT_CYAN, 18)
                    } else {
                        theme::BG_ELEVATED
                    };

                    egui::Frame::none()
                        .fill(fill)
                        .stroke(border)
                        .rounding(Rounding::same(6.0))
                        .inner_margin(egui::Margin::symmetric(10.0, 7.0))
                        .show(ui, |ui| {
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing = Vec2::new(8.0, 4.0);

                                // Enabled toggle switch
                                let mut enabled = rule.enabled;
                                if widgets::toggle_switch(ui, &mut enabled)
                                    .on_hover_text(if rule.enabled {
                                        "Rule enabled — click to pause"
                                    } else {
                                        "Rule paused — click to enable"
                                    })
                                    .changed()
                                {
                                    let mut updated = rule.clone();
                                    updated.enabled = enabled;
                                    toggle_rule = Some(updated);
                                }

                                // Exe name
                                ui.label(
                                    RichText::new(&rule.exe_name)
                                        .monospace()
                                        .size(12.5)
                                        .strong()
                                        .color(if rule.enabled {
                                            theme::TEXT_PRIMARY
                                        } else {
                                            theme::TEXT_MUTED
                                        }),
                                );

                                if is_game {
                                    widgets::status_pill(ui, "GAME", theme::ACCENT_GAME, None);
                                }
                                if is_running {
                                    widgets::status_pill(ui, "Running", theme::STATUS_OK, None);
                                }

                                // Cores summary (e.g. "C0-C5, C8") + count
                                let summary = widgets::format_core_summary(&rule.core_indices);
                                ui.label(
                                    RichText::new(format!(
                                        "{} ({}/{})",
                                        summary,
                                        rule.core_indices.len(),
                                        total_logical
                                    ))
                                    .monospace()
                                    .size(11.5)
                                    .color(if rule.enabled {
                                        theme::ACCENT_CYAN
                                    } else {
                                        theme::TEXT_MUTED
                                    }),
                                );

                                // Mode badge
                                widgets::core_mode_badge(ui, rule.mode, None);

                                // Right-aligned Edit & Delete buttons
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        ui.spacing_mut().item_spacing.x = 6.0;

                                        if ui
                                            .small_button(
                                                RichText::new("Delete")
                                                    .size(11.5)
                                                    .color(theme::STATUS_DANGER),
                                            )
                                            .on_hover_text(
                                                "Delete this persistent rule and clear live core restrictions",
                                            )
                                            .clicked()
                                        {
                                            delete_exe = Some(rule.exe_name.clone());
                                        }

                                        if ui
                                            .small_button(
                                                RichText::new("Edit")
                                                    .size(11.5)
                                                    .color(theme::ACCENT_CYAN),
                                            )
                                            .on_hover_text("Load this rule into the core picker above")
                                            .clicked()
                                        {
                                            edit_rule = Some(rule.clone());
                                        }
                                    },
                                );
                            });
                        });
                }
            });

        if let Some(updated) = toggle_rule {
            let exe = updated.exe_name.clone();
            let now_enabled = updated.enabled;
            engine.upsert_process_core_rule(updated);
            let _ = engine.save_all();
            state.feedback_banner = Some((
                format!(
                    "{} rule for '{}'.",
                    if now_enabled { "Enabled" } else { "Paused" },
                    exe
                ),
                true,
            ));
        }

        if let Some(rule) = edit_rule {
            let is_game = is_game_process(engine, &rule.exe_name);
            state.select_process(
                rule.exe_name.clone(),
                rule.exe_name.clone(),
                rule.core_indices,
                rule.mode,
                is_game,
            );
            state.feedback_banner = Some((
                format!("Loaded rule for '{}' into the core picker.", rule.exe_name),
                true,
            ));
        }

        if let Some(exe) = delete_exe {
            engine.remove_process_core_rule(&exe);
            let _ = engine.save_all();
            state.feedback_banner = Some((
                format!("Deleted persistent core rule for '{}'.", exe),
                true,
            ));
        }
    });
}

fn render_named_presets_panel(
    ui: &mut egui::Ui,
    engine: &mut AllocatorEngine,
    topology: &CpuTopology,
    masks: &[CoreMask],
    state: &mut CoresState,
) {
    let total_logical = topology.logical_count.max(topology.cores.len()).max(1);

    theme::card_frame().show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 8.0;

        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(8.0, 4.0);
            let toggle_text = if state.show_presets_manager {
                "v Named Mask Presets"
            } else {
                "> Named Mask Presets"
            };
            if ui
                .add(
                    egui::Button::new(
                        RichText::new(toggle_text)
                            .size(13.5)
                            .strong()
                            .color(theme::TEXT_PRIMARY),
                    )
                    .frame(false),
                )
                .clicked()
            {
                state.show_presets_manager = !state.show_presets_manager;
            }

            widgets::status_pill(
                ui,
                &format!("{} presets", masks.len()),
                theme::ACCENT_VIOLET,
                Some("Reusable core mask presets — click any preset to load it into the core picker."),
            );

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let can_save_preset =
                    !state.new_preset_name.trim().is_empty() && !state.picker_cores.is_empty();
                if ui
                    .add_enabled(
                        can_save_preset,
                        egui::Button::new(
                            RichText::new("Save Picker as Preset")
                                .size(11.0)
                                .color(theme::ACCENT_CYAN),
                        )
                        .small(),
                    )
                    .on_hover_text("Save the currently ticked cores in the picker as a reusable Named Mask preset")
                    .clicked()
                {
                    let name = state.new_preset_name.trim().to_string();
                    let id = unique_custom_mask_id(&name, engine.core_masks());
                    let new_mask = CoreMask {
                        id,
                        name: name.clone(),
                        description: format!(
                            "Custom preset ({})",
                            widgets::format_core_summary(&state.picker_cores)
                        ),
                        core_indices: state.picker_cores.clone(),
                        mode: state.picker_mode,
                        is_builtin: false,
                    };
                    match engine.upsert_core_mask(new_mask) {
                        Ok(()) => {
                            let _ = engine.save_all();
                            state.new_preset_name.clear();
                            state.show_presets_manager = true;
                            state.feedback_banner =
                                Some((format!("Saved named mask preset '{}'.", name), true));
                        }
                        Err(err) => {
                            state.feedback_banner =
                                Some((format!("Could not save preset: {}", err), false));
                        }
                    }
                }

                ui.add(
                    egui::TextEdit::singleline(&mut state.new_preset_name)
                        .hint_text("New preset name...")
                        .desired_width(150.0),
                );
            });
        });

        if !state.show_presets_manager {
            // Compact one-line preset quick-load chips even while collapsed
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(6.0, 5.0);
                for mask in masks {
                    let accent = theme::mode_accent_color(mask.mode);
                    let chip = egui::Button::new(
                        RichText::new(format!(
                            "{} ({})",
                            mask.name,
                            widgets::format_core_summary(&mask.core_indices)
                        ))
                        .size(11.0)
                        .color(theme::TEXT_PRIMARY),
                    )
                    .fill(theme::BG_ELEVATED)
                    .stroke(Stroke::new(1.0_f32, theme::with_alpha(accent, 110)))
                    .rounding(Rounding::same(5.0))
                    .small();
                    if ui
                        .add(chip)
                        .on_hover_text(format!(
                            "Load '{}' into core picker ({}/{} cores)",
                            mask.name,
                            mask.core_indices.len(),
                            total_logical
                        ))
                        .clicked()
                    {
                        load_preset_into_picker(engine, mask, state);
                    }
                }
            });
            return;
        }

        let mut load_mask: Option<CoreMask> = None;
        let mut duplicate_mask: Option<CoreMask> = None;
        let mut move_req: Option<(usize, isize)> = None;
        let mut delete_id: Option<String> = None;
        let mask_count = masks.len();

        for (idx, mask) in masks.iter().enumerate() {
            egui::Frame::none()
                .fill(theme::BG_ELEVATED)
                .stroke(Stroke::new(1.0_f32, theme::BORDER_SUBTLE))
                .rounding(Rounding::same(6.0))
                .inner_margin(egui::Margin::symmetric(10.0, 6.0))
                .show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(8.0, 4.0);
                        ui.label(
                            RichText::new(&mask.name)
                                .size(12.5)
                                .strong()
                                .color(theme::TEXT_PRIMARY),
                        );
                        ui.label(
                            RichText::new(if mask.is_builtin { "Built-in" } else { "Custom" })
                                .size(10.5)
                                .color(if mask.is_builtin {
                                    theme::TEXT_MUTED
                                } else {
                                    theme::ACCENT_TEAL
                                }),
                        );
                        ui.label(
                            RichText::new(format!(
                                "{} ({}/{})  |  {}",
                                widgets::format_core_summary(&mask.core_indices),
                                mask.core_indices.len(),
                                total_logical,
                                mask.mode.short_label(),
                            ))
                            .monospace()
                            .size(11.0)
                            .color(theme::TEXT_SECONDARY),
                        );

                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 5.0;
                            if !mask.is_builtin
                                && ui
                                    .small_button(
                                        RichText::new("Del")
                                            .size(11.0)
                                            .color(theme::STATUS_DANGER),
                                    )
                                    .clicked()
                            {
                                delete_id = Some(mask.id.clone());
                            }
                            if ui.small_button("Dup").clicked() {
                                duplicate_mask = Some(mask.clone());
                            }
                            if ui
                                .add_enabled(idx + 1 < mask_count, egui::Button::new("v").small())
                                .clicked()
                            {
                                move_req = Some((idx, 1));
                            }
                            if ui
                                .add_enabled(idx > 0, egui::Button::new("^").small())
                                .clicked()
                            {
                                move_req = Some((idx, -1));
                            }
                            if ui
                                .small_button(
                                    RichText::new("Load into Picker")
                                        .size(11.0)
                                        .color(theme::ACCENT_CYAN),
                                )
                                .clicked()
                            {
                                load_mask = Some(mask.clone());
                            }
                        });
                    });
                });
        }

        if let Some(m) = load_mask {
            load_preset_into_picker(engine, &m, state);
        }

        if let Some(m) = duplicate_mask {
            let new_id = unique_custom_mask_id(&m.name, engine.core_masks());
            let copy = CoreMask {
                id: new_id,
                name: format!("{} (Copy)", m.name),
                description: m.description.clone(),
                core_indices: m.core_indices.clone(),
                mode: m.mode,
                is_builtin: false,
            };
            match engine.upsert_core_mask(copy.clone()) {
                Ok(()) => {
                    let _ = engine.save_all();
                    state.feedback_banner = Some((
                        format!("Duplicated '{}' into preset '{}'.", m.name, copy.name),
                        true,
                    ));
                }
                Err(err) => {
                    state.feedback_banner =
                        Some((format!("Could not duplicate preset: {}", err), false));
                }
            }
        }

        if let Some((idx, delta)) = move_req {
            if engine.move_core_mask(idx, delta) {
                let _ = engine.save_all();
            }
        }

        if let Some(id) = delete_id {
            match engine.delete_core_mask(&id) {
                Ok(()) => {
                    let _ = engine.save_all();
                    state.feedback_banner = Some(("Deleted custom mask preset.".to_string(), true));
                }
                Err(err) => {
                    state.feedback_banner =
                        Some((format!("Could not delete preset: {}", err), false));
                }
            }
        }
    });
}

fn load_preset_into_picker(engine: &AllocatorEngine, mask: &CoreMask, state: &mut CoresState) {
    state.picker_cores = mask.core_indices.clone();
    state.picker_cores.sort_unstable();
    state.picker_cores.dedup();
    let is_game = state
        .selected_exe
        .as_deref()
        .map(|exe| is_game_process(engine, exe))
        .unwrap_or(false);
    if is_game {
        state.picker_mode = CoreRestrictionMode::CpuSet;
    } else if mask.mode != CoreRestrictionMode::None {
        state.picker_mode = mask.mode;
    }
    state.feedback_banner = Some((
        format!(
            "Loaded preset '{}' ({}) into core picker.",
            mask.name,
            widgets::format_core_summary(&state.picker_cores)
        ),
        true,
    ));
}

fn unique_custom_mask_id(name: &str, existing: &[CoreMask]) -> String {
    let slug: String = name
        .to_ascii_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    let base = format!("custom_{}", slug.trim_matches('_'));
    if !existing.iter().any(|m| m.id == base) {
        return base;
    }
    let mut n = 2usize;
    loop {
        let candidate = format!("{}_{}", base, n);
        if !existing.iter().any(|m| m.id == candidate) {
            return candidate;
        }
        n += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::ResourceProfile;
    use crate::platform::mock::MockBackend;

    fn test_demo_engine() -> AllocatorEngine {
        let mut engine = AllocatorEngine::with_backend(
            Box::new(MockBackend::new(true)),
            ResourceProfile::builtin_presets(),
        );
        engine.tick();
        engine
    }

    #[test]
    fn select_process_enforces_cpuset_for_games_and_dedups() {
        let mut state = CoresState::default();
        state.select_process(
            "VALORANT-Win64-Shipping.exe".to_string(),
            "Valorant".to_string(),
            vec![4, 2, 4, 0, 1],
            CoreRestrictionMode::Affinity,
            true,
        );
        assert_eq!(state.picker_mode, CoreRestrictionMode::CpuSet);
        assert_eq!(state.picker_cores, vec![0, 1, 2, 4]);
    }

    #[test]
    fn build_process_entries_marks_anti_cheat_blocked_and_pins_game_first() {
        let engine = test_demo_engine();
        let entries = build_process_entries(&engine, engine.snapshot());
        assert!(!entries.is_empty());
        assert!(entries[0].is_target_game);
        let vgc = entries
            .iter()
            .find(|e| e.norm_key == "vgc")
            .expect("demo mode should include vgc.exe");
        assert!(vgc.is_hard_blocked_ac);
        assert!(vgc.effective_cores.is_none());
    }

    #[test]
    fn cores_tab_renders_cleanly_in_demo_mode() {
        let mut engine = test_demo_engine();
        engine.upsert_process_core_rule(ProcessCoreRule {
            exe_name: "Spotify.exe".to_string(),
            core_indices: vec![8, 9, 10, 11],
            mode: CoreRestrictionMode::Affinity,
            enabled: true,
        });
        let mut state = CoresState::default();
        let ctx = egui::Context::default();
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                show(ui, &mut engine, &mut state);
            });
        });
        assert!(state.selected_exe.is_some());
        assert!(!state.picker_cores.is_empty());
    }
}
