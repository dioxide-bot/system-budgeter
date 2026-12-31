#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use system_budgeter::allocator::AllocatorEngine;
use system_budgeter::branding::{APP_NAME, APP_SLUG};
use system_budgeter::platform::tray::{SingleInstanceGuard, TrayController};
use system_budgeter::platform::TrayStatusUpdate;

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

    // Spawn dedicated background watchdog thread so rules, CPU Sets, and auto-game detection
    // continue running reliably even while the main window is hidden in the system tray.
    let stop_watchdog = Arc::new(AtomicBool::new(false));
    let watchdog_engine = Arc::clone(&shared_engine);
    let watchdog_stop = Arc::clone(&stop_watchdog);
    let watchdog_tray = tray_handle.clone();

    let watchdog_handle = std::thread::Builder::new()
        .name("sysbudget-watchdog".to_string())
        .spawn(move || {
            let mut last_status: Option<TrayStatusUpdate> = Some(initial_tray_status);

            while !watchdog_stop.load(Ordering::Relaxed) {
                let tick_ms = watchdog_engine
                    .lock()
                    .map(|g| g.settings().background_tick_ms.clamp(250, 10_000))
                    .unwrap_or(1000);

                // Sleep in 50ms slices so shutdown joins immediately without blocking.
                let mut slept = 0u64;
                while slept < tick_ms && !watchdog_stop.load(Ordering::Relaxed) {
                    let step = (tick_ms - slept).min(50);
                    std::thread::sleep(Duration::from_millis(step));
                    slept += step;
                }

                if watchdog_stop.load(Ordering::Relaxed) {
                    break;
                }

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
        });

    let result = system_budgeter::ui::run_app(
        Arc::clone(&shared_engine),
        tray_rx,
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
