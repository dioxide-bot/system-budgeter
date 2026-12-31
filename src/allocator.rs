use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use chrono::Utc;

use crate::models::{
    builtin_ccd_mask_id, format_core_indices_summary, normalize_exe_name, AppBudgetRule,
    AppRuntimeStatus, AppSettings, AppStatusKind, CoreMask, CorePartition, CoreRestrictionMode,
    CpuTopology, EnforcementLogEntry, LogSeverity, PriorityClass, ProcessCoreRule, ProcessInfo,
    ResourceProfile, SystemSnapshot, MASK_ID_ALL_CORES, MASK_ID_BG_CORES, MASK_ID_E_CORES,
    MASK_ID_GAME_CORES, MASK_ID_NO_SMT, MASK_ID_P_CORES,
};
use crate::platform::{create_default_backend, PlatformBackend, TrayStatusUpdate};
use crate::storage::{
    export_profile_json, import_profile_json, load_default_store, save_default_store, ProfileStore,
    CURRENT_STORE_VERSION,
};

const MAX_LOG_ENTRIES: usize = 250;
const MIB: u64 = 1024 * 1024;
const MIN_ENFORCED_RAM_BYTES: u64 = 64 * MIB;

/// Kernel anti-cheat drivers and background anti-cheat services that System Budgeter MUST NEVER
/// open handles to, budget, boost, or apply any CPU Set / Affinity mask to under any circumstances.
pub const ANTI_CHEAT_SERVICE_EXES: &[&str] = &[
    // Riot Vanguard services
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

/// Processes protected by kernel-level anti-cheat drivers (anti-cheat services + protected games).
/// Background budget rules and invasive priority/affinity boosts NEVER touch these processes.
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

/// Returns `true` if `process_name` is a kernel anti-cheat driver or anti-cheat service.
/// These processes are strictly hard-blocked from ALL System Budgeter operations (including CPU Sets).
pub fn is_anti_cheat_service(process_name: &str) -> bool {
    let norm = normalize_exe_name(process_name);
    if norm.is_empty() {
        return false;
    }
    ANTI_CHEAT_SERVICE_EXES.iter().any(|&svc| {
        norm == svc
            || norm.starts_with("easyanticheat")
            || norm.starts_with("battleye")
            || norm.starts_with("faceitservice")
    })
}

/// Returns `true` if any comma-separated executable in `exe_pattern` is a kernel anti-cheat service.
fn is_any_anti_cheat_service(exe_pattern: &str) -> bool {
    exe_pattern
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .any(is_anti_cheat_service)
}

/// Returns `true` if `process_name` matches a kernel anti-cheat service or anti-cheat protected game.
pub fn is_anti_cheat_protected_process(process_name: &str) -> bool {
    let norm = normalize_exe_name(process_name);
    if norm.is_empty() {
        return false;
    }
    is_anti_cheat_service(&norm)
        || ANTI_CHEAT_PROTECTED_EXES
            .iter()
            .any(|&protected| norm == protected || norm.starts_with("valorant"))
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

/// Auto-generates smart built-in `CoreMask`s tailored to the host CPU topology
/// (Intel P/E hybrid cores, AMD Dual-CCD, SMT/Hyper-Threading, plus universal splits).
pub fn generate_builtin_core_masks(
    topology: &CpuTopology,
    partition: &CorePartition,
) -> Vec<CoreMask> {
    let logical_count = topology.logical_count.max(partition.logical_cores).max(1);
    let all_cores: Vec<usize> = if topology.cores.is_empty() {
        (0..logical_count).collect()
    } else {
        topology.all_core_indices()
    };

    let mut masks = vec![
        CoreMask {
            id: MASK_ID_ALL_CORES.to_string(),
            name: "All Cores".to_string(),
            description: format!("All {} logical processors (unrestricted)", all_cores.len()),
            core_indices: all_cores,
            mode: CoreRestrictionMode::None,
            is_builtin: true,
        },
        CoreMask {
            id: MASK_ID_GAME_CORES.to_string(),
            name: "Gaming Split".to_string(),
            description: format!(
                "Primary {} logical cores reserved for the active game",
                partition.game_cores.len()
            ),
            core_indices: partition.game_cores.clone(),
            mode: CoreRestrictionMode::CpuSet,
            is_builtin: true,
        },
        CoreMask {
            id: MASK_ID_BG_CORES.to_string(),
            name: "Background Split".to_string(),
            description: format!(
                "Tail {} logical cores reserved for background apps",
                partition.background_cores.len()
            ),
            core_indices: partition.background_cores.clone(),
            mode: CoreRestrictionMode::CpuSet,
            is_builtin: true,
        },
    ];

    if topology.has_hybrid_cores {
        let p_cores = topology.p_core_indices();
        if !p_cores.is_empty() {
            masks.push(CoreMask {
                id: MASK_ID_P_CORES.to_string(),
                name: "P-Cores Only".to_string(),
                description: format!(
                    "All {} Performance core threads (ideal for games)",
                    p_cores.len()
                ),
                core_indices: p_cores,
                mode: CoreRestrictionMode::CpuSet,
                is_builtin: true,
            });
        }

        let e_cores = topology.e_core_indices();
        if !e_cores.is_empty() {
            masks.push(CoreMask {
                id: MASK_ID_E_CORES.to_string(),
                name: "E-Cores Only".to_string(),
                description: format!(
                    "All {} Efficiency cores (ideal for Spotify, Discord, browsers)",
                    e_cores.len()
                ),
                core_indices: e_cores,
                mode: CoreRestrictionMode::CpuSet,
                is_builtin: true,
            });
        }
    }

    if topology.ccd_count > 1 {
        for ccd in 0..topology.ccd_count {
            let ccd_idx = ccd as u8;
            let ccd_cores = topology.ccd_core_indices(ccd_idx);
            if !ccd_cores.is_empty() {
                masks.push(CoreMask {
                    id: builtin_ccd_mask_id(ccd_idx),
                    name: format!("CCD {}", ccd_idx),
                    description: format!(
                        "{} logical cores sharing Last-Level Cache group {} (minimizes cross-CCD latency)",
                        ccd_cores.len(),
                        ccd_idx
                    ),
                    core_indices: ccd_cores,
                    mode: CoreRestrictionMode::CpuSet,
                    is_builtin: true,
                });
            }
        }
    }

    if topology.has_smt {
        let no_smt = topology.no_smt_core_indices();
        if !no_smt.is_empty() && no_smt.len() < logical_count {
            masks.push(CoreMask {
                id: MASK_ID_NO_SMT.to_string(),
                name: "No-SMT (Physical Cores)".to_string(),
                description: format!(
                    "{} primary physical core threads (skips SMT/Hyper-Threading siblings)",
                    no_smt.len()
                ),
                core_indices: no_smt,
                mode: CoreRestrictionMode::CpuSet,
                is_builtin: true,
            });
        }
    }

    masks
}

#[derive(Clone, Debug, PartialEq)]
struct LastEnforcedKey {
    pids: Vec<u32>,
    ram_limit_bytes: u64,
    cpu_cap_tenths: u32,
    core_indices: Vec<usize>,
    core_mode: CoreRestrictionMode,
    efficiency_mode: bool,
    trim_working_set: bool,
    pin_to_background_cores: bool,
}

#[derive(Clone, Debug, PartialEq)]
struct LastGameMaskKey {
    pids: Vec<u32>,
    core_indices: Vec<usize>,
    core_mode: CoreRestrictionMode,
}

/// Core state machine coordinating profile budgets, CPU Set / Affinity masks, anti-cheat guards,
/// auto-activation, OS enforcement calls, telemetry aggregation, and guaranteed restoration on exit.
pub struct AllocatorEngine {
    backend: Box<dyn PlatformBackend>,
    profiles: Vec<ResourceProfile>,
    active_profile_index: usize,
    cpu_topology: CpuTopology,
    core_masks: Vec<CoreMask>,
    process_core_rules: Vec<ProcessCoreRule>,
    settings: AppSettings,
    enforcement_enabled: bool,
    auto_activated: bool,
    user_suppressed_auto_activate: bool,
    high_performance_power_active: bool,
    snapshot: SystemSnapshot,
    core_partition: CorePartition,
    app_statuses: Vec<AppRuntimeStatus>,
    logs: Vec<EnforcementLogEntry>,
    last_enforced: HashMap<String, LastEnforcedKey>,
    last_game_mask: Option<LastGameMaskKey>,
    applied_process_rule_pids: HashMap<u32, (String, Vec<usize>, CoreRestrictionMode)>,
    boosted_game_pids: HashSet<u32>,
    dirty_needs_restore: bool,
}

impl AllocatorEngine {
    /// Creates a new engine with the default platform backend and persisted (or built-in) profiles,
    /// custom core masks, process core rules, and settings.
    pub fn new(demo_mode: bool) -> Self {
        let store = load_default_store();
        let backend = create_default_backend(demo_mode);
        let mut engine = Self::with_backend_and_full_store(
            backend,
            store.profiles,
            store.core_masks,
            store.process_core_rules,
            store.settings,
        );
        engine.active_profile_index = store
            .active_profile_index
            .min(engine.profiles.len().saturating_sub(1));
        #[cfg(windows)]
        {
            if !demo_mode {
                engine.settings.start_with_windows = engine.backend.is_start_with_windows_enabled();
            }
        }
        engine
    }

    /// Creates an engine with an explicit backend and profile list (ideal for testing).
    pub fn with_backend(backend: Box<dyn PlatformBackend>, profiles: Vec<ResourceProfile>) -> Self {
        Self::with_backend_and_store(backend, profiles, Vec::new(), AppSettings::default())
    }

    /// Creates an engine with an explicit backend, profiles, custom core masks, and settings.
    pub fn with_backend_and_store(
        backend: Box<dyn PlatformBackend>,
        profiles: Vec<ResourceProfile>,
        custom_masks: Vec<CoreMask>,
        settings: AppSettings,
    ) -> Self {
        Self::with_backend_and_full_store(backend, profiles, custom_masks, Vec::new(), settings)
    }

    /// Creates an engine with an explicit backend, profiles, custom core masks,
    /// persistent process core rules, and settings.
    pub fn with_backend_and_full_store(
        backend: Box<dyn PlatformBackend>,
        mut profiles: Vec<ResourceProfile>,
        custom_masks: Vec<CoreMask>,
        process_core_rules: Vec<ProcessCoreRule>,
        mut settings: AppSettings,
    ) -> Self {
        if profiles.is_empty() {
            profiles = ResourceProfile::builtin_presets();
        }
        settings.background_tick_ms = settings.background_tick_ms.clamp(250, 10_000);
        let backend_name = backend.backend_name().to_string();
        let cpu_topology = backend.cpu_topology();
        let logical_cores = cpu_topology.logical_count.max(1);
        let reserved = profiles[0].reserved_game_cores;
        let core_partition = partition_cores(logical_cores, reserved);
        let mut core_masks = generate_builtin_core_masks(&cpu_topology, &core_partition);
        for mut mask in custom_masks {
            if !mask.is_builtin && !mask.id.trim().is_empty() && !mask.name.trim().is_empty() {
                mask.is_builtin = false;
                if !core_masks.iter().any(|existing| existing.id == mask.id) {
                    core_masks.push(mask);
                }
            }
        }

        let mut clean_rules = Vec::new();
        for mut rule in process_core_rules {
            let trimmed = rule.exe_name.trim().to_string();
            if trimmed.is_empty() || is_any_anti_cheat_service(&trimmed) {
                continue;
            }
            rule.exe_name = trimmed;
            rule.core_indices.retain(|&c| c < logical_cores);
            rule.core_indices.sort_unstable();
            rule.core_indices.dedup();
            let norm = normalize_exe_name(&rule.exe_name);
            if !clean_rules
                .iter()
                .any(|r: &ProcessCoreRule| normalize_exe_name(&r.exe_name) == norm)
            {
                clean_rules.push(rule);
            }
        }

        let mut engine = Self {
            backend,
            profiles,
            active_profile_index: 0,
            cpu_topology,
            core_masks,
            process_core_rules: clean_rules,
            settings,
            enforcement_enabled: false,
            auto_activated: false,
            user_suppressed_auto_activate: false,
            high_performance_power_active: false,
            snapshot: SystemSnapshot::default(),
            core_partition,
            app_statuses: Vec::new(),
            logs: Vec::new(),
            last_enforced: HashMap::new(),
            last_game_mask: None,
            applied_process_rule_pids: HashMap::new(),
            boosted_game_pids: HashSet::new(),
            dirty_needs_restore: false,
        };
        engine.push_log(
            LogSeverity::Info,
            crate::branding::APP_NAME,
            format!(
                "Engine v{} initialized with backend: {} ({} logical / {} physical cores)",
                env!("CARGO_PKG_VERSION"),
                backend_name,
                engine.cpu_topology.logical_count,
                engine.cpu_topology.physical_count
            ),
        );
        engine
    }

    /// Synchronizes built-in topology CoreMasks whenever CPU topology or core partition updates,
    /// while preserving all custom user masks and their ordering.
    fn refresh_builtin_masks(&mut self) {
        let fresh_builtins = generate_builtin_core_masks(&self.cpu_topology, &self.core_partition);
        let fresh_ids: HashSet<String> = fresh_builtins.iter().map(|m| m.id.clone()).collect();

        // Update existing built-in masks in place and drop stale built-ins.
        self.core_masks
            .retain(|m| !m.is_builtin || fresh_ids.contains(&m.id));

        for fresh in fresh_builtins {
            if let Some(existing) = self.core_masks.iter_mut().find(|m| m.id == fresh.id) {
                existing.name = fresh.name;
                existing.description = fresh.description;
                existing.core_indices = fresh.core_indices;
                existing.mode = fresh.mode;
                existing.is_builtin = true;
            } else {
                // Insert new built-in mask right before the first custom mask.
                let insert_pos = self
                    .core_masks
                    .iter()
                    .position(|m| !m.is_builtin)
                    .unwrap_or(self.core_masks.len());
                self.core_masks.insert(insert_pos, fresh);
            }
        }
    }

    /// Performs one telemetry & watchdog tick:
    /// 1. Refreshes OS system snapshot, CPU topology, and per-core utilization.
    /// 2. Detects target game and handles auto-activation / auto-restore.
    /// 3. Computes CPU core partition, built-in CoreMasks, and RAM byte budgets.
    /// 4. Applies CPU Set / Affinity core masks and background budgets when enforcement is active
    ///    (never touching anti-cheat services).
    /// 5. Rebuilds live `AppRuntimeStatus` rows for the UI.
    pub fn tick(&mut self) {
        let mut snap = self.backend.snapshot();
        if !snap.cpu_topology.cores.is_empty() {
            self.cpu_topology = snap.cpu_topology.clone();
        } else {
            snap.cpu_topology = self.cpu_topology.clone();
        }
        if snap.logical_cores == 0 {
            snap.logical_cores = self.cpu_topology.logical_count.max(1);
        }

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
            self.user_suppressed_auto_activate = false;
            self.last_game_mask = None;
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
                        "{} exited — restoring all background apps & core masks to normal",
                        profile.target_game_exe
                    ),
                );
                self.enforcement_enabled = false;
                self.auto_activated = false;
                self.perform_restore_internal(true);
            }
        }

        self.core_partition = partition_cores(snap.logical_cores, profile.reserved_game_cores);
        self.refresh_builtin_masks();
        let total_ram_bytes = snap.total_ram_bytes;

        // CPU Set Setter-style persistent per-executable rules apply to newly seen PIDs
        // automatically regardless of whether budget enforcement is engaged.
        let rule_controlled_pids = self.apply_process_core_rules(&snap.processes, &profile);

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

        // Build target game runtime status row + safe CPU Set / unprotected boost.
        let mut statuses = Vec::with_capacity(1 + profile.background_apps.len());
        let game_budget_bytes =
            compute_ram_budget_bytes(total_ram_bytes, profile.game_ram_target_pct);
        let game_pids: Vec<u32> = matching_game_procs.iter().map(|p| p.pid).collect();
        let safe_game_pids: Vec<u32> = matching_game_procs
            .iter()
            .filter(|p| !is_anti_cheat_service(&p.name))
            .map(|p| p.pid)
            .collect();
        let profile_game_pids: Vec<u32> = safe_game_pids
            .iter()
            .copied()
            .filter(|pid| !rule_controlled_pids.contains(pid))
            .collect();
        let game_ram_bytes: u64 = matching_game_procs.iter().map(|p| p.ram_bytes).sum();
        let game_cpu_pct: f32 = matching_game_procs.iter().map(|p| p.cpu_pct).sum();
        let game_is_protected = is_anti_cheat_protected_process(&profile.target_game_exe)
            || matching_game_procs
                .iter()
                .any(|p| p.is_anti_cheat_protected || is_anti_cheat_protected_process(&p.name));

        let game_display = if profile.target_game_display_name.trim().is_empty() {
            profile.target_game_exe.clone()
        } else {
            profile.target_game_display_name.clone()
        };

        let resolved_game_mask = self.resolve_game_core_mask(&profile);
        let matching_game_process_rule = self.find_enabled_process_rule(&profile.target_game_exe);
        let mut game_applied_mask_label: Option<String> = None;
        let mut game_applied_mode = CoreRestrictionMode::None;

        let game_notes = if !game_running {
            format!("Waiting for {}", profile.target_game_exe)
        } else if !self.enforcement_enabled {
            if let Some((rule_label, rule_cores, _)) = matching_game_process_rule {
                if self.settings.allow_cpu_set_on_games {
                    game_applied_mask_label = Some(rule_label.clone());
                    game_applied_mode = CoreRestrictionMode::CpuSet;
                    format!(
                        "Process rule active: CPU Set {} ({} cores) • budget paused",
                        rule_label,
                        rule_cores.len()
                    )
                } else {
                    "Detected (enforcement paused)".to_string()
                }
            } else {
                "Detected (enforcement paused)".to_string()
            }
        } else if safe_game_pids.is_empty() {
            "Anti-cheat service (hard-blocked from handle access)".to_string()
        } else {
            // Evaluate CoreMask application for the target game:
            // Allowed when (!anti_cheat_safe_mode && !game_is_protected)
            // OR (allow_cpu_set_on_games && mode == CpuSet).
            let mut note_parts: Vec<String> = Vec::new();
            if let Some((rule_label, rule_cores, _)) = matching_game_process_rule {
                if self.settings.allow_cpu_set_on_games && profile_game_pids.is_empty() {
                    game_applied_mask_label = Some(rule_label.clone());
                    game_applied_mode = CoreRestrictionMode::CpuSet;
                    note_parts.push(format!(
                        "CPU Set: {} ({} cores)",
                        rule_label,
                        rule_cores.len()
                    ));
                }
            }
            if !profile_game_pids.is_empty() {
                if let Some((mask_name, mask_cores, mask_mode)) = resolved_game_mask {
                    let can_apply_cpuset = mask_mode == CoreRestrictionMode::CpuSet
                        && self.settings.allow_cpu_set_on_games;
                    let can_apply_affinity = mask_mode == CoreRestrictionMode::Affinity
                        && !profile.anti_cheat_safe_mode
                        && !game_is_protected;

                    if (can_apply_cpuset || can_apply_affinity) && !mask_cores.is_empty() {
                        let key = LastGameMaskKey {
                            pids: profile_game_pids.clone(),
                            core_indices: mask_cores.clone(),
                            core_mode: mask_mode,
                        };
                        let changed = self.last_game_mask.as_ref() != Some(&key);
                        if changed {
                            match self.backend.apply_core_mask(
                                &profile_game_pids,
                                &game_display,
                                &mask_cores,
                                mask_mode,
                                true,
                            ) {
                                Ok(msg) => {
                                    self.last_game_mask = Some(key);
                                    self.dirty_needs_restore = true;
                                    self.push_log(LogSeverity::Success, &game_display, msg);
                                }
                                Err(err) => {
                                    self.last_game_mask = Some(key);
                                    self.push_log_dedup(&game_display, LogSeverity::Warning, err);
                                }
                            }
                        }
                        game_applied_mask_label = Some(mask_name.clone());
                        game_applied_mode = mask_mode;
                        note_parts.push(format!(
                            "{}: {} ({} cores)",
                            mask_mode.short_label(),
                            mask_name,
                            mask_cores.len()
                        ));
                    } else if mask_mode == CoreRestrictionMode::Affinity
                        && (profile.anti_cheat_safe_mode || game_is_protected)
                    {
                        note_parts.push(
                            "Hard Affinity blocked by Anti-Cheat Safe Mode (use CPU Set)"
                                .to_string(),
                        );
                    }
                }
            }

            // Optional priority boost when safe mode is explicitly OFF on unprotected games.
            if !profile.anti_cheat_safe_mode && !game_is_protected {
                let primary_pid = safe_game_pids[0];
                if !self.boosted_game_pids.contains(&primary_pid) {
                    // Pass 0 if a CoreMask is already managing core selection so boost doesn't conflict.
                    let boost_mask = if game_applied_mask_label.is_some() {
                        0
                    } else {
                        self.core_partition.game_core_mask
                    };
                    match self.backend.boost_unprotected_game(primary_pid, boost_mask) {
                        Ok(msg) => {
                            self.boosted_game_pids.insert(primary_pid);
                            self.dirty_needs_restore = true;
                            self.push_log(LogSeverity::Success, &game_display, msg);
                        }
                        Err(err) => {
                            self.push_log(LogSeverity::Warning, &game_display, err);
                        }
                    }
                }
                if note_parts.is_empty() {
                    note_parts.push(format!(
                        "Boosted on cores 0..{}",
                        self.core_partition.game_cores.len()
                    ));
                } else {
                    note_parts.push("Priority boosted".to_string());
                }
            } else if note_parts.is_empty() {
                if !profile.anti_cheat_safe_mode && game_is_protected {
                    note_parts
                        .push("Anti-cheat protected (background isolation active)".to_string());
                } else {
                    note_parts
                        .push("Anti-Cheat Safe Mode — game process never touched".to_string());
                }
            }

            note_parts.join(" • ")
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
            applied_core_mask_label: game_applied_mask_label,
            applied_core_mode: game_applied_mode,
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

            // Hard safety filter: NEVER target anti-cheat protected processes, anti-cheat services,
            // or the target game via a background rule.
            let mut safe_pids = Vec::new();
            let mut blocked_protected = false;
            for proc in &matching_procs {
                if proc.is_anti_cheat_protected
                    || is_anti_cheat_protected_process(&proc.name)
                    || is_anti_cheat_service(&proc.name)
                    || profile.matches_game_name(&proc.name)
                {
                    blocked_protected = true;
                } else {
                    safe_pids.push(proc.pid);
                }
            }
            safe_pids.sort_unstable();

            let (resolved_label, resolved_cores, resolved_mode) = self.resolve_rule_core_mask(rule);
            let mask_eligible_pids: Vec<u32> = safe_pids
                .iter()
                .copied()
                .filter(|pid| !rule_controlled_pids.contains(pid))
                .collect();

            let (status, notes, applied_label, applied_mode) = if !rule.enabled {
                (
                    AppStatusKind::Idle,
                    "Rule disabled".to_string(),
                    None,
                    CoreRestrictionMode::None,
                )
            } else if matching_procs.is_empty() {
                (
                    AppStatusKind::Idle,
                    "Not running".to_string(),
                    resolved_label,
                    resolved_mode,
                )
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
                    None,
                    CoreRestrictionMode::None,
                )
            } else if !self.enforcement_enabled {
                let over_ram = current_ram_bytes > enforced_limit_bytes;
                let over_cpu = current_cpu_pct > rule.cpu_cap_pct;
                let note = if over_ram || over_cpu {
                    "Over budget (enable enforcement to cap)".to_string()
                } else {
                    "Within budget (monitoring)".to_string()
                };
                (AppStatusKind::Idle, note, resolved_label, resolved_mode)
            } else {
                let (st, note) = self.enforce_background_rule(
                    rule,
                    &safe_pids,
                    &mask_eligible_pids,
                    enforced_limit_bytes,
                    current_ram_bytes,
                    current_cpu_pct,
                    resolved_label.as_deref(),
                    &resolved_cores,
                    resolved_mode,
                );
                (st, note, resolved_label, resolved_mode)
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
                applied_core_mask_label: applied_label,
                applied_core_mode: applied_mode,
            });
        }

        self.snapshot = snap;
        self.app_statuses = statuses;
    }

    fn sanitize_core_indices(&self, mut cores: Vec<usize>) -> Vec<usize> {
        let max_cores = self.cpu_topology.logical_count.max(1);
        cores.retain(|&c| c < max_cores);
        cores.sort_unstable();
        cores.dedup();
        cores
    }

    fn find_enabled_process_rule(
        &self,
        exe_name: &str,
    ) -> Option<(String, Vec<usize>, CoreRestrictionMode)> {
        if is_anti_cheat_service(exe_name) {
            return None;
        }
        for rule in &self.process_core_rules {
            if !rule.enabled
                || rule.mode == CoreRestrictionMode::None
                || rule.core_indices.is_empty()
            {
                continue;
            }
            if rule.matches_process_name(exe_name) {
                let cores = self.sanitize_core_indices(rule.core_indices.clone());
                if !cores.is_empty() {
                    return Some((
                        format!("Rule: {}", format_core_indices_summary(&cores)),
                        cores,
                        rule.mode,
                    ));
                }
            }
        }
        None
    }

    /// Applies enabled persistent `ProcessCoreRule`s to every newly seen matching PID
    /// (once per PID, not every tick), regardless of whether budget enforcement is active.
    /// Returns the set of currently-running PIDs governed by an enabled `ProcessCoreRule`.
    fn apply_process_core_rules(
        &mut self,
        processes: &[ProcessInfo],
        profile: &ResourceProfile,
    ) -> HashSet<u32> {
        let live_pids: HashSet<u32> = processes.iter().map(|p| p.pid).collect();
        self.applied_process_rule_pids
            .retain(|pid, _| live_pids.contains(pid));

        let mut controlled = HashSet::new();
        if self.process_core_rules.is_empty() {
            return controlled;
        }

        for proc in processes {
            if is_anti_cheat_service(&proc.name) {
                continue;
            }
            let matched = self.process_core_rules.iter().find(|r| {
                r.enabled
                    && r.mode != CoreRestrictionMode::None
                    && !r.core_indices.is_empty()
                    && r.matches_process_name(&proc.name)
            });
            let Some(rule) = matched.cloned() else {
                continue;
            };

            let cores = self.sanitize_core_indices(rule.core_indices);
            if cores.is_empty() {
                continue;
            }

            let is_game = profile.matches_game_name(&proc.name)
                || proc.is_anti_cheat_protected
                || is_anti_cheat_protected_process(&proc.name);
            let effective_mode = if is_game {
                CoreRestrictionMode::CpuSet
            } else {
                rule.mode
            };
            if is_game && !self.settings.allow_cpu_set_on_games {
                continue;
            }

            controlled.insert(proc.pid);

            let desired = (
                normalize_exe_name(&proc.name),
                cores.clone(),
                effective_mode,
            );
            if self.applied_process_rule_pids.get(&proc.pid) == Some(&desired) {
                continue;
            }

            match self.backend.apply_core_mask(
                &[proc.pid],
                &proc.name,
                &cores,
                effective_mode,
                is_game,
            ) {
                Ok(msg) => {
                    self.applied_process_rule_pids.insert(proc.pid, desired);
                    self.dirty_needs_restore = true;
                    self.push_log(LogSeverity::Success, &proc.name, msg);
                }
                Err(err) => {
                    self.applied_process_rule_pids.insert(proc.pid, desired);
                    self.push_log_dedup(&proc.name, LogSeverity::Warning, err);
                }
            }
        }

        controlled
    }

    fn resolve_game_core_mask(
        &self,
        profile: &ResourceProfile,
    ) -> Option<(String, Vec<usize>, CoreRestrictionMode)> {
        if profile.game_core_mode == CoreRestrictionMode::None {
            return None;
        }
        if !profile.game_custom_core_indices.is_empty() {
            let cores = self.sanitize_core_indices(profile.game_custom_core_indices.clone());
            if !cores.is_empty() {
                return Some((
                    format!("Custom: {}", format_core_indices_summary(&cores)),
                    cores,
                    profile.game_core_mode,
                ));
            }
        }
        let mask_id = profile.game_core_mask_id.as_deref()?;
        if mask_id == MASK_ID_ALL_CORES {
            return None;
        }
        let mask = self.get_core_mask(mask_id)?;
        if mask.core_indices.is_empty() {
            return None;
        }
        Some((
            mask.name.clone(),
            mask.core_indices.clone(),
            profile.game_core_mode,
        ))
    }

    fn resolve_rule_core_mask(
        &self,
        rule: &AppBudgetRule,
    ) -> (Option<String>, Vec<usize>, CoreRestrictionMode) {
        if rule.core_mode == CoreRestrictionMode::None {
            return (None, Vec::new(), CoreRestrictionMode::None);
        }
        if !rule.custom_core_indices.is_empty() {
            let cores = self.sanitize_core_indices(rule.custom_core_indices.clone());
            if !cores.is_empty() {
                return (
                    Some(format!("Custom: {}", format_core_indices_summary(&cores))),
                    cores,
                    rule.core_mode,
                );
            }
        }
        if let Some(mask_id) = rule.core_mask_id.as_deref() {
            if mask_id == MASK_ID_ALL_CORES {
                return (
                    Some("All Cores".to_string()),
                    Vec::new(),
                    CoreRestrictionMode::None,
                );
            }
            if let Some(mask) = self.get_core_mask(mask_id) {
                if !mask.core_indices.is_empty() {
                    return (
                        Some(mask.name.clone()),
                        mask.core_indices.clone(),
                        rule.core_mode,
                    );
                }
            }
        }
        if rule.pin_to_background_cores && !self.core_partition.background_cores.is_empty() {
            return (
                Some("Background Split".to_string()),
                self.core_partition.background_cores.clone(),
                rule.core_mode,
            );
        }
        (None, Vec::new(), CoreRestrictionMode::None)
    }

    #[allow(clippy::too_many_arguments)]
    fn enforce_background_rule(
        &mut self,
        rule: &AppBudgetRule,
        safe_pids: &[u32],
        mask_eligible_pids: &[u32],
        ram_limit_bytes: u64,
        current_ram_bytes: u64,
        current_cpu_pct: f32,
        mask_label: Option<&str>,
        core_indices: &[usize],
        core_mode: CoreRestrictionMode,
    ) -> (AppStatusKind, String) {
        let key = LastEnforcedKey {
            pids: safe_pids.to_vec(),
            ram_limit_bytes,
            cpu_cap_tenths: (rule.cpu_cap_pct * 10.0).round() as u32,
            core_indices: core_indices.to_vec(),
            core_mode,
            efficiency_mode: rule.efficiency_mode,
            trim_working_set: rule.trim_working_set,
            pin_to_background_cores: rule.pin_to_background_cores,
        };
        let config_or_pids_changed = self.last_enforced.get(&rule.app_name) != Some(&key);

        // Apply or clear CPU Set / Hard Affinity core mask via the dedicated backend method,
        // skipping any PIDs already governed by an enabled standalone `ProcessCoreRule`.
        if config_or_pids_changed && !mask_eligible_pids.is_empty() {
            if core_mode != CoreRestrictionMode::None && !core_indices.is_empty() {
                match self.backend.apply_core_mask(
                    mask_eligible_pids,
                    &rule.app_name,
                    core_indices,
                    core_mode,
                    false,
                ) {
                    Ok(msg) => {
                        self.dirty_needs_restore = true;
                        self.push_log(LogSeverity::Info, &rule.app_name, msg);
                    }
                    Err(err) => {
                        self.push_log(LogSeverity::Warning, &rule.app_name, err);
                    }
                }
            } else {
                let _ = self.backend.clear_core_mask(mask_eligible_pids);
            }
        }

        match self
            .backend
            .apply_background_budget(safe_pids, &rule.app_name, rule, ram_limit_bytes)
        {
            Ok(report) => {
                self.dirty_needs_restore = true;
                self.last_enforced.insert(rule.app_name.clone(), key);

                if config_or_pids_changed {
                    for warning in &report.warnings {
                        self.push_log(LogSeverity::Warning, &rule.app_name, warning.clone());
                    }
                    if !report.pids_succeeded.is_empty() {
                        let core_desc = match (mask_label, core_mode) {
                            (Some(lbl), m) if m != CoreRestrictionMode::None => {
                                format!(", {} '{}'", m.short_label(), lbl)
                            }
                            _ => String::new(),
                        };
                        self.push_log(
                            LogSeverity::Success,
                            &rule.app_name,
                            format!(
                                "Budgeted {} PID(s): RAM cap {:.0} MB ({:.1}%), CPU cap {:.0}%, {}EcoQoS{}",
                                report.pids_succeeded.len(),
                                bytes_to_mb(ram_limit_bytes),
                                rule.ram_budget_pct,
                                rule.cpu_cap_pct,
                                if rule.efficiency_mode { "" } else { "no " },
                                core_desc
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
                    let mask_tag = mask_label
                        .map(|l| format!("{} {}", core_mode.short_label(), l))
                        .unwrap_or_else(|| "unrestricted cores".to_string());
                    let mut note = format!(
                        "Trimming/throttling ({} PIDs, {})",
                        report.pids_succeeded.len(),
                        mask_tag
                    );
                    if !report.pids_access_denied.is_empty() {
                        note.push_str(&format!(
                            " [{} access denied]",
                            report.pids_access_denied.len()
                        ));
                    }
                    (AppStatusKind::Throttled, note)
                } else {
                    let mask_tag = match (mask_label, core_mode) {
                        (Some(l), m) if m != CoreRestrictionMode::None => {
                            format!(", {}: {}", m.short_label(), l)
                        }
                        _ => String::new(),
                    };
                    let mut note = format!(
                        "Capped ({} PIDs, {}priority {}{})",
                        report.pids_succeeded.len(),
                        if rule.efficiency_mode { "EcoQoS, " } else { "" },
                        rule.priority_class.label(),
                        mask_tag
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
                crate::branding::APP_NAME,
                format!("Enforcement enabled for profile '{}'", name),
            );
            self.tick();
        } else {
            self.enforcement_enabled = false;
            self.auto_activated = false;
            if self.snapshot.active_game_detected.is_some() {
                self.user_suppressed_auto_activate = true;
            }
            self.perform_restore_internal(true);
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

    pub fn cpu_topology(&self) -> &CpuTopology {
        &self.cpu_topology
    }

    pub fn core_masks(&self) -> &[CoreMask] {
        &self.core_masks
    }

    pub fn get_core_mask(&self, id: &str) -> Option<&CoreMask> {
        self.core_masks.iter().find(|m| m.id == id)
    }

    /// Creates or updates a user-defined `CoreMask`. Built-in masks cannot be overwritten.
    pub fn upsert_core_mask(&mut self, mut mask: CoreMask) -> Result<(), String> {
        let trimmed_name = mask.name.trim().to_string();
        if trimmed_name.is_empty() {
            return Err("Core mask name cannot be empty".to_string());
        }
        mask.name = trimmed_name;

        if mask.id.trim().is_empty() {
            let slug: String = mask
                .name
                .to_ascii_lowercase()
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
                .collect();
            mask.id = format!("custom_{}", slug);
        }

        if let Some(existing) = self.core_masks.iter().find(|m| m.id == mask.id) {
            if existing.is_builtin {
                return Err(format!(
                    "Built-in core mask '{}' cannot be overwritten; create a custom copy instead",
                    existing.name
                ));
            }
        }

        let max_cores = self.cpu_topology.logical_count.max(1);
        mask.core_indices.retain(|&idx| idx < max_cores);
        mask.core_indices.sort_unstable();
        mask.core_indices.dedup();
        mask.is_builtin = false;

        let name = mask.name.clone();
        let count = mask.core_indices.len();
        if let Some(existing) = self.core_masks.iter_mut().find(|m| m.id == mask.id) {
            *existing = mask;
            self.push_log(
                LogSeverity::Info,
                "CoreMasks",
                format!("Updated custom core mask '{}' ({} cores)", name, count),
            );
        } else {
            self.core_masks.push(mask);
            self.push_log(
                LogSeverity::Success,
                "CoreMasks",
                format!("Created custom core mask '{}' ({} cores)", name, count),
            );
        }

        self.last_enforced.clear();
        self.last_game_mask = None;
        Ok(())
    }

    /// Deletes a custom `CoreMask` by ID and clears any profile/rule references to it.
    pub fn delete_core_mask(&mut self, id: &str) -> Result<(), String> {
        let Some(pos) = self.core_masks.iter().position(|m| m.id == id) else {
            return Err(format!("Core mask '{}' not found", id));
        };
        if self.core_masks[pos].is_builtin {
            return Err(format!(
                "Built-in core mask '{}' cannot be deleted",
                self.core_masks[pos].name
            ));
        }

        let removed = self.core_masks.remove(pos);
        for profile in &mut self.profiles {
            if profile.game_core_mask_id.as_deref() == Some(id) {
                profile.game_core_mask_id = None;
            }
            for rule in &mut profile.background_apps {
                if rule.core_mask_id.as_deref() == Some(id) {
                    rule.core_mask_id = None;
                }
            }
        }
        self.last_enforced.clear();
        self.last_game_mask = None;
        self.push_log(
            LogSeverity::Info,
            "CoreMasks",
            format!("Deleted custom core mask '{}'", removed.name),
        );
        Ok(())
    }

    /// Reorders a `CoreMask` within `core_masks()` by `delta` (`-1` up, `+1` down).
    pub fn move_core_mask(&mut self, index: usize, delta: isize) -> bool {
        if index >= self.core_masks.len() || delta == 0 {
            return false;
        }
        let target = index as isize + delta;
        if target < 0 || (target as usize) >= self.core_masks.len() {
            return false;
        }
        let item = self.core_masks.remove(index);
        self.core_masks.insert(target as usize, item);
        true
    }

    /// Assigns (or clears) the named `CoreMask` and `CoreRestrictionMode` for the active profile's target game.
    /// Clears any custom per-core override so the named mask takes effect.
    pub fn assign_game_core_mask(&mut self, mask_id: Option<String>, mode: CoreRestrictionMode) {
        let game_name = self.active_profile().target_game_display_name.clone();
        {
            let profile = self.active_profile_mut();
            profile.game_core_mask_id = mask_id.clone();
            profile.game_core_mode = mode;
            profile.game_custom_core_indices.clear();
        }
        self.last_game_mask = None;

        if mask_id.is_none() || mode == CoreRestrictionMode::None {
            let game_pids: Vec<u32> = self
                .snapshot
                .processes
                .iter()
                .filter(|p| {
                    self.active_profile().matches_game_name(&p.name)
                        && !is_anti_cheat_service(&p.name)
                })
                .map(|p| p.pid)
                .collect();
            if !game_pids.is_empty() {
                let _ = self.backend.clear_core_mask(&game_pids);
            }
        }

        self.push_log(
            LogSeverity::Info,
            &game_name,
            format!(
                "Assigned game core mask {:?} (mode: {})",
                mask_id.as_deref().unwrap_or("None"),
                mode.label()
            ),
        );
    }

    /// Assigns (or clears) the named `CoreMask` and `CoreRestrictionMode` for an existing background app rule.
    /// Clears any custom per-core override so the named mask takes effect.
    pub fn assign_app_core_mask(
        &mut self,
        exe_name: &str,
        mask_id: Option<String>,
        mode: CoreRestrictionMode,
    ) {
        let target_norm = normalize_exe_name(exe_name);
        let mut updated_name: Option<String> = None;
        for rule in &mut self.active_profile_mut().background_apps {
            if rule.matches_process_name(exe_name)
                || normalize_exe_name(&rule.exe_name) == target_norm
            {
                rule.core_mask_id = mask_id.clone();
                rule.core_mode = mode;
                rule.custom_core_indices.clear();
                if mode == CoreRestrictionMode::None {
                    rule.pin_to_background_cores = false;
                } else if mask_id.is_some() {
                    rule.pin_to_background_cores = true;
                }
                updated_name = Some(rule.app_name.clone());
                break;
            }
        }
        if let Some(app_name) = updated_name {
            self.last_enforced.remove(&app_name);
            self.push_log(
                LogSeverity::Info,
                &app_name,
                format!(
                    "Assigned core mask {:?} (mode: {})",
                    mask_id.as_deref().unwrap_or("Auto Background Split"),
                    mode.label()
                ),
            );
        }
    }

    /// Sets explicit custom logical cores for a managed background app (or target game if `exe` matches it).
    /// Passing an empty `cores` vec clears the custom override and restores fallback to `core_mask_id`.
    pub fn set_app_custom_cores(
        &mut self,
        exe: &str,
        cores: Vec<usize>,
        mode: CoreRestrictionMode,
    ) {
        if is_any_anti_cheat_service(exe) {
            self.push_log(
                LogSeverity::Warning,
                exe,
                "Blocked custom core selection — kernel anti-cheat service is hard-protected"
                    .to_string(),
            );
            return;
        }

        if self.active_profile().matches_game_name(exe) {
            self.set_game_custom_cores(cores, mode);
            return;
        }

        let clean_cores = self.sanitize_core_indices(cores);
        let target_norm = normalize_exe_name(exe);
        let mut updated_name: Option<String> = None;
        let mut should_clear_running = false;

        for rule in &mut self.active_profile_mut().background_apps {
            if rule.matches_process_name(exe) || normalize_exe_name(&rule.exe_name) == target_norm {
                rule.custom_core_indices = clean_cores.clone();
                rule.core_mode = mode;
                if mode == CoreRestrictionMode::None {
                    rule.pin_to_background_cores = false;
                    should_clear_running = true;
                } else if !clean_cores.is_empty() {
                    rule.pin_to_background_cores = true;
                } else if rule.core_mask_id.is_none() && !rule.pin_to_background_cores {
                    should_clear_running = true;
                }
                updated_name = Some(rule.app_name.clone());
                break;
            }
        }

        if let Some(app_name) = updated_name {
            self.last_enforced.remove(&app_name);
            if should_clear_running {
                let matching_pids: Vec<u32> = self
                    .snapshot
                    .processes
                    .iter()
                    .filter(|p| {
                        normalize_exe_name(&p.name) == target_norm
                            && !is_anti_cheat_service(&p.name)
                    })
                    .map(|p| p.pid)
                    .collect();
                if !matching_pids.is_empty() {
                    let _ = self.backend.clear_core_mask(&matching_pids);
                }
            }
            if clean_cores.is_empty() {
                self.push_log(
                    LogSeverity::Info,
                    &app_name,
                    format!(
                        "Cleared custom cores (mode: {}, using named mask/default)",
                        mode.label()
                    ),
                );
            } else {
                self.push_log(
                    LogSeverity::Info,
                    &app_name,
                    format!(
                        "Set custom cores {} (mode: {})",
                        format_core_indices_summary(&clean_cores),
                        mode.label()
                    ),
                );
            }
            if self.enforcement_enabled {
                self.tick();
            }
        }
    }

    /// Sets explicit custom logical cores for the active profile's target game.
    /// Games only permit `CpuSet` (or `None` to clear); `Affinity` is safely coerced to `CpuSet`.
    /// Passing an empty `cores` vec clears the custom override and restores fallback to `game_core_mask_id`.
    pub fn set_game_custom_cores(&mut self, cores: Vec<usize>, mode: CoreRestrictionMode) {
        let game_exe = self.active_profile().target_game_exe.clone();
        if is_any_anti_cheat_service(&game_exe) {
            self.push_log(
                LogSeverity::Warning,
                &game_exe,
                "Blocked custom game cores — target matches kernel anti-cheat service".to_string(),
            );
            return;
        }

        let clean_cores = self.sanitize_core_indices(cores);
        let effective_mode = match mode {
            CoreRestrictionMode::Affinity => CoreRestrictionMode::CpuSet,
            other => other,
        };
        let game_name = self.active_profile().target_game_display_name.clone();
        let should_clear = {
            let profile = self.active_profile_mut();
            profile.game_custom_core_indices = clean_cores.clone();
            profile.game_core_mode = effective_mode;
            effective_mode == CoreRestrictionMode::None
                || (clean_cores.is_empty() && profile.game_core_mask_id.is_none())
        };
        self.last_game_mask = None;

        if should_clear {
            let game_pids: Vec<u32> = self
                .snapshot
                .processes
                .iter()
                .filter(|p| {
                    self.active_profile().matches_game_name(&p.name)
                        && !is_anti_cheat_service(&p.name)
                })
                .map(|p| p.pid)
                .collect();
            if !game_pids.is_empty() {
                let _ = self.backend.clear_core_mask(&game_pids);
            }
        }

        if clean_cores.is_empty() {
            self.push_log(
                LogSeverity::Info,
                &game_name,
                format!(
                    "Cleared custom game cores (mode: {}, using named mask)",
                    effective_mode.label()
                ),
            );
        } else {
            self.push_log(
                LogSeverity::Info,
                &game_name,
                format!(
                    "Set custom game cores {} (mode: {})",
                    format_core_indices_summary(&clean_cores),
                    effective_mode.label()
                ),
            );
        }

        if self.enforcement_enabled {
            self.tick();
        }
    }

    /// Returns all persistent CPU Set Setter-style per-executable core rules.
    pub fn process_core_rules(&self) -> &[ProcessCoreRule] {
        &self.process_core_rules
    }

    /// Creates or updates a persistent `ProcessCoreRule` (matched case-insensitively by `exe_name`).
    /// Hard-blocks anti-cheat services; coerces game processes to `CpuSet` mode.
    /// Immediately applies (or clears when disabled) on currently running matching PIDs.
    pub fn upsert_process_core_rule(&mut self, mut rule: ProcessCoreRule) {
        rule.exe_name = rule.exe_name.trim().to_string();
        if rule.exe_name.is_empty() {
            return;
        }
        if is_any_anti_cheat_service(&rule.exe_name) {
            self.push_log(
                LogSeverity::Warning,
                &rule.exe_name,
                "Blocked process core rule — kernel anti-cheat service is hard-protected"
                    .to_string(),
            );
            return;
        }

        rule.core_indices = self.sanitize_core_indices(rule.core_indices);

        let is_game_rule = self.active_profile().matches_game_name(&rule.exe_name)
            || is_anti_cheat_protected_process(&rule.exe_name);
        if is_game_rule && rule.mode == CoreRestrictionMode::Affinity {
            rule.mode = CoreRestrictionMode::CpuSet;
        }

        let target_norm = normalize_exe_name(&rule.exe_name);
        let summary = format_core_indices_summary(&rule.core_indices);
        let log_exe = rule.exe_name.clone();
        let rule_enabled = rule.enabled;
        let rule_mode = rule.mode;
        let rule_has_cores = !rule.core_indices.is_empty();

        if let Some(existing) = self
            .process_core_rules
            .iter_mut()
            .find(|r| normalize_exe_name(&r.exe_name) == target_norm)
        {
            *existing = rule;
        } else {
            self.process_core_rules.push(rule);
        }

        // Invalidate per-PID tracking for any running PIDs matching this rule.
        let matching_pids: Vec<u32> = self
            .snapshot
            .processes
            .iter()
            .filter(|p| {
                normalize_exe_name(&p.name) == target_norm && !is_anti_cheat_service(&p.name)
            })
            .map(|p| p.pid)
            .collect();
        for &pid in &matching_pids {
            self.applied_process_rule_pids.remove(&pid);
        }

        if !rule_enabled || rule_mode == CoreRestrictionMode::None || !rule_has_cores {
            if !matching_pids.is_empty() {
                let _ = self.backend.clear_core_mask(&matching_pids);
            }
            self.push_log(
                LogSeverity::Info,
                &log_exe,
                format!(
                    "Saved process core rule ({}, {}, {})",
                    summary,
                    rule_mode.label(),
                    if rule_enabled { "enabled" } else { "disabled" }
                ),
            );
        } else {
            self.push_log(
                LogSeverity::Success,
                &log_exe,
                format!(
                    "Saved process core rule: {} ({})",
                    summary,
                    rule_mode.label()
                ),
            );
            let processes = self.snapshot.processes.clone();
            let profile = self.active_profile().clone();
            let _ = self.apply_process_core_rules(&processes, &profile);
        }
    }

    /// Removes a persistent `ProcessCoreRule` matching `exe` and clears masks on its running PIDs.
    pub fn remove_process_core_rule(&mut self, exe: &str) {
        let target_norm = normalize_exe_name(exe);
        if target_norm.is_empty() {
            return;
        }
        let before = self.process_core_rules.len();
        self.process_core_rules.retain(|r| {
            normalize_exe_name(&r.exe_name) != target_norm && !r.matches_process_name(exe)
        });

        let matching_pids: Vec<u32> = self
            .snapshot
            .processes
            .iter()
            .filter(|p| {
                normalize_exe_name(&p.name) == target_norm && !is_anti_cheat_service(&p.name)
            })
            .map(|p| p.pid)
            .collect();
        for &pid in &matching_pids {
            self.applied_process_rule_pids.remove(&pid);
        }
        if !matching_pids.is_empty() {
            let _ = self.backend.clear_core_mask(&matching_pids);
        }
        if self.process_core_rules.len() != before {
            self.push_log(
                LogSeverity::Info,
                exe,
                format!("Removed persistent process core rule for '{}'", exe),
            );
        }
    }

    /// Returns the effective logical core indices currently configured for `exe`, if any.
    /// Precedence: enabled `ProcessCoreRule` -> active profile target game -> active profile background rule.
    /// Returns `None` for unrestricted processes or hard-blocked anti-cheat services.
    pub fn effective_core_indices_for(&self, exe: &str) -> Option<Vec<usize>> {
        if is_anti_cheat_service(exe) {
            return None;
        }

        if let Some((_, cores, _)) = self.find_enabled_process_rule(exe) {
            return Some(cores);
        }

        let profile = self.active_profile();
        if profile.matches_game_name(exe) {
            return self
                .resolve_game_core_mask(profile)
                .map(|(_, cores, _)| cores);
        }

        let target_norm = normalize_exe_name(exe);
        for rule in &profile.background_apps {
            if !rule.enabled {
                continue;
            }
            if rule.matches_process_name(exe) || normalize_exe_name(&rule.exe_name) == target_norm {
                let (_, cores, mode) = self.resolve_rule_core_mask(rule);
                if mode != CoreRestrictionMode::None && !cores.is_empty() {
                    return Some(cores);
                }
                return None;
            }
        }

        None
    }

    /// Immediately applies `cores` with `mode` to currently running PIDs matching `exe`
    /// (one-shot apply without creating a persistent `ProcessCoreRule`).
    /// Hard-blocks anti-cheat services; games only permit `CpuSet` mode.
    pub fn apply_process_cores_now(
        &mut self,
        exe: &str,
        cores: Vec<usize>,
        mode: CoreRestrictionMode,
    ) -> Result<String, String> {
        if is_any_anti_cheat_service(exe) {
            let msg = format!(
                "Blocked core assignment for '{}' — kernel anti-cheat service is hard-protected",
                exe
            );
            self.push_log(LogSeverity::Warning, exe, msg.clone());
            return Err(msg);
        }

        if mode == CoreRestrictionMode::None {
            return self.clear_process_cores_now(exe);
        }

        let clean_cores = self.sanitize_core_indices(cores);
        if clean_cores.is_empty() {
            return Err("Select at least one logical CPU core to apply".to_string());
        }

        let target_norm = normalize_exe_name(exe);
        let matching_procs: Vec<ProcessInfo> = self
            .snapshot
            .processes
            .iter()
            .filter(|p| {
                normalize_exe_name(&p.name) == target_norm && !is_anti_cheat_service(&p.name)
            })
            .cloned()
            .collect();
        if matching_procs.is_empty() {
            return Err(format!("No running processes found matching '{}'", exe));
        }

        let is_game = self.active_profile().matches_game_name(exe)
            || is_anti_cheat_protected_process(exe)
            || matching_procs
                .iter()
                .any(|p| p.is_anti_cheat_protected || is_anti_cheat_protected_process(&p.name));
        let effective_mode = if is_game {
            CoreRestrictionMode::CpuSet
        } else {
            mode
        };
        let pids: Vec<u32> = matching_procs.iter().map(|p| p.pid).collect();
        let res = self
            .backend
            .apply_core_mask(&pids, exe, &clean_cores, effective_mode, is_game);
        match &res {
            Ok(msg) => {
                self.dirty_needs_restore = true;
                self.push_log(LogSeverity::Success, exe, msg.clone());
            }
            Err(err) => {
                self.push_log(LogSeverity::Warning, exe, err.clone());
            }
        }
        res
    }

    /// Immediately clears CPU Set and Hard Affinity restrictions on currently running PIDs matching `exe`.
    pub fn clear_process_cores_now(&mut self, exe: &str) -> Result<String, String> {
        if is_any_anti_cheat_service(exe) {
            return Err(format!(
                "Blocked — '{}' is a hard-protected kernel anti-cheat service",
                exe
            ));
        }
        let target_norm = normalize_exe_name(exe);
        let pids: Vec<u32> = self
            .snapshot
            .processes
            .iter()
            .filter(|p| {
                normalize_exe_name(&p.name) == target_norm && !is_anti_cheat_service(&p.name)
            })
            .map(|p| p.pid)
            .collect();
        if pids.is_empty() {
            return Ok(format!("No running processes found matching '{}'", exe));
        }
        let res = self.backend.clear_core_mask(&pids);
        if let Ok(msg) = &res {
            self.push_log(LogSeverity::Info, exe, msg.clone());
        }
        res
    }

    /// CPU Set Setter-style one-click core mask assignment for ANY running process.
    ///
    /// - Hard-blocks kernel anti-cheat services (`vgc`, `vgtray`, `EasyAntiCheat`, `BEService`, `BEDaisy`, `faceitservice`).
    /// - Updates the target game mask if `exe_name` matches the active profile's target game.
    /// - Updates an existing background rule if one matches `exe_name`.
    /// - Otherwise adds a lightweight core-management rule for `exe_name` (non-intrusive RAM/CPU limits)
    ///   or clears the process's mask when `mask_id` is `None` / `mode == None`.
    pub fn apply_quick_process_mask(
        &mut self,
        exe_name: &str,
        mask_id: Option<String>,
        mode: CoreRestrictionMode,
    ) {
        if is_anti_cheat_service(exe_name) {
            self.push_log(
                LogSeverity::Warning,
                exe_name,
                "Blocked core mask assignment — kernel anti-cheat service is hard-protected"
                    .to_string(),
            );
            return;
        }

        if self.active_profile().matches_game_name(exe_name) {
            self.assign_game_core_mask(mask_id, mode);
            if self.enforcement_enabled {
                self.tick();
            }
            return;
        }

        let target_norm = normalize_exe_name(exe_name);
        let existing_idx = self.active_profile().background_apps.iter().position(|r| {
            r.matches_process_name(exe_name) || normalize_exe_name(&r.exe_name) == target_norm
        });

        let clear_requested = mask_id.is_none() || mode == CoreRestrictionMode::None;

        if let Some(idx) = existing_idx {
            let app_name = {
                let rule = &mut self.active_profile_mut().background_apps[idx];
                rule.core_mask_id = mask_id.clone();
                rule.core_mode = mode;
                rule.custom_core_indices.clear();
                rule.pin_to_background_cores = !clear_requested;
                rule.app_name.clone()
            };
            self.last_enforced.remove(&app_name);
        } else if !clear_requested {
            let clean_display = exe_name
                .trim()
                .strip_suffix(".exe")
                .or_else(|| exe_name.trim().strip_suffix(".EXE"))
                .unwrap_or(exe_name.trim())
                .to_string();
            self.active_profile_mut()
                .background_apps
                .push(AppBudgetRule {
                    app_name: clean_display.clone(),
                    exe_name: exe_name.trim().to_string(),
                    enabled: true,
                    ram_budget_pct: 20.0,
                    cpu_cap_pct: 100.0,
                    pin_to_background_cores: true,
                    efficiency_mode: false,
                    priority_class: PriorityClass::Normal,
                    trim_working_set: false,
                    core_mask_id: mask_id.clone(),
                    core_mode: mode,
                    custom_core_indices: Vec::new(),
                });
            self.push_log(
                LogSeverity::Success,
                &clean_display,
                format!(
                    "Added quick core rule for '{}' ({:?}, {})",
                    exe_name,
                    mask_id.as_deref().unwrap_or("Default"),
                    mode.label()
                ),
            );
        }

        // Immediately clear on running PIDs if user cleared the mask.
        if clear_requested {
            let matching_pids: Vec<u32> = self
                .snapshot
                .processes
                .iter()
                .filter(|p| {
                    normalize_exe_name(&p.name) == target_norm && !is_anti_cheat_service(&p.name)
                })
                .map(|p| p.pid)
                .collect();
            if !matching_pids.is_empty() {
                if let Ok(msg) = self.backend.clear_core_mask(&matching_pids) {
                    self.push_log(LogSeverity::Info, exe_name, msg);
                }
            }
        } else if self.enforcement_enabled {
            self.tick();
        }
    }

    pub fn settings(&self) -> &AppSettings {
        &self.settings
    }

    pub fn settings_mut(&mut self) -> &mut AppSettings {
        &mut self.settings
    }

    /// Updates persistent `AppSettings`, synchronizes `start_with_windows` with the OS registry
    /// backend, and persists the configuration to disk.
    pub fn update_settings(&mut self, mut new_settings: AppSettings) -> Result<(), String> {
        new_settings.background_tick_ms = new_settings.background_tick_ms.clamp(250, 10_000);

        if new_settings.start_with_windows != self.settings.start_with_windows {
            match self
                .backend
                .set_start_with_windows(new_settings.start_with_windows)
            {
                Ok(msg) => {
                    self.push_log(LogSeverity::Info, "Startup", msg);
                }
                Err(err) => {
                    self.push_log(LogSeverity::Error, "Startup", err.clone());
                    return Err(err);
                }
            }
        }

        let game_cpuset_changed =
            new_settings.allow_cpu_set_on_games != self.settings.allow_cpu_set_on_games;
        self.settings = new_settings;

        if game_cpuset_changed {
            self.last_game_mask = None;
            if !self.settings.allow_cpu_set_on_games {
                let game_pids: Vec<u32> = self
                    .snapshot
                    .processes
                    .iter()
                    .filter(|p| {
                        self.active_profile().matches_game_name(&p.name)
                            && !is_anti_cheat_service(&p.name)
                    })
                    .map(|p| p.pid)
                    .collect();
                if !game_pids.is_empty() {
                    let _ = self.backend.clear_core_mask(&game_pids);
                }
            }
        }

        Ok(())
    }

    /// Builds a lightweight status summary for the native system tray tooltip & right-click menu.
    pub fn tray_status(&self) -> TrayStatusUpdate {
        let profile = self.active_profile();
        let active_game = self.snapshot.active_game_detected.as_ref().map(|g| {
            if profile.target_game_display_name.trim().is_empty() {
                g.name.clone()
            } else {
                profile.target_game_display_name.clone()
            }
        });
        TrayStatusUpdate {
            enforcement_active: self.enforcement_enabled,
            active_game,
            profile_name: profile.name.clone(),
        }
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
            self.perform_restore_internal(true);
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
            self.perform_restore_internal(true);
        }
        self.profiles = ResourceProfile::builtin_presets();
        self.active_profile_index = 0;
        self.push_log(
            LogSeverity::Info,
            "Profiles",
            "Reset profiles to built-in defaults".to_string(),
        );
    }

    /// Persists all profiles, custom core masks, process core rules, and settings to the default OS config directory.
    pub fn save_profiles(&mut self) -> Result<PathBuf, String> {
        self.save_all()
    }

    /// Persists profiles, custom core masks, process core rules, and application settings to disk.
    pub fn save_all(&mut self) -> Result<PathBuf, String> {
        let custom_masks: Vec<CoreMask> = self
            .core_masks
            .iter()
            .filter(|m| !m.is_builtin)
            .cloned()
            .collect();
        let store = ProfileStore {
            version: CURRENT_STORE_VERSION,
            active_profile_index: self.active_profile_index,
            profiles: self.profiles.clone(),
            core_masks: custom_masks.clone(),
            process_core_rules: self.process_core_rules.clone(),
            settings: self.settings.clone(),
        };
        let path = save_default_store(&store)?;
        self.push_log(
            LogSeverity::Success,
            "Storage",
            format!(
                "Saved {} profile(s), {} custom mask(s), {} process rule(s), and settings to {}",
                self.profiles.len(),
                custom_masks.len(),
                self.process_core_rules.len(),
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

    /// Immediately restores all modified OS processes, core masks, & power plans and turns off enforcement.
    pub fn restore_now(&mut self) {
        self.enforcement_enabled = false;
        self.auto_activated = false;
        if self.snapshot.active_game_detected.is_some() {
            self.user_suppressed_auto_activate = true;
        }
        self.perform_restore_internal(false);
        self.tick();
    }

    /// Safe idempotent cleanup called on app exit and `Drop`, honoring `settings.clear_masks_on_exit`.
    pub fn shutdown_restore(&mut self) {
        self.enforcement_enabled = false;
        self.auto_activated = false;
        if self.settings.clear_masks_on_exit
            && (self.dirty_needs_restore || self.high_performance_power_active)
        {
            self.perform_restore_internal(true);
        }
    }

    fn perform_restore_internal(&mut self, clear_process_rule_tracking: bool) {
        let summary = self.backend.restore_all();
        self.last_enforced.clear();
        self.last_game_mask = None;
        if clear_process_rule_tracking {
            self.applied_process_rule_pids.clear();
        }
        self.boosted_game_pids.clear();
        self.high_performance_power_active = false;
        self.dirty_needs_restore = false;

        if summary.is_empty() {
            self.push_log(
                LogSeverity::Info,
                "Restore",
                "All processes, core masks, and power settings are at normal defaults".to_string(),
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
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use super::*;
    use crate::models::{CpuCoreInfo, EnforcementReport, PriorityClass};
    use crate::platform::mock::MockBackend;

    const GIB: u64 = 1024 * 1024 * 1024;

    #[test]
    fn budget_percentage_math_16gb_and_32gb() {
        let ram_16gb = 16 * GIB;
        let ram_32gb = 32 * GIB;

        let val_16 = compute_ram_budget_bytes(ram_16gb, 27.0);
        assert_eq!(val_16, (ram_16gb as f64 * 0.27).round() as u64);

        let bg_16 = compute_ram_budget_bytes(ram_16gb, 9.0);
        assert_eq!(bg_16, (ram_16gb as f64 * 0.09).round() as u64);

        let total_45 = compute_ram_budget_bytes(ram_16gb, 45.0);
        assert!((val_16 + bg_16 + bg_16).abs_diff(total_45) <= 2);

        let val_32 = compute_ram_budget_bytes(ram_32gb, 27.0);
        assert_eq!(val_32, (ram_32gb as f64 * 0.27).round() as u64);

        assert_eq!(compute_ram_budget_bytes(0, 27.0), 0);
        assert_eq!(compute_ram_budget_bytes(ram_16gb, -5.0), 0);
        assert_eq!(compute_ram_budget_bytes(ram_16gb, 150.0), ram_16gb);
    }

    #[test]
    fn core_mask_partitioning_for_4_8_16_32_cores() {
        let p4 = partition_cores(4, 0);
        assert_eq!(p4.game_cores, vec![0, 1, 2]);
        assert_eq!(p4.background_cores, vec![3]);
        assert_eq!(p4.game_core_mask, 0b0111);
        assert_eq!(p4.background_core_mask, 0b1000);
        assert_eq!(p4.game_core_mask & p4.background_core_mask, 0);

        let p8 = partition_cores(8, 0);
        assert_eq!(p8.game_cores, vec![0, 1, 2, 3, 4, 5]);
        assert_eq!(p8.background_cores, vec![6, 7]);
        assert_eq!(p8.game_core_mask, 0b0011_1111);
        assert_eq!(p8.background_core_mask, 0b1100_0000);
        assert_eq!(p8.game_core_mask & p8.background_core_mask, 0);

        let p16 = partition_cores(16, 0);
        assert_eq!(p16.game_cores.len(), 12);
        assert_eq!(p16.background_cores, vec![12, 13, 14, 15]);
        assert_eq!(p16.game_core_mask, 0x0FFF);
        assert_eq!(p16.background_core_mask, 0xF000);
        assert_eq!(p16.game_core_mask & p16.background_core_mask, 0);

        let p32 = partition_cores(32, 0);
        assert_eq!(p32.game_cores.len(), 24);
        assert_eq!(p32.background_cores.len(), 8);
        assert_eq!(p32.game_core_mask, 0x00FF_FFFF);
        assert_eq!(p32.background_core_mask, 0xFF00_0000);
        assert_eq!(p32.game_core_mask & p32.background_core_mask, 0);

        let custom = partition_cores(8, 5);
        assert_eq!(custom.game_cores, vec![0, 1, 2, 3, 4]);
        assert_eq!(custom.background_cores, vec![5, 6, 7]);
    }

    #[test]
    fn generates_builtin_masks_for_intel_hybrid_amd_dual_ccd_and_standard_smt() {
        // 1. Intel Hybrid (4P+SMT + 4E = 12T)
        let mut intel_cores = Vec::new();
        for i in 0..8 {
            intel_cores.push(CpuCoreInfo {
                logical_index: i,
                cpu_set_id: 256 + i as u32,
                physical_core_index: (i / 2) as u16,
                efficiency_class: 1,
                is_p_core: true,
                is_e_core: false,
                ccd_index: 0,
                is_smt_sibling: i % 2 == 1,
                usage_pct: 0.0,
            });
        }
        for i in 8..12 {
            intel_cores.push(CpuCoreInfo {
                logical_index: i,
                cpu_set_id: 256 + i as u32,
                physical_core_index: (4 + (i - 8)) as u16,
                efficiency_class: 0,
                is_p_core: false,
                is_e_core: true,
                ccd_index: 0,
                is_smt_sibling: false,
                usage_pct: 0.0,
            });
        }
        let intel_topo = CpuTopology {
            cores: intel_cores,
            logical_count: 12,
            physical_count: 8,
            has_hybrid_cores: true,
            ccd_count: 1,
            has_smt: true,
            cpu_brand: "Intel Hybrid".to_string(),
        };
        let intel_masks = generate_builtin_core_masks(&intel_topo, &partition_cores(12, 0));
        assert!(intel_masks
            .iter()
            .any(|m| m.id == MASK_ID_P_CORES && m.core_indices == vec![0, 1, 2, 3, 4, 5, 6, 7]));
        assert!(intel_masks
            .iter()
            .any(|m| m.id == MASK_ID_E_CORES && m.core_indices == vec![8, 9, 10, 11]));
        assert!(intel_masks
            .iter()
            .any(|m| m.id == MASK_ID_NO_SMT && m.core_indices == vec![0, 2, 4, 6, 8, 9, 10, 11]));
        assert!(!intel_masks.iter().any(|m| m.id == builtin_ccd_mask_id(0)));

        // 2. AMD Dual-CCD (Ryzen 9 7950X3D style: 16T across CCD0 [0..8] + CCD1 [8..16], SMT, non-hybrid)
        let mut amd_cores = Vec::new();
        for i in 0..16 {
            amd_cores.push(CpuCoreInfo {
                logical_index: i,
                cpu_set_id: 256 + i as u32,
                physical_core_index: (i / 2) as u16,
                efficiency_class: 0,
                is_p_core: true,
                is_e_core: false,
                ccd_index: if i < 8 { 0 } else { 1 },
                is_smt_sibling: i % 2 == 1,
                usage_pct: 0.0,
            });
        }
        let amd_topo = CpuTopology {
            cores: amd_cores,
            logical_count: 16,
            physical_count: 8,
            has_hybrid_cores: false,
            ccd_count: 2,
            has_smt: true,
            cpu_brand: "AMD Ryzen 9".to_string(),
        };
        let amd_masks = generate_builtin_core_masks(&amd_topo, &partition_cores(16, 0));
        assert!(amd_masks.iter().any(
            |m| m.id == builtin_ccd_mask_id(0) && m.core_indices == (0..8).collect::<Vec<_>>()
        ));
        assert!(amd_masks.iter().any(
            |m| m.id == builtin_ccd_mask_id(1) && m.core_indices == (8..16).collect::<Vec<_>>()
        ));
        assert!(amd_masks
            .iter()
            .any(|m| m.id == MASK_ID_NO_SMT && m.core_indices == vec![0, 2, 4, 6, 8, 10, 12, 14]));
        assert!(!amd_masks.iter().any(|m| m.id == MASK_ID_P_CORES));

        // 3. Standard SMT CPU (8T / 4C, single CCD, non-hybrid)
        let std_cores: Vec<CpuCoreInfo> = (0..8)
            .map(|i| CpuCoreInfo {
                logical_index: i,
                cpu_set_id: 256 + i as u32,
                physical_core_index: (i / 2) as u16,
                efficiency_class: 0,
                is_p_core: true,
                is_e_core: false,
                ccd_index: 0,
                is_smt_sibling: i % 2 == 1,
                usage_pct: 0.0,
            })
            .collect();
        let std_topo = CpuTopology {
            cores: std_cores,
            logical_count: 8,
            physical_count: 4,
            has_hybrid_cores: false,
            ccd_count: 1,
            has_smt: true,
            cpu_brand: "Standard 4C/8T".to_string(),
        };
        let std_masks = generate_builtin_core_masks(&std_topo, &partition_cores(8, 0));
        assert!(std_masks.iter().any(|m| m.id == MASK_ID_ALL_CORES));
        assert!(std_masks.iter().any(|m| m.id == MASK_ID_GAME_CORES));
        assert!(std_masks.iter().any(|m| m.id == MASK_ID_BG_CORES));
        assert!(std_masks
            .iter()
            .any(|m| m.id == MASK_ID_NO_SMT && m.core_indices == vec![0, 2, 4, 6]));
        assert!(!std_masks.iter().any(|m| m.id == MASK_ID_E_CORES));
        assert!(!std_masks.iter().any(|m| m.id == builtin_ccd_mask_id(0)));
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

        for svc in [
            "vgc.exe",
            "vgtray.exe",
            "EasyAntiCheat_EOS.exe",
            "BEService.exe",
            "BEDaisy.sys",
            "FACEITService.exe",
        ] {
            assert!(
                is_anti_cheat_service(svc),
                "expected '{}' to be hard-blocked anti-cheat service",
                svc
            );
        }
        assert!(!is_anti_cheat_service("VALORANT-Win64-Shipping.exe"));

        for safe_bg in ["Spotify.exe", "Discord.exe", "chrome.exe", "obs64.exe"] {
            assert!(
                !is_anti_cheat_protected_process(safe_bg),
                "expected '{}' NOT to be anti-cheat protected",
                safe_bg
            );
        }
    }

    struct CoreMaskCall {
        pids: Vec<u32>,
        core_indices: Vec<usize>,
        mode: CoreRestrictionMode,
        is_game_process: bool,
    }

    struct SpyState {
        budgeted_pids: Vec<u32>,
        core_masked_calls: Vec<CoreMaskCall>,
        cleared_mask_pids: Vec<u32>,
        boosted_pids: Vec<u32>,
        restore_calls: usize,
        power_states: Vec<bool>,
        startup_enabled: bool,
        processes: Vec<ProcessInfo>,
    }

    struct SpyBackend {
        state: Arc<Mutex<SpyState>>,
        topology: CpuTopology,
    }

    impl PlatformBackend for SpyBackend {
        fn snapshot(&mut self) -> SystemSnapshot {
            let processes = self.state.lock().unwrap().processes.clone();
            SystemSnapshot {
                total_ram_bytes: 16 * GIB,
                used_ram_bytes: 8 * GIB,
                total_cpu_pct: 40.0,
                logical_cores: self.topology.logical_count,
                processes,
                active_game_detected: None,
                is_elevated: true,
                os_name: "SpyOS".to_string(),
                is_demo_mode: true,
                cpu_topology: self.topology.clone(),
                per_core_usage: vec![25.0; self.topology.logical_count],
            }
        }

        fn cpu_topology(&self) -> CpuTopology {
            self.topology.clone()
        }

        fn apply_background_budget(
            &mut self,
            pids: &[u32],
            app_name: &str,
            _rule: &AppBudgetRule,
            _ram_limit_bytes: u64,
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

        fn apply_core_mask(
            &mut self,
            pids: &[u32],
            app_name: &str,
            core_indices: &[usize],
            mode: CoreRestrictionMode,
            is_game_process: bool,
        ) -> Result<String, String> {
            self.state
                .lock()
                .unwrap()
                .core_masked_calls
                .push(CoreMaskCall {
                    pids: pids.to_vec(),
                    core_indices: core_indices.to_vec(),
                    mode,
                    is_game_process,
                });
            Ok(format!("masked {}", app_name))
        }

        fn clear_core_mask(&mut self, pids: &[u32]) -> Result<String, String> {
            self.state
                .lock()
                .unwrap()
                .cleared_mask_pids
                .extend_from_slice(pids);
            Ok("cleared".to_string())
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

        fn set_start_with_windows(&self, enable: bool) -> Result<String, String> {
            self.state.lock().unwrap().startup_enabled = enable;
            Ok(format!("startup={}", enable))
        }

        fn is_start_with_windows_enabled(&self) -> bool {
            self.state.lock().unwrap().startup_enabled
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

    fn new_spy_state(processes: Vec<ProcessInfo>) -> Arc<Mutex<SpyState>> {
        Arc::new(Mutex::new(SpyState {
            budgeted_pids: Vec::new(),
            core_masked_calls: Vec::new(),
            cleared_mask_pids: Vec::new(),
            boosted_pids: Vec::new(),
            restore_calls: 0,
            power_states: Vec::new(),
            startup_enabled: false,
            processes,
        }))
    }

    #[test]
    fn engine_never_touches_vanguard_or_eac_services_even_if_configured_in_rules() {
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
                is_anti_cheat_protected: false,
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
        let spy_state = new_spy_state(processes);

        let mut profile = ResourceProfile::builtin_presets().remove(0);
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
            core_mask_id: Some(MASK_ID_BG_CORES.to_string()),
            core_mode: CoreRestrictionMode::CpuSet,
            custom_core_indices: Vec::new(),
        });

        let backend = Box::new(SpyBackend {
            state: Arc::clone(&spy_state),
            topology: CpuTopology::flat_fallback(8, "SpyCPU".to_string()),
        });

        {
            let mut engine = AllocatorEngine::with_backend(backend, vec![profile]);
            engine.tick();
            assert!(engine.is_enforcement_enabled());

            // Also attempt quick-assign, custom cores, and persistent process rule on vgc.exe — MUST all be hard-blocked!
            engine.apply_quick_process_mask(
                "vgc.exe",
                Some(MASK_ID_BG_CORES.to_string()),
                CoreRestrictionMode::CpuSet,
            );
            engine.set_app_custom_cores("vgc.exe", vec![6, 7], CoreRestrictionMode::CpuSet);
            engine.upsert_process_core_rule(ProcessCoreRule {
                exe_name: "vgc.exe".to_string(),
                core_indices: vec![6, 7],
                mode: CoreRestrictionMode::CpuSet,
                enabled: true,
            });
            engine.upsert_process_core_rule(ProcessCoreRule {
                exe_name: "EasyAntiCheat_EOS.exe".to_string(),
                core_indices: vec![6, 7],
                mode: CoreRestrictionMode::Affinity,
                enabled: true,
            });
            assert!(engine.process_core_rules().is_empty());
            assert_eq!(engine.effective_core_indices_for("vgc.exe"), None);
            assert!(engine
                .apply_process_cores_now("vgc.exe", vec![6, 7], CoreRestrictionMode::CpuSet)
                .is_err());

            let st = spy_state.lock().unwrap();
            assert_eq!(st.budgeted_pids, vec![200]); // ONLY Spotify budgeted!
            assert!(st.boosted_pids.is_empty()); // Valorant NEVER boosted!
                                                 // Anti-cheat services 101 (vgc) & 102 (EAC) MUST NEVER appear in core_masked_calls!
            for call in &st.core_masked_calls {
                assert!(
                    !call.pids.contains(&101),
                    "vgc.exe must NEVER be core-masked"
                );
                assert!(!call.pids.contains(&102), "EAC must NEVER be core-masked");
            }
            // Valorant (100) receives low-privilege CpuSet hint when allow_cpu_set_on_games is true.
            assert!(st.core_masked_calls.iter().any(|call| {
                call.pids == vec![100]
                    && call.mode == CoreRestrictionMode::CpuSet
                    && call.is_game_process
            }));
            assert_eq!(st.power_states, vec![true]);
        } // Drop occurs here -> MUST guarantee restore_all() when clear_masks_on_exit is true!

        let st = spy_state.lock().unwrap();
        assert_eq!(st.restore_calls, 1, "Drop must call restore_all()");
    }

    #[test]
    fn custom_cores_override_named_masks_and_empty_falls_back() {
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
                pid: 200,
                name: "Spotify.exe".to_string(),
                ram_bytes: 2 * GIB,
                cpu_pct: 12.0,
                is_anti_cheat_protected: false,
                access_denied: false,
            },
        ];
        let spy_state = new_spy_state(processes);
        let backend = Box::new(SpyBackend {
            state: Arc::clone(&spy_state),
            topology: CpuTopology::flat_fallback(16, "Spy16T".to_string()),
        });

        let mut engine = AllocatorEngine::with_backend(backend, ResourceProfile::builtin_presets());
        engine.tick();
        assert!(engine.is_enforcement_enabled());

        // Initially falls back to built-in masks (Game: 0..12, Spotify: 12..16).
        assert_eq!(
            engine.effective_core_indices_for("VALORANT-Win64-Shipping.exe"),
            Some((0..12).collect())
        );
        assert_eq!(
            engine.effective_core_indices_for("Spotify.exe"),
            Some(vec![12, 13, 14, 15])
        );

        // Set custom cores on game (passing Affinity MUST be coerced to CpuSet for game safety!)
        engine.set_game_custom_cores(vec![5, 2, 0, 2, 99], CoreRestrictionMode::Affinity);
        assert_eq!(
            engine.active_profile().game_custom_core_indices,
            vec![0, 2, 5]
        );
        assert_eq!(
            engine.active_profile().game_core_mode,
            CoreRestrictionMode::CpuSet
        );
        assert_eq!(
            engine.effective_core_indices_for("VALORANT-Win64-Shipping.exe"),
            Some(vec![0, 2, 5])
        );

        // Set custom cores on Spotify overriding named mask/background split.
        engine.set_app_custom_cores(
            "Spotify.exe",
            vec![15, 13, 13, 99],
            CoreRestrictionMode::Affinity,
        );
        assert_eq!(
            engine.effective_core_indices_for("Spotify.exe"),
            Some(vec![13, 15])
        );

        {
            let st = spy_state.lock().unwrap();
            assert!(st.core_masked_calls.iter().any(|c| {
                c.pids == vec![100]
                    && c.core_indices == vec![0, 2, 5]
                    && c.mode == CoreRestrictionMode::CpuSet
                    && c.is_game_process
            }));
            assert!(st.core_masked_calls.iter().any(|c| {
                c.pids == vec![200]
                    && c.core_indices == vec![13, 15]
                    && c.mode == CoreRestrictionMode::Affinity
                    && !c.is_game_process
            }));
        }

        // Clearing custom cores (empty vec) restores fallback to named mask / default partition.
        engine.set_app_custom_cores("Spotify.exe", Vec::new(), CoreRestrictionMode::CpuSet);
        assert_eq!(
            engine.effective_core_indices_for("Spotify.exe"),
            Some(vec![12, 13, 14, 15])
        );
        engine.set_game_custom_cores(Vec::new(), CoreRestrictionMode::CpuSet);
        assert_eq!(
            engine.effective_core_indices_for("VALORANT-Win64-Shipping.exe"),
            Some((0..12).collect())
        );
    }

    #[test]
    fn process_core_rules_apply_once_per_new_pid_even_when_enforcement_off() {
        let initial_procs = vec![
            ProcessInfo {
                pid: 301,
                name: "obs64.exe".to_string(),
                ram_bytes: 512 * MIB,
                cpu_pct: 8.0,
                is_anti_cheat_protected: false,
                access_denied: false,
            },
            ProcessInfo {
                pid: 401,
                name: "VALORANT-Win64-Shipping.exe".to_string(),
                ram_bytes: 3 * GIB,
                cpu_pct: 30.0,
                is_anti_cheat_protected: true,
                access_denied: false,
            },
        ];
        let spy_state = new_spy_state(initial_procs);
        let backend = Box::new(SpyBackend {
            state: Arc::clone(&spy_state),
            topology: CpuTopology::flat_fallback(16, "Spy16T".to_string()),
        });

        let mut profile = ResourceProfile::builtin_presets().remove(0);
        profile.auto_activate_on_game = false; // Keep budget enforcement OFF!

        let mut engine = AllocatorEngine::with_backend(backend, vec![profile]);
        assert!(!engine.is_enforcement_enabled());

        // Add persistent rules for obs64.exe and Valorant (even passing Affinity for Valorant -> forced CpuSet).
        engine.upsert_process_core_rule(ProcessCoreRule {
            exe_name: "obs64.exe".to_string(),
            core_indices: vec![14, 12, 13, 14],
            mode: CoreRestrictionMode::Affinity,
            enabled: true,
        });
        engine.upsert_process_core_rule(ProcessCoreRule {
            exe_name: "VALORANT-Win64-Shipping.exe".to_string(),
            core_indices: vec![0, 1, 2, 3, 4, 5],
            mode: CoreRestrictionMode::Affinity,
            enabled: true,
        });

        assert_eq!(engine.process_core_rules().len(), 2);
        assert_eq!(
            engine.effective_core_indices_for("obs64.exe"),
            Some(vec![12, 13, 14])
        );
        assert_eq!(
            engine.effective_core_indices_for("VALORANT-Win64-Shipping.exe"),
            Some(vec![0, 1, 2, 3, 4, 5])
        );
        assert_eq!(
            engine.process_core_rules()[1].mode,
            CoreRestrictionMode::CpuSet
        );

        // First tick applies each rule ONCE to PID 301 and PID 401.
        engine.tick();
        assert!(!engine.is_enforcement_enabled());
        // Additional ticks with the same PIDs MUST NOT re-apply!
        engine.tick();
        engine.tick();
        engine.tick();

        {
            let st = spy_state.lock().unwrap();
            let obs_calls: Vec<&CoreMaskCall> = st
                .core_masked_calls
                .iter()
                .filter(|c| c.pids == vec![301])
                .collect();
            assert_eq!(
                obs_calls.len(),
                1,
                "obs64 PID 301 should be masked exactly once across repeated ticks"
            );
            assert_eq!(obs_calls[0].core_indices, vec![12, 13, 14]);
            assert_eq!(obs_calls[0].mode, CoreRestrictionMode::Affinity);
            assert!(!obs_calls[0].is_game_process);

            let game_calls: Vec<&CoreMaskCall> = st
                .core_masked_calls
                .iter()
                .filter(|c| c.pids == vec![401])
                .collect();
            assert_eq!(
                game_calls.len(),
                1,
                "Valorant PID 401 should be masked exactly once across repeated ticks"
            );
            assert_eq!(game_calls[0].core_indices, vec![0, 1, 2, 3, 4, 5]);
            assert_eq!(game_calls[0].mode, CoreRestrictionMode::CpuSet);
            assert!(game_calls[0].is_game_process);
        }

        // Now a NEW PID 302 of obs64.exe launches -> MUST apply once to PID 302 only!
        spy_state.lock().unwrap().processes.push(ProcessInfo {
            pid: 302,
            name: "obs64.exe".to_string(),
            ram_bytes: 256 * MIB,
            cpu_pct: 4.0,
            is_anti_cheat_protected: false,
            access_denied: false,
        });
        engine.tick();
        engine.tick();

        {
            let st = spy_state.lock().unwrap();
            let pid301_count = st
                .core_masked_calls
                .iter()
                .filter(|c| c.pids == vec![301])
                .count();
            let pid302_count = st
                .core_masked_calls
                .iter()
                .filter(|c| c.pids == vec![302])
                .count();
            assert_eq!(pid301_count, 1);
            assert_eq!(
                pid302_count, 1,
                "newly launched PID 302 must receive rule exactly once"
            );
        }

        // Removing the obs64 rule clears running PIDs 301 and 302.
        engine.remove_process_core_rule("obs64.exe");
        assert_eq!(engine.process_core_rules().len(), 1);
        assert_eq!(engine.effective_core_indices_for("obs64.exe"), None);
        {
            let st = spy_state.lock().unwrap();
            assert!(st.cleared_mask_pids.contains(&301));
            assert!(st.cleared_mask_pids.contains(&302));
        }
    }

    #[test]
    fn format_core_indices_summary_compacts_ranges() {
        assert_eq!(format_core_indices_summary(&[]), "None");
        assert_eq!(format_core_indices_summary(&[4]), "C4");
        assert_eq!(
            format_core_indices_summary(&[8, 0, 1, 2, 3, 4, 5, 2]),
            "C0-C5, C8"
        );
        assert_eq!(format_core_indices_summary(&[0, 2, 4, 6]), "C0, C2, C4, C6");
    }

    #[test]
    fn core_mask_crud_reorder_and_quick_process_assignment() {
        let backend = Box::new(MockBackend::new(true));
        let mut engine = AllocatorEngine::with_backend(backend, ResourceProfile::builtin_presets());
        engine.tick();

        // Demo backend has hybrid + dual-CCD + SMT -> should auto-generate all smart built-ins.
        assert!(engine.get_core_mask(MASK_ID_P_CORES).is_some());
        assert!(engine.get_core_mask(MASK_ID_E_CORES).is_some());
        assert!(engine.get_core_mask(&builtin_ccd_mask_id(0)).is_some());
        assert!(engine.get_core_mask(&builtin_ccd_mask_id(1)).is_some());
        assert!(engine.get_core_mask(MASK_ID_NO_SMT).is_some());

        // Built-in deletion & overwrite must fail.
        assert!(engine.delete_core_mask(MASK_ID_P_CORES).is_err());
        assert!(engine
            .upsert_core_mask(CoreMask {
                id: MASK_ID_P_CORES.to_string(),
                name: "Hijack".to_string(),
                description: String::new(),
                core_indices: vec![0],
                mode: CoreRestrictionMode::CpuSet,
                is_builtin: false,
            })
            .is_err());

        // Create & update custom mask.
        engine
            .upsert_core_mask(CoreMask {
                id: "custom_obs".to_string(),
                name: "OBS Encoder".to_string(),
                description: "Tail 2 E-cores".to_string(),
                core_indices: vec![15, 14, 14, 99], // deduped & clamped
                mode: CoreRestrictionMode::CpuSet,
                is_builtin: false,
            })
            .expect("custom upsert should succeed");

        let obs = engine.get_core_mask("custom_obs").unwrap();
        assert_eq!(obs.core_indices, vec![14, 15]);

        // Reorder last mask up by 1.
        let last_idx = engine.core_masks().len() - 1;
        assert!(engine.move_core_mask(last_idx, -1));
        assert_eq!(engine.core_masks()[last_idx - 1].id, "custom_obs");

        // Quick-assign to an unmanaged running process (chrome.exe) and verify it gets added.
        engine.apply_quick_process_mask(
            "chrome.exe",
            Some("custom_obs".to_string()),
            CoreRestrictionMode::Affinity,
        );
        assert!(engine
            .active_profile()
            .background_apps
            .iter()
            .any(|r| r.matches_process_name("chrome.exe")
                && r.core_mask_id.as_deref() == Some("custom_obs")
                && r.core_mode == CoreRestrictionMode::Affinity));

        // Delete custom mask -> clears references cleanly.
        engine.delete_core_mask("custom_obs").unwrap();
        assert!(engine.get_core_mask("custom_obs").is_none());
        assert!(engine
            .active_profile()
            .background_apps
            .iter()
            .all(|r| r.core_mask_id.as_deref() != Some("custom_obs")));
    }

    #[test]
    fn settings_sync_startup_and_honor_clear_masks_on_exit() {
        let spy_state = new_spy_state(vec![ProcessInfo {
            pid: 200,
            name: "Spotify.exe".to_string(),
            ram_bytes: 2 * GIB,
            cpu_pct: 10.0,
            is_anti_cheat_protected: false,
            access_denied: false,
        }]);
        let backend = Box::new(SpyBackend {
            state: Arc::clone(&spy_state),
            topology: CpuTopology::flat_fallback(8, "SpyCPU".to_string()),
        });

        {
            let mut engine =
                AllocatorEngine::with_backend(backend, ResourceProfile::builtin_presets());
            let mut s = engine.settings().clone();
            s.start_with_windows = true;
            s.clear_masks_on_exit = false;
            engine
                .update_settings(s)
                .expect("settings update should succeed");
            assert!(spy_state.lock().unwrap().startup_enabled);

            engine.set_enforcement_enabled(true);
            engine.tick();
        } // clear_masks_on_exit == false -> restore_all() NOT called on Drop!

        assert_eq!(spy_state.lock().unwrap().restore_calls, 0);
    }

    #[test]
    fn background_watchdog_thread_ticks_and_stops_cleanly() {
        let backend = Box::new(MockBackend::new(true));
        let engine = Arc::new(Mutex::new(AllocatorEngine::with_backend(
            backend,
            ResourceProfile::builtin_presets(),
        )));
        let stop = Arc::new(AtomicBool::new(false));
        let ticks = Arc::new(Mutex::new(0usize));

        let engine_bg = Arc::clone(&engine);
        let stop_bg = Arc::clone(&stop);
        let ticks_bg = Arc::clone(&ticks);

        let handle = std::thread::spawn(move || {
            while !stop_bg.load(Ordering::Relaxed) {
                if let Ok(mut guard) = engine_bg.lock() {
                    guard.tick();
                    let _ = guard.tray_status();
                }
                *ticks_bg.lock().unwrap() += 1;
                std::thread::sleep(Duration::from_millis(20));
            }
        });

        std::thread::sleep(Duration::from_millis(90));
        stop.store(true, Ordering::SeqCst);
        handle.join().expect("watchdog thread must join cleanly");

        assert!(*ticks.lock().unwrap() >= 2);
        let status = engine.lock().unwrap().tray_status();
        assert!(status.enforcement_active);
        assert_eq!(status.active_game.as_deref(), Some("Valorant"));
    }

    #[test]
    fn demo_simulator_visibly_reduces_spotify_and_discord_ram() {
        let backend = Box::new(MockBackend::new(true));
        let mut engine = AllocatorEngine::with_backend(backend, ResourceProfile::builtin_presets());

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
