pub mod dashboard;
pub mod profiles;
pub mod theme;
pub mod widgets;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use eframe::egui::{self, RichText, Rounding, Stroke, Vec2};

use crate::allocator::AllocatorEngine;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ActiveTab {
    Dashboard,
    ProfilesAndLog,
}

/// Main native desktop application implementing `eframe::App`.
pub struct CoreAllocApp {
    engine: Arc<Mutex<AllocatorEngine>>,
    active_tab: ActiveTab,
    dashboard_state: dashboard::DashboardState,
    profiles_state: profiles::ProfilesState,
    last_tick: Instant,
    tick_interval: Duration,
    restored_on_exit: bool,
}

impl CoreAllocApp {
    pub fn new(cc: &eframe::CreationContext<'_>, engine: Arc<Mutex<AllocatorEngine>>) -> Self {
        theme::apply_theme(&cc.egui_ctx);
        Self {
            engine,
            active_tab: ActiveTab::Dashboard,
            dashboard_state: dashboard::DashboardState::default(),
            profiles_state: profiles::ProfilesState::default(),
            last_tick: Instant::now(),
            tick_interval: Duration::from_millis(1000),
            restored_on_exit: false,
        }
    }
}

impl eframe::App for CoreAllocApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Low idle CPU overhead: tick telemetry & watchdog once per second
        let now = Instant::now();
        if now.duration_since(self.last_tick) >= self.tick_interval {
            if let Ok(mut engine) = self.engine.lock() {
                engine.tick();
            }
            self.last_tick = now;
        }
        ctx.request_repaint_after(self.tick_interval);

        let Ok(mut engine) = self.engine.lock() else {
            return;
        };

        // Top Status Bar
        egui::TopBottomPanel::top("corealloc_top_bar")
            .frame(
                egui::Frame::none()
                    .fill(theme::BG_SURFACE)
                    .stroke(Stroke::new(1.0_f32, theme::BORDER_SUBTLE))
                    .inner_margin(egui::Margin::symmetric(14.0, 10.0)),
            )
            .show(ctx, |ui| {
                render_top_status_bar(ui, &mut engine);
            });

        // Sleek Navigation Sub-Bar
        egui::TopBottomPanel::top("corealloc_nav_bar")
            .frame(
                egui::Frame::none()
                    .fill(theme::BG_BASE)
                    .stroke(Stroke::new(1.0_f32, theme::BORDER_SUBTLE))
                    .inner_margin(egui::Margin::symmetric(14.0, 6.0)),
            )
            .show(ctx, |ui| {
                let log_count = engine.logs().len();
                let backend_name = engine.backend_name();
                let is_demo = engine.snapshot().is_demo_mode;

                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;

                    nav_tab_button(
                        ui,
                        "Live Dashboard",
                        self.active_tab == ActiveTab::Dashboard,
                        || self.active_tab = ActiveTab::Dashboard,
                    );
                    nav_tab_button(
                        ui,
                        &format!("Profiles & Activity Log ({})", log_count),
                        self.active_tab == ActiveTab::ProfilesAndLog,
                        || self.active_tab = ActiveTab::ProfilesAndLog,
                    );

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(
                            RichText::new(format!("Backend: {}", backend_name))
                                .monospace()
                                .size(11.0)
                                .color(theme::TEXT_MUTED),
                        );
                        if is_demo {
                            widgets::status_pill(
                                ui,
                                "DEMO SIMULATOR",
                                theme::ACCENT_VIOLET,
                                Some("Running with simulated Valorant, Spotify, Discord, and Chrome telemetry (--demo)."),
                            );
                        }
                    });
                });
            });

        // Bottom Safety Footer
        egui::TopBottomPanel::bottom("corealloc_footer")
            .frame(
                egui::Frame::none()
                    .fill(theme::BG_SURFACE)
                    .stroke(Stroke::new(1.0_f32, theme::BORDER_SUBTLE))
                    .inner_margin(egui::Margin::symmetric(14.0, 6.0)),
            )
            .show(ctx, |ui| {
                let snap = engine.snapshot().clone();
                let enforced = engine.is_enforcement_enabled();
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!(
                            "{}  |  RAM {:.1}/{:.1} GB ({:.0}%)  |  CPU {:.1}%  |  1 Hz low-overhead polling",
                            snap.os_name,
                            snap.used_ram_gb(),
                            snap.total_ram_gb(),
                            snap.used_ram_pct(),
                            snap.total_cpu_pct
                        ))
                        .size(11.0)
                        .color(theme::TEXT_MUTED),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if enforced {
                            if ui
                                .small_button(
                                    RichText::new("Emergency Restore All")
                                        .color(theme::ACCENT_AMBER)
                                        .strong(),
                                )
                                .on_hover_text(
                                    "Immediately release all Job Objects, restore original affinities, priorities, EcoQoS, and power plan.",
                                )
                                .clicked()
                            {
                                engine.restore_now();
                            }
                        } else {
                            ui.label(
                                RichText::new("All system defaults intact  |  Safe restore guaranteed on exit")
                                    .size(11.0)
                                    .color(theme::STATUS_OK),
                            );
                        }
                    });
                });
            });

        // Main Central Panel
        egui::CentralPanel::default()
            .frame(
                egui::Frame::none()
                    .fill(theme::BG_BASE)
                    .inner_margin(egui::Margin::symmetric(14.0, 12.0)),
            )
            .show(ctx, |ui| match self.active_tab {
                ActiveTab::Dashboard => {
                    dashboard::show(ui, &mut engine, &mut self.dashboard_state);
                }
                ActiveTab::ProfilesAndLog => {
                    profiles::show(ui, &mut engine, &mut self.profiles_state);
                }
            });
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        if !self.restored_on_exit {
            if let Ok(mut engine) = self.engine.lock() {
                engine.shutdown_restore();
            }
            self.restored_on_exit = true;
        }
    }
}

fn render_top_status_bar(ui: &mut egui::Ui, engine: &mut AllocatorEngine) {
    let is_elevated = engine.snapshot().is_elevated;
    let enforced = engine.is_enforcement_enabled();
    let anti_cheat_safe = engine.active_profile().anti_cheat_safe_mode;

    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(10.0, 6.0);

        // App Title Mark
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let (mark_rect, _) = ui.allocate_exact_size(Vec2::new(8.0, 22.0), egui::Sense::hover());
            ui.painter()
                .rect_filled(mark_rect, Rounding::same(2.0), theme::ACCENT_GAME);
            ui.label(
                RichText::new("COREALLOC")
                    .size(18.0)
                    .strong()
                    .color(theme::TEXT_PRIMARY),
            );
        });

        // Active Profile Selector Dropdown
        let profile_names: Vec<String> = engine.profiles().iter().map(|p| p.name.clone()).collect();
        let mut selected_idx = engine.active_profile_index();
        let current_name = profile_names
            .get(selected_idx)
            .cloned()
            .unwrap_or_else(|| "Default Profile".to_string());

        egui::ComboBox::from_id_salt("top_bar_profile_selector")
            .selected_text(RichText::new(current_name).strong())
            .width(210.0)
            .show_ui(ui, |ui| {
                for (idx, name) in profile_names.iter().enumerate() {
                    ui.selectable_value(&mut selected_idx, idx, name);
                }
            });
        if selected_idx != engine.active_profile_index() {
            engine.select_profile(selected_idx);
        }

        // Anti-Cheat Safe Mode Shield Badge
        if anti_cheat_safe {
            widgets::status_pill(
                ui,
                "SHIELD: Anti-Cheat Safe",
                theme::STATUS_OK,
                Some(
                    "Vanguard / EAC / BattlEye Safe Mode ACTIVE.\nZero DLL/memory injection, zero PROCESS_VM_READ/WRITE.\nNever touches Valorant or kernel anti-cheat processes.",
                ),
            );
        } else {
            widgets::status_pill(
                ui,
                "Custom Game Boost Mode",
                theme::ACCENT_AMBER,
                Some(
                    "Anti-Cheat Safe Mode is OFF for unprotected games. Vanguard/EAC/BattlEye processes are still strictly skipped.",
                ),
            );
        }

        // Admin Elevation Status Pill
        if is_elevated {
            widgets::status_pill(
                ui,
                "ADMIN",
                theme::ACCENT_CYAN,
                Some("Running with Administrator privileges — full Job Object, Power Plan, and priority enforcement available."),
            );
        } else {
            widgets::status_pill(
                ui,
                "STANDARD USER",
                theme::ACCENT_AMBER,
                Some("Not elevated. Right-click CoreAlloc.exe -> Run as Administrator for full Job Object CPU caps and Power Plan control."),
            );
        }

        // Right-aligned Primary Action Cluster: Auto-Watchdog + ENGAGE BUDGET / RESTORE DEFAULTS
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let (cta_text, cta_fill, cta_text_color, cta_stroke) = if enforced {
                (
                    "RESTORE DEFAULTS",
                    theme::with_alpha(theme::ACCENT_AMBER, 38),
                    theme::ACCENT_AMBER,
                    Stroke::new(1.5_f32, theme::ACCENT_AMBER),
                )
            } else {
                (
                    "ENGAGE BUDGET",
                    theme::ACCENT_GAME,
                    theme::TEXT_PRIMARY,
                    Stroke::new(1.0_f32, theme::ACCENT_GAME),
                )
            };

            let cta_btn = egui::Button::new(
                RichText::new(cta_text)
                    .size(13.0)
                    .strong()
                    .color(cta_text_color),
            )
            .fill(cta_fill)
            .stroke(cta_stroke)
            .rounding(Rounding::same(6.0))
            .min_size(Vec2::new(152.0, 30.0));

            if ui.add(cta_btn).clicked() {
                engine.toggle_enforcement();
            }

            let auto_wd = &mut engine.active_profile_mut().auto_activate_on_game;
            ui.checkbox(
                auto_wd,
                RichText::new("Auto-Watchdog")
                    .size(12.5)
                    .color(theme::TEXT_SECONDARY),
            )
            .on_hover_text(
                "Automatically engage budget when the target game starts, and cleanly restore defaults when the game closes.",
            );
        });
    });
}

fn nav_tab_button(ui: &mut egui::Ui, label: &str, selected: bool, on_click: impl FnOnce()) {
    let fill = if selected {
        theme::BG_ELEVATED
    } else {
        egui::Color32::TRANSPARENT
    };
    let stroke = if selected {
        Stroke::new(1.0_f32, theme::ACCENT_GAME)
    } else {
        Stroke::new(1.0_f32, egui::Color32::TRANSPARENT)
    };
    let text_color = if selected {
        theme::TEXT_PRIMARY
    } else {
        theme::TEXT_SECONDARY
    };

    let btn = egui::Button::new(RichText::new(label).size(12.5).strong().color(text_color))
        .fill(fill)
        .stroke(stroke)
        .rounding(Rounding::same(5.0));
    if ui.add(btn).clicked() {
        on_click();
    }
}

/// Launches the native `eframe` desktop GUI window for CoreAlloc.
pub fn run_app(engine: Arc<Mutex<AllocatorEngine>>) -> eframe::Result<()> {
    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("CoreAlloc — Game CPU & RAM Resource Budgeter")
            .with_inner_size([1180.0, 800.0])
            .with_min_inner_size([920.0, 620.0]),
        ..Default::default()
    };

    eframe::run_native(
        "CoreAlloc",
        native_options,
        Box::new(move |cc| Ok(Box::new(CoreAllocApp::new(cc, engine)))),
    )
}
