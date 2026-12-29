# CoreAlloc

**Lightweight, anti-cheat-safe Windows CPU & RAM Resource Budgeter for competitive gaming.**

CoreAlloc keeps background apps like **Spotify**, **Discord**, and web browsers strictly inside user-defined CPU and RAM budgets—and off your game's primary CPU cores—so titles like **Valorant** and **CS2** run with uncontested frame-time headroom and zero anti-cheat risk.

---

## Download for Windows (No Coding Required)

1. Go to the [**Latest Release**](https://github.com/dioxide-bot/corealloc/releases/latest).
2. Download **`CoreAlloc-Windows-x64.exe`** (standalone portable app—no installer required) or **`CoreAlloc-Windows-x64-Portable.zip`** (`CoreAlloc.exe` + docs).
3. Double-click **`CoreAlloc-Windows-x64.exe`** to launch.
   - **Recommended:** Right-click → **Run as Administrator** to unlock full Windows Job Object enforcement on elevated background apps and automatic **High Performance** Power Plan switching.
   - If Windows SmartScreen appears for an unsigned open-source binary, click **More info → Run anyway** (every binary is built transparently from this repository via GitHub Actions).
4. Choose a preset (default: **Valorant + Spotify + Discord**) and click **ENGAGE BUDGET** (or leave **Auto-Watchdog** enabled so CoreAlloc activates automatically whenever your game launches).

> **Zero Permanent Changes:** Toggling CoreAlloc off or closing the window automatically restores every background app's original CPU affinity, priority class, EcoQoS state, Job Object limits, and Windows Power Plan.

---

## How It Actually Works (and Why It's Safe for Valorant / Riot Vanguard)

### The Honest OS Reality
A common misconception about Windows game boosters is that you can "force" a game like Valorant to consume an exact slice of unused RAM (e.g., force it to allocate 27% of system RAM) or inject optimization hooks into the game process:

1. **Apps only commit RAM they actually request.** Windows' virtual memory manager gives a game whatever working set it asks for; forcing unused pages into a game does not add FPS. What actually hurts frame times is *memory contention* and *CPU scheduling jitter* from Electron/Chromium background apps (Spotify, Discord, Chrome).
2. **Riot Vanguard (`vgc.exe`) protects Valorant's process.** Attempting to open privileged handles, inject DLLs, or read/write process memory on `VALORANT-Win64-Shipping.exe` is blocked by Vanguard and risks anti-cheat flags.

### How CoreAlloc Achieves Your 27% / 45% Budget Safely
Instead of touching or injecting into Valorant, CoreAlloc enforces strict, reversible OS-level budgets **exclusively on background apps** using 100% legitimate, documented Win32 APIs:

| Target Allocation (Default Preset: 45% Active Budget) | How CoreAlloc Enforces It |
| --- | --- |
| **Valorant — 27% Reserved Headroom** | **Untouched in Anti-Cheat Safe Mode.** Protected from background contention by clearing primary CPU cores and capping/trimming background working sets so 27%+ RAM and dedicated P-cores stay immediately available. |
| **Spotify — 9% RAM / 8% CPU Cap** | Windows Job Object hard CPU rate cap (`JobObjectCpuRateControlInformation`), pinned to tail/background CPU cores (`SetProcessAffinityMask`), soft working-set cap + periodic trim (`SetProcessWorkingSetSizeEx` / `EmptyWorkingSet`), `BELOW_NORMAL` priority, and Windows 11 **EcoQoS Efficiency Mode**. |
| **Discord — 9% RAM / 10% CPU Cap** | Same native Windows OS controls with a slightly higher CPU ceiling so voice comms remain crystal clear without spiking frame times. |

### Legitimate Windows APIs Used
- **Job Object CPU Rate Hard Caps** (`CreateJobObjectW`, `SetInformationJobObject` with `JOB_OBJECT_CPU_RATE_CONTROL_HARD_CAP`) — enforces exact hard CPU% ceilings across multi-process Chromium/Electron trees (Spotify, Discord, Chrome).
- **CPU Core Pinning / Affinity Isolation** (`SetProcessAffinityMask`) — reserves primary logical cores exclusively for the game and pins background apps onto tail cores.
- **Working-Set RAM Budgets & Trimming** (`SetProcessWorkingSetSizeEx`, `EmptyWorkingSet`) — sets soft working-set ceilings and gently trims excess standby pages back to the OS when a background app exceeds its RAM budget.
- **Priority Classes** (`SetPriorityClass`) — lowers background apps (`BELOW_NORMAL` / `IDLE`) so the Windows thread scheduler always favors game render and input threads.
- **Windows 11 EcoQoS Efficiency Mode** (`SetProcessInformation` with `ProcessPowerThrottling`) — instructs Windows 11's Thread Director to schedule background apps onto efficiency cores at lower power states.
- **High Performance Power Plan** (`PowerGetActiveScheme` / `PowerSetActiveScheme`) — switches to High Performance while engaged and restores your exact previous power GUID on exit.
- **Anti-Cheat Safe Guard** — hard-coded denylist (`VALORANT-Win64-Shipping.exe`, `vgc.exe`, `vgtray.exe`, `EasyAntiCheat*`, `BEService.exe`, `FACEIT*`, etc.) ensures CoreAlloc **never** opens handles to protected games or anti-cheat services. Zero `PROCESS_VM_READ`, zero `PROCESS_VM_WRITE`, zero memory injection.

---

## Features

- **Stacked Live Allocation Bar** — Visualizes total system RAM and CPU usage broken down by Target Game headroom, each budgeted background app (with live MB & % vs. cap), System/Other, and Free Headroom.
- **Interactive CPU Core Map** — Real-time grid showing Game-Reserved Cores vs. Background-Pinned Cores.
- **Per-App Enforcement Controls** — Live sliders for RAM Budget % (with real-time MB readout), CPU Hard Cap %, Priority Class selector, EcoQoS toggle, Core Pin toggle, and Working-Set Trim toggle.
- **Live Running-Process Picker** — Add any background app (`chrome.exe`, `obs64.exe`, `msedge.exe`, etc.) in one click.
- **Auto-Watchdog** — Automatically engages your active profile when the target game launches and cleanly restores defaults when you quit the game.
- **Built-in Presets & JSON Profiles** — Includes *Valorant + Spotify + Discord*, *CS2 + Discord + Browser*, and *Custom Balanced*, with full save, export, and import support.
- **Ultra-Low Overhead** — Native Rust + `egui` desktop UI with a 1 Hz idle refresh rate (~0% CPU overhead while gaming) and zero console window in release builds.

---

## Architecture

```text
+-------------------------------------------------------------------------+
|                         CoreAlloc Desktop UI                            |
|                  (Rust + eframe / egui, ~0% idle CPU)                   |
|   [Stacked RAM/CPU Bars]  [CPU Core Map]  [Per-App Rules]  [Profiles]   |
+------------------------------------+------------------------------------+
                                     | Arc<Mutex<AllocatorEngine>>
                                     v
+-------------------------------------------------------------------------+
|                      AllocatorEngine (src/allocator.rs)                 |
|  - Percentage -> Byte RAM Budget Calculator                             |
|  - Logical CPU Core Partitioner (Game Primary Cores vs Background Tail) |
|  - Anti-Cheat Protected Process Guard (Vanguard / EAC / BattlEye)       |
|  - Auto-Watchdog & Guaranteed Restore-on-Exit / Drop                    |
+-------------------+---------------------------------+-------------------+
                    | PlatformBackend trait           |
        +-----------+-----------+         +-----------+-----------+
        | Windows (cfg(windows))|         | Linux / --demo Mode   |
        v                       |         v                       |
+-------------------------------+ +-------------------------------+
| Win32Backend (win32.rs)       | | MockBackend (mock.rs)         |
| - Job Objects (CPU Hard Cap)  | | - Simulated Valorant/Spotify/ |
| - Affinity Masks (Core Pin)   | |   Discord telemetry (--demo)  |
| - Working Set & EmptyWS       | | - Live sysinfo telemetry on   |
| - EcoQoS & Priority Classes   | |   non-Windows hosts           |
| - Power Plan Switch & Restore | |                               |
+-------------------------------+ +-------------------------------+
```

---

## Building From Source

Requires [Rust](https://rustup.rs/) (stable, Edition 2021).

```bash
git clone https://github.com/dioxide-bot/corealloc.git
cd corealloc

# Run unit tests
cargo test

# Build optimized standalone binary
cargo build --release
```

On Windows, the compiled standalone executable is written to:

```text
target\release\corealloc.exe
```

### Demo & Testing Mode (`--demo`)

Want to preview the UI and test live budget enforcement without launching a game (or on Linux)? Run CoreAlloc with `--demo`:

```bash
cargo run -- --demo
```

Demo mode simulates a realistic gaming session (Valorant, Spotify, Discord, and Chrome) where toggling enforcement, adjusting RAM/CPU sliders, and testing Auto-Watchdog visibly respond in real time.

---

## License

CoreAlloc is open-source software licensed under the [MIT License](LICENSE).
