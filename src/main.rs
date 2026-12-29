#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::sync::{Arc, Mutex};

use corealloc::allocator::AllocatorEngine;

fn main() -> eframe::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let demo_mode = args.iter().any(|arg| arg == "--demo" || arg == "-d");

    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        eprintln!(
            "CoreAlloc v{} — Lightweight anti-cheat-safe CPU & RAM budgeter\n\
             Usage: corealloc [--demo]\n\
             \n\
             Options:\n\
               -d, --demo    Run with realistic simulated telemetry (Valorant, Spotify, Discord, Chrome)\n\
               -h, --help    Show this help message",
            env!("CARGO_PKG_VERSION")
        );
        return Ok(());
    }

    let mut engine = AllocatorEngine::new(demo_mode);
    // Perform an initial snapshot so the UI immediately has telemetry on frame 1.
    engine.tick();

    let shared_engine = Arc::new(Mutex::new(engine));
    let result = corealloc::ui::run_app(Arc::clone(&shared_engine));

    // Belt-and-suspenders restoration on exit (Drop also guarantees restore).
    if let Ok(mut guard) = shared_engine.lock() {
        guard.shutdown_restore();
    }

    result
}
