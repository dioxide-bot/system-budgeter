#![cfg(windows)]

use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::mem::{size_of, zeroed};
use std::ptr;
use std::time::{Duration, Instant};

use sysinfo::{
    CpuRefreshKind, MemoryRefreshKind, ProcessRefreshKind, ProcessesToUpdate, RefreshKind, System,
};
use windows_sys::core::GUID;
use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, LocalFree, ERROR_ACCESS_DENIED, ERROR_INVALID_PARAMETER,
    ERROR_SUCCESS, FALSE, HANDLE, HLOCAL, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Security::{
    GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY,
};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectCpuRateControlInformation,
    SetInformationJobObject, JOBOBJECT_CPU_RATE_CONTROL_INFORMATION,
    JOBOBJECT_CPU_RATE_CONTROL_INFORMATION_0, JOB_OBJECT_CPU_RATE_CONTROL_ENABLE,
    JOB_OBJECT_CPU_RATE_CONTROL_HARD_CAP,
};
use windows_sys::Win32::System::Memory::{
    SetProcessWorkingSetSizeEx, QUOTA_LIMITS_HARDWS_MAX_DISABLE, QUOTA_LIMITS_HARDWS_MIN_DISABLE,
};
use windows_sys::Win32::System::Power::{PowerGetActiveScheme, PowerSetActiveScheme};
use windows_sys::Win32::System::ProcessStatus::K32EmptyWorkingSet;
use windows_sys::Win32::System::SystemInformation::{
    GetSystemInfo, GlobalMemoryStatusEx, MEMORYSTATUSEX, SYSTEM_INFO,
};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, GetPriorityClass, GetProcessAffinityMask, OpenProcess, OpenProcessToken,
    ProcessPowerThrottling, SetPriorityClass, SetProcessAffinityMask, SetProcessInformation,
    ABOVE_NORMAL_PRIORITY_CLASS, BELOW_NORMAL_PRIORITY_CLASS, HIGH_PRIORITY_CLASS,
    IDLE_PRIORITY_CLASS, NORMAL_PRIORITY_CLASS, PROCESS_ACCESS_RIGHTS, PROCESS_CREATION_FLAGS,
    PROCESS_POWER_THROTTLING_CURRENT_VERSION, PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
    PROCESS_POWER_THROTTLING_STATE, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_INFORMATION,
    PROCESS_SET_QUOTA, PROCESS_TERMINATE,
};

use crate::allocator::is_anti_cheat_protected_process;
use crate::models::{
    AppBudgetRule, EnforcementAction, EnforcementReport, PriorityClass, ProcessInfo, SystemSnapshot,
};
use crate::platform::PlatformBackend;

const MIB: u64 = 1024 * 1024;
/// Safe lower floor for minimum working set (64 MiB) so background apps never thrash.
const MIN_WORKING_SET_FLOOR_BYTES: u64 = 64 * MIB;
/// Minimum headroom between soft min and soft max working set (64 MiB).
const MIN_WORKING_SET_GAP_BYTES: u64 = 64 * MIB;
/// Cap on minimum working set floor so excess pages can still be trimmed under pressure.
const MAX_MIN_WORKING_SET_BYTES: u64 = 512 * MIB;
/// Minimum cooldown between `K32EmptyWorkingSet` trims on the same PID to avoid audio stutter.
const TRIM_COOLDOWN: Duration = Duration::from_secs(4);

/// Windows High Performance power scheme (`GUID_MIN_POWER_SAVINGS`).
const GUID_MIN_POWER_SAVINGS: GUID = GUID::from_u128(0x8c5e7fda_e8bf_4a96_9a85_a6e23a8c635c);

/// Strictly minimal Win32 access mask for managed background apps:
/// - `PROCESS_SET_INFORMATION | PROCESS_QUERY_LIMITED_INFORMATION`: affinity, priority, EcoQoS
/// - `PROCESS_SET_QUOTA | PROCESS_TERMINATE`: required by `AssignProcessToJobObject` and
///   `SetProcessWorkingSetSizeEx` / `K32EmptyWorkingSet`.
///
/// NEVER requests `PROCESS_VM_READ`, `PROCESS_VM_WRITE`, or `PROCESS_ALL_ACCESS`.
const BACKGROUND_FULL_ACCESS: PROCESS_ACCESS_RIGHTS = PROCESS_SET_INFORMATION
    | PROCESS_QUERY_LIMITED_INFORMATION
    | PROCESS_SET_QUOTA
    | PROCESS_TERMINATE;

/// Minimal access mask for scheduling-only changes (fallback for background apps and
/// unprotected game boost). NEVER requests memory read/write or terminate access.
const SCHEDULING_ONLY_ACCESS: PROCESS_ACCESS_RIGHTS =
    PROCESS_SET_INFORMATION | PROCESS_QUERY_LIMITED_INFORMATION;

/// Access mask used during cleanup restoration (affinity, priority, EcoQoS, working-set reset).
const RESTORE_FULL_ACCESS: PROCESS_ACCESS_RIGHTS =
    PROCESS_SET_INFORMATION | PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SET_QUOTA;

/// RAII wrapper around a Win32 `HANDLE` guaranteeing leak-free `CloseHandle` on drop.
struct OwnedHandle(HANDLE);

// SAFETY: Win32 kernel object handles (process, token, and Job Object handles) are process-wide
// opaque identifiers safe to move or share across threads when synchronized by `Win32Backend`.
unsafe impl Send for OwnedHandle {}
unsafe impl Sync for OwnedHandle {}

impl OwnedHandle {
    fn from_raw(raw: HANDLE) -> Option<Self> {
        if raw.is_null() || raw == INVALID_HANDLE_VALUE {
            None
        } else {
            Some(Self(raw))
        }
    }

    fn raw(&self) -> HANDLE {
        self.0
    }
}

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        if !self.0.is_null() && self.0 != INVALID_HANDLE_VALUE {
            // SAFETY: `self.0` is an exclusively owned valid Win32 handle.
            unsafe {
                CloseHandle(self.0);
            }
        }
    }
}

/// Active per-application Windows Job Object enforcing a hard CPU rate cap.
struct ManagedJob {
    handle: OwnedHandle,
    cpu_rate: u32,
    assigned_pids: HashSet<u32>,
    ineligible_pids: HashSet<u32>,
}

/// Original OS scheduling state captured before CoreAlloc's first modification to a PID.
#[derive(Clone, Copy, Debug, Default)]
struct SavedProcessState {
    original_affinity: Option<usize>,
    original_priority: Option<PROCESS_CREATION_FLAGS>,
    eco_qos_applied: bool,
    working_set_modified: bool,
}

/// Real Windows OS backend using Job Objects, CPU core affinity pinning, priority classes,
/// EcoQoS (`ProcessPowerThrottling`), soft working-set caps + trimming, and Power Plan control.
///
/// Designed to be 100% anti-cheat safe:
/// - NEVER uses `PROCESS_VM_READ`, `PROCESS_VM_WRITE`, `PROCESS_ALL_ACCESS`, or code injection.
/// - Refuses to open handles to anti-cheat protected processes (Valorant/Vanguard/EAC/BattlEye).
/// - Automatically restores every modified process, Job Object, and power scheme on `Drop`.
pub struct Win32Backend {
    sys: System,
    elevated: bool,
    job_objects: HashMap<String, ManagedJob>,
    saved_processes: HashMap<u32, SavedProcessState>,
    saved_power_scheme: Option<GUID>,
    last_pid_ram: HashMap<u32, u64>,
    last_pid_names: HashMap<u32, String>,
    last_trimmed_at: HashMap<u32, Instant>,
}

impl Default for Win32Backend {
    fn default() -> Self {
        Self::new()
    }
}

impl Win32Backend {
    pub fn new() -> Self {
        let mut sys = System::new_with_specifics(
            RefreshKind::new()
                .with_memory(MemoryRefreshKind::everything())
                .with_cpu(CpuRefreshKind::new().with_cpu_usage())
                .with_processes(ProcessRefreshKind::new().with_memory().with_cpu()),
        );
        sys.refresh_memory();
        sys.refresh_cpu_usage();
        sys.refresh_processes_specifics(
            ProcessesToUpdate::All,
            true,
            ProcessRefreshKind::new().with_memory().with_cpu(),
        );

        let elevated = Self::detect_elevation();

        Self {
            sys,
            elevated,
            job_objects: HashMap::new(),
            saved_processes: HashMap::new(),
            saved_power_scheme: None,
            last_pid_ram: HashMap::new(),
            last_pid_names: HashMap::new(),
            last_trimmed_at: HashMap::new(),
        }
    }

    /// Detects whether CoreAlloc is running with elevated Administrator privileges via
    /// `OpenProcessToken` + `GetTokenInformation(TokenElevation)`.
    fn detect_elevation() -> bool {
        // SAFETY: `GetCurrentProcess` returns a pseudo-handle that does not need to be closed.
        // `OpenProcessToken` writes a real handle into `token_raw` on success, immediately wrapped
        // in `OwnedHandle` for guaranteed `CloseHandle`.
        unsafe {
            let mut token_raw: HANDLE = ptr::null_mut();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token_raw) == 0 {
                return false;
            }
            let Some(token) = OwnedHandle::from_raw(token_raw) else {
                return false;
            };

            let mut elevation = TOKEN_ELEVATION { TokenIsElevated: 0 };
            let mut return_len: u32 = 0;
            let ok = GetTokenInformation(
                token.raw(),
                TokenElevation,
                (&mut elevation as *mut TOKEN_ELEVATION).cast::<c_void>(),
                size_of::<TOKEN_ELEVATION>() as u32,
                &mut return_len,
            );
            ok != 0 && elevation.TokenIsElevated != 0
        }
    }

    /// Reads total and used physical RAM from `GlobalMemoryStatusEx`, returning `None` on failure
    /// so the caller can fall back to `sysinfo`.
    fn query_physical_memory() -> Option<(u64, u64)> {
        // SAFETY: `MEMORYSTATUSEX` is a POD struct zero-initialized with `dwLength` set to its size.
        unsafe {
            let mut mem: MEMORYSTATUSEX = zeroed();
            mem.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
            if GlobalMemoryStatusEx(&mut mem) != 0 && mem.ullTotalPhys > 0 {
                let total = mem.ullTotalPhys;
                let used = total.saturating_sub(mem.ullAvailPhys);
                Some((total, used))
            } else {
                None
            }
        }
    }

    /// Reads logical processor count via `GetSystemInfo` as a safe fallback.
    fn query_logical_cores() -> usize {
        // SAFETY: `SYSTEM_INFO` is a POD struct initialized by `GetSystemInfo`.
        unsafe {
            let mut info: SYSTEM_INFO = zeroed();
            GetSystemInfo(&mut info);
            (info.dwNumberOfProcessors as usize).max(1)
        }
    }

    /// Converts CoreAlloc's `PriorityClass` enum to the corresponding Win32 priority class constant.
    fn map_priority_class(priority: PriorityClass) -> PROCESS_CREATION_FLAGS {
        match priority {
            PriorityClass::Idle => IDLE_PRIORITY_CLASS,
            PriorityClass::BelowNormal => BELOW_NORMAL_PRIORITY_CLASS,
            PriorityClass::Normal => NORMAL_PRIORITY_CLASS,
            PriorityClass::AboveNormal => ABOVE_NORMAL_PRIORITY_CLASS,
            PriorityClass::High => HIGH_PRIORITY_CLASS,
        }
    }

    /// Converts a percentage (`1.0..=100.0`) to Win32 `CpuRate` (`100..=10000`, where 10000 = 100%).
    fn compute_job_cpu_rate(cpu_cap_pct: f32) -> u32 {
        let pct = if cpu_cap_pct.is_finite() {
            cpu_cap_pct
        } else {
            100.0
        };
        (pct * 100.0).round().clamp(100.0, 10_000.0) as u32
    }

    /// Applies a hard CPU rate cap to an existing Job Object handle.
    fn set_job_cpu_rate(job: &OwnedHandle, cpu_rate: u32) -> Result<(), u32> {
        let info = JOBOBJECT_CPU_RATE_CONTROL_INFORMATION {
            ControlFlags: JOB_OBJECT_CPU_RATE_CONTROL_ENABLE | JOB_OBJECT_CPU_RATE_CONTROL_HARD_CAP,
            Anonymous: JOBOBJECT_CPU_RATE_CONTROL_INFORMATION_0 { CpuRate: cpu_rate },
        };
        // SAFETY: `job.raw()` is a valid Job Object handle and `info` has exact struct size.
        let ok = unsafe {
            SetInformationJobObject(
                job.raw(),
                JobObjectCpuRateControlInformation,
                (&info as *const JOBOBJECT_CPU_RATE_CONTROL_INFORMATION).cast::<c_void>(),
                size_of::<JOBOBJECT_CPU_RATE_CONTROL_INFORMATION>() as u32,
            )
        };
        if ok != 0 {
            Ok(())
        } else {
            Err(unsafe { GetLastError() })
        }
    }

    /// Ensures a Job Object exists for `app_name` and is configured with `cpu_rate`.
    fn ensure_job_object(&mut self, app_name: &str, cpu_rate: u32) -> Result<bool, String> {
        if let Some(existing) = self.job_objects.get_mut(app_name) {
            if existing.cpu_rate != cpu_rate {
                Self::set_job_cpu_rate(&existing.handle, cpu_rate).map_err(|err| {
                    format!(
                        "SetInformationJobObject(CpuRate={}) failed for '{}' (Win32 error {})",
                        cpu_rate, app_name, err
                    )
                })?;
                existing.cpu_rate = cpu_rate;
            }
            return Ok(true);
        }

        // SAFETY: Creating an unnamed Job Object with default security attributes.
        let raw_job = unsafe { CreateJobObjectW(ptr::null(), ptr::null()) };
        let Some(handle) = OwnedHandle::from_raw(raw_job) else {
            let err = unsafe { GetLastError() };
            return Err(format!(
                "CreateJobObjectW failed for '{}' (Win32 error {})",
                app_name, err
            ));
        };

        Self::set_job_cpu_rate(&handle, cpu_rate).map_err(|err| {
            format!(
                "SetInformationJobObject(CpuRate={}) failed for '{}' (Win32 error {})",
                cpu_rate, app_name, err
            )
        })?;

        self.job_objects.insert(
            app_name.to_string(),
            ManagedJob {
                handle,
                cpu_rate,
                assigned_pids: HashSet::new(),
                ineligible_pids: HashSet::new(),
            },
        );
        Ok(true)
    }

    /// Opens a process with `BACKGROUND_FULL_ACCESS`, gracefully falling back to
    /// `SCHEDULING_ONLY_ACCESS` if quota/job rights are denied.
    /// Returns `Ok((handle, has_quota_and_job_rights))` or `Err(win32_error)`.
    fn open_background_process(pid: u32) -> Result<(OwnedHandle, bool), u32> {
        // SAFETY: `OpenProcess` with non-memory-invasive rights; result immediately wrapped.
        let raw_full = unsafe { OpenProcess(BACKGROUND_FULL_ACCESS, FALSE, pid) };
        if let Some(h) = OwnedHandle::from_raw(raw_full) {
            return Ok((h, true));
        }

        let err_full = unsafe { GetLastError() };
        if err_full == ERROR_ACCESS_DENIED {
            let raw_sched = unsafe { OpenProcess(SCHEDULING_ONLY_ACCESS, FALSE, pid) };
            if let Some(h) = OwnedHandle::from_raw(raw_sched) {
                return Ok((h, false));
            }
            return Err(unsafe { GetLastError() });
        }

        Err(err_full)
    }

    /// Computes a guaranteed-valid affinity mask intersected with the OS `system_mask`.
    fn sanitize_affinity_mask(requested_mask: usize, system_mask: usize) -> usize {
        if system_mask == 0 {
            return requested_mask.max(1);
        }
        let masked = requested_mask & system_mask;
        if masked != 0 {
            return masked;
        }
        // Fallback to the highest available logical core bit in `system_mask`.
        let highest_bit = (usize::BITS - 1) - system_mask.leading_zeros();
        let tail_bit = 1usize << highest_bit;
        if (tail_bit & system_mask) != 0 {
            tail_bit
        } else {
            system_mask
        }
    }

    /// Applies or clears Windows 10/11 Efficiency Mode (EcoQoS) via `SetProcessInformation`.
    fn set_eco_qos(handle: &OwnedHandle, enable: bool) -> bool {
        // When disabling/restoring, passing `ControlMask = 0, StateMask = 0` hands execution speed
        // selection back to Windows default scheduling.
        let state = PROCESS_POWER_THROTTLING_STATE {
            Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
            ControlMask: if enable {
                PROCESS_POWER_THROTTLING_EXECUTION_SPEED
            } else {
                0
            },
            StateMask: if enable {
                PROCESS_POWER_THROTTLING_EXECUTION_SPEED
            } else {
                0
            },
        };

        // SAFETY: `handle.raw()` is valid and `state` matches `ProcessPowerThrottling` layout.
        let ok = unsafe {
            SetProcessInformation(
                handle.raw(),
                ProcessPowerThrottling,
                (&state as *const PROCESS_POWER_THROTTLING_STATE).cast::<c_void>(),
                size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
            )
        };
        ok != 0
    }

    /// Computes safe soft working-set `(min_ws, max_ws)` bounds with guaranteed >= 64 MiB floor
    /// and >= 64 MiB gap so background apps stay responsive without OOM crashes or page thrashing.
    fn compute_safe_working_set_bounds(ram_limit_bytes: u64, pid_count: usize) -> (usize, usize) {
        let divisor = (pid_count.max(1)) as u64;
        let per_pid_share = ram_limit_bytes / divisor;
        let min_ws_u64 =
            (per_pid_share / 2).clamp(MIN_WORKING_SET_FLOOR_BYTES, MAX_MIN_WORKING_SET_BYTES);
        let max_ws_u64 = per_pid_share.max(min_ws_u64.saturating_add(MIN_WORKING_SET_GAP_BYTES));

        let max_safe_usize = usize::MAX - 1;
        let min_ws = usize::try_from(min_ws_u64)
            .unwrap_or(max_safe_usize / 2)
            .min(max_safe_usize.saturating_sub(1));
        let max_ws = usize::try_from(max_ws_u64)
            .unwrap_or(max_safe_usize)
            .clamp(min_ws.saturating_add(1), max_safe_usize);
        (min_ws, max_ws)
    }

    /// Returns `true` if `pid` must never be opened or modified (kernel/system/self/anti-cheat).
    fn is_forbidden_pid(&self, pid: u32) -> Option<String> {
        if pid == 0 || pid == 4 {
            return Some(format!("System kernel PID {} is protected", pid));
        }
        if pid == std::process::id() {
            return Some("Refused to throttle CoreAlloc's own process".to_string());
        }
        if let Some(name) = self.last_pid_names.get(&pid) {
            if is_anti_cheat_protected_process(name) {
                return Some(format!(
                    "Refused to open anti-cheat protected process '{}' (PID {})",
                    name, pid
                ));
            }
        }
        None
    }
}

impl PlatformBackend for Win32Backend {
    fn snapshot(&mut self) -> SystemSnapshot {
        self.sys.refresh_memory();
        self.sys.refresh_cpu_usage();
        self.sys.refresh_processes_specifics(
            ProcessesToUpdate::All,
            true,
            ProcessRefreshKind::new().with_memory().with_cpu(),
        );

        let (total_ram_bytes, used_ram_bytes) = Self::query_physical_memory()
            .unwrap_or_else(|| (self.sys.total_memory(), self.sys.used_memory()));

        let logical_cores = {
            let from_sysinfo = self.sys.cpus().len();
            if from_sysinfo > 0 {
                from_sysinfo
            } else {
                Self::query_logical_cores()
            }
        };

        let total_cpu_pct = self.sys.global_cpu_usage().clamp(0.0, 100.0);
        let core_divisor = logical_cores as f32;

        self.last_pid_ram.clear();
        self.last_pid_names.clear();

        let mut processes = Vec::with_capacity(self.sys.processes().len());
        for (pid, proc_info) in self.sys.processes() {
            let pid_u32 = pid.as_u32();
            let name = proc_info.name().to_string_lossy().into_owned();
            let ram_bytes = proc_info.memory();
            let cpu_pct = (proc_info.cpu_usage() / core_divisor).clamp(0.0, 100.0);
            let protected = is_anti_cheat_protected_process(&name);

            self.last_pid_ram.insert(pid_u32, ram_bytes);
            self.last_pid_names.insert(pid_u32, name.clone());

            processes.push(ProcessInfo {
                pid: pid_u32,
                name,
                ram_bytes,
                cpu_pct,
                is_anti_cheat_protected: protected,
                access_denied: false,
            });
        }

        // Prune stale trim timestamps for exited PIDs.
        self.last_trimmed_at
            .retain(|pid, _| self.last_pid_names.contains_key(pid));

        let os_name = System::long_os_version().unwrap_or_else(|| "Windows".to_string());

        SystemSnapshot {
            total_ram_bytes,
            used_ram_bytes,
            total_cpu_pct,
            logical_cores,
            processes,
            active_game_detected: None,
            is_elevated: self.elevated,
            os_name,
            is_demo_mode: false,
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
            ..Default::default()
        };

        if pids.is_empty() {
            return Ok(report);
        }

        // 1. Create or update the per-app Windows Job Object for hard CPU rate control.
        let cpu_rate = Self::compute_job_cpu_rate(rule.cpu_cap_pct);
        let job_ready = match self.ensure_job_object(app_name, cpu_rate) {
            Ok(ready) => ready,
            Err(warning) => {
                report.warnings.push(warning);
                false
            }
        };

        let group_ram_bytes: u64 = pids
            .iter()
            .filter_map(|pid| self.last_pid_ram.get(pid).copied())
            .sum();
        let group_over_ram_budget = ram_limit_bytes > 0 && group_ram_bytes > ram_limit_bytes;
        let per_pid_share = ram_limit_bytes / (pids.len().max(1) as u64);
        let (min_ws, max_ws) = Self::compute_safe_working_set_bounds(ram_limit_bytes, pids.len());
        let target_priority = Self::map_priority_class(rule.priority_class);
        let now = Instant::now();

        let mut any_job_assigned = false;
        let mut any_affinity_pinned = false;
        let mut last_effective_mask = bg_core_mask;
        let mut any_eco_qos = false;
        let mut any_priority_set = false;
        let mut any_ram_cap_set = false;
        let mut any_ws_trimmed = false;

        for &pid in pids {
            // Defense-in-depth: never touch system PIDs, self, or anti-cheat protected processes.
            if let Some(reason) = self.is_forbidden_pid(pid) {
                report
                    .actions
                    .push(EnforcementAction::SkippedAntiCheatProtected { reason });
                continue;
            }

            let (proc_handle, has_quota_rights) = match Self::open_background_process(pid) {
                Ok(pair) => pair,
                Err(ERROR_INVALID_PARAMETER) => {
                    // Process exited between snapshot and enforcement tick; skip cleanly.
                    continue;
                }
                Err(err) => {
                    report.pids_access_denied.push(pid);
                    let reason = if err == ERROR_ACCESS_DENIED {
                        "ERROR_ACCESS_DENIED (process may be elevated or protected)".to_string()
                    } else {
                        format!("OpenProcess failed (Win32 error {})", err)
                    };
                    report
                        .actions
                        .push(EnforcementAction::AccessDenied { pid, reason });
                    continue;
                }
            };

            let mut pid_succeeded = false;

            // 2. Assign process to the app's Job Object (hard CPU rate cap).
            if job_ready && has_quota_rights {
                if let Some(job) = self.job_objects.get_mut(app_name) {
                    if job.assigned_pids.contains(&pid) {
                        any_job_assigned = true;
                        pid_succeeded = true;
                    } else if !job.ineligible_pids.contains(&pid) {
                        // SAFETY: Both handles are valid owned Win32 handles.
                        let assigned = unsafe {
                            AssignProcessToJobObject(job.handle.raw(), proc_handle.raw())
                        };
                        if assigned != 0 {
                            job.assigned_pids.insert(pid);
                            any_job_assigned = true;
                            pid_succeeded = true;
                        } else {
                            let err = unsafe { GetLastError() };
                            job.ineligible_pids.insert(pid);
                            if err == ERROR_ACCESS_DENIED {
                                report.warnings.push(format!(
                                    "PID {}: already in an incompatible/sandboxed Job Object (ERROR_ACCESS_DENIED); applying affinity/priority/EcoQoS fallback",
                                    pid
                                ));
                            } else {
                                report.warnings.push(format!(
                                    "PID {}: AssignProcessToJobObject failed (Win32 error {}); applying affinity/priority/EcoQoS fallback",
                                    pid, err
                                ));
                            }
                        }
                    }
                }
            }

            let saved = self.saved_processes.entry(pid).or_default();

            // 3. CPU Core Pinning (`GetProcessAffinityMask` + `SetProcessAffinityMask`).
            let mut proc_mask: usize = 0;
            let mut sys_mask: usize = 0;
            // SAFETY: `proc_handle.raw()` has `PROCESS_QUERY_LIMITED_INFORMATION`.
            let got_affinity = unsafe {
                GetProcessAffinityMask(proc_handle.raw(), &mut proc_mask, &mut sys_mask) != 0
            };
            if got_affinity && saved.original_affinity.is_none() && proc_mask != 0 {
                saved.original_affinity = Some(proc_mask);
            }

            if rule.pin_to_background_cores {
                let effective_mask = if got_affinity {
                    Self::sanitize_affinity_mask(bg_core_mask, sys_mask)
                } else {
                    bg_core_mask.max(1)
                };
                // SAFETY: `proc_handle.raw()` has `PROCESS_SET_INFORMATION` and `effective_mask`
                // is strictly a non-zero subset of `sys_mask`.
                if unsafe { SetProcessAffinityMask(proc_handle.raw(), effective_mask) } != 0 {
                    any_affinity_pinned = true;
                    last_effective_mask = effective_mask;
                    pid_succeeded = true;
                }
            } else if let Some(orig_mask) = saved.original_affinity {
                let _ = unsafe { SetProcessAffinityMask(proc_handle.raw(), orig_mask) };
            }

            // 4. Priority Class (`GetPriorityClass` + `SetPriorityClass`).
            if saved.original_priority.is_none() {
                // SAFETY: `proc_handle.raw()` has `PROCESS_QUERY_LIMITED_INFORMATION`.
                let orig_prio = unsafe { GetPriorityClass(proc_handle.raw()) };
                if orig_prio != 0 {
                    saved.original_priority = Some(orig_prio);
                }
            }
            // SAFETY: `proc_handle.raw()` has `PROCESS_SET_INFORMATION`.
            if unsafe { SetPriorityClass(proc_handle.raw(), target_priority) } != 0 {
                any_priority_set = true;
                pid_succeeded = true;
            }

            // 5. Windows 10/11 Efficiency Mode / EcoQoS (`ProcessPowerThrottling`).
            if rule.efficiency_mode {
                if Self::set_eco_qos(&proc_handle, true) {
                    saved.eco_qos_applied = true;
                    any_eco_qos = true;
                    pid_succeeded = true;
                }
            } else if saved.eco_qos_applied && Self::set_eco_qos(&proc_handle, false) {
                saved.eco_qos_applied = false;
            }

            // 6. Soft RAM Working Set Cap & Trimming (never hard-OOM-crashes background apps).
            if has_quota_rights && ram_limit_bytes > 0 {
                // SAFETY: Soft bounds (`HARDWS_MIN_DISABLE | HARDWS_MAX_DISABLE`) with >= 64 MiB
                // floor and >= 64 MiB gap gently page excess memory without crashing the app.
                let ws_ok = unsafe {
                    SetProcessWorkingSetSizeEx(
                        proc_handle.raw(),
                        min_ws,
                        max_ws,
                        QUOTA_LIMITS_HARDWS_MIN_DISABLE | QUOTA_LIMITS_HARDWS_MAX_DISABLE,
                    )
                };
                if ws_ok != 0 {
                    saved.working_set_modified = true;
                    any_ram_cap_set = true;
                    pid_succeeded = true;
                }

                if rule.trim_working_set && group_over_ram_budget {
                    let pid_ram = self.last_pid_ram.get(&pid).copied().unwrap_or(0);
                    let cooldown_ok = self
                        .last_trimmed_at
                        .get(&pid)
                        .map(|last| now.duration_since(*last) >= TRIM_COOLDOWN)
                        .unwrap_or(true);

                    if cooldown_ok && (pid_ram > per_pid_share || pid_ram > 32 * MIB) {
                        // SAFETY: Moves excess pages cleanly to standby/pagefile.
                        if unsafe { K32EmptyWorkingSet(proc_handle.raw()) } != 0 {
                            self.last_trimmed_at.insert(pid, now);
                            any_ws_trimmed = true;
                            pid_succeeded = true;
                        }
                    }
                }
            }

            if pid_succeeded {
                report.pids_succeeded.push(pid);
            } else {
                report.pids_access_denied.push(pid);
            }
        }

        report.job_object_active = any_job_assigned;

        if any_ram_cap_set {
            report.actions.push(EnforcementAction::JobMemoryCapApplied {
                limit_mb: ram_limit_bytes / MIB,
            });
        }
        if any_job_assigned {
            report
                .actions
                .push(EnforcementAction::JobCpuRateCapApplied {
                    cap_pct: rule.cpu_cap_pct.round().clamp(1.0, 100.0) as u32,
                });
        }
        if any_affinity_pinned {
            report.actions.push(EnforcementAction::AffinityPinned {
                core_mask: last_effective_mask,
            });
        }
        if any_eco_qos {
            report
                .actions
                .push(EnforcementAction::EfficiencyModeEnabled);
        }
        if any_priority_set {
            report.actions.push(EnforcementAction::PrioritySet {
                priority: rule.priority_class,
            });
        }
        if any_ws_trimmed {
            report.actions.push(EnforcementAction::WorkingSetTrimmed);
        }

        Ok(report)
    }

    fn boost_unprotected_game(
        &mut self,
        pid: u32,
        game_core_mask: usize,
    ) -> Result<String, String> {
        if let Some(reason) = self.is_forbidden_pid(pid) {
            return Err(reason);
        }

        // Strictly minimal access rights: NEVER `PROCESS_VM_READ`, `PROCESS_VM_WRITE`, or `PROCESS_ALL_ACCESS`.
        let raw_handle = unsafe { OpenProcess(SCHEDULING_ONLY_ACCESS, FALSE, pid) };
        let Some(proc_handle) = OwnedHandle::from_raw(raw_handle) else {
            let err = unsafe { GetLastError() };
            if err == ERROR_ACCESS_DENIED {
                return Err(format!(
                    "Access denied (ERROR_ACCESS_DENIED) for game PID {} — likely protected by kernel anti-cheat (e.g. Riot Vanguard/EAC) or elevated",
                    pid
                ));
            }
            return Err(format!(
                "Could not open game PID {} for scheduling boost (Win32 error {})",
                pid, err
            ));
        };

        let saved = self.saved_processes.entry(pid).or_default();

        // Save original priority before boosting.
        if saved.original_priority.is_none() {
            let orig_prio = unsafe { GetPriorityClass(proc_handle.raw()) };
            if orig_prio != 0 {
                saved.original_priority = Some(orig_prio);
            }
        }

        // Save original affinity and resolve a valid game core mask.
        let mut proc_mask: usize = 0;
        let mut sys_mask: usize = 0;
        let got_affinity = unsafe {
            GetProcessAffinityMask(proc_handle.raw(), &mut proc_mask, &mut sys_mask) != 0
        };
        if got_affinity && saved.original_affinity.is_none() && proc_mask != 0 {
            saved.original_affinity = Some(proc_mask);
        }

        let priority_ok = unsafe { SetPriorityClass(proc_handle.raw(), HIGH_PRIORITY_CLASS) != 0 };

        let mut affinity_note = String::new();
        if game_core_mask != 0 {
            let effective_mask = if got_affinity {
                Self::sanitize_affinity_mask(game_core_mask, sys_mask)
            } else {
                game_core_mask
            };
            if unsafe { SetProcessAffinityMask(proc_handle.raw(), effective_mask) } != 0 {
                affinity_note = format!(", pinned to core mask 0x{:X}", effective_mask);
            }
        }

        if !priority_ok && affinity_note.is_empty() {
            let err = unsafe { GetLastError() };
            return Err(format!(
                "Failed to apply scheduling boost to PID {} (Win32 error {})",
                pid, err
            ));
        }

        Ok(format!(
            "Boosted unprotected game PID {} (priority High{})",
            pid, affinity_note
        ))
    }

    fn set_high_performance_power(&mut self, enable: bool) -> Result<String, String> {
        if enable {
            let newly_saved = if self.saved_power_scheme.is_none() {
                let mut active_ptr: *mut GUID = ptr::null_mut();
                // SAFETY: `PowerGetActiveScheme` allocates a `GUID` freed below via `LocalFree`.
                let err = unsafe { PowerGetActiveScheme(ptr::null_mut(), &mut active_ptr) };
                if err != ERROR_SUCCESS || active_ptr.is_null() {
                    return Err(format!("PowerGetActiveScheme failed (Win32 error {})", err));
                }
                let prev_guid = unsafe { *active_ptr };
                unsafe {
                    LocalFree(active_ptr.cast::<c_void>() as HLOCAL);
                }
                self.saved_power_scheme = Some(prev_guid);
                true
            } else {
                false
            };

            // SAFETY: Switching active power scheme to built-in High Performance GUID.
            let err = unsafe { PowerSetActiveScheme(ptr::null_mut(), &GUID_MIN_POWER_SAVINGS) };
            if err == ERROR_SUCCESS {
                Ok("Switched Windows power plan to High Performance".to_string())
            } else {
                if newly_saved {
                    self.saved_power_scheme = None;
                }
                Err(format!(
                    "PowerSetActiveScheme(High Performance) failed (Win32 error {}) — plan may be unavailable on Modern Standby systems",
                    err
                ))
            }
        } else if let Some(prev_guid) = self.saved_power_scheme.take() {
            // SAFETY: Restoring previously captured active Windows power scheme GUID.
            let err = unsafe { PowerSetActiveScheme(ptr::null_mut(), &prev_guid) };
            if err == ERROR_SUCCESS {
                Ok("Restored original Windows power plan".to_string())
            } else {
                Err(format!(
                    "Failed to restore original Windows power plan (Win32 error {})",
                    err
                ))
            }
        } else {
            Ok("Power plan unchanged (no previous scheme saved)".to_string())
        }
    }

    fn restore_all(&mut self) -> Vec<String> {
        let mut summary = Vec::new();

        // 1. Close all Job Object handles first, immediately releasing OS CPU rate caps.
        let job_count = self.job_objects.len();
        if job_count > 0 {
            self.job_objects.clear();
            summary.push(format!(
                "Closed {} Windows Job Object(s) and released CPU rate caps",
                job_count
            ));
        }

        // 2. Restore affinity, priority, EcoQoS, and working-set limits for every touched PID.
        let mut restored_procs = 0usize;
        let saved_entries: Vec<(u32, SavedProcessState)> = self.saved_processes.drain().collect();
        for (pid, saved) in saved_entries {
            let (proc_handle, has_quota) = {
                let raw_full = unsafe { OpenProcess(RESTORE_FULL_ACCESS, FALSE, pid) };
                if let Some(h) = OwnedHandle::from_raw(raw_full) {
                    (h, true)
                } else {
                    let raw_sched = unsafe { OpenProcess(SCHEDULING_ONLY_ACCESS, FALSE, pid) };
                    match OwnedHandle::from_raw(raw_sched) {
                        Some(h) => (h, false),
                        None => continue, // Process already exited or inaccessible.
                    }
                }
            };

            let mut touched = false;

            if let Some(orig_mask) = saved.original_affinity {
                if unsafe { SetProcessAffinityMask(proc_handle.raw(), orig_mask) } != 0 {
                    touched = true;
                }
            }

            if let Some(orig_prio) = saved.original_priority {
                if unsafe { SetPriorityClass(proc_handle.raw(), orig_prio) } != 0 {
                    touched = true;
                }
            }

            if saved.eco_qos_applied && Self::set_eco_qos(&proc_handle, false) {
                touched = true;
            }

            if saved.working_set_modified && has_quota {
                // SAFETY: Passing `(usize::MAX, usize::MAX, 0)` clears working-set limits.
                if unsafe {
                    SetProcessWorkingSetSizeEx(proc_handle.raw(), usize::MAX, usize::MAX, 0)
                } != 0
                {
                    touched = true;
                }
            }

            if touched {
                restored_procs += 1;
            }
        }

        self.last_trimmed_at.clear();

        if restored_procs > 0 {
            summary.push(format!(
                "Restored original priority, CPU affinity, EcoQoS, and working-set limits on {} process(es)",
                restored_procs
            ));
        }

        // 3. Restore original Windows power scheme if changed.
        if self.saved_power_scheme.is_some() {
            match self.set_high_performance_power(false) {
                Ok(msg) => summary.push(msg),
                Err(err) => summary.push(err),
            }
        }

        summary
    }

    fn is_elevated(&self) -> bool {
        self.elevated
    }

    fn backend_name(&self) -> &'static str {
        "Windows Win32 (Job Objects + EcoQoS)"
    }
}

impl Drop for Win32Backend {
    fn drop(&mut self) {
        let _ = self.restore_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn job_cpu_rate_clamps_within_win32_bounds() {
        assert_eq!(Win32Backend::compute_job_cpu_rate(8.0), 800);
        assert_eq!(Win32Backend::compute_job_cpu_rate(10.5), 1050);
        assert_eq!(Win32Backend::compute_job_cpu_rate(0.0), 100);
        assert_eq!(Win32Backend::compute_job_cpu_rate(-5.0), 100);
        assert_eq!(Win32Backend::compute_job_cpu_rate(150.0), 10_000);
        assert_eq!(Win32Backend::compute_job_cpu_rate(f32::NAN), 10_000);
    }

    #[test]
    fn sanitize_affinity_mask_always_stays_within_system_mask() {
        let sys_mask = 0b1111_1111usize; // 8 logical cores
        assert_eq!(
            Win32Backend::sanitize_affinity_mask(0b1100_0000, sys_mask),
            0b1100_0000
        );
        // Out-of-range bits masked cleanly to valid subset
        assert_eq!(
            Win32Backend::sanitize_affinity_mask(0b1111_0000_0000, sys_mask),
            0b1000_0000
        );
        // Zero request falls back to tail core
        assert_eq!(
            Win32Backend::sanitize_affinity_mask(0, sys_mask),
            0b1000_0000
        );
    }

    #[test]
    fn working_set_bounds_enforce_safe_floors_and_gap() {
        let (min_small, max_small) = Win32Backend::compute_safe_working_set_bounds(16 * MIB, 4);
        assert!(min_small >= MIN_WORKING_SET_FLOOR_BYTES as usize);
        assert!(max_small >= min_small + MIN_WORKING_SET_GAP_BYTES as usize);
        assert!(max_small < usize::MAX);

        let (min_large, max_large) = Win32Backend::compute_safe_working_set_bounds(1500 * MIB, 2);
        assert!(min_large >= MIN_WORKING_SET_FLOOR_BYTES as usize);
        assert!(max_large >= min_large + MIN_WORKING_SET_GAP_BYTES as usize);
        assert!(max_large <= 750 * MIB as usize);
    }

    #[test]
    fn priority_class_mapping_matches_win32_constants() {
        assert_eq!(
            Win32Backend::map_priority_class(PriorityClass::Idle),
            IDLE_PRIORITY_CLASS
        );
        assert_eq!(
            Win32Backend::map_priority_class(PriorityClass::BelowNormal),
            BELOW_NORMAL_PRIORITY_CLASS
        );
        assert_eq!(
            Win32Backend::map_priority_class(PriorityClass::Normal),
            NORMAL_PRIORITY_CLASS
        );
        assert_eq!(
            Win32Backend::map_priority_class(PriorityClass::AboveNormal),
            ABOVE_NORMAL_PRIORITY_CLASS
        );
        assert_eq!(
            Win32Backend::map_priority_class(PriorityClass::High),
            HIGH_PRIORITY_CLASS
        );
    }
}
