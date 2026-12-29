use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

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
    /// Pin process affinity to reserved background logical cores.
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
    pub target_game_exe: String,
    /// Human-readable game name (e.g. "Valorant").
    #[serde(default)]
    pub target_game_display_name: String,
    /// Total active RAM pool percentage budgeted across game + managed background apps (e.g. 45.0).
    pub target_ram_total_pct: f32,
    /// Reserved RAM headroom percentage intended for the target game (e.g. 27.0).
    pub game_ram_target_pct: f32,
    /// When true (default), NEVER open/modify handles on games or anti-cheat protected processes.
    #[serde(default = "default_true")]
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
    /// Managed background applications to constrain while gaming.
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
        self.target_ram_total_pct - self.allocated_total_ram_pct()
    }

    /// Matches a process name against `target_game_exe`.
    pub fn matches_game_name(&self, process_name: &str) -> bool {
        let proc_norm = normalize_exe_name(process_name);
        let game_norm = normalize_exe_name(&self.target_game_exe);
        !game_norm.is_empty() && proc_norm == game_norm
    }

    /// Built-in default presets shipped with CoreAlloc.
    pub fn builtin_presets() -> Vec<ResourceProfile> {
        vec![
            ResourceProfile {
                id: "valorant-spotify-discord".to_string(),
                name: "Valorant + Spotify + Discord".to_string(),
                description: "45% active RAM budget: 27% headroom for Valorant, 9% RAM / 8% CPU cap for Spotify, 9% RAM / 10% CPU cap for Discord. Vanguard-safe (never touches game process).".to_string(),
                target_game_exe: "VALORANT-Win64-Shipping.exe".to_string(),
                target_game_display_name: "Valorant".to_string(),
                target_ram_total_pct: 45.0,
                game_ram_target_pct: 27.0,
                anti_cheat_safe_mode: true,
                auto_activate_on_game: true,
                enable_high_performance_power: true,
                reserved_game_cores: 0,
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
                anti_cheat_safe_mode: true,
                auto_activate_on_game: true,
                enable_high_performance_power: true,
                reserved_game_cores: 0,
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
                anti_cheat_safe_mode: true,
                auto_activate_on_game: false,
                enable_high_performance_power: false,
                reserved_game_cores: 0,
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
    pub is_anti_cheat_protected: bool,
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
        (self.used_ram_bytes as f64 / self.total_ram_bytes as f64 * 100.0) as f32
    }
}

/// Specific OS-level enforcement action taken by a `PlatformBackend`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub enum EnforcementAction {
    JobMemoryCapApplied { limit_mb: u64 },
    JobCpuRateCapApplied { cap_pct: u32 },
    AffinityPinned { core_mask: usize },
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
            AppStatusKind::ProtectedGame => "Protected (Safe)",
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
