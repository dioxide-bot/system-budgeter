use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// Well-known built-in `CoreMask` IDs generated dynamically from detected CPU topology.
pub const MASK_ID_ALL_CORES: &str = "builtin_all_cores";
pub const MASK_ID_GAME_CORES: &str = "builtin_game_cores";
pub const MASK_ID_BG_CORES: &str = "builtin_bg_cores";
pub const MASK_ID_P_CORES: &str = "builtin_p_cores";
pub const MASK_ID_E_CORES: &str = "builtin_e_cores";
pub const MASK_ID_NO_SMT: &str = "builtin_no_smt";

/// Builds the canonical built-in mask ID for a specific CCD / LLC group (`0`, `1`, ...).
pub fn builtin_ccd_mask_id(ccd_index: u8) -> String {
    format!("builtin_ccd_{}", ccd_index)
}

/// Strategy used to constrain a process to a set of logical CPU cores.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum CoreRestrictionMode {
    /// Windows CPU Sets (`SetProcessDefaultCpuSets` / `SetThreadSelectedCpuSets`).
    /// Soft scheduler preference — anti-cheat friendly and lets the OS avoid starvation.
    #[default]
    CpuSet,
    /// Classic Hard Process Affinity (`SetProcessAffinityMask`).
    /// Strictly restricts threads to the selected logical core bitmask.
    Affinity,
    /// Do not apply any CPU Set or Affinity restriction.
    None,
}

impl CoreRestrictionMode {
    pub fn label(&self) -> &'static str {
        match self {
            CoreRestrictionMode::CpuSet => "CPU Set",
            CoreRestrictionMode::Affinity => "Hard Affinity",
            CoreRestrictionMode::None => "Unrestricted",
        }
    }

    pub fn short_label(&self) -> &'static str {
        match self {
            CoreRestrictionMode::CpuSet => "CPU Set",
            CoreRestrictionMode::Affinity => "Affinity",
            CoreRestrictionMode::None => "None",
        }
    }

    pub fn all() -> &'static [CoreRestrictionMode] {
        &[
            CoreRestrictionMode::CpuSet,
            CoreRestrictionMode::Affinity,
            CoreRestrictionMode::None,
        ]
    }
}

/// Hardware topology and live utilization for a single logical CPU processor.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct CpuCoreInfo {
    /// Zero-based logical processor index (`0..logical_count`).
    pub logical_index: usize,
    /// Windows CPU Set identifier returned by `GetSystemCpuSetInformation` (e.g. `256`, `257`, ...).
    pub cpu_set_id: u32,
    /// Zero-based physical core index shared by SMT/Hyper-Threading sibling threads.
    pub physical_core_index: u16,
    /// Hardware efficiency class (higher = P-core on Intel hybrid architectures).
    pub efficiency_class: u8,
    /// `true` when this core belongs to the highest efficiency class on a hybrid CPU (or all cores on non-hybrid).
    pub is_p_core: bool,
    /// `true` when this core is an Efficiency core on a hybrid CPU.
    pub is_e_core: bool,
    /// Normalized 0-based CCD / Last-Level Cache group index (`LastLevelCacheIndex`).
    pub ccd_index: u8,
    /// `true` when this logical processor is the secondary SMT/Hyper-Threading sibling on its physical core.
    pub is_smt_sibling: bool,
    /// Current per-logical-core CPU utilization percentage (`0.0..=100.0`).
    pub usage_pct: f32,
}

/// Complete detected CPU topology (Intel P/E hybrid cores, AMD Dual-CCD, SMT/Hyper-Threading).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct CpuTopology {
    pub cores: Vec<CpuCoreInfo>,
    pub logical_count: usize,
    pub physical_count: usize,
    pub has_hybrid_cores: bool,
    pub ccd_count: usize,
    pub has_smt: bool,
    pub cpu_brand: String,
}

impl CpuTopology {
    /// Returns all logical core indices (`0..logical_count`).
    pub fn all_core_indices(&self) -> Vec<usize> {
        self.cores.iter().map(|c| c.logical_index).collect()
    }

    /// Returns logical core indices belonging to Performance cores.
    pub fn p_core_indices(&self) -> Vec<usize> {
        self.cores
            .iter()
            .filter(|c| c.is_p_core)
            .map(|c| c.logical_index)
            .collect()
    }

    /// Returns logical core indices belonging to Efficiency cores.
    pub fn e_core_indices(&self) -> Vec<usize> {
        self.cores
            .iter()
            .filter(|c| c.is_e_core)
            .map(|c| c.logical_index)
            .collect()
    }

    /// Returns logical core indices belonging to a specific CCD / LLC group.
    pub fn ccd_core_indices(&self, ccd_index: u8) -> Vec<usize> {
        self.cores
            .iter()
            .filter(|c| c.ccd_index == ccd_index)
            .map(|c| c.logical_index)
            .collect()
    }

    /// Returns primary non-SMT logical core indices (one thread per physical core).
    pub fn no_smt_core_indices(&self) -> Vec<usize> {
        self.cores
            .iter()
            .filter(|c| !c.is_smt_sibling)
            .map(|c| c.logical_index)
            .collect()
    }

    /// Resolves logical core indices to their corresponding Windows CPU Set IDs.
    pub fn cpu_set_ids_for(&self, core_indices: &[usize]) -> Vec<u32> {
        let mut ids = Vec::with_capacity(core_indices.len());
        for &idx in core_indices {
            if let Some(core) = self.cores.iter().find(|c| c.logical_index == idx) {
                if !ids.contains(&core.cpu_set_id) {
                    ids.push(core.cpu_set_id);
                }
            }
        }
        ids
    }

    /// Converts logical core indices into a `usize` affinity bitmask (clamped to pointer width).
    pub fn indices_to_bitmask(core_indices: &[usize]) -> usize {
        let max_bits = usize::BITS as usize;
        let mut mask = 0usize;
        for &idx in core_indices {
            if idx < max_bits {
                mask |= 1usize << idx;
            }
        }
        mask
    }

    /// Constructs a flat fallback topology when OS CPU Set queries are unavailable.
    pub fn flat_fallback(logical_count: usize, cpu_brand: String) -> Self {
        let count = logical_count.max(1);
        let cores = (0..count)
            .map(|i| CpuCoreInfo {
                logical_index: i,
                cpu_set_id: 256 + i as u32,
                physical_core_index: i as u16,
                efficiency_class: 0,
                is_p_core: true,
                is_e_core: false,
                ccd_index: 0,
                is_smt_sibling: false,
                usage_pct: 0.0,
            })
            .collect();
        Self {
            cores,
            logical_count: count,
            physical_count: count,
            has_hybrid_cores: false,
            ccd_count: 1,
            has_smt: false,
            cpu_brand,
        }
    }
}

/// Named, reusable CPU Core Mask preset (built-in or user-authored).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct CoreMask {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub core_indices: Vec<usize>,
    #[serde(default)]
    pub mode: CoreRestrictionMode,
    #[serde(default)]
    pub is_builtin: bool,
}

impl CoreMask {
    /// Returns the bitmask representation of `core_indices`.
    pub fn bitmask(&self) -> usize {
        CpuTopology::indices_to_bitmask(&self.core_indices)
    }

    /// Returns `true` if `logical_index` is enabled in this mask.
    pub fn contains_core(&self, logical_index: usize) -> bool {
        self.core_indices.contains(&logical_index)
    }
}

/// Persistent per-executable CPU core assignment rule (CPU Set Setter style).
///
/// When `enabled == true`, the watchdog automatically applies `core_indices` using `mode`
/// (`CpuSet` or `Affinity`) to every newly seen PID matching `exe_name`, regardless of whether
/// budget enforcement is engaged.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(default)]
pub struct ProcessCoreRule {
    pub exe_name: String,
    pub core_indices: Vec<usize>,
    pub mode: CoreRestrictionMode,
    pub enabled: bool,
}

impl Default for ProcessCoreRule {
    fn default() -> Self {
        Self {
            exe_name: String::new(),
            core_indices: Vec::new(),
            mode: CoreRestrictionMode::CpuSet,
            enabled: true,
        }
    }
}

impl ProcessCoreRule {
    /// Case-insensitive match against a running process name (handles optional `.exe` suffix
    /// and comma-separated executable patterns).
    pub fn matches_process_name(&self, process_name: &str) -> bool {
        let proc_norm = normalize_exe_name(process_name);
        if proc_norm.is_empty() {
            return false;
        }
        self.exe_name
            .split(',')
            .map(normalize_exe_name)
            .filter(|pat| !pat.is_empty())
            .any(|pat| pat == proc_norm)
    }
}

/// Normalizes a percentage to `0.0..=100.0`, eliminating `-0.0`, negative values, and `NaN`.
pub fn sanitize_pct(val: f32) -> f32 {
    if !val.is_finite() || val <= 0.0 {
        0.0
    } else if val > 100.0 {
        100.0
    } else {
        val
    }
}

/// Formats a list of logical core indices into a compact human-readable range summary,
/// e.g. `[0, 1, 2, 3, 4, 5, 8]` -> `"C0-C5, C8"`, `[]` -> `"None"`.
pub fn format_core_indices_summary(core_indices: &[usize]) -> String {
    if core_indices.is_empty() {
        return "None".to_string();
    }
    let mut sorted = core_indices.to_vec();
    sorted.sort_unstable();
    sorted.dedup();

    let mut parts: Vec<String> = Vec::new();
    let mut start = sorted[0];
    let mut prev = sorted[0];

    for &idx in &sorted[1..] {
        if idx == prev + 1 {
            prev = idx;
        } else {
            if start == prev {
                parts.push(format!("C{}", start));
            } else {
                parts.push(format!("C{}-C{}", start, prev));
            }
            start = idx;
            prev = idx;
        }
    }

    if start == prev {
        parts.push(format!("C{}", start));
    } else {
        parts.push(format!("C{}-C{}", start, prev));
    }

    parts.join(", ")
}

/// Persistent application behavior and system tray settings.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(default)]
pub struct AppSettings {
    /// Hide System Budgeter to the system tray when the window close (`X`) button is pressed.
    pub minimize_to_tray_on_close: bool,
    /// Start hidden in the system tray instead of immediately showing the main window.
    pub start_minimized: bool,
    /// Register System Budgeter in `HKCU\...\Run` to auto-launch minimized with Windows.
    pub start_with_windows: bool,
    /// Restore all core masks, priorities, EcoQoS, Job Objects, and power plans when exiting.
    pub clear_masks_on_exit: bool,
    /// Legacy setting retained for v1/v2 `profiles.json` backward compatibility.
    /// Per-process CPU Set and Hard Affinity controls are always available without artificial locks.
    pub allow_cpu_set_on_games: bool,
    /// Polling interval in milliseconds for the independent background watchdog thread.
    pub background_tick_ms: u64,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            minimize_to_tray_on_close: true,
            start_minimized: false,
            start_with_windows: false,
            clear_masks_on_exit: true,
            allow_cpu_set_on_games: true,
            background_tick_ms: 1000,
        }
    }
}

/// Windows process priority class mapped to OS scheduling levels.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum PriorityClass {
    Idle,
    #[default]
    BelowNormal,
    Normal,
    AboveNormal,
    High,
}

impl PriorityClass {
    pub fn label(&self) -> &'static str {
        match self {
            PriorityClass::Idle => "Idle",
            PriorityClass::BelowNormal => "Below Normal",
            PriorityClass::Normal => "Normal",
            PriorityClass::AboveNormal => "Above Normal",
            PriorityClass::High => "High",
        }
    }

    pub fn all() -> &'static [PriorityClass] {
        &[
            PriorityClass::Idle,
            PriorityClass::BelowNormal,
            PriorityClass::Normal,
            PriorityClass::AboveNormal,
            PriorityClass::High,
        ]
    }
}

/// Per-background-application CPU & RAM budget and throttling rule.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct AppBudgetRule {
    /// Friendly display name (e.g. "Spotify", "Discord").
    pub app_name: String,
    /// Executable name(s) to match, case-insensitive; comma-separated aliases allowed
    /// (e.g. "Spotify.exe" or "chrome.exe,msedge.exe").
    pub exe_name: String,
    /// Whether this rule is active during enforcement.
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Maximum RAM budget as a percentage of total system RAM (e.g. 9.0 for 9%).
    pub ram_budget_pct: f32,
    /// Maximum CPU rate cap as a percentage of total system CPU (e.g. 8.0 for 8%).
    pub cpu_cap_pct: f32,
    /// Pin process cores to reserved background logical cores when `core_mask_id` is `None`.
    #[serde(default = "default_true")]
    pub pin_to_background_cores: bool,
    /// Enable Windows EcoQoS / Efficiency Mode (`ProcessPowerThrottling`).
    #[serde(default = "default_true")]
    pub efficiency_mode: bool,
    /// Target process priority class.
    #[serde(default)]
    pub priority_class: PriorityClass,
    /// Periodically trim excess working set when exceeding RAM budget.
    #[serde(default = "default_true")]
    pub trim_working_set: bool,
    /// Optional named `CoreMask` ID override (e.g. `Some("builtin_e_cores")`).
    /// When `None` and `pin_to_background_cores` is `true`, falls back to the profile's background partition.
    #[serde(default)]
    pub core_mask_id: Option<String>,
    /// Restriction mechanism for core pinning (`CpuSet`, `Affinity`, or `None`).
    #[serde(default)]
    pub core_mode: CoreRestrictionMode,
    /// Explicit logical core indices selected directly by the user (CPU Set Setter style).
    /// When non-empty, overrides `core_mask_id` and `pin_to_background_cores`.
    #[serde(default)]
    pub custom_core_indices: Vec<usize>,
}

fn default_true() -> bool {
    true
}

impl AppBudgetRule {
    /// Case-insensitive match against a running process name (handles optional `.exe` suffix
    /// and comma-separated executable patterns).
    pub fn matches_process_name(&self, process_name: &str) -> bool {
        let proc_norm = normalize_exe_name(process_name);
        if proc_norm.is_empty() {
            return false;
        }
        self.exe_name
            .split(',')
            .map(normalize_exe_name)
            .filter(|pat| !pat.is_empty())
            .any(|pat| pat == proc_norm)
    }
}

/// Normalizes an executable or kernel driver name to lowercase without a trailing `.exe`/`.sys`.
pub fn normalize_exe_name(name: &str) -> String {
    let trimmed = name.trim().to_ascii_lowercase();
    let base = trimmed.rsplit(['\\', '/']).next().unwrap_or(&trimmed);
    base.strip_suffix(".exe")
        .or_else(|| base.strip_suffix(".sys"))
        .unwrap_or(base)
        .to_string()
}

/// Complete gaming & background resource allocation profile.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ResourceProfile {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// Target game executable (e.g. "VALORANT-Win64-Shipping.exe").
    #[serde(default)]
    pub target_game_exe: String,
    /// Human-readable game name (e.g. "Valorant").
    #[serde(default)]
    pub target_game_display_name: String,
    /// Total active RAM pool percentage budgeted across managed apps (e.g. 45.0).
    pub target_ram_total_pct: f32,
    /// Reserved RAM headroom percentage intended for the target game (e.g. 27.0).
    pub game_ram_target_pct: f32,
    /// Legacy setting retained for v1/v2 `profiles.json` backward compatibility.
    #[serde(default)]
    pub anti_cheat_safe_mode: bool,
    /// Automatically activate enforcement when `target_game_exe` is detected running.
    #[serde(default = "default_true")]
    pub auto_activate_on_game: bool,
    /// Switch Windows power plan to High Performance while active (restored on disable/exit).
    #[serde(default)]
    pub enable_high_performance_power: bool,
    /// Number of primary logical cores reserved for the game. `0` = automatic (~75% of logical cores).
    #[serde(default)]
    pub reserved_game_cores: usize,
    /// Optional named `CoreMask` ID assigned to the target game (e.g. `builtin_game_cores`, `builtin_p_cores`, `builtin_ccd_0`).
    #[serde(default)]
    pub game_core_mask_id: Option<String>,
    /// Core restriction mode applied to the target game (defaults to `CpuSet`).
    #[serde(default)]
    pub game_core_mode: CoreRestrictionMode,
    /// Explicit logical core indices selected directly for the target game.
    /// When non-empty, overrides `game_core_mask_id`.
    #[serde(default)]
    pub game_custom_core_indices: Vec<usize>,
    /// Managed applications to constrain and customize.
    pub background_apps: Vec<AppBudgetRule>,
}

impl ResourceProfile {
    /// Sum of `ram_budget_pct` for all enabled background app rules.
    pub fn total_background_ram_pct(&self) -> f32 {
        self.background_apps
            .iter()
            .filter(|r| r.enabled)
            .map(|r| r.ram_budget_pct.max(0.0))
            .sum()
    }

    /// Total allocated RAM percentage (game target + enabled background apps).
    pub fn allocated_total_ram_pct(&self) -> f32 {
        self.game_ram_target_pct.max(0.0) + self.total_background_ram_pct()
    }

    /// Remaining unallocated percentage within `target_ram_total_pct` (negative if over-budget).
    pub fn budget_remaining_pct(&self) -> f32 {
        let rem = self.target_ram_total_pct - self.allocated_total_ram_pct();
        if rem == 0.0 {
            0.0
        } else {
            rem
        }
    }

    /// Matches a process name against `target_game_exe`.
    pub fn matches_game_name(&self, process_name: &str) -> bool {
        let proc_norm = normalize_exe_name(process_name);
        let game_norm = normalize_exe_name(&self.target_game_exe);
        !game_norm.is_empty() && proc_norm == game_norm
    }

    /// Built-in default presets shipped with System Budgeter.
    pub fn builtin_presets() -> Vec<ResourceProfile> {
        vec![
            ResourceProfile {
                id: "valorant-spotify-discord".to_string(),
                name: "Valorant + Spotify + Discord".to_string(),
                description: "45% active RAM budget: 27% headroom for Valorant, 9% RAM / 8% CPU cap for Spotify, 9% RAM / 10% CPU cap for Discord with full CPU Set / Affinity core control.".to_string(),
                target_game_exe: "VALORANT-Win64-Shipping.exe".to_string(),
                target_game_display_name: "Valorant".to_string(),
                target_ram_total_pct: 45.0,
                game_ram_target_pct: 27.0,
                anti_cheat_safe_mode: false,
                auto_activate_on_game: true,
                enable_high_performance_power: true,
                reserved_game_cores: 0,
                game_core_mask_id: Some(MASK_ID_GAME_CORES.to_string()),
                game_core_mode: CoreRestrictionMode::CpuSet,
                game_custom_core_indices: Vec::new(),
                background_apps: vec![
                    AppBudgetRule {
                        app_name: "Spotify".to_string(),
                        exe_name: "Spotify.exe".to_string(),
                        enabled: true,
                        ram_budget_pct: 9.0,
                        cpu_cap_pct: 8.0,
                        pin_to_background_cores: true,
                        efficiency_mode: true,
                        priority_class: PriorityClass::BelowNormal,
                        trim_working_set: true,
                        core_mask_id: None,
                        core_mode: CoreRestrictionMode::CpuSet,
                        custom_core_indices: Vec::new(),
                    },
                    AppBudgetRule {
                        app_name: "Discord".to_string(),
                        exe_name: "Discord.exe".to_string(),
                        enabled: true,
                        ram_budget_pct: 9.0,
                        cpu_cap_pct: 10.0,
                        pin_to_background_cores: true,
                        efficiency_mode: true,
                        priority_class: PriorityClass::BelowNormal,
                        trim_working_set: true,
                        core_mask_id: None,
                        core_mode: CoreRestrictionMode::CpuSet,
                        custom_core_indices: Vec::new(),
                    },
                ],
            },
            ResourceProfile {
                id: "cs2-discord-browser".to_string(),
                name: "CS2 + Discord + Browser".to_string(),
                description: "55% active RAM budget: 35% headroom for Counter-Strike 2, 8% RAM for Discord, 12% RAM for Chrome/Edge pinned to tail cores.".to_string(),
                target_game_exe: "cs2.exe".to_string(),
                target_game_display_name: "Counter-Strike 2".to_string(),
                target_ram_total_pct: 55.0,
                game_ram_target_pct: 35.0,
                anti_cheat_safe_mode: false,
                auto_activate_on_game: true,
                enable_high_performance_power: true,
                reserved_game_cores: 0,
                game_core_mask_id: Some(MASK_ID_GAME_CORES.to_string()),
                game_core_mode: CoreRestrictionMode::CpuSet,
                game_custom_core_indices: Vec::new(),
                background_apps: vec![
                    AppBudgetRule {
                        app_name: "Discord".to_string(),
                        exe_name: "Discord.exe".to_string(),
                        enabled: true,
                        ram_budget_pct: 8.0,
                        cpu_cap_pct: 10.0,
                        pin_to_background_cores: true,
                        efficiency_mode: true,
                        priority_class: PriorityClass::BelowNormal,
                        trim_working_set: true,
                        core_mask_id: None,
                        core_mode: CoreRestrictionMode::CpuSet,
                        custom_core_indices: Vec::new(),
                    },
                    AppBudgetRule {
                        app_name: "Browser".to_string(),
                        exe_name: "chrome.exe,msedge.exe,firefox.exe".to_string(),
                        enabled: true,
                        ram_budget_pct: 12.0,
                        cpu_cap_pct: 12.0,
                        pin_to_background_cores: true,
                        efficiency_mode: true,
                        priority_class: PriorityClass::Idle,
                        trim_working_set: true,
                        core_mask_id: None,
                        core_mode: CoreRestrictionMode::CpuSet,
                        custom_core_indices: Vec::new(),
                    },
                ],
            },
            ResourceProfile {
                id: "custom-balanced".to_string(),
                name: "Custom Balanced".to_string(),
                description: "Flexible 60% active RAM profile for general gaming with Spotify, Discord, and Browser gently budgeted.".to_string(),
                target_game_exe: "game.exe".to_string(),
                target_game_display_name: "Target Game".to_string(),
                target_ram_total_pct: 60.0,
                game_ram_target_pct: 36.0,
                anti_cheat_safe_mode: false,
                auto_activate_on_game: false,
                enable_high_performance_power: false,
                reserved_game_cores: 0,
                game_core_mask_id: Some(MASK_ID_GAME_CORES.to_string()),
                game_core_mode: CoreRestrictionMode::CpuSet,
                game_custom_core_indices: Vec::new(),
                background_apps: vec![
                    AppBudgetRule {
                        app_name: "Spotify".to_string(),
                        exe_name: "Spotify.exe".to_string(),
                        enabled: true,
                        ram_budget_pct: 8.0,
                        cpu_cap_pct: 10.0,
                        pin_to_background_cores: true,
                        efficiency_mode: true,
                        priority_class: PriorityClass::BelowNormal,
                        trim_working_set: true,
                        core_mask_id: None,
                        core_mode: CoreRestrictionMode::CpuSet,
                        custom_core_indices: Vec::new(),
                    },
                    AppBudgetRule {
                        app_name: "Discord".to_string(),
                        exe_name: "Discord.exe".to_string(),
                        enabled: true,
                        ram_budget_pct: 8.0,
                        cpu_cap_pct: 10.0,
                        pin_to_background_cores: true,
                        efficiency_mode: true,
                        priority_class: PriorityClass::BelowNormal,
                        trim_working_set: true,
                        core_mask_id: None,
                        core_mode: CoreRestrictionMode::CpuSet,
                        custom_core_indices: Vec::new(),
                    },
                    AppBudgetRule {
                        app_name: "Chrome".to_string(),
                        exe_name: "chrome.exe".to_string(),
                        enabled: true,
                        ram_budget_pct: 8.0,
                        cpu_cap_pct: 12.0,
                        pin_to_background_cores: true,
                        efficiency_mode: true,
                        priority_class: PriorityClass::BelowNormal,
                        trim_working_set: true,
                        core_mask_id: None,
                        core_mode: CoreRestrictionMode::CpuSet,
                        custom_core_indices: Vec::new(),
                    },
                ],
            },
        ]
    }
}

/// Snapshot of a single OS process.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct ProcessInfo {
    pub pid: u32,
    pub name: String,
    pub ram_bytes: u64,
    pub cpu_pct: f32,
    #[serde(default)]
    pub is_anti_cheat_protected: bool,
    #[serde(default)]
    pub access_denied: bool,
}

/// Point-in-time system resource telemetry snapshot.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct SystemSnapshot {
    pub total_ram_bytes: u64,
    pub used_ram_bytes: u64,
    pub total_cpu_pct: f32,
    pub logical_cores: usize,
    pub processes: Vec<ProcessInfo>,
    pub active_game_detected: Option<ProcessInfo>,
    pub is_elevated: bool,
    pub os_name: String,
    pub is_demo_mode: bool,
    #[serde(default)]
    pub cpu_topology: CpuTopology,
    #[serde(default)]
    pub per_core_usage: Vec<f32>,
}

impl SystemSnapshot {
    pub fn total_ram_gb(&self) -> f64 {
        self.total_ram_bytes as f64 / (1024.0 * 1024.0 * 1024.0)
    }

    pub fn used_ram_gb(&self) -> f64 {
        self.used_ram_bytes as f64 / (1024.0 * 1024.0 * 1024.0)
    }

    pub fn used_ram_pct(&self) -> f32 {
        if self.total_ram_bytes == 0 {
            return 0.0;
        }
        sanitize_pct((self.used_ram_bytes as f64 / self.total_ram_bytes as f64 * 100.0) as f32)
    }
}

/// Specific OS-level enforcement action taken by a `PlatformBackend`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub enum EnforcementAction {
    JobMemoryCapApplied { limit_mb: u64 },
    JobCpuRateCapApplied { cap_pct: u32 },
    AffinityPinned { core_mask: usize },
    CpuSetApplied { core_count: usize },
    CoreMaskCleared,
    EfficiencyModeEnabled,
    PrioritySet { priority: PriorityClass },
    WorkingSetTrimmed,
    GameBoosted { core_mask: usize },
    PowerPlanChanged { high_performance: bool },
    SkippedAntiCheatProtected { reason: String },
    AccessDenied { pid: u32, reason: String },
    Restored { detail: String },
}

/// Result returned by `PlatformBackend::apply_background_budget`.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct EnforcementReport {
    pub app_name: String,
    pub pids_targeted: Vec<u32>,
    pub pids_succeeded: Vec<u32>,
    pub pids_access_denied: Vec<u32>,
    pub actions: Vec<EnforcementAction>,
    pub warnings: Vec<String>,
    pub job_object_active: bool,
}

/// Log entry severity level for UI activity feed.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogSeverity {
    Info,
    Success,
    Warning,
    Error,
}

/// Timestamped enforcement or lifecycle log entry.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct EnforcementLogEntry {
    pub timestamp: DateTime<Utc>,
    pub severity: LogSeverity,
    pub app_name: String,
    pub message: String,
}

/// Runtime enforcement state for an application row in the dashboard.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppStatusKind {
    ProtectedGame,
    Enforced,
    Throttled,
    Idle,
    AccessDenied,
}

impl AppStatusKind {
    pub fn label(&self) -> &'static str {
        match self {
            AppStatusKind::ProtectedGame => "Active",
            AppStatusKind::Enforced => "Enforced",
            AppStatusKind::Throttled => "Throttled",
            AppStatusKind::Idle => "Idle / Not Running",
            AppStatusKind::AccessDenied => "Access Denied",
        }
    }
}

/// Aggregated live usage & budget status for either the target game or a managed background app.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct AppRuntimeStatus {
    pub app_name: String,
    pub exe_name: String,
    pub pids: Vec<u32>,
    pub current_ram_bytes: u64,
    pub current_ram_mb: f64,
    pub current_ram_pct: f32,
    pub budget_ram_bytes: u64,
    pub budget_ram_mb: f64,
    pub budget_ram_pct: f32,
    pub current_cpu_pct: f32,
    pub cpu_cap_pct: Option<f32>,
    pub status: AppStatusKind,
    pub notes: String,
    #[serde(default)]
    pub applied_core_mask_label: Option<String>,
    #[serde(default)]
    pub applied_core_mode: CoreRestrictionMode,
}

/// Computed logical CPU core split between target game (primary cores) and background apps (tail cores).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
pub struct CorePartition {
    pub logical_cores: usize,
    pub game_cores: Vec<usize>,
    pub background_cores: Vec<usize>,
    pub game_core_mask: usize,
    pub background_core_mask: usize,
}
