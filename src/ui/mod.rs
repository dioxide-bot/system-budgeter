pub mod cores;
pub mod dashboard;
pub mod profiles;
pub mod theme;
pub mod widgets;

use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use eframe::egui::{self, RichText, Rounding, Stroke, Vec2};

use crate::allocator::AllocatorEngine;
use crate::branding;
use crate::platform::tray::TrayHandle;
use crate::platform::{TrayCommand, TrayStatusUpdate};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ActiveTab {
    Dashboard,
    CpuCores,
    ProfilesAndSettings,
}

/// Main native desktop application implementing `eframe::App`.
pub struct SystemBudgeterApp {
    engine: Arc<Mutex<AllocatorEngine>>,
    tray_rx: Receiver<TrayCommand>,
    tray_handle: TrayHandle,
    active_tab: ActiveTab,
    dashboard_state: dashboard::DashboardState,
    cores_state: cores::CoresState,
    profiles_state: profiles::ProfilesState,
    start_minimized: bool,
    did_initial_hide: bool,
    is_hidden_to_tray: bool,
    force_quit: bool,
    restored_on_exit: bool,
    last_tray_status: Option<TrayStatusUpdate>,
}

impl SystemBudgeterApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        engine: Arc<Mutex<AllocatorEngine>>,
        tray_rx: Receiver<TrayCommand>,
        tray_handle: TrayHandle,
        start_minimized: bool,
    ) -> Self {
        theme::apply_theme(&cc.egui_ctx);
        tray_handle.set_egui_context(cc.egui_ctx.clone());
        // Capture the native Win32 HWND right after winit creates ViewportId::ROOT
        // so direct tray ShowWindowAsync/SetForegroundWindow works even when started --minimized.
        let _ = tray_handle.capture_main_hwnd();

        Self::from_parts(engine, tray_rx, tray_handle, start_minimized)
    }

    fn from_parts(
        engine: Arc<Mutex<AllocatorEngine>>,
        tray_rx: Receiver<TrayCommand>,
        tray_handle: TrayHandle,
        start_minimized: bool,
    ) -> Self {
        let initial_status = engine.lock().ok().map(|e| e.tray_status());
        if let Some(ref status) = initial_status {
            tray_handle.update_status(status.clone());
        }

        Self {
            engine,
            tray_rx,
            tray_handle,
            active_tab: ActiveTab::Dashboard,
            dashboard_state: dashboard::DashboardState::default(),
            cores_state: cores::CoresState::default(),
            profiles_state: profiles::ProfilesState::default(),
            start_minimized,
            did_initial_hide: false,
            is_hidden_to_tray: start_minimized,
            force_quit: false,
            restored_on_exit: false,
            last_tray_status: initial_status,
        }
    }

    fn sync_tray_status(&mut self, status: TrayStatusUpdate) {
        if self.last_tray_status.as_ref() != Some(&status) {
            self.tray_handle.update_status(status.clone());
            self.last_tray_status = Some(status);
        }
    }

    fn perform_full_quit(&mut self, ctx: &egui::Context) {
        self.force_quit = true;
        self.tray_handle.request_force_quit();
        self.is_hidden_to_tray = false;
        if !self.restored_on_exit {
            if let Ok(mut engine) = self.engine.lock() {
                engine.shutdown_restore();
            }
            self.restored_on_exit = true;
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    fn hide_to_tray(&mut self, ctx: &egui::Context) {
        self.is_hidden_to_tray = true;
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
    }

    fn restore_from_tray(&mut self, ctx: &egui::Context) {
        self.did_initial_hide = true;
        self.is_hidden_to_tray = false;
        // Clear any stale close request so reopening never trips hide-on-close.
        if ctx.input(|i| i.viewport().close_requested()) && !self.force_quit {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        }
        // Send Visible(true) FIRST so winit updates WindowFlags::VISIBLE before Minimized/Focus.
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        ctx.request_repaint();
    }

    /// Processes atomic tray flags, queued tray commands, `--minimized` startup hiding, and
    /// close-to-tray interception. Returns `true` when the main UI should render this frame.
    fn process_tray_and_visibility(&mut self, ctx: &egui::Context) -> bool {
        // 0. Ensure native main window HWND is cached for direct Win32 tray wakeup.
        if self.tray_handle.main_hwnd() == 0 {
            let _ = self.tray_handle.capture_main_hwnd();
        }

        // 1. Honor atomic force-quit immediately (e.g. "Quit & Restore" from tray while hidden).
        if self.tray_handle.is_force_quit_requested() {
            self.perform_full_quit(ctx);
            return false;
        }

        // 2. Drain both the atomic show flag and incoming commands BEFORE initial-hide logic
        //    so opening from tray on a `--minimized` startup can never be overridden by frame 0.
        let mut woke_by_show = self.tray_handle.take_show_requested();

        while let Ok(cmd) = self.tray_rx.try_recv() {
            match cmd {
                TrayCommand::ShowWindow => {
                    woke_by_show = true;
                }
                TrayCommand::ToggleEnforcement => {
                    let status = self.engine.lock().ok().map(|mut engine| {
                        engine.toggle_enforcement();
                        engine.tray_status()
                    });
                    if let Some(status) = status {
                        self.sync_tray_status(status);
                    }
                }
                TrayCommand::RestoreAll => {
                    let status = self.engine.lock().ok().map(|mut engine| {
                        engine.restore_now();
                        engine.tray_status()
                    });
                    if let Some(status) = status {
                        self.sync_tray_status(status);
                    }
                }
                TrayCommand::Quit => {
                    self.perform_full_quit(ctx);
                    return false;
                }
            }
        }

        if woke_by_show {
            self.restore_from_tray(ctx);
        } else if self.start_minimized && !self.did_initial_hide {
            // Honor --minimized / start_minimized strictly once on frame 0 if not woken.
            self.did_initial_hide = true;
            self.hide_to_tray(ctx);
        }

        // 3. Intercept window close (X button): hide silently to System Tray when configured.
        if !woke_by_show && ctx.input(|i| i.viewport().close_requested()) && !self.force_quit {
            let minimize_to_tray = self
                .engine
                .lock()
                .map(|e| e.settings().minimize_to_tray_on_close)
                .unwrap_or(true);
            if minimize_to_tray {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.hide_to_tray(ctx);
            }
        }

        // 4. Near-zero GUI CPU overhead while tucked in the System Tray.
        //    (Background watchdog thread ticks & handles tray actions directly; native Win32
        //     tray wakeup restores WS_VISIBLE and triggers an immediate WM_PAINT -> update().)
        if self.is_hidden_to_tray {
            ctx.request_repaint_after(Duration::from_secs(2));
            return false;
        }

        true
    }
}

impl eframe::App for SystemBudgeterApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if !self.process_tray_and_visibility(ctx) {
            return;
        }

        // Visible refresh cadence: read latest snapshots from background watchdog thread at ~1 Hz
        ctx.request_repaint_after(Duration::from_millis(1000));

        let mut request_hide_to_tray = false;
        let mut request_full_quit = false;
        let latest_tray_status: Option<TrayStatusUpdate>;

        {
            let Ok(mut engine) = self.engine.lock() else {
                return;
            };

            // Top Status Bar
            egui::TopBottomPanel::top("sysbudget_top_bar")
                .frame(
                    egui::Frame::none()
                        .fill(theme::BG_SURFACE)
                        .stroke(Stroke::new(1.0_f32, theme::BORDER_SUBTLE))
                        .inner_margin(egui::Margin::symmetric(14.0, 10.0)),
                )
                .show(ctx, |ui| {
                    if render_top_status_bar(ui, &mut engine) {
                        request_hide_to_tray = true;
                    }
                });

            // Sleek 3-Tab Navigation Sub-Bar
            egui::TopBottomPanel::top("sysbudget_nav_bar")
                .frame(
                    egui::Frame::none()
                        .fill(theme::BG_BASE)
                        .stroke(Stroke::new(1.0_f32, theme::BORDER_SUBTLE))
                        .inner_margin(egui::Margin::symmetric(14.0, 6.0)),
                )
                .show(ctx, |ui| {
                    let log_count = engine.logs().len();
                    let rule_count = engine.process_core_rules().len();
                    let backend_name = engine.backend_name();
                    let is_demo = engine.snapshot().is_demo_mode;

                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;

                        nav_tab_button(
                            ui,
                            "Dashboard",
                            self.active_tab == ActiveTab::Dashboard,
                            || self.active_tab = ActiveTab::Dashboard,
                        );
                        let cores_tab_label = if rule_count > 0 {
                            format!("CPU Cores ({} rules)", rule_count)
                        } else {
                            "CPU Cores".to_string()
                        };
                        nav_tab_button(
                            ui,
                            &cores_tab_label,
                            self.active_tab == ActiveTab::CpuCores,
                            || self.active_tab = ActiveTab::CpuCores,
                        );
                        nav_tab_button(
                            ui,
                            &format!("Profiles & Settings ({})", log_count),
                            self.active_tab == ActiveTab::ProfilesAndSettings,
                            || self.active_tab = ActiveTab::ProfilesAndSettings,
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
            egui::TopBottomPanel::bottom("sysbudget_footer")
                .frame(
                    egui::Frame::none()
                        .fill(theme::BG_SURFACE)
                        .stroke(Stroke::new(1.0_f32, theme::BORDER_SUBTLE))
                        .inner_margin(egui::Margin::symmetric(14.0, 6.0)),
                )
                .show(ctx, |ui| {
                    let snap = engine.snapshot().clone();
                    let enforced = engine.is_enforcement_enabled();
                    let tray_on_close = engine.settings().minimize_to_tray_on_close;
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(format!(
                                "{}  |  RAM {:.1}/{:.1} GB ({:.0}%)  |  CPU {:.1}%  |  Background Watchdog{}",
                                snap.os_name,
                                snap.used_ram_gb(),
                                snap.total_ram_gb(),
                                snap.used_ram_pct(),
                                snap.total_cpu_pct,
                                if tray_on_close { " (Tray Active)" } else { "" }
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
                                        "Immediately release all Job Objects, restore original CPU Sets, affinities, priorities, EcoQoS, and power plan.",
                                    )
                                    .clicked()
                                {
                                    engine.restore_now();
                                }
                            } else {
                                ui.label(
                                    RichText::new(
                                        "All system defaults intact  |  Safe restore guaranteed on exit",
                                    )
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
                    ActiveTab::CpuCores => {
                        cores::show(ui, &mut engine, &mut self.cores_state);
                    }
                    ActiveTab::ProfilesAndSettings => {
                        if profiles::show(ui, &mut engine, &mut self.profiles_state) {
                            request_full_quit = true;
                        }
                    }
                });

            latest_tray_status = Some(engine.tray_status());
        }

        if let Some(status) = latest_tray_status {
            self.sync_tray_status(status);
        }

        if request_full_quit {
            self.perform_full_quit(ctx);
        } else if request_hide_to_tray {
            self.hide_to_tray(ctx);
        }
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

/// Renders the top status bar and returns `true` if the user clicked **"Hide to Tray"**.
fn render_top_status_bar(ui: &mut egui::Ui, engine: &mut AllocatorEngine) -> bool {
    let mut hide_clicked = false;
    let is_elevated = engine.snapshot().is_elevated;
    let enforced = engine.is_enforcement_enabled();
    let anti_cheat_safe = engine.active_profile().anti_cheat_safe_mode;

    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(10.0, 6.0);

        // App Title Mark
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            widgets::draw_brand_logo(ui, 26.0);
            ui.label(
                RichText::new(branding::APP_UPPER)
                    .size(18.0)
                    .strong()
                    .color(theme::TEXT_PRIMARY),
            );
            ui.label(
                RichText::new(format!("v{}", env!("CARGO_PKG_VERSION")))
                    .monospace()
                    .size(11.0)
                    .strong()
                    .color(theme::ACCENT_CYAN),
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
            .width(205.0)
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
                    "Vanguard / EAC / BattlEye Safe Mode ACTIVE.\nZero DLL/memory injection, zero PROCESS_VM_READ/WRITE.\nKernel anti-cheat services are strictly hard-blocked; optional game CPU Sets use low-privilege hints only.",
                ),
            );
        } else {
            widgets::status_pill(
                ui,
                "Custom Game Boost Mode",
                theme::ACCENT_AMBER,
                Some(
                    "Anti-Cheat Safe Mode is OFF for unprotected games. Vanguard/EAC/BattlEye services remain strictly blocked.",
                ),
            );
        }

        // Admin Elevation Status Pill
        if is_elevated {
            widgets::status_pill(
                ui,
                "ADMIN",
                theme::ACCENT_CYAN,
                Some("Running with Administrator privileges — full CPU Sets, Job Object, Power Plan, and priority enforcement available."),
            );
        } else {
            widgets::status_pill(
                ui,
                "STANDARD USER",
                theme::ACCENT_AMBER,
                Some("Not elevated. Right-click SystemBudgeter.exe -> Run as Administrator for full Job Object CPU caps and Power Plan control."),
            );
        }

        // Right-aligned Primary Action Cluster: Hide to Tray + ENGAGE BUDGET / RESTORE DEFAULTS + Auto-Watchdog
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            // Subtle Hide to Tray icon button
            let tray_btn = egui::Button::new(
                RichText::new("_ Tray")
                    .size(11.5)
                    .color(theme::TEXT_SECONDARY),
            )
            .fill(theme::BG_ELEVATED)
            .stroke(Stroke::new(1.0_f32, theme::BORDER_SUBTLE))
            .rounding(Rounding::same(5.0))
            .min_size(Vec2::new(62.0, 28.0));
            if ui
                .add(tray_btn)
                .on_hover_text(
                    "Hide System Budgeter to the System Tray — background watchdog stays active with near-0% GUI CPU overhead.",
                )
                .clicked()
            {
                hide_clicked = true;
            }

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
            .min_size(Vec2::new(150.0, 30.0));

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
                "Automatically engage budget & core masks when the target game starts, and cleanly restore defaults when the game closes.",
            );
        });
    });

    hide_clicked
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

/// Launches the native `eframe` desktop GUI window for System Budgeter with System Tray integration.
pub fn run_app(
    engine: Arc<Mutex<AllocatorEngine>>,
    tray_rx: Receiver<TrayCommand>,
    tray_handle: TrayHandle,
    start_minimized: bool,
) -> eframe::Result<()> {
    let window_icon = Arc::new(egui::IconData {
        rgba: branding::logo_rgba(64),
        width: 64,
        height: 64,
    });

    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(branding::APP_NAME)
            .with_icon(window_icon)
            .with_inner_size([1200.0, 820.0])
            .with_min_inner_size([920.0, 620.0])
            .with_visible(!start_minimized),
        ..Default::default()
    };

    eframe::run_native(
        branding::APP_NAME,
        native_options,
        Box::new(move |cc| {
            Ok(Box::new(SystemBudgeterApp::new(
                cc,
                engine,
                tray_rx,
                tray_handle,
                start_minimized,
            )))
        }),
    )
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use super::*;
    use crate::platform::tray::TrayController;

    fn make_test_app(
        start_minimized: bool,
    ) -> (
        SystemBudgeterApp,
        mpsc::Sender<TrayCommand>,
        TrayHandle,
        TrayController,
    ) {
        let engine = Arc::new(Mutex::new(AllocatorEngine::new(true)));
        let (controller, _ctrl_rx, handle) = TrayController::spawn();
        let (ui_tx, ui_rx) = mpsc::channel();
        let app = SystemBudgeterApp::from_parts(engine, ui_rx, handle.clone(), start_minimized);
        (app, ui_tx, handle, controller)
    }

    #[test]
    fn start_minimized_woken_before_frame_zero_never_rehides() {
        let (mut app, _ui_tx, handle, mut controller) = make_test_app(true);
        let ctx = egui::Context::default();

        // Simulate user clicking tray icon before frame 0 ever ran on Windows (--minimized).
        handle.request_show();

        let should_render = app.process_tray_and_visibility(&ctx);
        assert!(
            should_render,
            "Show request on --minimized startup must render immediately"
        );
        assert!(!app.is_hidden_to_tray);
        assert!(app.did_initial_hide);

        // Subsequent frame must stay visible (no hide loop).
        assert!(app.process_tray_and_visibility(&ctx));
        assert!(!app.is_hidden_to_tray);

        controller.shutdown();
    }

    #[test]
    fn hide_to_tray_then_show_command_and_atomic_wake_restore_cleanly() {
        let (mut app, ui_tx, handle, mut controller) = make_test_app(false);
        let ctx = egui::Context::default();

        assert!(app.process_tray_and_visibility(&ctx));
        app.hide_to_tray(&ctx);
        assert!(app.is_hidden_to_tray);
        assert!(!app.process_tray_and_visibility(&ctx));

        // Wake via TrayCommand::ShowWindow
        ui_tx.send(TrayCommand::ShowWindow).unwrap();
        assert!(app.process_tray_and_visibility(&ctx));
        assert!(!app.is_hidden_to_tray);

        // Hide again and wake via atomic show_requested only
        app.hide_to_tray(&ctx);
        assert!(!app.process_tray_and_visibility(&ctx));
        handle.request_show();
        assert!(app.process_tray_and_visibility(&ctx));
        assert!(!app.is_hidden_to_tray);

        controller.shutdown();
    }

    #[test]
    fn force_quit_while_hidden_restores_and_exits_immediately() {
        let (mut app, _ui_tx, handle, mut controller) = make_test_app(true);
        let ctx = egui::Context::default();

        // Frame 0 hides to tray when not woken.
        assert!(!app.process_tray_and_visibility(&ctx));
        assert!(app.is_hidden_to_tray);

        // Tray "Quit & Restore" sets force_quit while hidden.
        handle.request_force_quit();
        assert!(!app.process_tray_and_visibility(&ctx));
        assert!(app.force_quit);
        assert!(app.restored_on_exit);
        assert!(!app.is_hidden_to_tray);

        controller.shutdown();
    }
}
