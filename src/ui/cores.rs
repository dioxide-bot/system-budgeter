use std::collections::{BTreeMap, HashSet};

use eframe::egui::{self, RichText, Rounding, Stroke, Vec2};

use crate::allocator::{is_anti_cheat_service, AllocatorEngine};
use crate::models::{normalize_exe_name, CoreMask, CoreRestrictionMode, CpuTopology};
use crate::ui::theme;
use crate::ui::widgets;

/// Transient UI state for the CPU Cores & Masks (CPU Set Setter-style) tab.
#[derive(Default)]
pub struct CoresState {
    pub selected_mask_id: Option<String>,
    pub draft_id: String,
    pub draft_name: String,
    pub draft_description: String,
    pub draft_cores: Vec<usize>,
    pub draft_mode: CoreRestrictionMode,
    pub draft_is_builtin: bool,
    pub draft_dirty: bool,
    pub drag_paint_state: Option<bool>,
    pub process_search: String,
    pub feedback_banner: Option<(String, bool)>,
    pub quick_process_assignments: BTreeMap<String, (Option<String>, CoreRestrictionMode)>,
}

impl CoresState {
    fn load_mask_into_draft(&mut self, mask: &CoreMask) {
        self.selected_mask_id = Some(mask.id.clone());
        self.draft_id = mask.id.clone();
        self.draft_name = mask.name.clone();
        self.draft_description = mask.description.clone();
        self.draft_cores = mask.core_indices.clone();
        self.draft_cores.sort_unstable();
        self.draft_cores.dedup();
        self.draft_mode = mask.mode;
        self.draft_is_builtin = mask.is_builtin;
        self.draft_dirty = false;
        self.drag_paint_state = None;
    }

    fn start_new_custom_draft(&mut self, topology: &CpuTopology, existing_count: usize) {
        let next_num = existing_count + 1;
        let id = format!("custom_mask_{}", next_num);
        self.selected_mask_id = None;
        self.draft_id = id;
        self.draft_name = format!("Custom Mask {}", next_num);
        self.draft_description = "User-defined logical core mask.".to_string();
        self.draft_cores = topology.all_core_indices();
        self.draft_mode = CoreRestrictionMode::CpuSet;
        self.draft_is_builtin = false;
        self.draft_dirty = true;
        self.drag_paint_state = None;
    }
}

/// Renders the CPU Cores & Masks tab (CPU Set Setter-style topology, heatmap, mask editor, and quick process table).
pub fn show(ui: &mut egui::Ui, engine: &mut AllocatorEngine, state: &mut CoresState) {
    let topology = engine.cpu_topology().clone();
    let snapshot = engine.snapshot().clone();
    let masks: Vec<CoreMask> = engine.core_masks().to_vec();

    // Initialize draft from the first mask on initial visit
    if state.draft_id.is_empty() {
        if let Some(first) = masks.first() {
            state.load_mask_into_draft(first);
        } else {
            state.start_new_custom_draft(&topology, 0);
        }
    }

    egui::ScrollArea::vertical()
        .id_salt("cores_tab_scroll")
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

            // 1. Detected CPU Topology Card + Live Per-Core Usage Heatmap
            render_topology_and_heatmap_card(ui, &topology, &snapshot.per_core_usage);

            // 2. Named Core Masks Panel (Left) + Click-and-Drag Core Mask Editor (Right)
            let wide_layout = ui.available_width() >= 900.0;
            if wide_layout {
                ui.columns(2, |cols| {
                    render_named_masks_panel(&mut cols[0], engine, &topology, &masks, state);
                    render_mask_editor_panel(
                        &mut cols[1],
                        engine,
                        &topology,
                        &snapshot.per_core_usage,
                        state,
                    );
                });
            } else {
                render_named_masks_panel(ui, engine, &topology, &masks, state);
                render_mask_editor_panel(ui, engine, &topology, &snapshot.per_core_usage, state);
            }

            // 3. Quick Process Core Assignment Table (Bottom)
            render_quick_process_table(ui, engine, &snapshot, &masks, state);
        });
}

fn render_topology_and_heatmap_card(
    ui: &mut egui::Ui,
    topology: &CpuTopology,
    per_core_usage: &[f32],
) {
    theme::card_frame().show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 10.0;

        let brand = if topology.cpu_brand.trim().is_empty() {
            "Detected CPU Topology".to_string()
        } else {
            topology.cpu_brand.clone()
        };

        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(8.0, 5.0);
            ui.label(
                RichText::new(&brand)
                    .size(15.0)
                    .strong()
                    .color(theme::TEXT_PRIMARY),
            );

            widgets::status_pill(
                ui,
                &format!(
                    "{} Logical / {} Physical Cores",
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
                    &format!("Intel Hybrid ({}P / {}E)", p_cnt, e_cnt),
                    theme::ACCENT_GAME,
                    Some("Hybrid P-Core / E-Core efficiency classes detected. Pin games to P-Cores and background apps to E-Cores."),
                );
            }

            if topology.ccd_count > 1 {
                widgets::status_pill(
                    ui,
                    &format!("AMD Dual-CCD ({} CCDs)", topology.ccd_count),
                    theme::ACCENT_VIOLET,
                    Some("Multiple Last-Level Cache groups (CCD0/CCD1) detected. Keeping games on a single CCD avoids cross-CCD L3 cache latency."),
                );
            }

            if topology.has_smt {
                widgets::status_pill(
                    ui,
                    "SMT / HT",
                    theme::ACCENT_TEAL,
                    Some("Simultaneous Multithreading / Hyper-Threading active. Use No-SMT masks to isolate physical cores."),
                );
            }
        });

        // Global CPU Set vs Hard Affinity explainer callout
        theme::callout_frame(theme::ACCENT_CYAN).show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(8.0, 4.0);
                widgets::status_pill(
                    ui,
                    "CPU Set (Soft Hint — Anti-Cheat Friendly)",
                    theme::ACCENT_CYAN,
                    None,
                );
                ui.label(
                    RichText::new("vs")
                        .size(11.5)
                        .strong()
                        .color(theme::TEXT_MUTED),
                );
                widgets::status_pill(ui, "Hard Affinity (Strict Bitmask)", theme::ACCENT_AMBER, None);
                ui.label(
                    RichText::new(
                        "CPU Sets steer the Windows scheduler using low-privilege hints (zero memory injection, no starvation). Hard Affinity strictly locks background threads to exact cores.",
                    )
                    .size(11.5)
                    .color(theme::TEXT_SECONDARY),
                );
            });
        });

        widgets::section_header(
            ui,
            "Live Per-Core CPU Utilization Heatmap",
            Some("Color-coded load per logical thread — hover any core for topology & CPU Set ID"),
        );

        widgets::draw_per_core_heatmap(ui, topology, per_core_usage);
    });
}

fn render_named_masks_panel(
    ui: &mut egui::Ui,
    engine: &mut AllocatorEngine,
    topology: &CpuTopology,
    masks: &[CoreMask],
    state: &mut CoresState,
) {
    theme::card_frame().show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 8.0;

        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Named Core Masks")
                    .size(14.5)
                    .strong()
                    .color(theme::TEXT_PRIMARY),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let new_btn = egui::Button::new(
                    RichText::new("+ New Mask")
                        .size(12.0)
                        .strong()
                        .color(theme::ACCENT_CYAN),
                )
                .fill(theme::with_alpha(theme::ACCENT_CYAN, 24))
                .stroke(Stroke::new(
                    1.0_f32,
                    theme::with_alpha(theme::ACCENT_CYAN, 140),
                ))
                .rounding(Rounding::same(5.0));
                if ui.add(new_btn).clicked() {
                    state.start_new_custom_draft(topology, masks.len());
                }
            });
        });

        let mut select_mask: Option<CoreMask> = None;
        let mut duplicate_mask: Option<CoreMask> = None;
        let mut move_req: Option<(usize, isize)> = None;
        let mut delete_id: Option<String> = None;

        let total_logical = topology.logical_count.max(topology.cores.len()).max(1);
        let mask_count = masks.len();

        egui::ScrollArea::vertical()
            .id_salt("named_masks_list_scroll")
            .max_height(380.0)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 6.0;

                for (idx, mask) in masks.iter().enumerate() {
                    let is_selected = state.selected_mask_id.as_deref() == Some(mask.id.as_str());
                    let accent = theme::mode_accent_color(mask.mode);
                    let border = if is_selected {
                        accent
                    } else {
                        theme::BORDER_SUBTLE
                    };
                    let fill = if is_selected {
                        theme::with_alpha(accent, 22)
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
                                    ui.horizontal_wrapped(|ui| {
                                        let name_btn = ui.add(
                                            egui::Button::new(
                                                RichText::new(&mask.name)
                                                    .size(13.0)
                                                    .strong()
                                                    .color(theme::TEXT_PRIMARY),
                                            )
                                            .frame(false),
                                        );
                                        if name_btn.clicked() {
                                            select_mask = Some(mask.clone());
                                        }

                                        if mask.is_builtin {
                                            ui.label(
                                                RichText::new("Built-in")
                                                    .size(10.0)
                                                    .color(theme::TEXT_MUTED),
                                            );
                                        } else {
                                            ui.label(
                                                RichText::new("Custom")
                                                    .size(10.0)
                                                    .color(theme::ACCENT_TEAL),
                                            );
                                        }
                                    });

                                    ui.horizontal_wrapped(|ui| {
                                        ui.spacing_mut().item_spacing.x = 6.0;
                                        ui.label(
                                            RichText::new(format!(
                                                "{}/{} cores  |  {}  |  0x{:X}",
                                                mask.core_indices.len(),
                                                total_logical,
                                                mask.mode.short_label(),
                                                mask.bitmask()
                                            ))
                                            .monospace()
                                            .size(10.5)
                                            .color(theme::TEXT_MUTED),
                                        );
                                    });
                                });

                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        ui.spacing_mut().item_spacing.x = 4.0;
                                        if !mask.is_builtin
                                            && ui
                                                .small_button(
                                                    RichText::new("Del")
                                                        .size(11.0)
                                                        .color(theme::STATUS_DANGER),
                                                )
                                                .on_hover_text("Delete custom mask")
                                                .clicked()
                                        {
                                            delete_id = Some(mask.id.clone());
                                        }

                                        if ui
                                            .small_button("Dup")
                                            .on_hover_text("Duplicate into a new custom mask")
                                            .clicked()
                                        {
                                            duplicate_mask = Some(mask.clone());
                                        }

                                        if ui
                                            .add_enabled(
                                                idx + 1 < mask_count,
                                                egui::Button::new("v").small(),
                                            )
                                            .on_hover_text("Move Down")
                                            .clicked()
                                        {
                                            move_req = Some((idx, 1));
                                        }
                                        if ui
                                            .add_enabled(idx > 0, egui::Button::new("^").small())
                                            .on_hover_text("Move Up")
                                            .clicked()
                                        {
                                            move_req = Some((idx, -1));
                                        }

                                        if !is_selected && ui.small_button("Edit").clicked() {
                                            select_mask = Some(mask.clone());
                                        }
                                    },
                                );
                            });
                        });
                }
            });

        if let Some(m) = select_mask {
            state.load_mask_into_draft(&m);
        }

        if let Some(m) = duplicate_mask {
            let new_id = unique_custom_mask_id(&m.name, engine.core_masks());
            let copy = CoreMask {
                id: new_id.clone(),
                name: format!("{} (Copy)", m.name),
                description: m.description.clone(),
                core_indices: m.core_indices.clone(),
                mode: m.mode,
                is_builtin: false,
            };
            match engine.upsert_core_mask(copy.clone()) {
                Ok(()) => {
                    let _ = engine.save_all();
                    state.load_mask_into_draft(&copy);
                    state.feedback_banner = Some((
                        format!("Duplicated '{}' into custom mask '{}'.", m.name, copy.name),
                        true,
                    ));
                }
                Err(err) => {
                    state.feedback_banner =
                        Some((format!("Could not duplicate mask: {}", err), false));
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
                    if state.selected_mask_id.as_deref() == Some(id.as_str()) {
                        if let Some(first) = engine.core_masks().first().cloned() {
                            state.load_mask_into_draft(&first);
                        }
                    }
                    state.feedback_banner = Some(("Deleted custom core mask.".to_string(), true));
                }
                Err(err) => {
                    state.feedback_banner =
                        Some((format!("Could not delete mask: {}", err), false));
                }
            }
        }
    });
}

fn render_mask_editor_panel(
    ui: &mut egui::Ui,
    engine: &mut AllocatorEngine,
    topology: &CpuTopology,
    per_core_usage: &[f32],
    state: &mut CoresState,
) {
    theme::card_frame().show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 10.0;

        widgets::section_header(
            ui,
            "Interactive Click-and-Drag Core Mask Editor",
            Some(if state.draft_is_builtin {
                "Built-in preset — click & drag cores, then Save as Custom Copy"
            } else {
                "Click a core or hold & drag across tiles to paint selection"
            }),
        );

        // Name & Mode selector row
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);
            ui.label(
                RichText::new("Mask Name:")
                    .size(12.0)
                    .color(theme::TEXT_SECONDARY),
            );
            let name_resp = ui.add(
                egui::TextEdit::singleline(&mut state.draft_name)
                    .hint_text("e.g. Valorant P-Cores")
                    .desired_width(180.0),
            );
            if name_resp.changed() {
                state.draft_dirty = true;
            }

            ui.label(
                RichText::new("Mode:")
                    .size(12.0)
                    .color(theme::TEXT_SECONDARY),
            );
            egui::ComboBox::from_id_salt("mask_editor_mode_combo")
                .selected_text(match state.draft_mode {
                    CoreRestrictionMode::CpuSet => "CPU Set (Recommended)",
                    CoreRestrictionMode::Affinity => "Hard Affinity",
                    CoreRestrictionMode::None => "Unrestricted",
                })
                .width(165.0)
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_value(
                            &mut state.draft_mode,
                            CoreRestrictionMode::CpuSet,
                            "CPU Set (Recommended)",
                        )
                        .changed()
                    {
                        state.draft_dirty = true;
                    }
                    if ui
                        .selectable_value(
                            &mut state.draft_mode,
                            CoreRestrictionMode::Affinity,
                            "Hard Affinity",
                        )
                        .changed()
                    {
                        state.draft_dirty = true;
                    }
                    if ui
                        .selectable_value(
                            &mut state.draft_mode,
                            CoreRestrictionMode::None,
                            "Unrestricted",
                        )
                        .changed()
                    {
                        state.draft_dirty = true;
                    }
                });
        });

        // Quick Preset buttons
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(5.0, 5.0);
            ui.label(
                RichText::new("Quick Presets:")
                    .size(11.5)
                    .color(theme::TEXT_MUTED),
            );

            if ui.small_button("All").clicked() {
                state.draft_cores = topology.all_core_indices();
                state.draft_dirty = true;
            }
            if ui.small_button("None").clicked() {
                state.draft_cores.clear();
                state.draft_dirty = true;
            }
            if ui
                .small_button(if topology.has_smt {
                    "Even / No-SMT"
                } else {
                    "Even"
                })
                .on_hover_text("Select one primary thread per physical core (or even indices)")
                .clicked()
            {
                state.draft_cores = if topology.has_smt {
                    topology.no_smt_core_indices()
                } else {
                    topology
                        .all_core_indices()
                        .into_iter()
                        .filter(|c| c % 2 == 0)
                        .collect()
                };
                state.draft_dirty = true;
            }
            if ui
                .small_button("Odd")
                .on_hover_text("Select odd logical core indices (e.g. SMT sibling threads)")
                .clicked()
            {
                state.draft_cores = topology
                    .all_core_indices()
                    .into_iter()
                    .filter(|c| c % 2 == 1)
                    .collect();
                state.draft_dirty = true;
            }

            if topology.has_hybrid_cores {
                if ui
                    .small_button(RichText::new("P-Cores").color(theme::ACCENT_GAME))
                    .clicked()
                {
                    state.draft_cores = topology.p_core_indices();
                    state.draft_dirty = true;
                }
                if ui
                    .small_button(RichText::new("E-Cores").color(theme::ACCENT_TEAL))
                    .clicked()
                {
                    state.draft_cores = topology.e_core_indices();
                    state.draft_dirty = true;
                }
            }

            if topology.ccd_count > 1 {
                for ccd in 0..topology.ccd_count {
                    let label = format!("CCD {}", ccd);
                    let color = if ccd == 0 {
                        theme::ACCENT_CYAN
                    } else {
                        theme::ACCENT_VIOLET
                    };
                    if ui.small_button(RichText::new(label).color(color)).clicked() {
                        state.draft_cores = topology.ccd_core_indices(ccd as u8);
                        state.draft_dirty = true;
                    }
                }
            }

            if ui
                .small_button("Invert")
                .on_hover_text("Flip selected and unselected cores")
                .clicked()
            {
                let current: HashSet<usize> = state.draft_cores.iter().copied().collect();
                state.draft_cores = topology
                    .all_core_indices()
                    .into_iter()
                    .filter(|c| !current.contains(c))
                    .collect();
                state.draft_dirty = true;
            }
        });

        // Click-and-Drag Interactive Core Grid
        if widgets::draw_interactive_core_grid(
            ui,
            topology,
            per_core_usage,
            &mut state.draft_cores,
            &mut state.drag_paint_state,
            state.draft_mode,
        ) {
            state.draft_dirty = true;
        }

        // Live summary & Save controls
        let selected_logical = state.draft_cores.len();
        let total_logical = topology.logical_count.max(topology.cores.len()).max(1);
        let selected_physical: HashSet<u16> = state
            .draft_cores
            .iter()
            .filter_map(|&idx| topology.cores.iter().find(|c| c.logical_index == idx))
            .map(|c| c.physical_core_index)
            .collect();
        let bitmask = CpuTopology::indices_to_bitmask(&state.draft_cores);

        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new(format!(
                    "Selected: {}/{} logical  |  {} physical core(s)  |  Mask: 0x{:X}",
                    selected_logical,
                    total_logical,
                    selected_physical.len(),
                    bitmask
                ))
                .monospace()
                .size(11.5)
                .color(theme::TEXT_SECONDARY),
            );

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let save_label = if state.draft_is_builtin {
                    "Save as Custom Copy"
                } else {
                    "Save Mask"
                };
                let can_save = !state.draft_name.trim().is_empty() && !state.draft_cores.is_empty();
                let save_btn = egui::Button::new(
                    RichText::new(save_label)
                        .size(12.5)
                        .strong()
                        .color(theme::BG_BASE),
                )
                .fill(if can_save {
                    theme::ACCENT_CYAN
                } else {
                    theme::BORDER_STRONG
                })
                .rounding(Rounding::same(5.0));

                if ui.add_enabled(can_save, save_btn).clicked() {
                    let (target_id, target_name) = if state.draft_is_builtin {
                        let base_name = if state.draft_name.ends_with("(Custom)") {
                            state.draft_name.trim().to_string()
                        } else {
                            format!("{} (Custom)", state.draft_name.trim())
                        };
                        (
                            unique_custom_mask_id(&base_name, engine.core_masks()),
                            base_name,
                        )
                    } else {
                        let id = if state.draft_id.trim().is_empty() {
                            unique_custom_mask_id(&state.draft_name, engine.core_masks())
                        } else {
                            state.draft_id.clone()
                        };
                        (id, state.draft_name.trim().to_string())
                    };

                    let saved_mask = CoreMask {
                        id: target_id,
                        name: target_name.clone(),
                        description: state.draft_description.clone(),
                        core_indices: state.draft_cores.clone(),
                        mode: state.draft_mode,
                        is_builtin: false,
                    };

                    match engine.upsert_core_mask(saved_mask.clone()) {
                        Ok(()) => {
                            let _ = engine.save_all();
                            state.load_mask_into_draft(&saved_mask);
                            state.feedback_banner =
                                Some((format!("Saved core mask '{}'.", target_name), true));
                        }
                        Err(err) => {
                            state.feedback_banner =
                                Some((format!("Failed to save mask: {}", err), false));
                        }
                    }
                }
            });
        });
    });
}

fn render_quick_process_table(
    ui: &mut egui::Ui,
    engine: &mut AllocatorEngine,
    snapshot: &crate::models::SystemSnapshot,
    masks: &[CoreMask],
    state: &mut CoresState,
) {
    theme::card_frame().show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 8.0;

        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new("Quick Process Core Assignments")
                    .size(14.5)
                    .strong()
                    .color(theme::TEXT_PRIMARY),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut state.process_search)
                        .hint_text("Search running processes (valorant, spotify, discord, obs...)")
                        .desired_width(290.0),
                );
            });
        });

        // Aggregate live running processes by normalized executable name
        struct ProcRow {
            norm_key: String,
            display_name: String,
            exe_name: String,
            ram_mb: f64,
            cpu_pct: f32,
            pid_count: usize,
            is_target_game: bool,
            is_managed_bg: bool,
            is_hard_blocked_ac: bool,
            current_mask_id: Option<String>,
            current_mode: CoreRestrictionMode,
            live_mask_label: Option<String>,
            live_mode: CoreRestrictionMode,
        }

        let profile = engine.active_profile().clone();
        let app_statuses = engine.app_statuses().to_vec();
        let target_game_norm = normalize_exe_name(&profile.target_game_exe);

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

        let mut rows: Vec<ProcRow> = Vec::new();

        // Always pin Target Game at the very top
        let game_status = app_statuses.first();
        let game_agg = agg_map.remove(&target_game_norm);
        let game_display = if profile.target_game_display_name.trim().is_empty() {
            profile.target_game_exe.clone()
        } else {
            profile.target_game_display_name.clone()
        };
        rows.push(ProcRow {
            norm_key: target_game_norm.clone(),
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
            is_hard_blocked_ac: false,
            current_mask_id: profile.game_core_mask_id.clone(),
            current_mode: profile.game_core_mode,
            live_mask_label: game_status.and_then(|s| s.applied_core_mask_label.clone()),
            live_mode: game_status
                .map(|s| s.applied_core_mode)
                .unwrap_or(profile.game_core_mode),
        });

        // Next: Managed Background Apps (Spotify, Discord, etc.)
        for rule in &profile.background_apps {
            let mut sum_ram = 0u64;
            let mut sum_cpu = 0.0f32;
            let mut sum_pids = 0usize;
            for alias in rule.exe_name.split(',') {
                let norm = normalize_exe_name(alias);
                if let Some((_, ram, cpu, cnt)) = agg_map.remove(&norm) {
                    sum_ram = sum_ram.saturating_add(ram);
                    sum_cpu += cpu;
                    sum_pids += cnt;
                }
            }
            let rt = app_statuses.iter().skip(1).find(|s| {
                s.app_name.eq_ignore_ascii_case(&rule.app_name)
                    || s.exe_name.eq_ignore_ascii_case(&rule.exe_name)
            });
            rows.push(ProcRow {
                norm_key: normalize_exe_name(&rule.exe_name),
                display_name: rule.app_name.clone(),
                exe_name: rule.exe_name.clone(),
                ram_mb: sum_ram as f64 / (1024.0 * 1024.0),
                cpu_pct: sum_cpu,
                pid_count: sum_pids,
                is_target_game: false,
                is_managed_bg: true,
                is_hard_blocked_ac: is_anti_cheat_service(&rule.exe_name),
                current_mask_id: rule.core_mask_id.clone(),
                current_mode: rule.core_mode,
                live_mask_label: rt.and_then(|s| s.applied_core_mask_label.clone()),
                live_mode: rt.map(|s| s.applied_core_mode).unwrap_or(rule.core_mode),
            });
        }

        // Remaining running processes sorted by RAM descending
        let mut other_rows: Vec<ProcRow> = agg_map
            .into_iter()
            .map(|(norm, (exe, ram, cpu, cnt))| {
                let (mask_id, mode) = state
                    .quick_process_assignments
                    .get(&norm)
                    .cloned()
                    .unwrap_or((None, CoreRestrictionMode::CpuSet));
                let has_mask = mask_id.is_some();
                let live_label = mask_id.as_deref().and_then(|id| {
                    masks.iter().find(|m| m.id == id).map(|m| m.name.clone())
                });
                ProcRow {
                    norm_key: norm,
                    display_name: exe.clone(),
                    exe_name: exe.clone(),
                    ram_mb: ram as f64 / (1024.0 * 1024.0),
                    cpu_pct: cpu,
                    pid_count: cnt,
                    is_target_game: false,
                    is_managed_bg: false,
                    is_hard_blocked_ac: is_anti_cheat_service(&exe),
                    current_mask_id: mask_id,
                    current_mode: mode,
                    live_mask_label: live_label,
                    live_mode: if has_mask {
                        mode
                    } else {
                        CoreRestrictionMode::None
                    },
                }
            })
            .collect();
        other_rows.sort_by(|a, b| {
            b.ram_mb
                .partial_cmp(&a.ram_mb)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        rows.extend(other_rows.into_iter().take(40));

        let search_lower = state.process_search.trim().to_ascii_lowercase();
        let allow_game_cpuset = engine.settings().allow_cpu_set_on_games;

        enum RowAction {
            TargetGame(Option<String>, CoreRestrictionMode),
            ManagedApp(String, Option<String>, CoreRestrictionMode),
            QuickProcess(String, String, Option<String>, CoreRestrictionMode),
        }
        let mut pending_actions: Vec<RowAction> = Vec::new();

        egui::ScrollArea::vertical()
            .id_salt("quick_process_table_scroll")
            .max_height(300.0)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 6.0;

                for (row_idx, row) in rows.iter().enumerate() {
                    if !search_lower.is_empty()
                        && !row.display_name.to_ascii_lowercase().contains(&search_lower)
                        && !row.exe_name.to_ascii_lowercase().contains(&search_lower)
                    {
                        continue;
                    }

                    let row_fill = if row.is_target_game {
                        theme::with_alpha(theme::ACCENT_GAME, 16)
                    } else {
                        theme::BG_ELEVATED
                    };
                    let row_border = if row.is_target_game {
                        theme::with_alpha(theme::ACCENT_GAME, 95)
                    } else {
                        theme::BORDER_SUBTLE
                    };

                    egui::Frame::none()
                        .fill(row_fill)
                        .stroke(Stroke::new(1.0_f32, row_border))
                        .rounding(Rounding::same(5.0))
                        .inner_margin(egui::Margin::symmetric(10.0, 7.0))
                        .show(ui, |ui| {
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing = Vec2::new(8.0, 4.0);

                                // Process identity & live telemetry
                                ui.label(
                                    RichText::new(&row.display_name)
                                        .size(12.5)
                                        .strong()
                                        .color(theme::TEXT_PRIMARY),
                                );
                                if !row.display_name.eq_ignore_ascii_case(&row.exe_name) {
                                    ui.label(
                                        RichText::new(&row.exe_name)
                                            .monospace()
                                            .size(11.0)
                                            .color(theme::TEXT_MUTED),
                                    );
                                }

                                if row.is_target_game {
                                    widgets::status_pill(
                                        ui,
                                        "TARGET GAME",
                                        theme::ACCENT_GAME,
                                        Some(if allow_game_cpuset {
                                            "Uses low-privilege Windows CPU Set hints (anti-cheat friendly)."
                                        } else {
                                            "Game CPU Set hints disabled in Profiles & Settings — background isolation active."
                                        }),
                                    );
                                } else if row.is_hard_blocked_ac {
                                    widgets::status_pill(
                                        ui,
                                        "Anti-Cheat Service (Blocked)",
                                        theme::STATUS_DANGER,
                                        Some("Kernel anti-cheat services (Vanguard, EAC, BattlEye) are strictly never touched."),
                                    );
                                } else if row.is_managed_bg {
                                    widgets::status_pill(
                                        ui,
                                        "Managed App",
                                        theme::ACCENT_DISCORD,
                                        None,
                                    );
                                }

                                if row.pid_count > 0 {
                                    ui.label(
                                        RichText::new(format!(
                                            "{}x  |  {:.0} MB  |  {:.1}% CPU",
                                            row.pid_count, row.ram_mb, row.cpu_pct
                                        ))
                                        .monospace()
                                        .size(11.0)
                                        .color(theme::TEXT_SECONDARY),
                                    );
                                } else {
                                    ui.label(
                                        RichText::new("Idle")
                                            .size(11.0)
                                            .color(theme::TEXT_MUTED),
                                    );
                                }

                                // Live applied mask pill
                                if row.live_mask_label.is_some()
                                    || row.live_mode != CoreRestrictionMode::None
                                {
                                    widgets::core_mode_badge(
                                        ui,
                                        row.live_mode,
                                        row.live_mask_label.as_deref(),
                                    );
                                }

                                // Right-aligned controls: Clear + Mode toggle + Core Mask dropdown
                                if !row.is_hard_blocked_ac {
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            // Clear button
                                            let has_assignment = row.current_mask_id.is_some()
                                                || row.current_mode != CoreRestrictionMode::None;
                                            if ui
                                                .add_enabled(
                                                    has_assignment,
                                                    egui::Button::new(
                                                        RichText::new("Clear")
                                                            .size(11.0)
                                                            .color(theme::TEXT_SECONDARY),
                                                    )
                                                    .small(),
                                                )
                                                .on_hover_text(
                                                    "Clear CPU Set and Affinity restriction for this process",
                                                )
                                                .clicked()
                                            {
                                                if row.is_target_game {
                                                    pending_actions.push(RowAction::TargetGame(
                                                        None,
                                                        CoreRestrictionMode::None,
                                                    ));
                                                } else if row.is_managed_bg {
                                                    pending_actions.push(RowAction::ManagedApp(
                                                        row.exe_name.clone(),
                                                        None,
                                                        CoreRestrictionMode::None,
                                                    ));
                                                } else {
                                                    pending_actions.push(RowAction::QuickProcess(
                                                        row.norm_key.clone(),
                                                        row.exe_name.clone(),
                                                        None,
                                                        CoreRestrictionMode::None,
                                                    ));
                                                }
                                            }

                                            // CPU Set / Affinity toggle button
                                            let mode_accent =
                                                theme::mode_accent_color(row.current_mode);
                                            let mode_btn = egui::Button::new(
                                                RichText::new(row.current_mode.short_label())
                                                    .size(11.0)
                                                    .strong()
                                                    .color(mode_accent),
                                            )
                                            .fill(theme::with_alpha(mode_accent, 22))
                                            .stroke(Stroke::new(
                                                1.0_f32,
                                                theme::with_alpha(mode_accent, 110),
                                            ))
                                            .small();
                                            let mode_tip = if row.is_target_game {
                                                "Click to toggle between CPU Set (anti-cheat friendly soft hint) and None"
                                            } else {
                                                "Click to toggle between CPU Set (soft hint) and Hard Affinity (strict bitmask)"
                                            };
                                            if ui.add(mode_btn).on_hover_text(mode_tip).clicked() {
                                                let next_mode = if row.is_target_game {
                                                    match row.current_mode {
                                                        CoreRestrictionMode::CpuSet => {
                                                            CoreRestrictionMode::None
                                                        }
                                                        _ => CoreRestrictionMode::CpuSet,
                                                    }
                                                } else {
                                                    match row.current_mode {
                                                        CoreRestrictionMode::CpuSet => {
                                                            CoreRestrictionMode::Affinity
                                                        }
                                                        CoreRestrictionMode::Affinity => {
                                                            CoreRestrictionMode::CpuSet
                                                        }
                                                        CoreRestrictionMode::None => {
                                                            CoreRestrictionMode::CpuSet
                                                        }
                                                    }
                                                };
                                                if row.is_target_game {
                                                    pending_actions.push(RowAction::TargetGame(
                                                        row.current_mask_id.clone(),
                                                        next_mode,
                                                    ));
                                                } else if row.is_managed_bg {
                                                    pending_actions.push(RowAction::ManagedApp(
                                                        row.exe_name.clone(),
                                                        row.current_mask_id.clone(),
                                                        next_mode,
                                                    ));
                                                } else {
                                                    pending_actions.push(RowAction::QuickProcess(
                                                        row.norm_key.clone(),
                                                        row.exe_name.clone(),
                                                        row.current_mask_id.clone(),
                                                        next_mode,
                                                    ));
                                                }
                                            }

                                            // Core Mask dropdown
                                            let current_label = row
                                                .current_mask_id
                                                .as_deref()
                                                .and_then(|id| {
                                                    masks
                                                        .iter()
                                                        .find(|m| m.id == id)
                                                        .map(|m| m.name.as_str())
                                                })
                                                .unwrap_or(if row.is_managed_bg {
                                                    "Auto (BG Pool)"
                                                } else {
                                                    "None (All Cores)"
                                                });

                                            let mut chosen_mask = row.current_mask_id.clone();
                                            let mut mask_changed = false;

                                            egui::ComboBox::from_id_salt(format!(
                                                "quick_mask_combo_{}_{}",
                                                row_idx, row.norm_key
                                            ))
                                            .selected_text(
                                                RichText::new(current_label).size(11.5),
                                            )
                                            .width(155.0)
                                            .show_ui(ui, |ui| {
                                                let none_label = if row.is_managed_bg {
                                                    "Auto (BG Pool)"
                                                } else {
                                                    "None (All Cores)"
                                                };
                                                if ui
                                                    .selectable_value(
                                                        &mut chosen_mask,
                                                        None,
                                                        none_label,
                                                    )
                                                    .changed()
                                                {
                                                    mask_changed = true;
                                                }
                                                for m in masks {
                                                    if ui
                                                        .selectable_value(
                                                            &mut chosen_mask,
                                                            Some(m.id.clone()),
                                                            format!(
                                                                "{} ({}c)",
                                                                m.name,
                                                                m.core_indices.len()
                                                            ),
                                                        )
                                                        .changed()
                                                    {
                                                        mask_changed = true;
                                                    }
                                                }
                                            });

                                            if mask_changed {
                                                let effective_mode = if chosen_mask.is_some()
                                                    && row.current_mode == CoreRestrictionMode::None
                                                {
                                                    CoreRestrictionMode::CpuSet
                                                } else {
                                                    row.current_mode
                                                };
                                                if row.is_target_game {
                                                    pending_actions.push(RowAction::TargetGame(
                                                        chosen_mask,
                                                        effective_mode,
                                                    ));
                                                } else if row.is_managed_bg {
                                                    pending_actions.push(RowAction::ManagedApp(
                                                        row.exe_name.clone(),
                                                        chosen_mask,
                                                        effective_mode,
                                                    ));
                                                } else {
                                                    pending_actions.push(RowAction::QuickProcess(
                                                        row.norm_key.clone(),
                                                        row.exe_name.clone(),
                                                        chosen_mask,
                                                        effective_mode,
                                                    ));
                                                }
                                            }
                                        },
                                    );
                                }
                            });
                        });
                }
            });

        // Apply queued mutations cleanly after the scroll area borrow ends
        for action in pending_actions {
            match action {
                RowAction::TargetGame(mask_id, mode) => {
                    engine.assign_game_core_mask(mask_id, mode);
                    let _ = engine.save_all();
                }
                RowAction::ManagedApp(exe, mask_id, mode) => {
                    engine.assign_app_core_mask(&exe, mask_id, mode);
                    let _ = engine.save_all();
                }
                RowAction::QuickProcess(norm, exe, mask_id, mode) => {
                    if mask_id.is_none() || mode == CoreRestrictionMode::None {
                        state.quick_process_assignments.remove(&norm);
                    } else {
                        state
                            .quick_process_assignments
                            .insert(norm, (mask_id.clone(), mode));
                    }
                    engine.apply_quick_process_mask(&exe, mask_id, mode);
                }
            }
        }
    });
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
