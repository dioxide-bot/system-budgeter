<p align="center">
  <img src="assets/logo.svg" width="96" height="96" alt="System Budgeter Logo" />
</p>

<h1 align="center">System Budgeter v2.1.1</h1>

<p align="center">
  <strong>Lightweight, anti-cheat-safe Windows CPU Set Setter, Background Core Manager &amp; RAM/CPU Resource Budgeter for competitive gaming.</strong>
</p>

System Budgeter *(formerly CoreAlloc)* combines **CPU Set Setter-style core control** (native Windows CPU Sets, real Intel P/E-core & AMD Dual-CCD topology detection, interactive Core Masks, and live per-core usage heatmaps) with **strict OS-level background RAM/CPU budgeting** and a **true Background & System Tray daemon mode**—keeping apps like **Spotify**, **Discord**, and web browsers off your game's primary cores and inside tight budgets so titles like **Valorant** and **CS2** run with uncontested frame times and zero anti-cheat risk.

---

## Download for Windows (No Coding Required)

1. Go to the [**Latest Release (System Budgeter v2.1.1)**](https://github.com/dioxide-bot/system-budgeter/releases/latest).
2. Download either:
   - [**`SystemBudgeter-Windows-x64.exe`**](https://github.com/dioxide-bot/system-budgeter/releases/latest/download/SystemBudgeter-Windows-x64.exe) — Standalone single-file portable Windows x64 executable with the embedded System Budgeter app icon (no installer required).
   - [**`SystemBudgeter-Windows-x64-Portable.zip`**](https://github.com/dioxide-bot/system-budgeter/releases/latest/download/SystemBudgeter-Windows-x64-Portable.zip) — Portable archive containing `SystemBudgeter.exe`, `README.md`, and `LICENSE`.
3. Double-click **`SystemBudgeter-Windows-x64.exe`** to launch.
   - **Recommended:** Right-click → **Run as Administrator** to unlock full Windows Job Object enforcement on elevated background apps and automatic **High Performance** Power Plan switching.
   - If Windows SmartScreen appears for an unsigned open-source binary, click **More info → Run anyway** (every binary is built transparently from this repository via GitHub Actions).
4. Pick a preset (default: **Valorant + Spotify + Discord**), customize Core Masks if desired, and click **ENGAGE BUDGET**—or close the window to tuck System Budgeter quietly into your **System Tray** while **Auto-Watchdog** activates automatically whenever your game launches.

> **Zero Permanent Changes:** Toggling System Budgeter off, clicking **Restore All Masks**, or quitting via the System Tray automatically restores every process's Windows CPU Sets, CPU affinity, priority class, EcoQoS state, Job Object limits, and Windows Power Plan.

---

## What's New in System Budgeter v2.1.1

### Duplicate Tray Icon Fix & Single-Instance Enforcement
- **Windows Single-Instance Guard:** Uses a named per-session mutex (`Local\SystemBudgeter_SingleInstance_Mutex`) so re-launching System Budgeter while it is minimized to the System Tray brings the existing window forward (including across elevation boundaries via UIPI `ChangeWindowMessageFilterEx`) instead of creating a duplicate tray icon.
- **Strictly `NIM_MODIFY` on Preset/Status Updates:** A deterministic `TrayIconMachine` state machine guarantees `Shell_NotifyIconW(NIM_ADD)` runs at most once per process; switching presets/profiles only sends `NIM_MODIFY` (`NIF_TIP`) when tooltip text actually changes.
- **Clean Explorer Recovery & Zero Ghost Icons:** Deduplicates `TaskbarCreated` recovery (`NIM_DELETE` before `NIM_ADD`, guarding `TaskbarCreated != 0`) and guarantees `NIM_DELETE` on exit, `WM_ENDSESSION`, and Win32 console/logoff signals.

### Rebrand & Unified Minimalist Logo (v2.1.0)
- **New Name & Identity:** Rebranded from CoreAlloc to **System Budgeter**, with seamless automatic migration of existing legacy CoreAlloc profiles and automatic cleanup of legacy `CoreAlloc` startup registry entries.
- **Crisp Unified Logo Everywhere:** A minimalist dark-obsidian tile with 3 colored resource-budget bars (`#FF4655` Game, `#1DB954` Media, `#5865F2` Comms + `#38BDF8` status indicator) embedded natively in:
  - The Windows `.exe` file icon (`assets/icon.ico`, multi-resolution `16×16` through `256×256`),
  - The native window titlebar and Windows taskbar,
  - The Windows System Tray icon, and
  - The in-app top navigation bar.

### CPU Set Setter-Style Per-Core Selection & Persistent Process Rules
- **Pick Exact Logical Cores for Any App or Game:** Choose named masks *or* click **`Custom...`** directly on the Dashboard's Target Game and Background App cards to expand an inline click-and-drag logical core picker (`C0..CN` with `P`/`E`, `CCD`, `SMT` tags, live per-core load bars, and quick buttons: `All`, `None`, `Even (no-SMT)`, `Odd`, `P-cores`, `E-cores`, `CCD0`, `CCD1`, `Invert`).
- **Searchable Running Processes & Persistent Rules (**`CPU Cores`** Tab):** Browse and filter every running Windows process, tick exact logical cores, pick **CPU Set (Soft Hint)** or **Hard Affinity (Strict)** (games are strictly limited to safe `CPU Set` hints; kernel anti-cheat services are hard-blocked), and click **Apply Now** or **Save as Rule**.
- **Automatic Enforcement on Launch:** Enabled persistent **Process Core Rules** are stored in your config and applied automatically once per newly spawned PID by the background watchdog—even while RAM/CPU budget enforcement is paused—just like CPU Set Setter.
- **High-Contrast RAM & CPU Limiter Sliders:** Rebuilt slider visuals across Dashboard app cards and Profile settings with contrasting slate rails, accent-colored trailing fill bars, crisp circular handles, and responsive layout wrapping with zero clipping.

### Background & System Tray Mode
- **Silent Minimize-to-Tray on Close** — Clicking the window close button (`X`) or **Hide to Tray** tucks System Budgeter silently into the Windows System Tray with **near-0% GUI CPU overhead** instead of terminating enforcement.
- **Dedicated Background Watchdog Thread** — A lightweight `sysbudget-watchdog` thread continuously monitors launching/exiting games, enforces persistent process core rules and per-app CPU Sets / RAM / CPU budgets, and refreshes tray tooltips even while the GUI is hidden.
- **Native Windows System Tray Menu** — Left-click or double-click the System Budgeter tray icon to reopen the window; right-click for instant access to:
  - **Open System Budgeter**
  - **Engage Budget / Pause Budget** (live state-aware toggle)
  - **Restore All Masks**
  - **Quit & Restore** (cleanly stops the watchdog, removes the tray icon, and restores all OS defaults)
- **Start with Windows & `--minimized` Launch** — One-click **Start with Windows** toggle in **Profiles & Settings** registers System Budgeter under `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` (`SystemBudgeter`) with `--minimized` (also supports `--tray` / `-m` on the CLI) so System Budgeter boots silently into the tray.
- **Guaranteed Restore on Exit** — Configurable **Restore / Clear Masks on Exit** (enabled by default) guarantees clean teardown of all CPU Sets, Hard Affinity masks, Job Objects, priorities, EcoQoS, and Power Plans when quitting.

### CPU Set Setter-Style Core Control Details
- **Windows CPU Sets (Default) vs. Hard Affinity**:
  - **CPU Set (Soft / Modern — Default):** Uses `SetProcessDefaultCpuSets` + per-thread `SetThreadSelectedCpuSets` (via Toolhelp thread enumeration with strictly minimal `PROCESS_SET_LIMITED_INFORMATION` / `THREAD_SET_LIMITED_INFORMATION`). Lets Windows' scheduler steer threads cleanly onto your chosen cores without hard-locking OS/anti-cheat threads or breaking multi-group systems.
  - **Hard Affinity (Strict):** Uses `SetProcessAffinityMask` for background apps when you want an absolute core fence. Switching between **CPU Set** and **Hard Affinity** automatically clears the previous mode first so they never conflict.
- **Real Hardware CPU Topology Detection** — Queries Windows' native `GetSystemCpuSetInformation` API to automatically detect:
  - **Intel Hybrid P-Cores & E-Cores** (`EfficiencyClass`)
  - **AMD Dual-CCD / Multi-LLC Domains** (`LastLevelCacheIndex`, e.g., Ryzen 9 7950X3D / 9950X3D V-Cache CCD 0 vs. frequency CCD 1)
  - **Physical Cores & SMT / Hyper-Threading Siblings** (`CoreIndex`)
- **Named Mask Presets & Custom Core Masks** — Automatically populates ready-to-use presets tailored to your CPU (**All Cores**, **Gaming Split**, **Background Split**, **P-Cores Only**, **E-Cores Only**, **CCD 0**, **CCD 1**, **No-SMT**) that can be assigned directly or loaded into the core picker as a starting point, plus full CRUD support to save, duplicate, reorder, and delete custom presets.
- **Live Per-Core CPU Usage Heatmap** — Real-time per-core utilization grid (`C0..CN`) color-coded from cool slate → cyan → amber → crimson, tagged with `P`/`E`, `CCD`, and `SMT` badges and tooltips.

---

## RAM/CPU Budgeting & Anti-Cheat Safety (Valorant / Vanguard / EAC / BattlEye)

### The Honest OS Reality
A common misconception about Windows game boosters is that you can "force" a game like Valorant to consume an exact slice of unused RAM (e.g., force it to allocate 27% of system RAM) or inject optimization hooks into the game process:

1. **Apps only commit RAM they actually request.** Windows' virtual memory manager gives a game whatever working set it asks for; forcing unused pages into a game does not add FPS. What actually hurts frame times is *memory contention* and *CPU scheduling jitter* from Electron/Chromium background apps (Spotify, Discord, Chrome).
2. **Kernel anti-cheats (`vgc.exe`, `EasyAntiCheat`, `BEService.exe`) protect competitive games.** Attempting to open privileged memory handles, inject DLLs, or read/write process memory on `VALORANT-Win64-Shipping.exe` is blocked by Vanguard and risks anti-cheat flags.

### How System Budgeter Achieves Your 45% → 27% / 9% / 9% Budget Safely
Instead of injecting into or tampering with Valorant, System Budgeter enforces strict, reversible OS-level budgets **exclusively on background apps** using 100% legitimate, documented Win32 APIs:

| Target Allocation (Default Preset: 45% Active Budget) | How System Budgeter Enforces It |
| --- | --- |
| **Valorant — 27% Reserved Headroom** | **Protected in Anti-Cheat Safe Mode.** Background apps are cleared off your game's primary P-cores/CCD 0 and capped/trimmed so 27%+ RAM and dedicated cores stay immediately available. Optional low-privilege Windows CPU Set hints (`PROCESS_SET_LIMITED_INFORMATION`) gracefully fall back if Vanguard restricts access. |
| **Spotify — 9% RAM / 8% CPU Cap** | Windows Job Object hard CPU rate cap (`JobObjectCpuRateControlInformation`), pinned to background/E-cores via **Windows CPU Sets** or **Hard Affinity**, soft working-set cap + periodic trim (`SetProcessWorkingSetSizeEx` / `K32EmptyWorkingSet`), `BELOW_NORMAL` priority, and Windows 11 **EcoQoS Efficiency Mode**. |
| **Discord — 9% RAM / 10% CPU Cap** | Same native Windows OS controls with a slightly higher CPU ceiling so voice comms remain crystal clear without spiking game frame times. |

### Anti-Cheat Safety Guarantees & Legitimate Win32 APIs Used
- **Zero Memory Injection or Invasive Access Rights:** System Budgeter **never** uses `PROCESS_VM_READ`, `PROCESS_VM_WRITE`, `PROCESS_ALL_ACCESS`, `WriteProcessMemory`, `ReadProcessMemory`, `VirtualAllocEx`, `CreateRemoteThread`, or `LoadLibrary`. Zero DLL hooks and zero kernel drivers.
- **Hard-Blocked Anti-Cheat Services:** Kernel anti-cheat services (`vgc`, `vgtray`, `vgk`, `EasyAntiCheat*`, `BEService`, `BEDaisy`, `faceitservice`, `RiotClientServices`, etc.) are strictly hard-blocked across all code paths—System Budgeter will never open a handle to them, even for CPU Sets.
- **Windows CPU Sets (`GetSystemCpuSetInformation`, `SetProcessDefaultCpuSets`, `SetThreadSelectedCpuSets`)** — Uses strictly minimal `PROCESS_SET_LIMITED_INFORMATION` and `THREAD_SET_LIMITED_INFORMATION` rights.
- **Hard Affinity Isolation (`SetProcessAffinityMask`)** — Available for background apps (blocked on game processes for anti-cheat safety).
- **Job Object CPU Rate Hard Caps (`CreateJobObjectW`, `SetInformationJobObject`)** — Enforces exact hard CPU% ceilings across multi-process Chromium/Electron trees (Spotify, Discord, Chrome).
- **Working-Set RAM Budgets & Trimming (`SetProcessWorkingSetSizeEx`, `K32EmptyWorkingSet`)** — Soft working-set ceilings with safe 64 MiB floors and cooldown-throttled trimming so background apps never OOM-crash or stutter audio.
- **Priority Classes (`SetPriorityClass`) & Windows 11 EcoQoS (`SetProcessInformation` / `ProcessPowerThrottling`)** — Directs background apps onto efficiency cores at lower power states.
- **High Performance Power Plan (`PowerGetActiveScheme` / `PowerSetActiveScheme`)** — Switches to High Performance while engaged and restores your exact previous power GUID on exit.

---

## Features Overview

- **3-Tab Tactical Interface** — **Dashboard** (live stacked RAM/CPU allocation bars, game card, and per-app budget & Core Mask controls), **CPU Cores & Masks** (topology badge, live per-core heatmap, click-and-drag Core Mask editor, and quick process core assignment), and **Profiles & Settings** (presets, JSON import/export, System Tray & startup settings, and live activity log).
- **Built-in Presets & Persistent JSON Config** — Includes *Valorant + Spotify + Discord* (45% → 27% / 9% / 9%), *CS2 + Discord + Browser*, and *Custom Balanced*, automatically saving profiles, custom Core Masks, and tray/startup preferences with backward compatibility for v1.0/CoreAlloc profiles.
- **Ultra-Low Overhead** — Native Rust + `egui` desktop UI with zero console window in release builds, 1 Hz visible refresh, and near-0% GUI overhead while minimized to the System Tray.

---

## Architecture

```text
+-----------------------------------------------------------------------------+
|                    System Budgeter v2.1.1 Desktop UI                        |
|                 (Rust + eframe / egui, hides to System Tray)                |
|  [Dashboard: RAM/CPU Bars]  [CPU Cores & Masks: Heatmap/Grid]  [Settings]   |
+---------------------+---------------------------------+---------------------+
                      | Arc<Mutex<AllocatorEngine>>     | TrayCommand / Status
                      v                                 v
+----------------------------------------+   +--------------------------------+
|  AllocatorEngine (src/allocator.rs)    |   | Native Win32 Tray (tray.rs)    |
|  - Background Watchdog (main.rs)       |   | - Single-Instance Mutex Guard  |
|  - Auto-Generated & Custom Core Masks  |   | - TrayIconMachine (NIM_MODIFY) |
|  - RAM % -> Byte Budget Calculator     |   | - TaskbarCreated recovery      |
|  - Anti-Cheat Service Hard-Block Guard |   | - Clean NIM_DELETE on shutdown |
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
