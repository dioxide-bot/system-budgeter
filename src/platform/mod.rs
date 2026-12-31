use crate::models::{
    AppBudgetRule, CoreRestrictionMode, CpuTopology, EnforcementReport, SystemSnapshot,
};

pub mod mock;
pub mod tray;

#[cfg(windows)]
pub mod win32;

/// Commands sent from the native system tray icon/menu to the desktop GUI loop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayCommand {
    /// Restore / show and focus the main System Budgeter window.
    ShowWindow,
    /// Toggle budget and core-mask enforcement on/off.
    ToggleEnforcement,
    /// Immediately restore all modified processes, CPU Sets, affinities, and power plans.
    RestoreAll,
    /// Cleanly restore (if configured) and exit System Budgeter completely.
    Quit,
}

/// Live status payload pushed from the engine/watchdog to update the system tray tooltip and menu.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct TrayStatusUpdate {
    pub enforcement_active: bool,
    pub active_game: Option<String>,
    pub profile_name: String,
}

/// OS-specific enforcement and telemetry backend.
///
/// Implementations must be `Send + Sync` so `AllocatorEngine` can be safely shared
/// between the UI thread and the independent background watchdog thread.
pub trait PlatformBackend: Send + Sync {
    /// Captures current system memory, CPU, logical core topology, per-core usage, and running processes.
    fn snapshot(&mut self) -> SystemSnapshot;

    /// Returns the detected hardware CPU topology (Intel P/E cores, AMD Dual-CCD, SMT, CPU Set IDs).
    fn cpu_topology(&self) -> CpuTopology;

    /// Applies RAM cap (Job Object / working set soft bounds & trim), CPU rate cap,
    /// EcoQoS efficiency mode, and priority class to the specified background app PIDs.
    ///
    /// Core pinning (CPU Sets and Hard Affinity) is intentionally handled separately by
    /// [`PlatformBackend::apply_core_mask`] so CPU Set and Hard Affinity modes never conflict.
    ///
    /// Implementations must NEVER target anti-cheat or protected game processes and should
    /// gracefully skip `ERROR_ACCESS_DENIED` PIDs rather than failing the whole app group.
    fn apply_background_budget(
        &mut self,
        pids: &[u32],
        app_name: &str,
        rule: &AppBudgetRule,
        ram_limit_bytes: u64,
    ) -> Result<EnforcementReport, String>;

    /// Applies a CPU core restriction (`CoreRestrictionMode::CpuSet` or `CoreRestrictionMode::Affinity`)
    /// to the given PIDs, automatically clearing any conflicting previous mode first.
    ///
    /// - Anti-cheat services (`vgc`, `vgtray`, `EasyAntiCheat`, `BEService`, `BEDaisy`, `faceitservice`)
    ///   MUST always be hard-blocked.
    /// - When `is_game_process == true`, only low-privilege `CoreRestrictionMode::CpuSet`
    ///   (`PROCESS_SET_LIMITED_INFORMATION` / `THREAD_SET_LIMITED_INFORMATION`) is permitted.
    /// - When `mode == CoreRestrictionMode::None`, clears any previously applied core mask.
    fn apply_core_mask(
        &mut self,
        pids: &[u32],
        app_name: &str,
        core_indices: &[usize],
        mode: CoreRestrictionMode,
        is_game_process: bool,
    ) -> Result<String, String>;

    /// Clears BOTH CPU Sets and Hard Affinity restrictions on the specified PIDs.
    fn clear_core_mask(&mut self, pids: &[u32]) -> Result<String, String>;

    /// Optional priority/affinity boost for unprotected games when Anti-Cheat Safe Mode is disabled.
    /// Pass `game_core_mask == 0` to boost priority without altering affinity/CPU Sets.
    fn boost_unprotected_game(&mut self, pid: u32, game_core_mask: usize)
        -> Result<String, String>;

    /// Switches the Windows power scheme to High Performance (or restores the previous scheme).
    fn set_high_performance_power(&mut self, enable: bool) -> Result<String, String>;

    /// Enables or disables auto-launch on Windows login (`HKCU\...\Run` with `--minimized`).
    fn set_start_with_windows(&self, enable: bool) -> Result<String, String>;

    /// Returns whether the Windows login startup entry is currently configured.
    fn is_start_with_windows_enabled(&self) -> bool;

    /// Cleanly restores all modified processes (CPU Sets, affinity, priority, EcoQoS),
    /// closes Job Objects, and reverts any changed power plan.
    fn restore_all(&mut self) -> Vec<String>;

    /// Returns whether the current process is running with elevated/administrator privileges.
    fn is_elevated(&self) -> bool;

    /// Human-readable backend identifier (e.g. `"Windows Win32 (CPU Sets + Job Objects + EcoQoS)"`).
    fn backend_name(&self) -> &'static str;
}

/// Creates the appropriate platform backend for the current OS and runtime mode.
pub fn create_default_backend(demo_mode: bool) -> Box<dyn PlatformBackend> {
    if demo_mode {
        return Box::new(mock::MockBackend::new(true));
    }

    #[cfg(windows)]
    {
        Box::new(win32::Win32Backend::new())
    }

    #[cfg(not(windows))]
    {
        Box::new(mock::MockBackend::new(false))
    }
}
