<p align="center">
  <img src="assets/logo.svg" width="96" height="96" alt="System Budgeter Logo" />
</p>

<h1 align="center">System Budgeter v2.3.0</h1>

<p align="center">
  <strong>Lightweight Windows CPU Set Setter, Per-Process Core Manager &amp; RAM/CPU Resource Budgeter for competitive gaming.</strong>
</p>

System Budgeter *(formerly CoreAlloc)* combines **CPU Set Setter-style core control** (native Windows CPU Sets, Hard Affinity, real Intel P/E-core & AMD Dual-CCD topology detection, interactive Core Masks, and live per-core usage heatmaps) with **strict OS-level RAM/CPU budgeting** and a **true Background & System Tray daemon mode**—giving you full per-process customization over games and background apps alike (Valorant, CS2, Spotify, Discord, Chrome, OBS, and more) with strictly documented Win32 scheduling APIs and automatic restore on exit.

---

## Download for Windows (No Coding Required)

1. Go to the [**Latest Release (System Budgeter v2.3.0)**](https://github.com/dioxide-bot/system-budgeter/releases/latest).
2. Download either:
   - [**`SystemBudgeter-Windows-x64.exe`**](https://github.com/dioxide-bot/system-budgeter/releases/latest/download/SystemBudgeter-Windows-x64.exe) — Standalone single-file portable Windows x64 executable with the embedded System Budgeter app icon (no installer required).
   - [**`SystemBudgeter-Windows-x64-Portable.zip`**](https://github.com/dioxide-bot/system-budgeter/releases/latest/download/SystemBudgeter-Windows-x64-Portable.zip) — Portable archive containing `SystemBudgeter.exe`, `README.md`, and `LICENSE`.
3. Double-click **`SystemBudgeter-Windows-x64.exe`** to launch.
   - **Recommended:** Right-click → **Run as Administrator** to unlock full Windows Job Object enforcement, elevated process core assignment, and automatic **High Performance** Power Plan switching.
   - If Windows SmartScreen appears for an unsigned open-source binary, click **More info → Run anyway** (every binary is built transparently from this repository via GitHub Actions).
4. Pick a preset (default: **Valorant + Spotify + Discord**), add or customize any running app with **`+ Add App`** or the **CPU Cores** tab, and click **ENGAGE BUDGET**—or close the window to tuck System Budgeter quietly into your **System Tray** while **Auto-Watchdog** monitors rules in the background.

> **Zero Permanent Changes:** Toggling System Budgeter off, clicking **Restore All Masks**, or quitting via the System Tray automatically restores every process's Windows CPU Sets, CPU affinity, priority class, EcoQoS state, Job Object limits, and Windows Power Plan.

---

## What's New in System Budgeter v2.3.0

### Unified Dashboard — Removed the Red `TARGET GAME` Card
- **Cleaner, Uncluttered Dashboard:** Completely removed the red `TARGET GAME` (`game.exe`) card from the Dashboard and replaced the target-game KPI tile with **Managed Apps**.
- **First-Class `+ Add App` Customization:** Renamed `+ Add Background App` to **`+ Add App`** so you can add Valorant, Spotify, Discord, Chrome, OBS, or any other running process directly as a full customizable card with RAM Budget slider, CPU Cap slider, Priority, EcoQoS, Core Pin, Working-Set Trim, and inline vertical checkbox Core Picker.
- **No `-0.0%` Artifacts:** Sanitized all live CPU and RAM percentage readouts across the Dashboard, CPU Cores tab, heatmap, and status bar.

### Full Per-Process Core Control — Zero Artificial "Protected" Lockouts
- **Unrestricted Customization Across Every User Process:** Removed all artificial process-name lockouts (`Protected`, `Vanguard Protected`, `BLOCKED (Anti-Cheat)`, `CPU Set Only` restrictions, and the top-bar `SHIELD: Anti-Cheat Safe` pill) across the Dashboard, **CPU Cores** tab, **Profiles & Settings**, allocator engine, and Win32 backend.
- **Both `CPU Set (Soft Hint)` and `Hard Affinity (Strict)` Enabled Everywhere:** Every user process—including `VALORANT-Win64-Shipping.exe` and any other game or app—now supports both native Windows **CPU Sets** (`SetProcessDefaultCpuSets` + per-thread `SetThreadSelectedCpuSets`) and **Hard Affinity** (`SetProcessAffinityMask`) with conflict-free switching. Only Windows kernel PIDs (`0`, `4`) and System Budgeter's own PID are skipped.

### Previous Highlights (v2.2.0 & v2.1.x)
- **CPU Set Setter-Style Vertical Checkbox Core Picker (`v2.2.0`):** Multi-column vertical checkbox rows (`P-Core 0 T0`, `P-Core 0 T1`, ..., `E-Core 4`, ... on Intel Hybrid CPUs; per-CCD columns on AMD Dual-CCD; clean splits up to 64+ threads) with custom vector checkmarks, click-and-drag painting, keyboard navigation, and `Mask type:` directly underneath.
- **Instant System Tray Reopen & Hidden-Window Controls (`v2.2.0`):** Direct Win32 restore (`ShowWindowAsync` + `SetWindowPos` + `SetForegroundWindow`) on tray click / double-click / re-launch, plus instant background watchdog handling for **Engage / Pause Budget**, **Restore All Masks**, and **Quit & Restore** while hidden.
- **Single-Instance Guard & Zero Duplicate Tray Icons (`v2.1.1`):** Per-session named mutex (`Local\SystemBudgeter_SingleInstance_Mutex`), deterministic `TrayIconMachine` (`NIM_ADD` at most once per process, `NIM_MODIFY` on status updates), deduplicated `TaskbarCreated` recovery, and guaranteed `NIM_DELETE` teardown.
- **Unified Branding & Persistent Process Core Rules (`v2.1.0`):** Minimalist 3-bar System Budgeter logo (`assets/icon.ico`) embedded across `.exe`, window titlebar, taskbar, System Tray, and UI; searchable per-process core rules applied automatically once per newly spawned PID; and high-contrast RAM/CPU limiter sliders.

### Background & System Tray Mode
- **Silent Minimize-to-Tray on Close** — Clicking the window close button (`X`) or **Hide to Tray** tucks System Budgeter silently into the Windows System Tray with **near-0% GUI CPU overhead** instead of terminating enforcement.
- **Dedicated Background Watchdog Thread** — A lightweight `sysbudget-watchdog` thread continuously monitors processes, enforces persistent process core rules and per-app CPU Sets / Hard Affinity / RAM / CPU budgets, and refreshes tray tooltips even while the GUI is hidden.
- **Native Windows System Tray Menu** — Left-click or double-click the System Budgeter tray icon to reopen the window; right-click for instant access to:
  - **Open System Budgeter**
  - **Engage Budget / Pause Budget** (live state-aware toggle)
  - **Restore All Masks**
  - **Quit & Restore** (cleanly stops the watchdog, removes the tray icon, and restores all OS defaults)
- **Start with Windows & `--minimized` Launch** — One-click **Start with Windows** toggle in **Profiles & Settings** registers System Budgeter under `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` (`SystemBudgeter`) with `--minimized` (also supports `--tray` / `-m` on the CLI) so System Budgeter boots silently into the tray.
- **Guaranteed Restore on Exit** — Configurable **Restore / Clear Masks on Exit** (enabled by default) guarantees clean teardown of all CPU Sets, Hard Affinity masks, Job Objects, priorities, EcoQoS, and Power Plans when quitting.

### CPU Set Setter-Style Core Control Details
- **Windows CPU Sets (Default) vs. Hard Affinity**:
  - **CPU Set (Soft Hint — Default):** Uses `SetProcessDefaultCpuSets` + per-thread `SetThreadSelectedCpuSets` (via Toolhelp thread enumeration with strictly minimal `PROCESS_SET_LIMITED_INFORMATION` / `THREAD_SET_LIMITED_INFORMATION`). Lets Windows' scheduler steer threads cleanly onto your chosen cores without hard-locking OS threads or breaking multi-group systems.
  - **Hard Affinity (Strict):** Uses `SetProcessAffinityMask` (`PROCESS_SET_INFORMATION | PROCESS_QUERY_LIMITED_INFORMATION`) when you want an absolute core fence on any process. Switching between **CPU Set** and **Hard Affinity** automatically clears the previous mode first so they never conflict.
- **Real Hardware CPU Topology Detection** — Queries Windows' native `GetSystemCpuSetInformation` API to automatically detect:
  - **Intel Hybrid P-Cores & E-Cores** (`EfficiencyClass`)
  - **AMD Dual-CCD / Multi-LLC Domains** (`LastLevelCacheIndex`, e.g., Ryzen 9 7950X3D / 9950X3D V-Cache CCD 0 vs. frequency CCD 1)
  - **Physical Cores & SMT / Hyper-Threading Siblings** (`CoreIndex`)
- **Named Mask Presets & Custom Core Masks** — Automatically populates ready-to-use presets tailored to your CPU (**All Cores**, **Gaming Split**, **Background Split**, **P-Cores Only**, **E-Cores Only**, **CCD 0**, **CCD 1**, **No-SMT**) that can be assigned directly or loaded into the core picker as a starting point, plus full CRUD support to save, duplicate, reorder, and delete custom presets.
- **Live Per-Core CPU Usage Heatmap** — Real-time per-core utilization grid (`C0..CN`) color-coded from cool slate → cyan → amber → crimson, tagged with `P`/`E`, `CCD`, and `SMT` badges and tooltips.

---

## RAM/CPU Budgeting & Legitimate Win32 Scheduling APIs

### How System Budgeter Controls CPU & RAM Cleanly
System Budgeter uses 100% legitimate, documented Windows OS scheduling and resource-control APIs—never memory injection or invasive access rights:

| Control | Win32 API & Behavior |
| --- | --- |
| **Windows CPU Sets (Soft Hint)** | `GetSystemCpuSetInformation`, `SetProcessDefaultCpuSets`, and per-thread `SetThreadSelectedCpuSets` using strictly minimal `PROCESS_SET_LIMITED_INFORMATION` / `THREAD_SET_LIMITED_INFORMATION`. |
| **Hard Affinity (Strict)** | `SetProcessAffinityMask` using `PROCESS_SET_INFORMATION \| PROCESS_QUERY_LIMITED_INFORMATION`, clearing prior CPU Sets automatically to prevent conflicts. |
| **Job Object CPU Rate Hard Caps** | `CreateJobObjectW` + `SetInformationJobObject` (`JobObjectCpuRateControlInformation`) enforcing exact hard CPU% ceilings across multi-process Chromium/Electron trees (Spotify, Discord, Chrome). |
| **Working-Set RAM Budgets & Trimming** | `SetProcessWorkingSetSizeEx` and cooldown-throttled `K32EmptyWorkingSet` with safe 64 MiB floors so background apps stay within RAM budgets without OOM-crashing or audio stutter. |
| **Priority Classes & Windows 11 EcoQoS** | `SetPriorityClass` and `SetProcessInformation` (`ProcessPowerThrottling`) to steer background apps onto efficiency cores at lower power states. |
| **High Performance Power Plan** | `PowerGetActiveScheme` / `PowerSetActiveScheme` switching to High Performance while engaged and restoring your exact previous power GUID on exit. |

- **Zero Memory Injection or Invasive Access Rights:** System Budgeter **never** uses `PROCESS_VM_READ`, `PROCESS_VM_WRITE`, `PROCESS_ALL_ACCESS`, `WriteProcessMemory`, `ReadProcessMemory`, `VirtualAllocEx`, `CreateRemoteThread`, or `LoadLibrary`. Zero DLL hooks and zero kernel drivers.
- **No Artificial Process-Name Lockouts:** Only Windows kernel PIDs (`0`, `4`) and System Budgeter's own PID are skipped. If Windows itself returns `ERROR_ACCESS_DENIED` on a protected kernel or elevated process, System Budgeter reports the exact OS error cleanly and suggests running as Administrator.

---

## Features Overview

- **3-Tab Tactical Interface** — **Dashboard** (live stacked RAM/CPU allocation bars, core partition map, and per-app budget & Core Mask controls via `+ Add App`), **CPU Cores** (topology badges, live per-core heatmap, running process inspector with vertical checkbox Core Picker and `CPU Set` / `Hard Affinity` toggle), and **Profiles & Settings** (presets, JSON import/export, System Tray & startup settings, and live activity log).
- **Built-in Presets & Persistent JSON Config** — Includes *Valorant + Spotify + Discord*, *CS2 + Discord + Browser*, and *Custom Balanced*, automatically saving profiles, custom Core Masks, persistent process rules, and tray/startup preferences with full backward compatibility for v1.x/v2.x profiles.
- **Ultra-Low Overhead** — Native Rust + `egui` desktop UI with zero console window in release builds, 1 Hz visible refresh, and near-0% GUI overhead while minimized to the System Tray.

---

## Architecture

```text
+-----------------------------------------------------------------------------+
|                    System Budgeter v2.3.0 Desktop UI                        |
|                 (Rust + eframe / egui, hides to System Tray)                |
|  [Dashboard: RAM/CPU Bars]    [CPU Cores: Heatmap & Picker]    [Settings]   |
+---------------------+---------------------------------+---------------------+
                      | Arc<Mutex<AllocatorEngine>>     | TrayCommand / Status
                      v                                 v
+----------------------------------------+   +--------------------------------+
|  AllocatorEngine (src/allocator.rs)    |   | Native Win32 Tray (tray.rs)    |
|  - Background Watchdog (main.rs)       |   | - Single-Instance Mutex Guard  |
|  - Auto-Generated & Custom Core Masks  |   | - TrayIconMachine (NIM_MODIFY) |
|  - RAM % -> Byte Budget Calculator     |   | - TaskbarCreated recovery      |
|  - Full Per-Process Core Customization |   | - Clean NIM_DELETE on shutdown |
|  - Guaranteed Restore-on-Exit / Drop   |   +--------------------------------+
+----------+--------------------+--------+
           | PlatformBackend    |
   +-------+--------+   +-------+--------+
   | Windows (win32)|   | Linux / --demo |
   v                |   v                |
+-------------------+ +------------------+
| Win32Backend      | | MockBackend      |
| - CPU Topology    | | - 16T Hybrid +   |
| - CPU Sets & Aff. | |   Dual-CCD Demo  |
| - Job Objects     | | - Live sysinfo   |
| - Working Set     | |   per-core stats |
| - EcoQoS / Power  | |   on Linux hosts |
| - HKCU Run Key    | |                  |
+-------------------+ +------------------+
```

---

## CLI Options & Building From Source

Requires [Rust](https://rustup.rs/) (stable, Edition 2021).

```bash
git clone https://github.com/dioxide-bot/system-budgeter.git
cd system-budgeter

# Run unit tests
cargo test

# Build optimized standalone binary
cargo build --release
```

On Windows, the compiled standalone executable (with embedded `assets/icon.ico` resource) is written to `target\release\system-budgeter.exe`.

### Command-Line Flags

```bash
system-budgeter [OPTIONS]

Options:
  -m, --minimized  Start minimized in the System Tray (alias: --tray)
  -d, --demo       Run with realistic simulated 16-thread hybrid & dual-CCD telemetry
  -h, --help       Show help message
```

Use `cargo run -- --demo` to preview the System Budgeter UI, per-core heatmap, click-and-drag Core Mask editor, and live budget enforcement without launching a game (or on Linux).

---

## License

System Budgeter is open-source software licensed under the [MIT License](LICENSE).
