use crate::models::{AppBudgetRule, EnforcementReport, SystemSnapshot};

pub mod mock;

#[cfg(windows)]
pub mod win32;

/// OS-specific enforcement and telemetry backend.
///
/// Implementations must be `Send + Sync` so `AllocatorEngine` can be safely shared
/// between the UI thread and background watchdog/polling threads.
pub trait PlatformBackend: Send + Sync {
    /// Captures current system memory, CPU, logical core count, and running processes.
    fn snapshot(&mut self) -> SystemSnapshot;

    /// Applies RAM cap (Job Object), CPU rate cap, affinity mask, EcoQoS efficiency mode,
    /// priority class, and working set trim to the specified background app PIDs.
    ///
    /// Implementations must NEVER target anti-cheat or protected game processes and should
    /// gracefully skip `ERROR_ACCESS_DENIED` PIDs rather than failing the whole app group.
    fn apply_background_budget(
        &mut self,
        pids: &[u32],
        app_name: &str,
        rule: &AppBudgetRule,
        ram_limit_bytes: u64,
        bg_core_mask: usize,
    ) -> Result<EnforcementReport, String>;

    /// Optional boost for unprotected games when Anti-Cheat Safe Mode is explicitly disabled.
    /// Sets game priority to AboveNormal/High and pins affinity to `game_core_mask`.
    fn boost_unprotected_game(&mut self, pid: u32, game_core_mask: usize)
        -> Result<String, String>;

    /// Switches the Windows power scheme to High Performance (or restores the previous scheme).
    fn set_high_performance_power(&mut self, enable: bool) -> Result<String, String>;

    /// Cleanly restores all modified processes (affinity, priority, EcoQoS), closes Job Objects,
    /// and reverts any changed power plan. Returns human-readable summary lines.
    fn restore_all(&mut self) -> Vec<String>;

    /// Returns whether the current process is running with elevated/administrator privileges.
    fn is_elevated(&self) -> bool;

    /// Human-readable backend identifier (e.g. `"Windows Win32 (Job Objects + EcoQoS)"` or `"Mock Simulator"`).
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
