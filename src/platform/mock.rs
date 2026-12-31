use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};

use sysinfo::{CpuRefreshKind, MemoryRefreshKind, ProcessRefreshKind, RefreshKind, System};

use crate::models::{
    sanitize_pct, AppBudgetRule, CoreRestrictionMode, CpuCoreInfo, CpuTopology, EnforcementAction,
    EnforcementReport, PriorityClass, ProcessInfo, SystemSnapshot,
};
use crate::platform::PlatformBackend;

const GIB: u64 = 1024 * 1024 * 1024;
const MIB: u64 = 1024 * 1024;

#[derive(Clone, Debug)]
struct SimulatedProcess {
    pid: u32,
    name: String,
    base_ram_bytes: u64,
    current_ram_bytes: u64,
    base_cpu_pct: f32,
    current_cpu_pct: f32,
    ram_cap_bytes: Option<u64>,
    cpu_cap_pct: Option<f32>,
    assigned_cores: Option<Vec<usize>>,
    core_mode: CoreRestrictionMode,
    efficiency_mode: bool,
    priority: PriorityClass,
}

/// Cross-platform fallback and interactive demo simulator backend.
///
/// - When `demo_mode == true`: simulates a 16 GB / 16-thread hybrid Windows 11 gaming PC
///   (4 P-cores w/ SMT + 8 E-cores across 2 LLC/CCD clusters) running Valorant, Riot Vanguard,
///   Spotify, Discord, and Chrome so users and reviewers can watch both RAM trimming and
///   live per-core CPU heatmap rebalancing react in real time.
/// - When `demo_mode == false`: reads real host telemetry via `sysinfo` and simulates
///   enforcement bookkeeping safely without touching host processes.
pub struct MockBackend {
    demo_mode: bool,
    tick_counter: u64,
    total_ram_bytes: u64,
    topology: CpuTopology,
    sim_processes: Vec<SimulatedProcess>,
    sys: Option<System>,
    high_perf_power: bool,
    start_with_windows: AtomicBool,
    enforced_apps: HashMap<String, Vec<u32>>,
    applied_core_masks: HashMap<u32, (Vec<usize>, CoreRestrictionMode)>,
    boosted_games: Vec<u32>,
}

impl MockBackend {
    pub fn new(demo_mode: bool) -> Self {
        if demo_mode {
            let total_ram_bytes = 16 * GIB;
            Self {
                demo_mode: true,
                tick_counter: 0,
                total_ram_bytes,
                topology: Self::build_demo_hybrid_topology(),
                sim_processes: Self::initial_demo_processes(),
                sys: None,
                high_perf_power: false,
                start_with_windows: AtomicBool::new(false),
                enforced_apps: HashMap::new(),
                applied_core_masks: HashMap::new(),
                boosted_games: Vec::new(),
            }
        } else {
            let mut sys = System::new_with_specifics(
                RefreshKind::new()
                    .with_memory(MemoryRefreshKind::everything())
                    .with_cpu(CpuRefreshKind::everything())
                    .with_processes(ProcessRefreshKind::new().with_memory().with_cpu()),
            );
            sys.refresh_all();
            let total_ram_bytes = sys.total_memory().max(8 * GIB);
            let topology = Self::build_host_topology(&sys);
            Self {
                demo_mode: false,
                tick_counter: 0,
                total_ram_bytes,
                topology,
                sim_processes: Vec::new(),
                sys: Some(sys),
                high_perf_power: false,
                start_with_windows: AtomicBool::new(false),
                enforced_apps: HashMap::new(),
                applied_core_masks: HashMap::new(),
                boosted_games: Vec::new(),
            }
        }
    }

    /// Builds a realistic 16-thread hybrid + dual-LLC demo CPU topology:
    /// - Logical cores 0..8: 4 P-cores with SMT (phys 0..4, efficiency_class 1, CCD 0)
    /// - Logical cores 8..16: 8 E-cores without SMT (phys 4..12, efficiency_class 0, CCD 1)
    fn build_demo_hybrid_topology() -> CpuTopology {
        let mut cores = Vec::with_capacity(16);
        for logical in 0..8 {
            let phys = (logical / 2) as u16;
            let is_smt = logical % 2 == 1;
            cores.push(CpuCoreInfo {
                logical_index: logical,
                cpu_set_id: 256 + logical as u32,
                physical_core_index: phys,
                efficiency_class: 1,
                is_p_core: true,
                is_e_core: false,
                ccd_index: 0,
                is_smt_sibling: is_smt,
                usage_pct: 0.0,
            });
        }
        for offset in 0..8 {
            let logical = 8 + offset;
            let phys = (4 + offset) as u16;
            cores.push(CpuCoreInfo {
                logical_index: logical,
                cpu_set_id: 256 + logical as u32,
                physical_core_index: phys,
                efficiency_class: 0,
                is_p_core: false,
                is_e_core: true,
                ccd_index: 1,
                is_smt_sibling: false,
                usage_pct: 0.0,
            });
        }

        CpuTopology {
            cores,
            logical_count: 16,
            physical_count: 12,
            has_hybrid_cores: true,
            ccd_count: 2,
            has_smt: true,
            cpu_brand: "Intel Core i7-14700K (Simulated 4P+8E / 16T)".to_string(),
        }
    }

    fn build_host_topology(sys: &System) -> CpuTopology {
        let cpus = sys.cpus();
        let logical_count = cpus.len().max(1);
        let physical_count = sys
            .physical_core_count()
            .unwrap_or(logical_count)
            .clamp(1, logical_count);
        let has_smt = logical_count > physical_count;
        let brand = cpus
            .first()
            .map(|c| c.brand().trim().to_string())
            .filter(|b| !b.is_empty())
            .unwrap_or_else(|| format!("{}-Thread Host CPU", logical_count));

        let mut cores = Vec::with_capacity(logical_count);
        for (idx, cpu) in cpus.iter().enumerate() {
            let (phys, is_smt) = if has_smt && logical_count == physical_count * 2 {
                ((idx / 2) as u16, idx % 2 == 1)
            } else if has_smt {
                ((idx % physical_count) as u16, idx >= physical_count)
            } else {
                (idx as u16, false)
            };
            cores.push(CpuCoreInfo {
                logical_index: idx,
                cpu_set_id: 256 + idx as u32,
                physical_core_index: phys,
                efficiency_class: 0,
                is_p_core: true,
                is_e_core: false,
                ccd_index: 0,
                is_smt_sibling: is_smt,
                usage_pct: sanitize_pct(cpu.cpu_usage()),
            });
        }
        if cores.is_empty() {
            return CpuTopology::flat_fallback(1, brand);
        }

        CpuTopology {
            cores,
            logical_count,
            physical_count,
            has_hybrid_cores: false,
            ccd_count: 1,
            has_smt,
            cpu_brand: brand,
        }
    }

    fn initial_demo_processes() -> Vec<SimulatedProcess> {
        vec![
            // Valorant (~25.5% of 16 GB = ~4,180 MB) — fully customizable (CPU Set or Hard Affinity)
            SimulatedProcess {
                pid: 4100,
                name: "VALORANT-Win64-Shipping.exe".to_string(),
                base_ram_bytes: 4180 * MIB,
                current_ram_bytes: 4180 * MIB,
                base_cpu_pct: 36.5,
                current_cpu_pct: 36.5,
                ram_cap_bytes: None,
                cpu_cap_pct: None,
                assigned_cores: None,
                core_mode: CoreRestrictionMode::None,
                efficiency_mode: false,
                priority: PriorityClass::Normal,
            },
            // Riot Vanguard helper services
            SimulatedProcess {
                pid: 1120,
                name: "vgc.exe".to_string(),
                base_ram_bytes: 138 * MIB,
                current_ram_bytes: 138 * MIB,
                base_cpu_pct: 0.9,
                current_cpu_pct: 0.9,
                ram_cap_bytes: None,
                cpu_cap_pct: None,
                assigned_cores: None,
                core_mode: CoreRestrictionMode::None,
                efficiency_mode: false,
                priority: PriorityClass::Normal,
            },
            SimulatedProcess {
                pid: 1124,
                name: "vgtray.exe".to_string(),
                base_ram_bytes: 42 * MIB,
                current_ram_bytes: 42 * MIB,
                base_cpu_pct: 0.2,
                current_cpu_pct: 0.2,
                ram_cap_bytes: None,
                cpu_cap_pct: None,
                assigned_cores: None,
                core_mode: CoreRestrictionMode::None,
                efficiency_mode: false,
                priority: PriorityClass::Normal,
            },
            // Spotify multi-process group (~11.8% of 16 GB unconstrained = ~1,930 MB total)
            SimulatedProcess {
                pid: 5201,
                name: "Spotify.exe".to_string(),
                base_ram_bytes: 1180 * MIB,
                current_ram_bytes: 1180 * MIB,
                base_cpu_pct: 7.4,
                current_cpu_pct: 7.4,
                ram_cap_bytes: None,
                cpu_cap_pct: None,
                assigned_cores: None,
                core_mode: CoreRestrictionMode::None,
                efficiency_mode: false,
                priority: PriorityClass::Normal,
            },
            SimulatedProcess {
                pid: 5202,
                name: "Spotify.exe".to_string(),
                base_ram_bytes: 750 * MIB,
                current_ram_bytes: 750 * MIB,
                base_cpu_pct: 5.2,
                current_cpu_pct: 5.2,
                ram_cap_bytes: None,
                cpu_cap_pct: None,
                assigned_cores: None,
                core_mode: CoreRestrictionMode::None,
                efficiency_mode: false,
                priority: PriorityClass::Normal,
            },
            // Discord multi-process group (~12.4% of 16 GB unconstrained = ~2,030 MB total)
            SimulatedProcess {
                pid: 6301,
                name: "Discord.exe".to_string(),
                base_ram_bytes: 980 * MIB,
                current_ram_bytes: 980 * MIB,
                base_cpu_pct: 6.8,
                current_cpu_pct: 6.8,
                ram_cap_bytes: None,
                cpu_cap_pct: None,
                assigned_cores: None,
                core_mode: CoreRestrictionMode::None,
                efficiency_mode: false,
                priority: PriorityClass::Normal,
            },
            SimulatedProcess {
                pid: 6302,
                name: "Discord.exe".to_string(),
                base_ram_bytes: 670 * MIB,
                current_ram_bytes: 670 * MIB,
                base_cpu_pct: 5.4,
                current_cpu_pct: 5.4,
                ram_cap_bytes: None,
                cpu_cap_pct: None,
                assigned_cores: None,
                core_mode: CoreRestrictionMode::None,
                efficiency_mode: false,
                priority: PriorityClass::Normal,
            },
            SimulatedProcess {
                pid: 6303,
                name: "Discord.exe".to_string(),
                base_ram_bytes: 380 * MIB,
                current_ram_bytes: 380 * MIB,
                base_cpu_pct: 2.9,
                current_cpu_pct: 2.9,
                ram_cap_bytes: None,
                cpu_cap_pct: None,
                assigned_cores: None,
                core_mode: CoreRestrictionMode::None,
                efficiency_mode: false,
                priority: PriorityClass::Normal,
            },
            // Chrome browser (~13.5% of 16 GB unconstrained = ~2,210 MB total)
            SimulatedProcess {
                pid: 7401,
                name: "chrome.exe".to_string(),
                base_ram_bytes: 1320 * MIB,
                current_ram_bytes: 1320 * MIB,
                base_cpu_pct: 8.6,
                current_cpu_pct: 8.6,
                ram_cap_bytes: None,
                cpu_cap_pct: None,
                assigned_cores: None,
                core_mode: CoreRestrictionMode::None,
                efficiency_mode: false,
                priority: PriorityClass::Normal,
            },
            SimulatedProcess {
                pid: 7402,
                name: "chrome.exe".to_string(),
                base_ram_bytes: 890 * MIB,
                current_ram_bytes: 890 * MIB,
                base_cpu_pct: 5.8,
                current_cpu_pct: 5.8,
                ram_cap_bytes: None,
                cpu_cap_pct: None,
                assigned_cores: None,
                core_mode: CoreRestrictionMode::None,
                efficiency_mode: false,
                priority: PriorityClass::Normal,
            },
            // Windows shell
            SimulatedProcess {
                pid: 2048,
                name: "explorer.exe".to_string(),
                base_ram_bytes: 290 * MIB,
                current_ram_bytes: 290 * MIB,
                base_cpu_pct: 1.1,
                current_cpu_pct: 1.1,
                ram_cap_bytes: None,
                cpu_cap_pct: None,
                assigned_cores: None,
                core_mode: CoreRestrictionMode::None,
                efficiency_mode: false,
                priority: PriorityClass::Normal,
            },
        ]
    }

    fn step_demo_simulation(&mut self) -> Vec<f32> {
        self.tick_counter = self.tick_counter.wrapping_add(1);
        let phase = self.tick_counter as f64 * 0.45;
        let logical_cores = self.topology.logical_count.max(1);

        for (idx, proc) in self.sim_processes.iter_mut().enumerate() {
            let wave = ((phase + idx as f64 * 1.1).sin()) as f32;
            let target_ram = match proc.ram_cap_bytes {
                Some(cap) => {
                    let jitter = 0.89 + (wave * 0.035);
                    ((cap as f64) * jitter as f64).max(32.0 * MIB as f64) as u64
                }
                None => {
                    let jitter = 1.0 + (wave * 0.04);
                    ((proc.base_ram_bytes as f64) * jitter as f64) as u64
                }
            };

            proc.current_ram_bytes =
                ((proc.current_ram_bytes as f64 * 0.55) + (target_ram as f64 * 0.45)) as u64;

            let target_cpu = match proc.cpu_cap_pct {
                Some(cap) => {
                    let eco_scale = if proc.efficiency_mode { 0.82 } else { 0.92 };
                    (cap * eco_scale + wave * (cap * 0.08)).clamp(0.2, cap)
                }
                None => (proc.base_cpu_pct + wave * (proc.base_cpu_pct * 0.08)).max(0.1),
            };
            proc.current_cpu_pct = proc.current_cpu_pct * 0.5 + target_cpu * 0.5;
        }

        // Compute realistic per-core heatmap load reacting directly to assigned core masks!
        let mut per_core = vec![0.0f32; logical_cores];
        for (core_idx, slot) in per_core.iter_mut().enumerate() {
            let idle_wave = (((phase * 0.7) + core_idx as f64 * 0.6).sin() * 1.5) as f32;
            *slot = (3.5 + idle_wave).max(1.0);
        }

        let all_cores: Vec<usize> = (0..logical_cores).collect();
        for (p_idx, proc) in self.sim_processes.iter().enumerate() {
            let total_core_load = proc.current_cpu_pct * logical_cores as f32;
            let targets: &[usize] = match &proc.assigned_cores {
                Some(cores) if !cores.is_empty() => cores.as_slice(),
                _ => all_cores.as_slice(),
            };
            let share = total_core_load / targets.len() as f32;
            for (pos, &core_idx) in targets.iter().enumerate() {
                if core_idx < logical_cores {
                    let jitter =
                        1.0 + (((phase + (p_idx + pos) as f64 * 0.85).cos()) as f32 * 0.16);
                    per_core[core_idx] += (share * jitter).max(0.0);
                }
            }
        }

        for (i, load) in per_core.iter_mut().enumerate() {
            *load = sanitize_pct(*load);
            if let Some(core_info) = self.topology.cores.get_mut(i) {
                core_info.usage_pct = *load;
            }
        }
        per_core
    }
}

impl PlatformBackend for MockBackend {
    fn snapshot(&mut self) -> SystemSnapshot {
        if self.demo_mode {
            let per_core_usage = self.step_demo_simulation();
            let processes: Vec<ProcessInfo> = self
                .sim_processes
                .iter()
                .map(|p| ProcessInfo {
                    pid: p.pid,
                    name: p.name.clone(),
                    ram_bytes: p.current_ram_bytes,
                    cpu_pct: sanitize_pct(p.current_cpu_pct),
                    is_anti_cheat_protected: false,
                    access_denied: false,
                })
                .collect();

            let proc_ram: u64 = processes.iter().map(|p| p.ram_bytes).sum();
            let used_ram_bytes = (proc_ram + 2150 * MIB).min(self.total_ram_bytes);
            let total_cpu_pct: f32 = sanitize_pct(
                processes
                    .iter()
                    .map(|p| p.cpu_pct)
                    .sum::<f32>()
                    .clamp(1.0, 99.0),
            );

            SystemSnapshot {
                total_ram_bytes: self.total_ram_bytes,
                used_ram_bytes,
                total_cpu_pct,
                logical_cores: self.topology.logical_count,
                processes,
                active_game_detected: None,
                is_elevated: true,
                os_name: "Windows 11 Pro (Demo Simulation)".to_string(),
                is_demo_mode: true,
                cpu_topology: self.topology.clone(),
                per_core_usage,
            }
        } else {
            let sys = self.sys.as_mut().expect("sysinfo initialized in live mode");
            sys.refresh_memory();
            sys.refresh_cpu_usage();
            sys.refresh_processes_specifics(
                sysinfo::ProcessesToUpdate::All,
                true,
                ProcessRefreshKind::new().with_memory().with_cpu(),
            );

            let logical_cores = sys.cpus().len().max(1);
            let total_ram_bytes = sys.total_memory();
            let used_ram_bytes = sys.used_memory();
            let total_cpu_pct = sanitize_pct(sys.global_cpu_usage());

            let per_core_usage: Vec<f32> = sys
                .cpus()
                .iter()
                .map(|c| sanitize_pct(c.cpu_usage()))
                .collect();
            for (i, &usage) in per_core_usage.iter().enumerate() {
                if let Some(core) = self.topology.cores.get_mut(i) {
                    core.usage_pct = usage;
                }
            }

            let processes: Vec<ProcessInfo> = sys
                .processes()
                .iter()
                .map(|(pid, process)| {
                    let name = process.name().to_string_lossy().to_string();
                    ProcessInfo {
                        pid: pid.as_u32(),
                        is_anti_cheat_protected: false,
                        name,
                        ram_bytes: process.memory(),
                        cpu_pct: sanitize_pct(process.cpu_usage() / logical_cores as f32),
                        access_denied: false,
                    }
                })
                .collect();

            let os_name = format!(
                "{} {} (Read-Only Telemetry / Simulated Caps)",
                System::name().unwrap_or_else(|| "Linux".to_string()),
                System::os_version().unwrap_or_default()
            );

            SystemSnapshot {
                total_ram_bytes,
                used_ram_bytes,
                total_cpu_pct,
                logical_cores,
                processes,
                active_game_detected: None,
                is_elevated: false,
                os_name: os_name.trim().to_string(),
                is_demo_mode: false,
                cpu_topology: self.topology.clone(),
                per_core_usage,
            }
        }
    }

    fn cpu_topology(&self) -> CpuTopology {
        self.topology.clone()
    }

    fn apply_background_budget(
        &mut self,
        pids: &[u32],
        app_name: &str,
        rule: &AppBudgetRule,
        ram_limit_bytes: u64,
    ) -> Result<EnforcementReport, String> {
        let mut report = EnforcementReport {
            app_name: app_name.to_string(),
            pids_targeted: pids.to_vec(),
            job_object_active: !pids.is_empty(),
            ..Default::default()
        };

        if pids.is_empty() {
            return Ok(report);
        }

        let per_pid_ram = (ram_limit_bytes / pids.len() as u64).max(32 * MIB);
        let per_pid_cpu = (rule.cpu_cap_pct / pids.len() as f32).max(0.5);

        if self.demo_mode {
            for &pid in pids {
                if pid == 0 || pid == 4 || pid == std::process::id() {
                    continue;
                }
                if let Some(proc) = self.sim_processes.iter_mut().find(|p| p.pid == pid) {
                    proc.ram_cap_bytes = Some(per_pid_ram);
                    proc.cpu_cap_pct = Some(per_pid_cpu);
                    proc.efficiency_mode = rule.efficiency_mode;
                    proc.priority = rule.priority_class;
                    if rule.trim_working_set && proc.current_ram_bytes > per_pid_ram {
                        proc.current_ram_bytes = ((proc.current_ram_bytes as f64 * 0.4)
                            + (per_pid_ram as f64 * 0.55))
                            as u64;
                    }
                    report.pids_succeeded.push(pid);
                }
            }
        } else {
            for &pid in pids {
                if pid != 0 && pid != 4 && pid != std::process::id() {
                    report.pids_succeeded.push(pid);
                }
            }
        }

        if !report.pids_succeeded.is_empty() {
            report.actions.push(EnforcementAction::JobMemoryCapApplied {
                limit_mb: ram_limit_bytes / MIB,
            });
            report
                .actions
                .push(EnforcementAction::JobCpuRateCapApplied {
                    cap_pct: rule.cpu_cap_pct.round().clamp(1.0, 100.0) as u32,
                });
            if rule.efficiency_mode {
                report
                    .actions
                    .push(EnforcementAction::EfficiencyModeEnabled);
            }
            report.actions.push(EnforcementAction::PrioritySet {
                priority: rule.priority_class,
            });
            if rule.trim_working_set {
                report.actions.push(EnforcementAction::WorkingSetTrimmed);
            }
            self.enforced_apps
                .insert(app_name.to_string(), report.pids_succeeded.clone());
        }

        Ok(report)
    }

    fn apply_core_mask(
        &mut self,
        pids: &[u32],
        app_name: &str,
        core_indices: &[usize],
        mode: CoreRestrictionMode,
        _is_game_process: bool,
    ) -> Result<String, String> {
        if pids.is_empty() {
            return Ok(format!("No running PIDs for {}", app_name));
        }
        if mode == CoreRestrictionMode::None || core_indices.is_empty() {
            return self.clear_core_mask(pids);
        }

        let valid_cores: Vec<usize> = core_indices
            .iter()
            .copied()
            .filter(|&c| c < self.topology.logical_count)
            .collect();
        if valid_cores.is_empty() {
            return Err(format!("No valid logical cores in mask for {}", app_name));
        }

        let mut applied_count = 0usize;
        for &pid in pids {
            if pid == 0 || pid == 4 || pid == std::process::id() {
                continue;
            }
            if self.demo_mode {
                if let Some(proc) = self.sim_processes.iter_mut().find(|p| p.pid == pid) {
                    proc.assigned_cores = Some(valid_cores.clone());
                    proc.core_mode = mode;
                    self.applied_core_masks
                        .insert(pid, (valid_cores.clone(), mode));
                    applied_count += 1;
                }
            } else {
                self.applied_core_masks
                    .insert(pid, (valid_cores.clone(), mode));
                applied_count += 1;
            }
        }

        Ok(format!(
            "Simulated {} ({} cores) applied to {} ({} PIDs)",
            mode.label(),
            valid_cores.len(),
            app_name,
            applied_count
        ))
    }

    fn clear_core_mask(&mut self, pids: &[u32]) -> Result<String, String> {
        let mut cleared = 0usize;
        for &pid in pids {
            if self.applied_core_masks.remove(&pid).is_some() {
                cleared += 1;
            }
            if self.demo_mode {
                if let Some(proc) = self.sim_processes.iter_mut().find(|p| p.pid == pid) {
                    if proc.assigned_cores.is_some() || proc.core_mode != CoreRestrictionMode::None
                    {
                        proc.assigned_cores = None;
                        proc.core_mode = CoreRestrictionMode::None;
                    }
                }
            }
        }
        Ok(format!("Cleared simulated core mask on {} PID(s)", cleared))
    }

    fn boost_unprotected_game(
        &mut self,
        pid: u32,
        game_core_mask: usize,
    ) -> Result<String, String> {
        if self.demo_mode {
            if let Some(proc) = self.sim_processes.iter_mut().find(|p| p.pid == pid) {
                proc.priority = PriorityClass::AboveNormal;
                if game_core_mask != 0 {
                    let indices: Vec<usize> = (0..self.topology.logical_count)
                        .filter(|&i| (game_core_mask & (1usize << i)) != 0)
                        .collect();
                    proc.assigned_cores = Some(indices);
                    proc.core_mode = CoreRestrictionMode::Affinity;
                }
            }
        }
        if !self.boosted_games.contains(&pid) {
            self.boosted_games.push(pid);
        }
        if game_core_mask == 0 {
            Ok(format!(
                "Simulated priority boost applied to PID {} (AboveNormal)",
                pid
            ))
        } else {
            Ok(format!(
                "Simulated boost applied to PID {} (game core mask 0x{:X}, priority AboveNormal)",
                pid, game_core_mask
            ))
        }
    }

    fn set_high_performance_power(&mut self, enable: bool) -> Result<String, String> {
        self.high_perf_power = enable;
        if enable {
            Ok("Simulated High Performance power plan enabled".to_string())
        } else {
            Ok("Simulated power plan restored to Balanced".to_string())
        }
    }

    fn set_start_with_windows(&self, enable: bool) -> Result<String, String> {
        self.start_with_windows.store(enable, Ordering::SeqCst);
        if enable {
            Ok("Simulated Start with Windows enabled (--minimized)".to_string())
        } else {
            Ok("Simulated Start with Windows disabled".to_string())
        }
    }

    fn is_start_with_windows_enabled(&self) -> bool {
        self.start_with_windows.load(Ordering::SeqCst)
    }

    fn restore_all(&mut self) -> Vec<String> {
        let mut restored = Vec::new();
        if self.demo_mode {
            for proc in &mut self.sim_processes {
                if proc.ram_cap_bytes.is_some()
                    || proc.cpu_cap_pct.is_some()
                    || proc.assigned_cores.is_some()
                    || proc.core_mode != CoreRestrictionMode::None
                    || proc.efficiency_mode
                    || proc.priority != PriorityClass::Normal
                {
                    proc.ram_cap_bytes = None;
                    proc.cpu_cap_pct = None;
                    proc.assigned_cores = None;
                    proc.core_mode = CoreRestrictionMode::None;
                    proc.efficiency_mode = false;
                    proc.priority = PriorityClass::Normal;
                }
            }
        }
        if !self.enforced_apps.is_empty() {
            let names: Vec<String> = self.enforced_apps.keys().cloned().collect();
            self.enforced_apps.clear();
            restored.push(format!(
                "Released simulated budgets for: {}",
                names.join(", ")
            ));
        }
        if !self.applied_core_masks.is_empty() {
            let count = self.applied_core_masks.len();
            self.applied_core_masks.clear();
            restored.push(format!(
                "Cleared simulated CPU Set / Affinity masks on {} PID(s)",
                count
            ));
        }
        if !self.boosted_games.is_empty() {
            self.boosted_games.clear();
            restored.push("Restored boosted game priority/affinity".to_string());
        }
        if self.high_perf_power {
            self.high_perf_power = false;
            restored.push("Restored previous Windows power plan".to_string());
        }
        restored
    }

    fn is_elevated(&self) -> bool {
        self.demo_mode
    }

    fn backend_name(&self) -> &'static str {
        if self.demo_mode {
            "Demo Simulator (16 GB / 16T Hybrid)"
        } else {
            "Host Telemetry (Non-Windows Simulation)"
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn demo_backend_allows_cpuset_and_affinity_on_valorant_and_all_processes() {
        let mut backend = MockBackend::new(true);
        let snap = backend.snapshot();

        // No process in demo snapshot should be marked protected.
        for proc in &snap.processes {
            assert!(
                !proc.is_anti_cheat_protected,
                "Process '{}' must not be flagged protected",
                proc.name
            );
        }

        let val_pid = snap
            .processes
            .iter()
            .find(|p| p.name == "VALORANT-Win64-Shipping.exe")
            .expect("Valorant present in demo")
            .pid;
        let vgc_pid = snap
            .processes
            .iter()
            .find(|p| p.name == "vgc.exe")
            .expect("vgc present in demo")
            .pid;

        // Valorant accepts BOTH CpuSet and Affinity cleanly without any "Protected" error!
        let cpuset_res = backend
            .apply_core_mask(
                &[val_pid],
                "VALORANT-Win64-Shipping.exe",
                &[0, 1, 2, 3],
                CoreRestrictionMode::CpuSet,
                true,
            )
            .expect("Valorant CpuSet should succeed");
        assert!(cpuset_res.contains("1 PIDs"));
        assert!(!cpuset_res.to_ascii_lowercase().contains("protected"));

        let affinity_res = backend
            .apply_core_mask(
                &[val_pid],
                "VALORANT-Win64-Shipping.exe",
                &[0, 2, 4, 6],
                CoreRestrictionMode::Affinity,
                true,
            )
            .expect("Valorant Affinity should succeed");
        assert!(affinity_res.contains("1 PIDs"));
        assert!(!affinity_res.to_ascii_lowercase().contains("protected"));

        // vgc.exe also accepts both CpuSet and Affinity cleanly!
        let vgc_res = backend
            .apply_core_mask(
                &[vgc_pid],
                "vgc.exe",
                &[8, 9],
                CoreRestrictionMode::Affinity,
                false,
            )
            .expect("vgc Affinity should succeed");
        assert!(vgc_res.contains("1 PIDs"));
    }
}
