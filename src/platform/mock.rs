use std::collections::HashMap;

use sysinfo::{CpuRefreshKind, MemoryRefreshKind, ProcessRefreshKind, RefreshKind, System};

use crate::allocator::is_anti_cheat_protected_process;
use crate::models::{
    AppBudgetRule, EnforcementAction, EnforcementReport, PriorityClass, ProcessInfo, SystemSnapshot,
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
    is_anti_cheat_protected: bool,
    ram_cap_bytes: Option<u64>,
    cpu_cap_pct: Option<f32>,
    pinned_mask: Option<usize>,
    efficiency_mode: bool,
    priority: PriorityClass,
}

/// Cross-platform fallback and interactive demo simulator backend.
///
/// - When `demo_mode == true`: simulates a 16 GB / 16-thread Windows 11 gaming PC running
///   Valorant, Riot Vanguard (`vgc.exe`, `vgtray.exe`), Spotify, Discord, and Chrome so users
///   and reviewers on Linux or Windows can watch RAM trimming & CPU caps react live.
/// - When `demo_mode == false`: reads real host telemetry via `sysinfo` and simulates
///   enforcement bookkeeping safely without touching host processes.
pub struct MockBackend {
    demo_mode: bool,
    tick_counter: u64,
    total_ram_bytes: u64,
    logical_cores: usize,
    sim_processes: Vec<SimulatedProcess>,
    sys: Option<System>,
    high_perf_power: bool,
    enforced_apps: HashMap<String, Vec<u32>>,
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
                logical_cores: 16,
                sim_processes: Self::initial_demo_processes(),
                sys: None,
                high_perf_power: false,
                enforced_apps: HashMap::new(),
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
            let logical_cores = sys.cpus().len().max(1);
            Self {
                demo_mode: false,
                tick_counter: 0,
                total_ram_bytes,
                logical_cores,
                sim_processes: Vec::new(),
                sys: Some(sys),
                high_perf_power: false,
                enforced_apps: HashMap::new(),
                boosted_games: Vec::new(),
            }
        }
    }

    fn initial_demo_processes() -> Vec<SimulatedProcess> {
        vec![
            // Valorant (~25.5% of 16 GB = ~4,180 MB) — protected by Riot Vanguard
            SimulatedProcess {
                pid: 4100,
                name: "VALORANT-Win64-Shipping.exe".to_string(),
                base_ram_bytes: 4180 * MIB,
                current_ram_bytes: 4180 * MIB,
                base_cpu_pct: 36.5,
                current_cpu_pct: 36.5,
                is_anti_cheat_protected: true,
                ram_cap_bytes: None,
                cpu_cap_pct: None,
                pinned_mask: None,
                efficiency_mode: false,
                priority: PriorityClass::Normal,
            },
            // Riot Vanguard kernel helper services
            SimulatedProcess {
                pid: 1120,
                name: "vgc.exe".to_string(),
                base_ram_bytes: 138 * MIB,
                current_ram_bytes: 138 * MIB,
                base_cpu_pct: 0.9,
                current_cpu_pct: 0.9,
                is_anti_cheat_protected: true,
                ram_cap_bytes: None,
                cpu_cap_pct: None,
                pinned_mask: None,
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
                is_anti_cheat_protected: true,
                ram_cap_bytes: None,
                cpu_cap_pct: None,
                pinned_mask: None,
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
                is_anti_cheat_protected: false,
                ram_cap_bytes: None,
                cpu_cap_pct: None,
                pinned_mask: None,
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
                is_anti_cheat_protected: false,
                ram_cap_bytes: None,
                cpu_cap_pct: None,
                pinned_mask: None,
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
                is_anti_cheat_protected: false,
                ram_cap_bytes: None,
                cpu_cap_pct: None,
                pinned_mask: None,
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
                is_anti_cheat_protected: false,
                ram_cap_bytes: None,
                cpu_cap_pct: None,
                pinned_mask: None,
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
                is_anti_cheat_protected: false,
                ram_cap_bytes: None,
                cpu_cap_pct: None,
                pinned_mask: None,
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
                is_anti_cheat_protected: false,
                ram_cap_bytes: None,
                cpu_cap_pct: None,
                pinned_mask: None,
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
                is_anti_cheat_protected: false,
                ram_cap_bytes: None,
                cpu_cap_pct: None,
                pinned_mask: None,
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
                is_anti_cheat_protected: false,
                ram_cap_bytes: None,
                cpu_cap_pct: None,
                pinned_mask: None,
                efficiency_mode: false,
                priority: PriorityClass::Normal,
            },
        ]
    }

    fn step_demo_simulation(&mut self) {
        self.tick_counter = self.tick_counter.wrapping_add(1);
        let phase = self.tick_counter as f64 * 0.45;

        for (idx, proc) in self.sim_processes.iter_mut().enumerate() {
            let wave = ((phase + idx as f64 * 1.1).sin()) as f32;
            let target_ram = match proc.ram_cap_bytes {
                Some(cap) => {
                    // Gently hover around 86%..93% of the per-PID share of the RAM cap.
                    let jitter = 0.89 + (wave * 0.035);
                    ((cap as f64) * jitter as f64).max(32.0 * MIB as f64) as u64
                }
                None => {
                    let jitter = 1.0 + (wave * 0.04);
                    ((proc.base_ram_bytes as f64) * jitter as f64) as u64
                }
            };

            // Smooth convergence so the UI visibly animates trimming and restoration.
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
    }
}

impl PlatformBackend for MockBackend {
    fn snapshot(&mut self) -> SystemSnapshot {
        if self.demo_mode {
            self.step_demo_simulation();
            let processes: Vec<ProcessInfo> = self
                .sim_processes
                .iter()
                .map(|p| ProcessInfo {
                    pid: p.pid,
                    name: p.name.clone(),
                    ram_bytes: p.current_ram_bytes,
                    cpu_pct: p.current_cpu_pct,
                    is_anti_cheat_protected: p.is_anti_cheat_protected,
                    access_denied: false,
                })
                .collect();

            // Add ~2.1 GB baseline Windows OS kernel/service overhead.
            let proc_ram: u64 = processes.iter().map(|p| p.ram_bytes).sum();
            let used_ram_bytes = (proc_ram + 2150 * MIB).min(self.total_ram_bytes);
            let total_cpu_pct: f32 = processes
                .iter()
                .map(|p| p.cpu_pct)
                .sum::<f32>()
                .clamp(1.0, 99.0);

            SystemSnapshot {
                total_ram_bytes: self.total_ram_bytes,
                used_ram_bytes,
                total_cpu_pct,
                logical_cores: self.logical_cores,
                processes,
                active_game_detected: None,
                is_elevated: true,
                os_name: "Windows 11 Pro (Demo Simulation)".to_string(),
                is_demo_mode: true,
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
            let total_cpu_pct = sys.global_cpu_usage();

            let processes: Vec<ProcessInfo> = sys
                .processes()
                .iter()
                .map(|(pid, process)| {
                    let name = process.name().to_string_lossy().to_string();
                    ProcessInfo {
                        pid: pid.as_u32(),
                        is_anti_cheat_protected: is_anti_cheat_protected_process(&name),
                        name,
                        ram_bytes: process.memory(),
                        cpu_pct: process.cpu_usage() / logical_cores as f32,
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
            }
        }
    }

    fn apply_background_budget(
        &mut self,
        pids: &[u32],
        app_name: &str,
        rule: &AppBudgetRule,
        ram_limit_bytes: u64,
        bg_core_mask: usize,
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
                if let Some(proc) = self.sim_processes.iter_mut().find(|p| p.pid == pid) {
                    if proc.is_anti_cheat_protected {
                        report
                            .actions
                            .push(EnforcementAction::SkippedAntiCheatProtected {
                                reason: format!(
                                    "Refused to modify protected process {}",
                                    proc.name
                                ),
                            });
                        continue;
                    }
                    proc.ram_cap_bytes = Some(per_pid_ram);
                    proc.cpu_cap_pct = Some(per_pid_cpu);
                    if rule.pin_to_background_cores {
                        proc.pinned_mask = Some(bg_core_mask);
                    }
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
            report.pids_succeeded.extend_from_slice(pids);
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
            if rule.pin_to_background_cores {
                report.actions.push(EnforcementAction::AffinityPinned {
                    core_mask: bg_core_mask,
                });
            }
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

    fn boost_unprotected_game(
        &mut self,
        pid: u32,
        game_core_mask: usize,
    ) -> Result<String, String> {
        if self.demo_mode {
            if let Some(proc) = self.sim_processes.iter_mut().find(|p| p.pid == pid) {
                if proc.is_anti_cheat_protected {
                    return Err(format!(
                        "Refused to boost anti-cheat protected process {} (PID {})",
                        proc.name, pid
                    ));
                }
                proc.priority = PriorityClass::AboveNormal;
                proc.pinned_mask = Some(game_core_mask);
            }
        }
        if !self.boosted_games.contains(&pid) {
            self.boosted_games.push(pid);
        }
        Ok(format!(
            "Simulated boost applied to PID {} (game core mask 0x{:X}, priority AboveNormal)",
            pid, game_core_mask
        ))
    }

    fn set_high_performance_power(&mut self, enable: bool) -> Result<String, String> {
        self.high_perf_power = enable;
        if enable {
            Ok("Simulated High Performance power plan enabled".to_string())
        } else {
            Ok("Simulated power plan restored to Balanced".to_string())
        }
    }

    fn restore_all(&mut self) -> Vec<String> {
        let mut restored = Vec::new();
        if self.demo_mode {
            for proc in &mut self.sim_processes {
                if proc.ram_cap_bytes.is_some()
                    || proc.cpu_cap_pct.is_some()
                    || proc.pinned_mask.is_some()
                    || proc.efficiency_mode
                    || proc.priority != PriorityClass::Normal
                {
                    proc.ram_cap_bytes = None;
                    proc.cpu_cap_pct = None;
                    proc.pinned_mask = None;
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
            "Demo Simulator (16 GB / 16 Cores)"
        } else {
            "Host Telemetry (Non-Windows Simulation)"
        }
    }
}
