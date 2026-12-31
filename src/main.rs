#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use system_budgeter::allocator::AllocatorEngine;
use system_budgeter::branding::{APP_NAME, APP_SLUG};
use system_budgeter::platform::tray::{SingleInstanceGuard, TrayController, TrayHandle};
use system_budgeter::platform::{TrayCommand, TrayStatusUpdate};

/// Handles tray commands immediately in the background watchdog thread so
/// "Engage / Pause Budget", "Restore All Masks", and "Quit & Restore" work instantaneously
/// even while the main Win32 window is hidden in the system tray (`SW_HIDE`).
///
/// Returns `true` when the watchdog should exit (`TrayCommand::Quit`).
fn handle_background_tray_command(
    cmd: TrayCommand,
    engine: &Arc<Mutex<AllocatorEngine>>,
    tray_handle: &TrayHandle,
    ui_tray_tx: &mpsc::Sender<TrayCommand>,
    last_status: &mut Option<TrayStatusUpdate>,
) -> bool {
    match cmd {
        TrayCommand::ShowWindow => {
            // Native Win32 ShowWindowAsync + foreground lift already ran on the tray thread;
            // arm the atomic flag and forward to the UI queue so `App::update` synchronizes
            // `winit`'s `WindowFlags::VISIBLE` and clears `is_hidden_to_tray`.
            tray_handle.request_show();
            let _ = ui_tray_tx.send(TrayCommand::ShowWindow);
            tray_handle.wake_egui();
            false
        }
        TrayCommand::ToggleEnforcement => {
            let next_status = engine.lock().ok().map(|mut guard| {
                guard.toggle_enforcement();
                guard.tray_status()
            });
            if let Some(status) = next_status {
                if last_status.as_ref() != Some(&status) {
                    tray_handle.update_status(status.clone());
                    *last_status = Some(status);
                }
            }
            tray_handle.wake_egui();
            false
        }
        TrayCommand::RestoreAll => {
            let next_status = engine.lock().ok().map(|mut guard| {
                guard.restore_now();
                guard.tray_status()
            });
            if let Some(status) = next_status {
                if last_status.as_ref() != Some(&status) {
                    tray_handle.update_status(status.clone());
                    *last_status = Some(status);
                }
            }
            tray_handle.wake_egui();
            false
        }
        TrayCommand::Quit => {
            tray_handle.request_force_quit();
            if let Ok(mut guard) = engine.lock() {
                guard.shutdown_restore();
            }
            let _ = ui_tray_tx.send(TrayCommand::Quit);
            tray_handle.wake_main_window_for_quit();
            true
        }
    }
}

fn main() -> eframe::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let demo_mode = args.iter().any(|arg| arg == "--demo" || arg == "-d");
    let cli_minimized = args
        .iter()
        .any(|arg| arg == "--minimized" || arg == "--tray" || arg == "-m");

    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        eprintln!(
            "{} v{} — Anti-cheat-safe Windows Game CPU & RAM Resource Budgeter\n\
             Usage: {} [--minimized] [--demo]\n\
             \n\
             Options:\n\
               -m, --minimized  Start minimized in the system tray (alias: --tray)\n\
               -d, --demo       Run with realistic simulated hybrid 16-thread telemetry\n\
               -h, --help       Show this help message",
            APP_NAME,
            env!("CARGO_PKG_VERSION"),
            APP_SLUG,
        );
        return Ok(());
    }

    // Enforce single running instance on Windows before spawning tray icon or GUI.
    // If another instance is already running (e.g. minimized in the system tray),
    // wake & focus its existing window and exit cleanly without duplicating the tray icon.
    let Some(_single_instance) = SingleInstanceGuard::acquire_or_wake_existing() else {
        return Ok(());
    };

    let mut engine = AllocatorEngine::new(demo_mode);
    // Perform an initial snapshot so the UI and tray immediately have telemetry on frame 1.
    engine.tick();

    let start_minimized = cli_minimized || engine.settings().start_minimized;
    let initial_tray_status = engine.tray_status();

    let shared_engine = Arc::new(Mutex::new(engine));

    // Spawn native system tray icon controller (no-op stub on non-Windows platforms).
    let (mut tray_controller, tray_rx, tray_handle) =
        TrayController::spawn_with_status(initial_tray_status.clone());
    let (ui_tray_tx, ui_tray_rx) = mpsc::channel::<TrayCommand>();

    // Spawn dedicated background watchdog thread so rules, CPU Sets, auto-game detection,
    // AND tray actions (`ToggleEnforcement`, `RestoreAll`, `Quit`) execute instantaneously
    // even while the main window is hidden in the system tray (`SW_HIDE`).
    let stop_watchdog = Arc::new(AtomicBool::new(false));
    let watchdog_engine = Arc::clone(&shared_engine);
    let watchdog_stop = Arc::clone(&stop_watchdog);
    let watchdog_tray = tray_handle.clone();

    let watchdog_handle = std::thread::Builder::new()
        .name("sysbudget-watchdog".to_string())
        .spawn(move || {
            let mut last_status: Option<TrayStatusUpdate> = Some(initial_tray_status);
            let mut last_tick = Instant::now();

            while !watchdog_stop.load(Ordering::Relaxed) {
                let tick_ms = watchdog_engine
                    .lock()
                    .map(|g| g.settings().background_tick_ms.clamp(250, 10_000))
                    .unwrap_or(1000);
                let tick_interval = Duration::from_millis(tick_ms);
                let wait_time = tick_interval
                    .saturating_sub(last_tick.elapsed())
                    .min(Duration::from_millis(50));

                match tray_rx.recv_timeout(wait_time) {
                    Ok(cmd) => {
                        if handle_background_tray_command(
                            cmd,
                            &watchdog_engine,
                            &watchdog_tray,
                            &ui_tray_tx,
                            &mut last_status,
                        ) {
                            break;
                        }
                        continue;
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                    Err(mpsc::RecvTimeoutError::Disconnected) => {
                        if watchdog_stop.load(Ordering::Relaxed) {
                            break;
                        }
                        std::thread::sleep(wait_time);
                    }
                }

                if watchdog_stop.load(Ordering::Relaxed) {
                    break;
                }

                if last_tick.elapsed() >= tick_interval {
                    last_tick = Instant::now();
                    let next_status = if let Ok(mut guard) = watchdog_engine.lock() {
                        guard.tick();
                        Some(guard.tray_status())
                    } else {
                        None
                    };

                    if let Some(status) = next_status {
                        if last_status.as_ref() != Some(&status) {
                            watchdog_tray.update_status(status.clone());
                            last_status = Some(status);
                        }
                    }
                }
            }
        });

    let result = system_budgeter::ui::run_app(
        Arc::clone(&shared_engine),
        ui_tray_rx,
        tray_handle,
        start_minimized,
    );

    // Cleanly stop background watchdog thread before final restoration and tray teardown.
    stop_watchdog.store(true, Ordering::SeqCst);
    if let Ok(handle) = watchdog_handle {
        let _ = handle.join();
    }

    // Belt-and-suspenders restoration on exit (honors `settings.clear_masks_on_exit`; Drop also runs).
    if let Ok(mut guard) = shared_engine.lock() {
        guard.shutdown_restore();
    }

    // Deterministically remove the system tray icon (`NIM_DELETE`) and join the tray thread
    // before `_single_instance` drops on exit.
    tray_controller.shutdown();

    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn background_watchdog_handles_toggle_restore_show_and_quit_while_hidden() {
        let mut engine = AllocatorEngine::new(true);
        engine.active_profile_mut().auto_activate_on_game = false;
        engine.tick();
        let initial_status = engine.tray_status();
        let shared_engine = Arc::new(Mutex::new(engine));
        let (mut controller, _ctrl_rx, tray_handle) =
            TrayController::spawn_with_status(initial_status.clone());
        let (ui_tx, ui_rx) = mpsc::channel();
        let mut last_status = Some(initial_status);

        // ToggleEnforcement engages immediately in background without needing UI frame.
        assert!(!shared_engine.lock().unwrap().is_enforcement_enabled());
        assert!(!handle_background_tray_command(
            TrayCommand::ToggleEnforcement,
            &shared_engine,
            &tray_handle,
            &ui_tx,
            &mut last_status,
        ));
        assert!(shared_engine.lock().unwrap().is_enforcement_enabled());
        assert!(last_status.as_ref().unwrap().enforcement_active);

        // RestoreAll restores immediately in background and updates tray status.
        assert!(!handle_background_tray_command(
            TrayCommand::RestoreAll,
            &shared_engine,
            &tray_handle,
            &ui_tx,
            &mut last_status,
        ));
        assert!(!shared_engine.lock().unwrap().is_enforcement_enabled());
        assert!(!last_status.as_ref().unwrap().enforcement_active);

        // ShowWindow arms atomic flag AND forwards to UI queue.
        assert!(!handle_background_tray_command(
            TrayCommand::ShowWindow,
            &shared_engine,
            &tray_handle,
            &ui_tx,
            &mut last_status,
        ));
        assert!(tray_handle.take_show_requested());
        assert_eq!(ui_rx.try_recv(), Ok(TrayCommand::ShowWindow));

        // Quit sets force_quit, restores engine, forwards Quit, and signals watchdog exit.
        assert!(handle_background_tray_command(
            TrayCommand::Quit,
            &shared_engine,
            &tray_handle,
            &ui_tx,
            &mut last_status,
        ));
        assert!(tray_handle.is_force_quit_requested());
        assert_eq!(ui_rx.try_recv(), Ok(TrayCommand::Quit));

        controller.shutdown();
    }
}
