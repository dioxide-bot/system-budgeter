use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use chrono::Utc;

use crate::models::{
    normalize_exe_name, AppBudgetRule, AppRuntimeStatus, AppStatusKind, CorePartition,
    EnforcementLogEntry, LogSeverity, ProcessInfo, ResourceProfile, SystemSnapshot,
};
use crate::platform::{create_default_backend, PlatformBackend};
use crate::storage::{
    export_profile_json, import_profile_json, load_default_store, save_default_store, ProfileStore,
};

const MAX_LOG_ENTRIES: usize = 250;
const MIB: u64 = 1024 * 1024;
const MIN_ENFORCED_RAM_BYTES: u64 = 64 * MIB;

/// Processes protected by kernel-level anti-cheat drivers or known anti-cheat services.
/// CoreAlloc NEVER opens handles to or modifies these processes regardless of user settings.
pub const ANTI_CHEAT_PROTECTED_EXES: &[&str] = &[
    // Riot Vanguard & Valorant
    "valorant-win64-shipping",
    "valorant",
    "vgc",
    "vgtray",
    "riotclientservices",
    "riotclientux",
    "riotclientuxrender",
    // Easy Anti-Cheat (EAC)
    "easyanticheat",
    "easyanticheat_eos",
    "easyanticheat_x64",
    "easyanticheat_x86",
    // BattlEye
    "beservice",
    "bedaisy",
    "battleye",
    // FACEIT / ESEA
    "faceit",
    "faceitclient",
    "faceitservice",
    "eseaclient",
    // PunkBuster / GameGuard / kernel anti-cheats
    "pnkbstra",
    "pnkbstrb",
    "gamemon",
    "gamemon64",
    "xhunter1",
    "mhyprot2",
    "hoyokprotect",
];

/// Returns `true` if `process_name` matches a kernel anti-cheat service or anti-cheat protected game.
pub fn is_anti_cheat_protected_process(process_name: &str) -> bool {
    let norm = normalize_exe_name(process_name);
    if norm.is_empty() {
        return false;
    }
    ANTI_CHEAT_PROTECTED_EXES.iter().any(|&protected| {
        norm == protected
            || norm.starts_with("easyanticheat")
            || norm.starts_with("battleye")
            || norm.starts_with("valorant")
    })
}

/// Converts a percentage of total system RAM into an exact byte budget.
pub fn compute_ram_budget_bytes(total_ram_bytes: u64, pct: f32) -> u64 {
    if total_ram_bytes == 0 || pct <= 0.0 || !pct.is_finite() {
        return 0;
    }
    let clamped_pct = (pct as f64).clamp(0.0, 100.0);
    ((total_ram_bytes as f64) * (clamped_pct / 100.0)).round() as u64
}

/// Splits logical CPU cores into primary cores for the target game and tail cores for background apps.
///
/// When `reserved_game_cores == 0`, automatically reserves ~75% of logical cores for the game
/// and assigns the remaining ~25% (minimum 1 core when `logical_cores >= 2`) to background apps.
pub fn partition_cores(logical_cores: usize, reserved_game_cores: usize) -> CorePartition {
    let cores = logical_cores.max(1);
    if cores == 1 {
        return CorePartition {
            logical_cores: 1,
            game_cores: vec![0],
            background_cores: vec![0],
            game_core_mask: 1,
            background_core_mask: 1,
        };
    }

    let game_count = if reserved_game_cores == 0 {
        let bg_count = (cores / 4).max(1);
        cores.saturating_sub(bg_count).max(1)
    } else {
        reserved_game_cores.clamp(1, cores - 1)
    };

    let game_cores: Vec<usize> = (0..game_count).collect();
    let background_cores: Vec<usize> = (game_count..cores).collect();

    let max_mask_bits = usize::BITS as usize;
    let mut game_core_mask = 0usize;
    for &c in &game_cores {
        if c < max_mask_bits {
            game_core_mask |= 1usize << c;
        }
    }
    if game_core_mask == 0 {
        game_core_mask = 1usize;
    }

    let mut background_core_mask = 0usize;
    for &c in &background_cores {
        if c < max_mask_bits {
            background_core_mask |= 1usize << c;
        }
    }
    if background_core_mask == 0 {
        background_core_mask = 1usize << (max_mask_bits - 1);
    }

    CorePartition {
        logical_cores: cores,
        game_cores,
        background_cores,
        game_core_mask,
        background_core_mask,
    }
}

#[derive(Clone, Debug, PartialEq)]
struct LastEnforcedKey {
    pids: Vec<u32>,
    ram_limit_bytes: u64,
    cpu_cap_tenths: u32,
    bg_core_mask: usize,
    efficiency_mode: bool,
    trim_working_set: bool,
    pin_to_background_cores: bool,
}

/// Core state machine coordinating profile budgets, anti-cheat guards, auto-activation,
/// OS enforcement calls, telemetry aggregation, and guaranteed restoration on exit.
pub struct AllocatorEngine {
    backend: Box<dyn PlatformBackend>,
    profiles: Vec<ResourceProfile>,
    active_profile_index: usize,
    enforcement_enabled: bool,
    auto_activated: bool,
    user_suppressed_auto_activate: bool,
    high_performance_power_active: bool,
    snapshot: SystemSnapshot,
    core_partition: CorePartition,
    app_statuses: Vec<AppRuntimeStatus>,
    logs: Vec<EnforcementLogEntry>,
    last_enforced: HashMap<String, LastEnforcedKey>,
    boosted_game_pids: HashSet<u32>,
    dirty_needs_restore: bool,
}

impl AllocatorEngine {
    /// Creates a new engine with the default platform backend and persisted (or built-in) profiles.
    pub fn new(demo_mode: bool) -> Self {
        let store = load_default_store();
        let backend = create_default_backend(demo_mode);
        let mut engine = Self::with_backend(backend, store.profiles);
        engine.active_profile_index = store
            .active_profile_index
            .min(engine.profiles.len().saturating_sub(1));
        engine
    }

    /// Creates an engine with an explicit backend and profile list (ideal for testing).
    pub fn with_backend(
        backend: Box<dyn PlatformBackend>,
        mut profiles: Vec<ResourceProfile>,
    ) -> Self {
        if profiles.is_empty() {
            profiles = ResourceProfile::builtin_presets();
        }
        let backend_name = backend.backend_name().to_string();
        let mut engine = Self {
            backend,
            profiles,
            active_profile_index: 0,
            enforcement_enabled: false,
            auto_activated: false,
            user_suppressed_auto_activate: false,
            high_performance_power_active: false,
            snapshot: SystemSnapshot::default(),
            core_partition: partition_cores(8, 0),
            app_statuses: Vec::new(),
            logs: Vec::new(),
            last_enforced: HashMap::new(),
            boosted_game_pids: HashSet::new(),
            dirty_needs_restore: false,
        };
        engine.push_log(
            LogSeverity::Info,
            "CoreAlloc",
            format!("Engine initialized with backend: {}", backend_name),
        );
        engine
    }

    /// Performs one telemetry & watchdog tick:
    /// 1. Refreshes OS system snapshot.
    /// 2. Detects target game and handles auto-activation / auto-restore.
    /// 3. Computes CPU core partition and RAM byte budgets.
    /// 4. Applies background app caps when enforcement is active (never touching anti-cheat processes).
    /// 5. Rebuilds live `AppRuntimeStatus` rows for the UI.
    pub fn tick(&mut self) {
        let mut snap = self.backend.snapshot();
        let profile = self.active_profile().clone();

        // Detect active target game processes in snapshot.
        let matching_game_procs: Vec<ProcessInfo> = snap
            .processes
            .iter()
            .filter(|p| profile.matches_game_name(&p.name))
            .cloned()
            .collect();

        let game_running = !matching_game_procs.is_empty();
        if game_running {
            let total_game_ram: u64 = matching_game_procs.iter().map(|p| p.ram_bytes).sum();
            let total_game_cpu: f32 = matching_game_procs.iter().map(|p| p.cpu_pct).sum();
            let primary = &matching_game_procs[0];
            snap.active_game_detected = Some(ProcessInfo {
                pid: primary.pid,
                name: primary.name.clone(),
                ram_bytes: total_game_ram,
                cpu_pct: total_game_cpu,
                is_anti_cheat_protected: primary.is_anti_cheat_protected
                    || is_anti_cheat_protected_process(&primary.name),
                access_denied: primary.access_denied,
            });
        } else {
            snap.active_game_detected = None;
            // Game is no longer running — clear manual suppression so next launch auto-activates.
            self.user_suppressed_auto_activate = false;
        }

        // Auto-activation watchdog.
        if profile.auto_activate_on_game {
            if game_running && !self.enforcement_enabled && !self.user_suppressed_auto_activate {
                self.enforcement_enabled = true;
                self.auto_activated = true;
                self.push_log(
                    LogSeverity::Success,
                    &profile.target_game_display_name,
                    format!(
                        "Detected {} — auto-activated profile '{}'",
                        profile.target_game_exe, profile.name
                    ),
                );
            } else if !game_running && self.enforcement_enabled && self.auto_activated {
                self.push_log(
                    LogSeverity::Info,
                    &profile.target_game_display_name,
                    format!(
                        "{} exited — restoring all background apps to normal",
                        profile.target_game_exe
                    ),
                );
                self.enforcement_enabled = false;
                self.auto_activated = false;
                self.perform_restore_internal();
            }
        }

        self.core_partition = partition_cores(snap.logical_cores, profile.reserved_game_cores);
        let total_ram_bytes = snap.total_ram_bytes;

        // Power plan management.
        if self.enforcement_enabled {
            if profile.enable_high_performance_power && !self.high_performance_power_active {
                match self.backend.set_high_performance_power(true) {
                    Ok(msg) => {
                        self.high_performance_power_active = true;
                        self.dirty_needs_restore = true;
                        self.push_log(LogSeverity::Info, "Power", msg);
                    }
                    Err(err) => {
                        self.push_log(LogSeverity::Warning, "Power", err);
                    }
                }
            } else if !profile.enable_high_performance_power && self.high_performance_power_active {
                match self.backend.set_high_performance_power(false) {
                    Ok(msg) => {
                        self.high_performance_power_active = false;
                        self.push_log(LogSeverity::Info, "Power", msg);
                    }
                    Err(err) => {
                        self.push_log(LogSeverity::Warning, "Power", err);
                    }
                }
            }
        }

        // Build target game runtime status row + optional boost (only if safe mode OFF & non-anti-cheat).
        let mut statuses = Vec::with_capacity(1 + profile.background_apps.len());
        let game_budget_bytes =
            compute_ram_budget_bytes(total_ram_bytes, profile.game_ram_target_pct);
        let game_pids: Vec<u32> = matching_game_procs.iter().map(|p| p.pid).collect();
        let game_ram_bytes: u64 = matching_game_procs.iter().map(|p| p.ram_bytes).sum();
        let game_cpu_pct: f32 = matching_game_procs.iter().map(|p| p.cpu_pct).sum();
        let game_is_protected = is_anti_cheat_protected_process(&profile.target_game_exe)
            || matching_game_procs
                .iter()
                .any(|p| p.is_anti_cheat_protected || is_anti_cheat_protected_process(&p.name));

        let game_notes = if !game_running {
            format!("Waiting for {}", profile.target_game_exe)
        } else if profile.anti_cheat_safe_mode || game_is_protected {
            if !profile.anti_cheat_safe_mode && game_is_protected {
                "Anti-cheat protected (hard-blocked from handle access)".to_string()
            } else {
                "Anti-Cheat Safe Mode — game process never touched".to_string()
            }
        } else if self.enforcement_enabled {
            let primary_pid = game_pids[0];
            if !self.boosted_game_pids.contains(&primary_pid) {
                match self
                    .backend
                    .boost_unprotected_game(primary_pid, self.core_partition.game_core_mask)
                {
                    Ok(msg) => {
                        self.boosted_game_pids.insert(primary_pid);
                        self.dirty_needs_restore = true;
                        self.push_log(LogSeverity::Success, &profile.target_game_display_name, msg);
                    }
                    Err(err) => {
                        self.push_log(LogSeverity::Warning, &profile.target_game_display_name, err);
                    }
                }
            }
            format!(
                "Boosted on cores 0..{}",
                self.core_partition.game_cores.len()
            )
        } else {
            "Detected (enforcement paused)".to_string()
        };

        let game_display = if profile.target_game_display_name.trim().is_empty() {
            profile.target_game_exe.clone()
        } else {
            profile.target_game_display_name.clone()
        };

        statuses.push(AppRuntimeStatus {
            app_name: game_display,
            exe_name: profile.target_game_exe.clone(),
            pids: game_pids,
            current_ram_bytes: game_ram_bytes,
            current_ram_mb: bytes_to_mb(game_ram_bytes),
            current_ram_pct: bytes_to_pct(game_ram_bytes, total_ram_bytes),
            budget_ram_bytes: game_budget_bytes,
            budget_ram_mb: bytes_to_mb(game_budget_bytes),
            budget_ram_pct: profile.game_ram_target_pct,
            current_cpu_pct: game_cpu_pct,
            cpu_cap_pct: None,
            status: if game_running {
                AppStatusKind::ProtectedGame
            } else {
                AppStatusKind::Idle
            },
            notes: game_notes,
        });

        // Process each background app rule.
        for rule in &profile.background_apps {
            let matching_procs: Vec<&ProcessInfo> = snap
                .processes
                .iter()
                .filter(|p| rule.matches_process_name(&p.name))
                .collect();

            let raw_budget_bytes = compute_ram_budget_bytes(total_ram_bytes, rule.ram_budget_pct);
            let enforced_limit_bytes = if total_ram_bytes > 512 * MIB {
                raw_budget_bytes.max(MIN_ENFORCED_RAM_BYTES)
            } else {
                raw_budget_bytes
            };

            let current_ram_bytes: u64 = matching_procs.iter().map(|p| p.ram_bytes).sum();
            let current_cpu_pct: f32 = matching_procs.iter().map(|p| p.cpu_pct).sum();
            let all_pids: Vec<u32> = matching_procs.iter().map(|p| p.pid).collect();

            // Hard safety filter: NEVER target anti-cheat protected processes or the target game.
            let mut safe_pids = Vec::new();
            let mut blocked_protected = false;
            for proc in &matching_procs {
                if proc.is_anti_cheat_protected
                    || is_anti_cheat_protected_process(&proc.name)
                    || profile.matches_game_name(&proc.name)
                {
                    blocked_protected = true;
                } else {
                    safe_pids.push(proc.pid);
                }
            }
            safe_pids.sort_unstable();

            let (status, notes) = if !rule.enabled {
                (AppStatusKind::Idle, "Rule disabled".to_string())
            } else if matching_procs.is_empty() {
                (AppStatusKind::Idle, "Not running".to_string())
            } else if blocked_protected && safe_pids.is_empty() {
                if self.enforcement_enabled {
                    self.push_log_dedup(
                        &rule.app_name,
                        LogSeverity::Warning,
                        format!(
                            "Blocked rule for '{}' — matches anti-cheat protected or target game process",
                            rule.exe_name
                        ),
                    );
                }
                (
                    AppStatusKind::ProtectedGame,
                    "Skipped — anti-cheat safety guard".to_string(),
                )
            } else if !self.enforcement_enabled {
                let over_ram = current_ram_bytes > enforced_limit_bytes;
                let over_cpu = current_cpu_pct > rule.cpu_cap_pct;
                let note = if over_ram || over_cpu {
                    "Over budget (enable enforcement to cap)".to_string()
                } else {
                    "Within budget (monitoring)".to_string()
                };
                (AppStatusKind::Idle, note)
            } else {
                self.enforce_background_rule(
                    rule,
                    &safe_pids,
                    enforced_limit_bytes,
                    current_ram_bytes,
                    current_cpu_pct,
                )
            };

            statuses.push(AppRuntimeStatus {
                app_name: rule.app_name.clone(),
                exe_name: rule.exe_name.clone(),
                pids: all_pids,
                current_ram_bytes,
                current_ram_mb: bytes_to_mb(current_ram_bytes),
                current_ram_pct: bytes_to_pct(current_ram_bytes, total_ram_bytes),
                budget_ram_bytes: raw_budget_bytes,
                budget_ram_mb: bytes_to_mb(raw_budget_bytes),
                budget_ram_pct: rule.ram_budget_pct,
                current_cpu_pct,
                cpu_cap_pct: Some(rule.cpu_cap_pct),
                status,
                notes,
            });
        }

        self.snapshot = snap;
        self.app_statuses = statuses;
    }

    fn enforce_background_rule(
        &mut self,
        rule: &AppBudgetRule,
        safe_pids: &[u32],
        ram_limit_bytes: u64,
        current_ram_bytes: u64,
        current_cpu_pct: f32,
    ) -> (AppStatusKind, String) {
        let bg_mask = self.core_partition.background_core_mask;
        let key = LastEnforcedKey {
            pids: safe_pids.to_vec(),
            ram_limit_bytes,
            cpu_cap_tenths: (rule.cpu_cap_pct * 10.0).round() as u32,
            bg_core_mask: bg_mask,
            efficiency_mode: rule.efficiency_mode,
            trim_working_set: rule.trim_working_set,
            pin_to_background_cores: rule.pin_to_background_cores,
        };
        let config_or_pids_changed = self.last_enforced.get(&rule.app_name) != Some(&key);

        match self.backend.apply_background_budget(
            safe_pids,
            &rule.app_name,
            rule,
            ram_limit_bytes,
            bg_mask,
        ) {
            Ok(report) => {
                self.dirty_needs_restore = true;
                self.last_enforced.insert(rule.app_name.clone(), key);

                if config_or_pids_changed {
                    for warning in &report.warnings {
                        self.push_log(LogSeverity::Warning, &rule.app_name, warning.clone());
                    }
                    if !report.pids_succeeded.is_empty() {
                        self.push_log(
                            LogSeverity::Success,
                            &rule.app_name,
                            format!(
                                "Budgeted {} PID(s): RAM cap {:.0} MB ({:.1}%), CPU cap {:.0}%, {}EcoQoS, mask 0x{:X}",
                                report.pids_succeeded.len(),
                                bytes_to_mb(ram_limit_bytes),
                                rule.ram_budget_pct,
                                rule.cpu_cap_pct,
                                if rule.efficiency_mode { "" } else { "no " },
                                bg_mask
                            ),
                        );
                    }
                }

                if report.pids_succeeded.is_empty() && !report.pids_access_denied.is_empty() {
                    (
                        AppStatusKind::AccessDenied,
                        format!(
                            "Access denied for {} PID(s) — run as Administrator if elevated",
                            report.pids_access_denied.len()
                        ),
                    )
                } else if current_ram_bytes > ram_limit_bytes
                    || current_cpu_pct > rule.cpu_cap_pct * 1.05
                {
                    let mut note = format!(
                        "Trimming/throttling ({} PIDs, tail cores {:?})",
                        report.pids_succeeded.len(),
                        self.core_partition.background_cores
                    );
                    if !report.pids_access_denied.is_empty() {
                        note.push_str(&format!(
                            " [{} access denied]",
                            report.pids_access_denied.len()
                        ));
                    }
                    (AppStatusKind::Throttled, note)
                } else {
                    let mut note = format!(
                        "Capped ({} PIDs, {}priority {})",
                        report.pids_succeeded.len(),
                        if rule.efficiency_mode { "EcoQoS, " } else { "" },
                        rule.priority_class.label()
                    );
                    if !report.pids_access_denied.is_empty() {
                        note.push_str(&format!(
                            " [{} access denied]",
                            report.pids_access_denied.len()
                        ));
                    }
                    (AppStatusKind::Enforced, note)
                }
            }
            Err(err) => {
                if config_or_pids_changed {
                    self.push_log(LogSeverity::Error, &rule.app_name, err.clone());
                }
                (AppStatusKind::AccessDenied, err)
            }
        }
    }

    /// Manually enables or disables budget enforcement. Disabling immediately restores all processes.
    pub fn set_enforcement_enabled(&mut self, enabled: bool) {
        if enabled == self.enforcement_enabled {
            return;
        }
        if enabled {
            self.enforcement_enabled = true;
            self.auto_activated = false;
            self.user_suppressed_auto_activate = false;
            let name = self.active_profile().name.clone();
            self.push_log(
                LogSeverity::Success,
                "CoreAlloc",
                format!("Enforcement enabled for profile '{}'", name),
            );
            self.tick();
        } else {
            self.enforcement_enabled = false;
            self.auto_activated = false;
            // Prevent immediate re-activation while the same game session is still running.
            if self.snapshot.active_game_detected.is_some() {
                self.user_suppressed_auto_activate = true;
            }
            self.perform_restore_internal();
            self.tick();
        }
    }

    /// Toggles enforcement on/off and returns the new state.
    pub fn toggle_enforcement(&mut self) -> bool {
        let next = !self.enforcement_enabled;
        self.set_enforcement_enabled(next);
        self.enforcement_enabled
    }

    pub fn is_enforcement_enabled(&self) -> bool {
        self.enforcement_enabled
    }

    pub fn is_auto_activated(&self) -> bool {
        self.auto_activated
    }

    pub fn is_high_performance_power_active(&self) -> bool {
        self.high_performance_power_active
    }

    pub fn backend_name(&self) -> &'static str {
        self.backend.backend_name()
    }

    pub fn profiles(&self) -> &[ResourceProfile] {
        &self.profiles
    }

    pub fn active_profile_index(&self) -> usize {
        self.active_profile_index
    }

    pub fn active_profile(&self) -> &ResourceProfile {
        &self.profiles[self.active_profile_index]
    }

    pub fn active_profile_mut(&mut self) -> &mut ResourceProfile {
        &mut self.profiles[self.active_profile_index]
    }

    /// Switches the active profile. If enforcement is active, clears old caps first before applying the new profile.
    pub fn select_profile(&mut self, index: usize) -> bool {
        if index >= self.profiles.len() {
            return false;
        }
        if index == self.active_profile_index {
            return true;
        }
        let was_enabled = self.enforcement_enabled;
        if was_enabled {
            self.perform_restore_internal();
        }
        self.active_profile_index = index;
        self.user_suppressed_auto_activate = false;
        let name = self.profiles[index].name.clone();
        self.push_log(
            LogSeverity::Info,
            "Profiles",
            format!("Switched active profile to '{}'", name),
        );
        self.tick();
        true
    }

    /// Appends a new profile, selects it, and returns its index.
    pub fn add_profile(&mut self, profile: ResourceProfile) -> usize {
        let name = profile.name.clone();
        self.profiles.push(profile);
        let idx = self.profiles.len() - 1;
        self.select_profile(idx);
        self.push_log(
            LogSeverity::Success,
            "Profiles",
            format!("Added profile '{}'", name),
        );
        idx
    }

    /// Deletes a profile by index (always keeping at least one profile).
    pub fn delete_profile(&mut self, index: usize) -> Result<(), String> {
        if self.profiles.len() <= 1 {
            return Err("Cannot delete the last remaining profile".to_string());
        }
        if index >= self.profiles.len() {
            return Err("Profile index out of bounds".to_string());
        }
        let removed = self.profiles.remove(index);
        if self.active_profile_index >= self.profiles.len() {
            self.active_profile_index = self.profiles.len() - 1;
        }
        self.push_log(
            LogSeverity::Info,
            "Profiles",
            format!("Deleted profile '{}'", removed.name),
        );
        Ok(())
    }

    /// Restores the built-in default presets.
    pub fn reset_presets(&mut self) {
        if self.enforcement_enabled {
            self.perform_restore_internal();
        }
        self.profiles = ResourceProfile::builtin_presets();
        self.active_profile_index = 0;
        self.push_log(
            LogSeverity::Info,
            "Profiles",
            "Reset profiles to built-in defaults".to_string(),
        );
    }

    /// Persists all profiles to the default OS config directory.
    pub fn save_profiles(&mut self) -> Result<PathBuf, String> {
        let store = ProfileStore {
            version: 1,
            active_profile_index: self.active_profile_index,
            profiles: self.profiles.clone(),
        };
        let path = save_default_store(&store)?;
        self.push_log(
            LogSeverity::Success,
            "Storage",
            format!(
                "Saved {} profile(s) to {}",
                self.profiles.len(),
                path.display()
            ),
        );
        Ok(path)
    }

    /// Exports the active profile as pretty-printed JSON.
    pub fn export_active_profile_json(&self) -> Result<String, String> {
        export_profile_json(self.active_profile())
    }

    /// Imports a profile from JSON, appends & selects it, and returns its index.
    pub fn import_profile_json(&mut self, json: &str) -> Result<usize, String> {
        let profile = import_profile_json(json)?;
        Ok(self.add_profile(profile))
    }

    pub fn snapshot(&self) -> &SystemSnapshot {
        &self.snapshot
    }

    pub fn core_partition(&self) -> &CorePartition {
        &self.core_partition
    }

    pub fn app_statuses(&self) -> &[AppRuntimeStatus] {
        &self.app_statuses
    }

    pub fn logs(&self) -> &[EnforcementLogEntry] {
        &self.logs
    }

    pub fn clear_logs(&mut self) {
        self.logs.clear();
    }

    /// Immediately restores all modified OS processes & power plans and turns off enforcement.
    pub fn restore_now(&mut self) {
        self.enforcement_enabled = false;
        self.auto_activated = false;
        if self.snapshot.active_game_detected.is_some() {
            self.user_suppressed_auto_activate = true;
        }
        self.perform_restore_internal();
        self.tick();
    }

    /// Safe idempotent cleanup called on app exit and `Drop`.
    pub fn shutdown_restore(&mut self) {
        self.enforcement_enabled = false;
        self.auto_activated = false;
        if self.dirty_needs_restore || self.high_performance_power_active {
            self.perform_restore_internal();
        }
    }

    fn perform_restore_internal(&mut self) {
        let summary = self.backend.restore_all();
        self.last_enforced.clear();
        self.boosted_game_pids.clear();
        self.high_performance_power_active = false;
        self.dirty_needs_restore = false;

        if summary.is_empty() {
            self.push_log(
                LogSeverity::Info,
                "Restore",
                "All processes and power settings are at normal defaults".to_string(),
            );
        } else {
            for line in summary {
                self.push_log(LogSeverity::Info, "Restore", line);
            }
        }
    }

    fn push_log(&mut self, severity: LogSeverity, app_name: impl Into<String>, message: String) {
        self.logs.push(EnforcementLogEntry {
            timestamp: Utc::now(),
            severity,
            app_name: app_name.into(),
            message,
        });
        if self.logs.len() > MAX_LOG_ENTRIES {
            let overflow = self.logs.len() - MAX_LOG_ENTRIES;
            self.logs.drain(0..overflow);
        }
    }

    fn push_log_dedup(&mut self, app_name: &str, severity: LogSeverity, message: String) {
        if let Some(last) = self.logs.last() {
            if last.app_name == app_name && last.message == message {
                return;
            }
        }
        self.push_log(severity, app_name, message);
    }
}

impl Drop for AllocatorEngine {
    fn drop(&mut self) {
        self.shutdown_restore();
    }
}

fn bytes_to_mb(bytes: u64) -> f64 {
    bytes as f64 / (MIB as f64)
}

fn bytes_to_pct(bytes: u64, total_ram_bytes: u64) -> f32 {
    if total_ram_bytes == 0 {
        return 0.0;
    }
    (bytes as f64 / total_ram_bytes as f64 * 100.0) as f32
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;
    use crate::models::{EnforcementReport, PriorityClass};
    use crate::platform::mock::MockBackend;

    const GIB: u64 = 1024 * 1024 * 1024;

    #[test]
    fn budget_percentage_math_16gb_and_32gb() {
        let ram_16gb = 16 * GIB;
        let ram_32gb = 32 * GIB;

        // 27% of 16 GB = 4.32 GiB
        let val_16 = compute_ram_budget_bytes(ram_16gb, 27.0);
        assert_eq!(val_16, (ram_16gb as f64 * 0.27).round() as u64);

        // 9% of 16 GB = 1.44 GiB
        let bg_16 = compute_ram_budget_bytes(ram_16gb, 9.0);
        assert_eq!(bg_16, (ram_16gb as f64 * 0.09).round() as u64);

        // 27% + 9% + 9% == 45%
        let total_45 = compute_ram_budget_bytes(ram_16gb, 45.0);
        assert!((val_16 + bg_16 + bg_16).abs_diff(total_45) <= 2);

        // 27% of 32 GB
        let val_32 = compute_ram_budget_bytes(ram_32gb, 27.0);
        assert_eq!(val_32, (ram_32gb as f64 * 0.27).round() as u64);

        // Edge cases
        assert_eq!(compute_ram_budget_bytes(0, 27.0), 0);
        assert_eq!(compute_ram_budget_bytes(ram_16gb, -5.0), 0);
        assert_eq!(compute_ram_budget_bytes(ram_16gb, 150.0), ram_16gb);
    }

    #[test]
    fn core_mask_partitioning_for_4_8_16_32_cores() {
        // 4 cores -> 3 game [0,1,2] (0b0111 = 0x7), 1 bg [3] (0b1000 = 0x8)
        let p4 = partition_cores(4, 0);
        assert_eq!(p4.game_cores, vec![0, 1, 2]);
        assert_eq!(p4.background_cores, vec![3]);
        assert_eq!(p4.game_core_mask, 0b0111);
        assert_eq!(p4.background_core_mask, 0b1000);
        assert_eq!(p4.game_core_mask & p4.background_core_mask, 0);

        // 8 cores -> 6 game [0..6], 2 bg [6,7]
        let p8 = partition_cores(8, 0);
        assert_eq!(p8.game_cores, vec![0, 1, 2, 3, 4, 5]);
        assert_eq!(p8.background_cores, vec![6, 7]);
        assert_eq!(p8.game_core_mask, 0b0011_1111);
        assert_eq!(p8.background_core_mask, 0b1100_0000);
        assert_eq!(p8.game_core_mask & p8.background_core_mask, 0);

        // 16 cores -> 12 game [0..12], 4 bg [12..16]
        let p16 = partition_cores(16, 0);
        assert_eq!(p16.game_cores.len(), 12);
        assert_eq!(p16.background_cores, vec![12, 13, 14, 15]);
        assert_eq!(p16.game_core_mask, 0x0FFF);
        assert_eq!(p16.background_core_mask, 0xF000);
        assert_eq!(p16.game_core_mask & p16.background_core_mask, 0);

        // 32 cores -> 24 game [0..24], 8 bg [24..32]
        let p32 = partition_cores(32, 0);
        assert_eq!(p32.game_cores.len(), 24);
        assert_eq!(p32.background_cores.len(), 8);
        assert_eq!(p32.game_core_mask, 0x00FF_FFFF);
        assert_eq!(p32.background_core_mask, 0xFF00_0000);
        assert_eq!(p32.game_core_mask & p32.background_core_mask, 0);

        // Explicit reservation override
        let custom = partition_cores(8, 5);
        assert_eq!(custom.game_cores, vec![0, 1, 2, 3, 4]);
        assert_eq!(custom.background_cores, vec![5, 6, 7]);
    }

    #[test]
    fn anti_cheat_guard_detects_vanguard_eac_battleye_faceit() {
        for exe in [
            "VALORANT-Win64-Shipping.exe",
            "vgc.exe",
            "vgtray.exe",
            "EasyAntiCheat.exe",
            "EasyAntiCheat_EOS.exe",
            "BEService.exe",
            "BEDaisy.sys",
            "FACEITService.exe",
            "C:\\Program Files\\Riot Vanguard\\vgc.exe",
        ] {
            assert!(
                is_anti_cheat_protected_process(exe),
                "expected '{}' to be anti-cheat protected",
                exe
            );
        }

        for safe_bg in ["Spotify.exe", "Discord.exe", "chrome.exe", "obs64.exe"] {
            assert!(
                !is_anti_cheat_protected_process(safe_bg),
                "expected '{}' NOT to be anti-cheat protected",
                safe_bg
            );
        }
    }

    struct SpyState {
        budgeted_pids: Vec<u32>,
        boosted_pids: Vec<u32>,
        restore_calls: usize,
        power_states: Vec<bool>,
    }

    struct SpyBackend {
        state: Arc<Mutex<SpyState>>,
        processes: Vec<ProcessInfo>,
    }

    impl PlatformBackend for SpyBackend {
        fn snapshot(&mut self) -> SystemSnapshot {
            SystemSnapshot {
                total_ram_bytes: 16 * GIB,
                used_ram_bytes: 8 * GIB,
                total_cpu_pct: 40.0,
                logical_cores: 8,
                processes: self.processes.clone(),
                active_game_detected: None,
                is_elevated: true,
                os_name: "SpyOS".to_string(),
                is_demo_mode: true,
            }
        }

        fn apply_background_budget(
            &mut self,
            pids: &[u32],
            app_name: &str,
            _rule: &AppBudgetRule,
            _ram_limit_bytes: u64,
            _bg_core_mask: usize,
        ) -> Result<EnforcementReport, String> {
            self.state
                .lock()
                .unwrap()
                .budgeted_pids
                .extend_from_slice(pids);
            Ok(EnforcementReport {
                app_name: app_name.to_string(),
                pids_targeted: pids.to_vec(),
                pids_succeeded: pids.to_vec(),
                job_object_active: true,
                ..Default::default()
            })
        }

        fn boost_unprotected_game(
            &mut self,
            pid: u32,
            _game_core_mask: usize,
        ) -> Result<String, String> {
            self.state.lock().unwrap().boosted_pids.push(pid);
            Ok(format!("boosted {}", pid))
        }

        fn set_high_performance_power(&mut self, enable: bool) -> Result<String, String> {
            self.state.lock().unwrap().power_states.push(enable);
            Ok(format!("power={}", enable))
        }

        fn restore_all(&mut self) -> Vec<String> {
            self.state.lock().unwrap().restore_calls += 1;
            vec!["restored".to_string()]
        }

        fn is_elevated(&self) -> bool {
            true
        }

        fn backend_name(&self) -> &'static str {
            "SpyBackend"
        }
    }

    #[test]
    fn engine_never_touches_vanguard_or_eac_even_if_configured_in_rules() {
        let spy_state = Arc::new(Mutex::new(SpyState {
            budgeted_pids: Vec::new(),
            boosted_pids: Vec::new(),
            restore_calls: 0,
            power_states: Vec::new(),
        }));

        let processes = vec![
            ProcessInfo {
                pid: 100,
                name: "VALORANT-Win64-Shipping.exe".to_string(),
                ram_bytes: 4 * GIB,
                cpu_pct: 35.0,
                is_anti_cheat_protected: true,
                access_denied: false,
            },
            ProcessInfo {
                pid: 101,
                name: "vgc.exe".to_string(),
                ram_bytes: 128 * MIB,
                cpu_pct: 1.0,
                is_anti_cheat_protected: true,
                access_denied: false,
            },
            ProcessInfo {
                pid: 102,
                name: "EasyAntiCheat_EOS.exe".to_string(),
                ram_bytes: 96 * MIB,
                cpu_pct: 0.5,
                is_anti_cheat_protected: false, // Even if backend forgets to flag it!
                access_denied: false,
            },
            ProcessInfo {
                pid: 200,
                name: "Spotify.exe".to_string(),
                ram_bytes: 2 * GIB,
                cpu_pct: 12.0,
                is_anti_cheat_protected: false,
                access_denied: false,
            },
        ];

        let mut profile = ResourceProfile::builtin_presets().remove(0);
        // Deliberately try to disable safe mode and sneak anti-cheat into background rules.
        profile.anti_cheat_safe_mode = false;
        profile.background_apps.push(AppBudgetRule {
            app_name: "VanguardAttempt".to_string(),
            exe_name: "vgc.exe,EasyAntiCheat_EOS.exe,VALORANT-Win64-Shipping.exe".to_string(),
            enabled: true,
            ram_budget_pct: 2.0,
            cpu_cap_pct: 2.0,
            pin_to_background_cores: true,
            efficiency_mode: true,
            priority_class: PriorityClass::Idle,
            trim_working_set: true,
        });

        let backend = Box::new(SpyBackend {
            state: Arc::clone(&spy_state),
            processes,
        });

        {
            let mut engine = AllocatorEngine::with_backend(backend, vec![profile]);
            engine.tick(); // Auto-activates because Valorant is detected.
            assert!(engine.is_enforcement_enabled());

            let st = spy_state.lock().unwrap();
            assert_eq!(st.budgeted_pids, vec![200]); // ONLY Spotify was touched!
            assert!(st.boosted_pids.is_empty()); // Valorant NEVER boosted even with safe_mode=false!
            assert_eq!(st.power_states, vec![true]);
        } // Drop occurs here -> MUST guarantee restore_all()!

        let st = spy_state.lock().unwrap();
        assert_eq!(st.restore_calls, 1, "Drop must call restore_all()");
    }

    #[test]
    fn demo_simulator_visibly_reduces_spotify_and_discord_ram() {
        let backend = Box::new(MockBackend::new(true));
        let mut engine = AllocatorEngine::with_backend(backend, ResourceProfile::builtin_presets());

        // Turn off auto-activate first to measure unconstrained baseline.
        engine.active_profile_mut().auto_activate_on_game = false;
        engine.tick();
        let baseline_spotify_ram = engine
            .app_statuses()
            .iter()
            .find(|s| s.app_name == "Spotify")
            .unwrap()
            .current_ram_bytes;

        engine.set_enforcement_enabled(true);
        for _ in 0..5 {
            engine.tick();
        }
        let capped_spotify_ram = engine
            .app_statuses()
            .iter()
            .find(|s| s.app_name == "Spotify")
            .unwrap()
            .current_ram_bytes;

        assert!(
            capped_spotify_ram < baseline_spotify_ram,
            "Expected capped Spotify RAM ({}) to drop below baseline ({})",
            capped_spotify_ram,
            baseline_spotify_ram
        );

        engine.restore_now();
        assert!(!engine.is_enforcement_enabled());
    }
}
