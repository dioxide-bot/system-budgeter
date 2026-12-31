#![cfg(windows)]

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::ffi::c_void;
use std::mem::{size_of, zeroed};
use std::ptr;
use std::time::{Duration, Instant};

use sysinfo::{
    CpuRefreshKind, MemoryRefreshKind, ProcessRefreshKind, ProcessesToUpdate, RefreshKind, System,
};
use windows_sys::core::GUID;
use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, LocalFree, ERROR_ACCESS_DENIED, ERROR_FILE_NOT_FOUND,
    ERROR_INSUFFICIENT_BUFFER, ERROR_INVALID_PARAMETER, ERROR_SUCCESS, FALSE, HANDLE, HLOCAL,
    INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Security::{
    GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY,
};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Thread32First, Thread32Next, TH32CS_SNAPTHREAD, THREADENTRY32,
};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectCpuRateControlInformation,
    SetInformationJobObject, JOBOBJECT_CPU_RATE_CONTROL_INFORMATION,
    JOBOBJECT_CPU_RATE_CONTROL_INFORMATION_0, JOB_OBJECT_CPU_RATE_CONTROL_ENABLE,
    JOB_OBJECT_CPU_RATE_CONTROL_HARD_CAP,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleFileNameW;
use windows_sys::Win32::System::Memory::{
    SetProcessWorkingSetSizeEx, QUOTA_LIMITS_HARDWS_MAX_DISABLE, QUOTA_LIMITS_HARDWS_MIN_DISABLE,
};
use windows_sys::Win32::System::Power::{PowerGetActiveScheme, PowerSetActiveScheme};
use windows_sys::Win32::System::ProcessStatus::K32EmptyWorkingSet;
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
    HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_OPTION_NON_VOLATILE, REG_SZ,
};
use windows_sys::Win32::System::SystemInformation::{
    CpuSetInformation, GetSystemCpuSetInformation, GetSystemInfo, GlobalMemoryStatusEx,
    MEMORYSTATUSEX, SYSTEM_CPU_SET_INFORMATION, SYSTEM_INFO,
};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, GetPriorityClass, GetProcessAffinityMask, OpenProcess, OpenProcessToken,
    OpenThread, ProcessPowerThrottling, SetPriorityClass, SetProcessAffinityMask,
    SetProcessDefaultCpuSets, SetProcessInformation, SetThreadSelectedCpuSets,
    ABOVE_NORMAL_PRIORITY_CLASS, BELOW_NORMAL_PRIORITY_CLASS, HIGH_PRIORITY_CLASS,
    IDLE_PRIORITY_CLASS, NORMAL_PRIORITY_CLASS, PROCESS_ACCESS_RIGHTS, PROCESS_CREATION_FLAGS,
    PROCESS_POWER_THROTTLING_CURRENT_VERSION, PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
    PROCESS_POWER_THROTTLING_STATE, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_INFORMATION,
    PROCESS_SET_LIMITED_INFORMATION, PROCESS_SET_QUOTA, PROCESS_TERMINATE,
    THREAD_SET_LIMITED_INFORMATION,
};

use crate::allocator::is_anti_cheat_protected_process;
use crate::branding::{APP_NAME, APP_REGISTRY_VALUE, LEGACY_REGISTRY_VALUE};
use crate::models::{
    normalize_exe_name, AppBudgetRule, CoreRestrictionMode, CpuCoreInfo, CpuTopology,
    EnforcementAction, EnforcementReport, PriorityClass, ProcessInfo, SystemSnapshot,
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

/// Registry Run subkey for Start with Windows (`HKCU\...\Run`).
const RUN_SUBKEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";

/// Strictly minimal Win32 access mask for managed background apps:
/// - `PROCESS_SET_INFORMATION | PROCESS_QUERY_LIMITED_INFORMATION`: priority, EcoQoS, affinity
/// - `PROCESS_SET_QUOTA | PROCESS_TERMINATE`: required by `AssignProcessToJobObject` and
///   `SetProcessWorkingSetSizeEx` / `K32EmptyWorkingSet`.
///
/// NEVER requests `PROCESS_VM_READ`, `PROCESS_VM_WRITE`, or `PROCESS_ALL_ACCESS`.
const BACKGROUND_FULL_ACCESS: PROCESS_ACCESS_RIGHTS = PROCESS_SET_INFORMATION
    | PROCESS_QUERY_LIMITED_INFORMATION
    | PROCESS_SET_QUOTA
    | PROCESS_TERMINATE;

/// Minimal access mask for scheduling-only changes (fallback for background apps,
/// Hard Affinity updates, and unprotected game priority boost).
/// NEVER requests memory read/write or terminate access.
const SCHEDULING_ONLY_ACCESS: PROCESS_ACCESS_RIGHTS =
    PROCESS_SET_INFORMATION | PROCESS_QUERY_LIMITED_INFORMATION;

/// Strictly minimal access mask for Windows CPU Sets (`SetProcessDefaultCpuSets`).
/// Safe for low-privilege hints; NEVER requests memory read/write, quota, or terminate rights.
const CPU_SET_MINIMAL_ACCESS: PROCESS_ACCESS_RIGHTS = PROCESS_SET_LIMITED_INFORMATION;

/// Access mask used during cleanup restoration (affinity, priority, EcoQoS, working-set reset).
const RESTORE_FULL_ACCESS: PROCESS_ACCESS_RIGHTS =
    PROCESS_SET_INFORMATION | PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SET_QUOTA;

/// Hard-blocked anti-cheat services & kernel drivers that System Budgeter MUST NEVER open a handle to,
/// even with `PROCESS_SET_LIMITED_INFORMATION`.
const HARD_BLOCKED_ANTI_CHEAT_SERVICES: &[&str] = &[
    // Riot Vanguard & Riot Client services
    "vgc",
    "vgtray",
    "vgk",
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
    "faceitservice",
    "faceitclient",
    "eseaclient",
    // PunkBuster / GameGuard / kernel anti-cheat services
    "pnkbstra",
    "pnkbstrb",
    "gamemon",
    "gamemon64",
    "xhunter1",
    "mhyprot2",
    "hoyokprotect",
];

/// Returns `true` if `name` is a kernel anti-cheat service/daemon that must ALWAYS be hard-blocked.
fn is_hard_blocked_anti_cheat_service(name: &str) -> bool {
    let norm = normalize_exe_name(name);
    if norm.is_empty() {
        return false;
    }
    HARD_BLOCKED_ANTI_CHEAT_SERVICES.iter().any(|&svc| {
        norm == svc
            || norm.starts_with("easyanticheat")
            || norm.starts_with("battleye")
            || norm.starts_with("faceitservice")
    })
}

/// Encodes a Rust `&str` as a null-terminated UTF-16 wide string for Win32 `*W` APIs.
fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// RAII wrapper around a Win32 `HANDLE` guaranteeing leak-free `CloseHandle` on drop.
struct OwnedHandle(HANDLE);

// SAFETY: Win32 kernel object handles (process, thread, snapshot, token, and Job Object handles)
// are process-wide opaque identifiers safe to move or share across threads when synchronized by `Win32Backend`.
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

/// RAII wrapper around a Win32 Registry `HKEY` guaranteeing `RegCloseKey` on drop.
struct OwnedRegKey(HKEY);

impl Drop for OwnedRegKey {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: `self.0` was opened by `RegOpenKeyExW` or `RegCreateKeyExW`.
            unsafe {
                RegCloseKey(self.0);
            }
        }
    }
}

/// Raw CPU Set record extracted from `SYSTEM_CPU_SET_INFORMATION`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct RawCpuSetRecord {
    id: u32,
    group: u16,
    logical_processor_index: u8,
    core_index: u8,
    last_level_cache_index: u8,
    efficiency_class: u8,
}

/// Active per-application Windows Job Object enforcing a hard CPU rate cap.
struct ManagedJob {
    handle: OwnedHandle,
    cpu_rate: u32,
    assigned_pids: HashSet<u32>,
    ineligible_pids: HashSet<u32>,
}

/// Original OS scheduling state captured before System Budgeter's first modification to a PID.
#[derive(Clone, Copy, Debug, Default)]
struct SavedProcessState {
    original_affinity: Option<usize>,
    affinity_modified: bool,
    cpu_set_applied: bool,
    original_priority: Option<PROCESS_CREATION_FLAGS>,
    eco_qos_applied: bool,
    working_set_modified: bool,
}

/// Real Windows OS backend implementing CPU Set Setter-style core control
/// (`GetSystemCpuSetInformation`, `SetProcessDefaultCpuSets`, `SetThreadSelectedCpuSets`),
/// conflict-free Hard Affinity switching, Job Objects, priority classes, EcoQoS
/// (`ProcessPowerThrottling`), soft working-set caps + trimming, Power Plan control, and
/// `HKCU\...\Run` startup registration.
///
/// Designed to be 100% anti-cheat safe:
/// - NEVER uses `PROCESS_VM_READ`, `PROCESS_VM_WRITE`, `PROCESS_ALL_ACCESS`, or code injection.
/// - Hard-blocks anti-cheat services (`vgc`, `vgtray`, `EasyAntiCheat`, `BEService`, `BEDaisy`, `faceitservice`).
/// - For game processes (`is_game_process == true`), ONLY permits low-privilege Windows CPU Sets
///   (`PROCESS_SET_LIMITED_INFORMATION` / `THREAD_SET_LIMITED_INFORMATION`).
/// - Automatically restores every modified process, CPU Set, affinity, Job Object, and power scheme on `Drop`.
pub struct Win32Backend {
    sys: System,
    elevated: bool,
    topology: CpuTopology,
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
        let cpu_brand = sys
            .cpus()
            .first()
            .map(|c| c.brand().trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "Windows CPU".to_string());
        let fallback_cores = {
            let from_sysinfo = sys.cpus().len();
            if from_sysinfo > 0 {
                from_sysinfo
            } else {
                Self::query_logical_cores()
            }
        };
        let topology = Self::detect_cpu_topology(fallback_cores, cpu_brand);

        Self {
            sys,
            elevated,
            topology,
            job_objects: HashMap::new(),
            saved_processes: HashMap::new(),
            saved_power_scheme: None,
            last_pid_ram: HashMap::new(),
            last_pid_names: HashMap::new(),
            last_trimmed_at: HashMap::new(),
        }
    }

    /// Detects real hardware CPU topology via `GetSystemCpuSetInformation` (two-call buffer sizing
    /// pattern, stepping through variable-size `SYSTEM_CPU_SET_INFORMATION` records by `record.Size`).
    /// Falls back cleanly to `CpuTopology::flat_fallback` if the Win32 query fails.
    pub fn detect_cpu_topology(fallback_logical_cores: usize, cpu_brand: String) -> CpuTopology {
        let raw_records = Self::query_system_cpu_set_records();
        if raw_records.is_empty() {
            let cores = fallback_logical_cores.max(Self::query_logical_cores());
            return CpuTopology::flat_fallback(cores, cpu_brand);
        }
        Self::build_topology_from_raw_records(&raw_records, cpu_brand)
    }

    /// Queries raw `SYSTEM_CPU_SET_INFORMATION` entries from Windows.
    fn query_system_cpu_set_records() -> Vec<RawCpuSetRecord> {
        let mut required_len: u32 = 0;

        // First call: pass NULL buffer to determine required byte size.
        // SAFETY: Passing NULL buffer with length 0 is the documented Win32 size-query pattern.
        let first_ok = unsafe {
            GetSystemCpuSetInformation(ptr::null_mut(), 0, &mut required_len, ptr::null_mut(), 0)
        };
        if first_ok == 0 {
            let err = unsafe { GetLastError() };
            if err != ERROR_INSUFFICIENT_BUFFER || required_len == 0 {
                return Vec::new();
            }
        }
        if required_len == 0 {
            return Vec::new();
        }

        let mut buffer = vec![0u8; required_len as usize];
        let mut returned_len: u32 = 0;

        // Second call: populate `SYSTEM_CPU_SET_INFORMATION` records into `buffer`.
        // SAFETY: `buffer` has `required_len` writable bytes; we parse records via `read_unaligned`
        // stepping strictly by `record.Size` with bounds validation.
        let second_ok = unsafe {
            GetSystemCpuSetInformation(
                buffer.as_mut_ptr().cast::<SYSTEM_CPU_SET_INFORMATION>(),
                required_len,
                &mut returned_len,
                ptr::null_mut(),
                0,
            )
        };
        if second_ok == 0 || returned_len == 0 {
            return Vec::new();
        }

        let valid_len = (returned_len as usize).min(buffer.len());
        let mut records = Vec::new();
        let mut offset = 0usize;
        let min_struct_size = size_of::<SYSTEM_CPU_SET_INFORMATION>();

        while offset + min_struct_size <= valid_len {
            // SAFETY: Bounds checked above (`offset + min_struct_size <= valid_len`), and
            // `read_unaligned` handles arbitrary byte offsets safely.
            let entry: SYSTEM_CPU_SET_INFORMATION = unsafe {
                ptr::read_unaligned(
                    buffer
                        .as_ptr()
                        .add(offset)
                        .cast::<SYSTEM_CPU_SET_INFORMATION>(),
                )
            };

            let step = entry.Size as usize;
            if step == 0 || offset.saturating_add(step) > valid_len {
                break;
            }

            if entry.Type == CpuSetInformation {
                // SAFETY: `entry.Type == CpuSetInformation` guarantees `Anonymous.CpuSet` is active.
                let cs = unsafe { entry.Anonymous.CpuSet };
                records.push(RawCpuSetRecord {
                    id: cs.Id,
                    group: cs.Group,
                    logical_processor_index: cs.LogicalProcessorIndex,
                    core_index: cs.CoreIndex,
                    last_level_cache_index: cs.LastLevelCacheIndex,
                    efficiency_class: cs.EfficiencyClass,
                });
            }

            offset += step;
        }

        records
    }

    /// Transforms raw `SYSTEM_CPU_SET_INFORMATION` records into a normalized `CpuTopology`,
    /// identifying Intel hybrid P/E cores (`EfficiencyClass`), AMD multi-CCD / LLC domains
    /// (`LastLevelCacheIndex`), and SMT/Hyper-Threading sibling threads (`CoreIndex`).
    fn build_topology_from_raw_records(
        raw_records: &[RawCpuSetRecord],
        cpu_brand: String,
    ) -> CpuTopology {
        let mut sorted = raw_records.to_vec();
        sorted.sort_by_key(|r| (r.group, r.logical_processor_index, r.id));

        // Normalize unique `(group, last_level_cache_index)` pairs to sequential `0, 1, ...`.
        let distinct_llcs: BTreeSet<(u16, u8)> = sorted
            .iter()
            .map(|r| (r.group, r.last_level_cache_index))
            .collect();
        let llc_map: BTreeMap<(u16, u8), u8> = distinct_llcs
            .into_iter()
            .enumerate()
            .map(|(idx, key)| (key, (idx.min(u8::MAX as usize)) as u8))
            .collect();
        let ccd_count = llc_map.len().max(1);

        // Detect Intel/ARM hybrid architectures via distinct `EfficiencyClass` values.
        let distinct_eff: BTreeSet<u8> = sorted.iter().map(|r| r.efficiency_class).collect();
        let has_hybrid_cores = distinct_eff.len() > 1;
        let max_eff = distinct_eff.iter().copied().max().unwrap_or(0);

        // Normalize `(group, core_index)` pairs to sequential physical core indices & detect SMT.
        let mut core_to_phys: HashMap<(u16, u8), u16> = HashMap::new();
        let mut core_thread_counts: HashMap<(u16, u8), usize> = HashMap::new();
        let mut has_smt = false;

        let mut cores = Vec::with_capacity(sorted.len());
        for (logical_index, rec) in sorted.iter().enumerate() {
            let core_key = (rec.group, rec.core_index);
            let next_phys_id = core_to_phys.len() as u16;
            let physical_core_index = *core_to_phys.entry(core_key).or_insert(next_phys_id);

            let seen_on_core = core_thread_counts.entry(core_key).or_insert(0);
            let is_smt_sibling = *seen_on_core > 0;
            *seen_on_core += 1;
            if is_smt_sibling {
                has_smt = true;
            }

            let ccd_index = llc_map
                .get(&(rec.group, rec.last_level_cache_index))
                .copied()
                .unwrap_or(0);

            let (is_p_core, is_e_core) = if has_hybrid_cores {
                (
                    rec.efficiency_class == max_eff,
                    rec.efficiency_class < max_eff,
                )
            } else {
                (true, false)
            };

            cores.push(CpuCoreInfo {
                logical_index,
                cpu_set_id: rec.id,
                physical_core_index,
                efficiency_class: rec.efficiency_class,
                is_p_core,
                is_e_core,
                ccd_index,
                is_smt_sibling,
                usage_pct: 0.0,
            });
        }

        let logical_count = cores.len();
        let physical_count = core_to_phys.len().max(1);

        CpuTopology {
            cores,
            logical_count,
            physical_count,
            has_hybrid_cores,
            ccd_count,
            has_smt,
            cpu_brand,
        }
    }

    /// Detects whether System Budgeter is running with elevated Administrator privileges via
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

    /// Takes a single Toolhelp thread snapshot and groups thread IDs for every PID in `target_pids`.
    fn snapshot_threads_for_pids(target_pids: &HashSet<u32>) -> HashMap<u32, Vec<u32>> {
        let mut by_pid: HashMap<u32, Vec<u32>> = HashMap::new();
        if target_pids.is_empty() {
            return by_pid;
        }

        // SAFETY: `TH32CS_SNAPTHREAD` snapshots system threads; handle is immediately wrapped in `OwnedHandle`.
        let raw_snap = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) };
        let Some(snap) = OwnedHandle::from_raw(raw_snap) else {
            return by_pid;
        };

        // SAFETY: `THREADENTRY32` is zero-initialized with `dwSize` set to its exact struct size.
        unsafe {
            let mut entry: THREADENTRY32 = zeroed();
            entry.dwSize = size_of::<THREADENTRY32>() as u32;

            if Thread32First(snap.raw(), &mut entry) != 0 {
                loop {
                    if target_pids.contains(&entry.th32OwnerProcessID) {
                        by_pid
                            .entry(entry.th32OwnerProcessID)
                            .or_default()
                            .push(entry.th32ThreadID);
                    }
                    entry.dwSize = size_of::<THREADENTRY32>() as u32;
                    if Thread32Next(snap.raw(), &mut entry) == 0 {
                        break;
                    }
                }
            }
        }

        by_pid
    }

    /// Applies (or clears when `cpu_set_ids` is empty) `SetThreadSelectedCpuSets` on each thread
    /// using strictly minimal `THREAD_SET_LIMITED_INFORMATION`.
    fn apply_thread_cpu_sets(tids: &[u32], cpu_set_ids: &[u32]) -> usize {
        let mut updated = 0usize;
        let (ids_ptr, ids_len) = if cpu_set_ids.is_empty() {
            (ptr::null(), 0u32)
        } else {
            (cpu_set_ids.as_ptr(), cpu_set_ids.len() as u32)
        };

        for &tid in tids {
            // SAFETY: Minimal `THREAD_SET_LIMITED_INFORMATION` handle wrapped in RAII `OwnedHandle`.
            let raw_thread = unsafe { OpenThread(THREAD_SET_LIMITED_INFORMATION, FALSE, tid) };
            let Some(thread_handle) = OwnedHandle::from_raw(raw_thread) else {
                continue;
            };
            // SAFETY: `thread_handle.raw()` is valid and `(ids_ptr, ids_len)` points to `cpu_set_ids`.
            if unsafe { SetThreadSelectedCpuSets(thread_handle.raw(), ids_ptr, ids_len) } != 0 {
                updated += 1;
            }
        }

        updated
    }

    /// Clears process default CPU Sets AND per-thread selected CPU Sets for `pid`.
    /// Returns `true` if either the process default or any thread CPU Set was cleared.
    fn clear_pid_cpu_sets(pid: u32, tids: &[u32]) -> bool {
        let mut cleared = false;

        // SAFETY: Minimal `PROCESS_SET_LIMITED_INFORMATION` handle wrapped in RAII `OwnedHandle`.
        let raw_proc = unsafe { OpenProcess(CPU_SET_MINIMAL_ACCESS, FALSE, pid) };
        if let Some(proc_handle) = OwnedHandle::from_raw(raw_proc) {
            // SAFETY: Passing `(null, 0)` clears any default CPU Sets on the process.
            if unsafe { SetProcessDefaultCpuSets(proc_handle.raw(), ptr::null(), 0) } != 0 {
                cleared = true;
            }
        }

        if Self::apply_thread_cpu_sets(tids, &[]) > 0 {
            cleared = true;
        }

        cleared
    }

    /// Restores a previously modified Hard Affinity mask for `pid` (falling back to the OS
    /// `system_affinity_mask` if `original_affinity` was not saved). Ignores `ACCESS_DENIED`.
    fn clear_pid_affinity(pid: u32, original_affinity: Option<usize>) -> bool {
        // SAFETY: Non-memory-invasive scheduling handle wrapped in `OwnedHandle`.
        let raw_proc = unsafe { OpenProcess(SCHEDULING_ONLY_ACCESS, FALSE, pid) };
        let Some(proc_handle) = OwnedHandle::from_raw(raw_proc) else {
            return false;
        };

        let mut proc_mask: usize = 0;
        let mut sys_mask: usize = 0;
        let got_mask = unsafe {
            GetProcessAffinityMask(proc_handle.raw(), &mut proc_mask, &mut sys_mask) != 0
        };

        let restore_mask = match (original_affinity, got_mask) {
            (Some(orig), true) if (orig & sys_mask) != 0 => orig & sys_mask,
            (Some(orig), false) if orig != 0 => orig,
            (_, true) if sys_mask != 0 => sys_mask,
            _ => return false,
        };

        // SAFETY: `proc_handle.raw()` has `PROCESS_SET_INFORMATION` and `restore_mask` is valid.
        unsafe { SetProcessAffinityMask(proc_handle.raw(), restore_mask) != 0 }
    }

    /// Converts System Budgeter's `PriorityClass` enum to the corresponding Win32 priority class constant.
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

    /// Returns `Some(reason)` if `pid` must NEVER be opened for background budgeting or boost
    /// (system kernel PIDs, self, anti-cheat services, or anti-cheat protected games).
    fn is_forbidden_pid(&self, pid: u32) -> Option<String> {
        if pid == 0 || pid == 4 {
            return Some(format!("System kernel PID {} is protected", pid));
        }
        if pid == std::process::id() {
            return Some(format!("Refused to throttle {}'s own process", APP_NAME));
        }
        if let Some(name) = self.last_pid_names.get(&pid) {
            if is_hard_blocked_anti_cheat_service(name) || is_anti_cheat_protected_process(name) {
                return Some(format!(
                    "Refused to open anti-cheat protected process '{}' (PID {})",
                    name, pid,
                ));
            }
        }
        None
    }

    /// Defense-in-depth check specifically for `apply_core_mask` / `clear_core_mask`.
    /// - ALWAYS blocks kernel PIDs (0, 4), self, and anti-cheat services (`vgc`, `vgtray`,
    ///   `EasyAntiCheat`, `BEService`, `BEDaisy`, `faceitservice`, etc.).
    /// - For non-game processes (`is_game_process == false`), also blocks anti-cheat protected processes.
    /// - For game processes (`is_game_process == true`), allows low-privilege `CoreRestrictionMode::CpuSet`
    ///   on the game executable while still hard-blocking all anti-cheat services.
    fn is_forbidden_core_mask_pid(&self, pid: u32, is_game_process: bool) -> Option<String> {
        if pid == 0 || pid == 4 {
            return Some(format!("System kernel PID {} is protected", pid));
        }
        if pid == std::process::id() {
            return Some(format!("Refused to modify {}'s own process", APP_NAME));
        }
        if let Some(name) = self.last_pid_names.get(&pid) {
            if is_hard_blocked_anti_cheat_service(name) {
                return Some(format!(
                    "Hard-blocked anti-cheat service '{}' (PID {})",
                    name, pid
                ));
            }
            if !is_game_process && is_anti_cheat_protected_process(name) {
                return Some(format!(
                    "Refused to apply background core mask to anti-cheat protected process '{}' (PID {})",
                    name, pid
                ));
            }
        }
        None
    }

    /// Queries the full path of the currently running System Budgeter executable via `GetModuleFileNameW`.
    fn current_executable_path() -> Result<String, String> {
        let mut buf: Vec<u16> = vec![0u16; 260];
        loop {
            // SAFETY: Passing NULL `hModule` retrieves the current executable's path into `buf`.
            let len =
                unsafe { GetModuleFileNameW(ptr::null_mut(), buf.as_mut_ptr(), buf.len() as u32) };
            if len == 0 {
                let err = unsafe { GetLastError() };
                return Err(format!("GetModuleFileNameW failed (Win32 error {})", err));
            }
            if (len as usize) < buf.len() {
                return Ok(String::from_utf16_lossy(&buf[..len as usize]));
            }
            if buf.len() >= 32_768 {
                return Err("Executable path exceeds maximum Windows path length".to_string());
            }
            buf.resize(buf.len() * 2, 0);
        }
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

        let mut per_core_usage: Vec<f32> = self
            .sys
            .cpus()
            .iter()
            .map(|c| {
                let u = c.cpu_usage();
                if u.is_finite() {
                    u.clamp(0.0, 100.0)
                } else {
                    0.0
                }
            })
            .collect();

        let logical_cores = self.topology.logical_count.max(per_core_usage.len()).max(1);

        if per_core_usage.len() < self.topology.cores.len() {
            per_core_usage.resize(self.topology.cores.len(), 0.0);
        }
        for (i, core) in self.topology.cores.iter_mut().enumerate() {
            core.usage_pct = per_core_usage.get(i).copied().unwrap_or(0.0);
        }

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
            let protected =
                is_hard_blocked_anti_cheat_service(&name) || is_anti_cheat_protected_process(&name);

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
            cpu_topology: self.topology.clone(),
            per_core_usage,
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
                                    "PID {}: already in an incompatible/sandboxed Job Object (ERROR_ACCESS_DENIED); applying priority/EcoQoS/CPU Set fallback",
                                    pid
                                ));
                            } else {
                                report.warnings.push(format!(
                                    "PID {}: AssignProcessToJobObject failed (Win32 error {}); applying priority/EcoQoS/CPU Set fallback",
                                    pid, err
                                ));
                            }
                        }
                    }
                }
            }

            let saved = self.saved_processes.entry(pid).or_default();

            // 3. Priority Class (`GetPriorityClass` + `SetPriorityClass`).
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

            // 4. Windows 10/11 Efficiency Mode / EcoQoS (`ProcessPowerThrottling`).
            if rule.efficiency_mode {
                if Self::set_eco_qos(&proc_handle, true) {
                    saved.eco_qos_applied = true;
                    any_eco_qos = true;
                    pid_succeeded = true;
                }
            } else if saved.eco_qos_applied && Self::set_eco_qos(&proc_handle, false) {
                saved.eco_qos_applied = false;
            }

            // 5. Soft RAM Working Set Cap & Trimming (never hard-OOM-crashes background apps).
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

    fn apply_core_mask(
        &mut self,
        pids: &[u32],
        app_name: &str,
        core_indices: &[usize],
        mode: CoreRestrictionMode,
        is_game_process: bool,
    ) -> Result<String, String> {
        if pids.is_empty() {
            return Ok(format!("No running PIDs for '{}'", app_name));
        }

        if mode == CoreRestrictionMode::None {
            return self.clear_core_mask(pids);
        }

        if core_indices.is_empty() {
            return Err(format!(
                "Core mask for '{}' has no logical cores selected",
                app_name
            ));
        }

        // Anti-cheat safety invariant: game processes may ONLY use low-privilege Windows CPU Sets.
        if is_game_process && mode != CoreRestrictionMode::CpuSet {
            return Err(format!(
                "Anti-cheat safety: '{}' only permits low-privilege CPU Set mode (Hard Affinity blocked on game processes)",
                app_name
            ));
        }

        let pid_set: HashSet<u32> = pids.iter().copied().collect();
        let threads_by_pid = Self::snapshot_threads_for_pids(&pid_set);

        match mode {
            CoreRestrictionMode::CpuSet => {
                let cpu_set_ids = self.topology.cpu_set_ids_for(core_indices);
                if cpu_set_ids.is_empty() {
                    return Err(format!(
                        "No valid Windows CPU Set IDs resolved for '{}' (requested {} core(s))",
                        app_name,
                        core_indices.len()
                    ));
                }

                let mut succeeded_pids = 0usize;
                let mut total_threads_updated = 0usize;
                let mut access_denied_pids = Vec::new();
                let mut skipped_reasons = Vec::new();

                for &pid in pids {
                    if let Some(reason) = self.is_forbidden_core_mask_pid(pid, is_game_process) {
                        skipped_reasons.push(reason);
                        continue;
                    }

                    // Step 1 (conflict-free mode switch): if we previously set Hard Affinity on
                    // this PID, restore its affinity mask first so Affinity and CPU Sets never fight.
                    let had_affinity = self
                        .saved_processes
                        .get(&pid)
                        .map(|s| s.affinity_modified)
                        .unwrap_or(false);
                    if had_affinity {
                        let orig = self
                            .saved_processes
                            .get(&pid)
                            .and_then(|s| s.original_affinity);
                        if Self::clear_pid_affinity(pid, orig) {
                            if let Some(saved) = self.saved_processes.get_mut(&pid) {
                                saved.affinity_modified = false;
                            }
                        }
                    }

                    // Step 2: Open with strictly minimal `PROCESS_SET_LIMITED_INFORMATION`.
                    // NEVER `PROCESS_VM_READ`, `PROCESS_VM_WRITE`, or `PROCESS_ALL_ACCESS`.
                    let raw_proc = unsafe { OpenProcess(CPU_SET_MINIMAL_ACCESS, FALSE, pid) };
                    let Some(proc_handle) = OwnedHandle::from_raw(raw_proc) else {
                        let err = unsafe { GetLastError() };
                        if err == ERROR_INVALID_PARAMETER {
                            continue; // Process exited between snapshot and enforcement.
                        }
                        if err == ERROR_ACCESS_DENIED {
                            access_denied_pids.push(pid);
                        }
                        continue;
                    };

                    // Step 3: Set process default CPU Sets for future threads.
                    // SAFETY: `proc_handle.raw()` has `PROCESS_SET_LIMITED_INFORMATION` and
                    // `cpu_set_ids` is a non-empty slice of valid OS CPU Set IDs.
                    let proc_ok = unsafe {
                        SetProcessDefaultCpuSets(
                            proc_handle.raw(),
                            cpu_set_ids.as_ptr(),
                            cpu_set_ids.len() as u32,
                        ) != 0
                    };

                    // Step 4: Move all existing threads onto the selected CPU Sets immediately.
                    let tids = threads_by_pid.get(&pid).map(Vec::as_slice).unwrap_or(&[]);
                    let threads_updated = Self::apply_thread_cpu_sets(tids, &cpu_set_ids);
                    total_threads_updated += threads_updated;

                    if proc_ok || threads_updated > 0 {
                        let saved = self.saved_processes.entry(pid).or_default();
                        saved.cpu_set_applied = true;
                        succeeded_pids += 1;
                    } else {
                        let err = unsafe { GetLastError() };
                        if err == ERROR_ACCESS_DENIED || is_game_process {
                            access_denied_pids.push(pid);
                        }
                    }
                }

                if succeeded_pids > 0 {
                    Ok(format!(
                        "Applied CPU Set ({} core(s)) to '{}' ({} PID(s), {} thread(s))",
                        cpu_set_ids.len(),
                        app_name,
                        succeeded_pids,
                        total_threads_updated
                    ))
                } else if is_game_process && !access_denied_pids.is_empty() {
                    Ok(format!(
                        "Vanguard/OS protected '{}' (background isolation active)",
                        app_name
                    ))
                } else if !skipped_reasons.is_empty() {
                    Err(skipped_reasons.join("; "))
                } else if !access_denied_pids.is_empty() {
                    Err(format!(
                        "Access denied applying CPU Set to '{}' (PIDs {:?})",
                        app_name, access_denied_pids
                    ))
                } else {
                    Ok(format!("No active processes updated for '{}'", app_name))
                }
            }
            CoreRestrictionMode::Affinity => {
                let requested_mask = CpuTopology::indices_to_bitmask(core_indices);
                if requested_mask == 0 {
                    return Err(format!(
                        "Core mask for '{}' produced an empty affinity bitmask",
                        app_name
                    ));
                }

                let mut succeeded_pids = 0usize;
                let mut last_effective_mask = requested_mask;
                let mut access_denied_pids = Vec::new();
                let mut skipped_reasons = Vec::new();

                for &pid in pids {
                    if let Some(reason) = self.is_forbidden_core_mask_pid(pid, false) {
                        skipped_reasons.push(reason);
                        continue;
                    }

                    // Step 1 (conflict-free mode switch): clear any prior process/thread CPU Sets
                    // before applying Hard Affinity.
                    let tids = threads_by_pid.get(&pid).map(Vec::as_slice).unwrap_or(&[]);
                    Self::clear_pid_cpu_sets(pid, tids);
                    if let Some(saved) = self.saved_processes.get_mut(&pid) {
                        saved.cpu_set_applied = false;
                    }

                    // Step 2: Open with non-memory-invasive scheduling rights.
                    let raw_proc = unsafe { OpenProcess(SCHEDULING_ONLY_ACCESS, FALSE, pid) };
                    let Some(proc_handle) = OwnedHandle::from_raw(raw_proc) else {
                        let err = unsafe { GetLastError() };
                        if err == ERROR_INVALID_PARAMETER {
                            continue;
                        }
                        if err == ERROR_ACCESS_DENIED {
                            access_denied_pids.push(pid);
                        }
                        continue;
                    };

                    let saved = self.saved_processes.entry(pid).or_default();

                    let mut proc_mask: usize = 0;
                    let mut sys_mask: usize = 0;
                    // SAFETY: `proc_handle.raw()` has `PROCESS_QUERY_LIMITED_INFORMATION`.
                    let got_affinity = unsafe {
                        GetProcessAffinityMask(proc_handle.raw(), &mut proc_mask, &mut sys_mask)
                            != 0
                    };
                    if got_affinity && saved.original_affinity.is_none() && proc_mask != 0 {
                        saved.original_affinity = Some(proc_mask);
                    }

                    let effective_mask = if got_affinity {
                        Self::sanitize_affinity_mask(requested_mask, sys_mask)
                    } else {
                        requested_mask
                    };

                    // SAFETY: `proc_handle.raw()` has `PROCESS_SET_INFORMATION` and `effective_mask`
                    // is a valid non-zero subset of `sys_mask`.
                    if unsafe { SetProcessAffinityMask(proc_handle.raw(), effective_mask) } != 0 {
                        saved.affinity_modified = true;
                        last_effective_mask = effective_mask;
                        succeeded_pids += 1;
                    }
                }

                if succeeded_pids > 0 {
                    Ok(format!(
                        "Applied Hard Affinity 0x{:X} to '{}' ({} PID(s))",
                        last_effective_mask, app_name, succeeded_pids
                    ))
                } else if !skipped_reasons.is_empty() {
                    Err(skipped_reasons.join("; "))
                } else if !access_denied_pids.is_empty() {
                    Err(format!(
                        "Access denied applying Hard Affinity to '{}' (PIDs {:?})",
                        app_name, access_denied_pids
                    ))
                } else {
                    Ok(format!("No active processes updated for '{}'", app_name))
                }
            }
            CoreRestrictionMode::None => self.clear_core_mask(pids),
        }
    }

    fn clear_core_mask(&mut self, pids: &[u32]) -> Result<String, String> {
        if pids.is_empty() {
            return Ok("No PIDs specified to clear core mask".to_string());
        }

        let pid_set: HashSet<u32> = pids.iter().copied().collect();
        let threads_by_pid = Self::snapshot_threads_for_pids(&pid_set);

        let mut cleared_pids = 0usize;

        for &pid in pids {
            if pid == 0 || pid == 4 || pid == std::process::id() {
                continue;
            }
            if let Some(name) = self.last_pid_names.get(&pid) {
                if is_hard_blocked_anti_cheat_service(name) {
                    continue;
                }
            }

            let tids = threads_by_pid.get(&pid).map(Vec::as_slice).unwrap_or(&[]);

            let cleared_cpu_set = Self::clear_pid_cpu_sets(pid, tids);

            let (had_affinity, orig_affinity) = self
                .saved_processes
                .get(&pid)
                .map(|s| (s.affinity_modified, s.original_affinity))
                .unwrap_or((false, None));

            let cleared_affinity = if had_affinity {
                Self::clear_pid_affinity(pid, orig_affinity)
            } else {
                false
            };

            if let Some(saved) = self.saved_processes.get_mut(&pid) {
                saved.cpu_set_applied = false;
                if cleared_affinity {
                    saved.affinity_modified = false;
                }
            }

            if cleared_cpu_set || cleared_affinity {
                cleared_pids += 1;
            }
        }

        Ok(format!(
            "Cleared CPU Sets & Affinity on {} process(es)",
            cleared_pids
        ))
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

        let priority_ok = unsafe { SetPriorityClass(proc_handle.raw(), HIGH_PRIORITY_CLASS) != 0 };

        let mut affinity_note = String::new();
        if game_core_mask != 0 {
            let mut proc_mask: usize = 0;
            let mut sys_mask: usize = 0;
            let got_affinity = unsafe {
                GetProcessAffinityMask(proc_handle.raw(), &mut proc_mask, &mut sys_mask) != 0
            };
            if got_affinity && saved.original_affinity.is_none() && proc_mask != 0 {
                saved.original_affinity = Some(proc_mask);
            }

            let effective_mask = if got_affinity {
                Self::sanitize_affinity_mask(game_core_mask, sys_mask)
            } else {
                game_core_mask
            };
            if unsafe { SetProcessAffinityMask(proc_handle.raw(), effective_mask) } != 0 {
                saved.affinity_modified = true;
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

    fn set_start_with_windows(&self, enable: bool) -> Result<String, String> {
        let subkey_w = to_wide_null(RUN_SUBKEY);
        let value_name_w = to_wide_null(APP_REGISTRY_VALUE);
        let legacy_name_w = to_wide_null(LEGACY_REGISTRY_VALUE);

        if enable {
            let exe_path = Self::current_executable_path()?;
            let command = format!("\"{}\" --minimized", exe_path);
            let command_w = to_wide_null(&command);
            let byte_len = (command_w.len() * size_of::<u16>()) as u32;

            let mut hkey: HKEY = ptr::null_mut();
            // SAFETY: Creating/opening current user's Run key with `KEY_SET_VALUE`; closed via `OwnedRegKey`.
            let err = unsafe {
                RegCreateKeyExW(
                    HKEY_CURRENT_USER,
                    subkey_w.as_ptr(),
                    0,
                    ptr::null(),
                    REG_OPTION_NON_VOLATILE,
                    KEY_SET_VALUE,
                    ptr::null(),
                    &mut hkey,
                    ptr::null_mut(),
                )
            };
            if err != ERROR_SUCCESS {
                return Err(format!(
                    "Failed to open HKCU Run registry key (Win32 error {})",
                    err
                ));
            }
            let _key = OwnedRegKey(hkey);

            // SAFETY: `command_w` is null-terminated UTF-16 and `byte_len` includes the trailing null u16.
            let set_err = unsafe {
                RegSetValueExW(
                    hkey,
                    value_name_w.as_ptr(),
                    0,
                    REG_SZ,
                    command_w.as_ptr().cast::<u8>(),
                    byte_len,
                )
            };
            if set_err != ERROR_SUCCESS {
                return Err(format!(
                    "RegSetValueExW('{}') failed (Win32 error {})",
                    APP_REGISTRY_VALUE, set_err
                ));
            }

            // Best-effort cleanup of any legacy `CoreAlloc` startup entry so upgrades never duplicate.
            // SAFETY: Deleting only the legacy Run value under the already-opened HKCU Run key.
            let _ = unsafe { RegDeleteValueW(hkey, legacy_name_w.as_ptr()) };

            Ok(format!("Enabled Start with Windows ({})", command))
        } else {
            let mut hkey: HKEY = ptr::null_mut();
            // SAFETY: Opening current user's Run key with `KEY_SET_VALUE`; closed via `OwnedRegKey`.
            let open_err = unsafe {
                RegOpenKeyExW(
                    HKEY_CURRENT_USER,
                    subkey_w.as_ptr(),
                    0,
                    KEY_SET_VALUE,
                    &mut hkey,
                )
            };
            if open_err == ERROR_FILE_NOT_FOUND {
                return Ok("Start with Windows already disabled".to_string());
            }
            if open_err != ERROR_SUCCESS {
                return Err(format!(
                    "Failed to open HKCU Run registry key (Win32 error {})",
                    open_err
                ));
            }
            let _key = OwnedRegKey(hkey);

            // SAFETY: Deleting only System Budgeter's own Run value (and any legacy CoreAlloc entry).
            let del_err = unsafe { RegDeleteValueW(hkey, value_name_w.as_ptr()) };
            let _ = unsafe { RegDeleteValueW(hkey, legacy_name_w.as_ptr()) };
            if del_err == ERROR_SUCCESS || del_err == ERROR_FILE_NOT_FOUND {
                Ok("Disabled Start with Windows".to_string())
            } else {
                Err(format!(
                    "RegDeleteValueW('{}') failed (Win32 error {})",
                    APP_REGISTRY_VALUE, del_err
                ))
            }
        }
    }

    fn is_start_with_windows_enabled(&self) -> bool {
        let subkey_w = to_wide_null(RUN_SUBKEY);
        let value_name_w = to_wide_null(APP_REGISTRY_VALUE);

        let mut hkey: HKEY = ptr::null_mut();
        // SAFETY: Read-only query on current user's Run key; closed via `OwnedRegKey`.
        let open_err =
            unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, subkey_w.as_ptr(), 0, KEY_READ, &mut hkey) };
        if open_err != ERROR_SUCCESS {
            return false;
        }
        let _key = OwnedRegKey(hkey);

        let mut val_type: u32 = 0;
        let mut cb_data: u32 = 0;
        // SAFETY: Passing NULL `lpData` queries the value's type and required byte length.
        let query_err = unsafe {
            RegQueryValueExW(
                hkey,
                value_name_w.as_ptr(),
                ptr::null(),
                &mut val_type,
                ptr::null_mut(),
                &mut cb_data,
            )
        };
        query_err == ERROR_SUCCESS && val_type == REG_SZ && cb_data > size_of::<u16>() as u32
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

        // 2. Restore CPU Sets, affinity, priority, EcoQoS, and working-set limits for every touched PID.
        let saved_entries: Vec<(u32, SavedProcessState)> = self.saved_processes.drain().collect();
        let cpu_set_pids: HashSet<u32> = saved_entries
            .iter()
            .filter(|(_, s)| s.cpu_set_applied)
            .map(|(pid, _)| *pid)
            .collect();
        let threads_by_pid = Self::snapshot_threads_for_pids(&cpu_set_pids);

        let mut restored_procs = 0usize;
        let mut cleared_cpu_sets = 0usize;

        for (pid, saved) in saved_entries {
            let mut touched = false;

            // Always clear CPU Sets first using minimal `PROCESS_SET_LIMITED_INFORMATION` so
            // low-privilege game processes also have their CPU Sets restored cleanly.
            if saved.cpu_set_applied {
                let tids = threads_by_pid.get(&pid).map(Vec::as_slice).unwrap_or(&[]);
                if Self::clear_pid_cpu_sets(pid, tids) {
                    cleared_cpu_sets += 1;
                    touched = true;
                }
            }

            let needs_sched_restore = saved.affinity_modified
                || saved.original_priority.is_some()
                || saved.eco_qos_applied
                || saved.working_set_modified;

            if needs_sched_restore {
                let proc_pair = {
                    let raw_full = unsafe { OpenProcess(RESTORE_FULL_ACCESS, FALSE, pid) };
                    if let Some(h) = OwnedHandle::from_raw(raw_full) {
                        Some((h, true))
                    } else {
                        let raw_sched = unsafe { OpenProcess(SCHEDULING_ONLY_ACCESS, FALSE, pid) };
                        OwnedHandle::from_raw(raw_sched).map(|h| (h, false))
                    }
                };

                if let Some((proc_handle, has_quota)) = proc_pair {
                    if saved.affinity_modified {
                        if let Some(orig_mask) = saved.original_affinity {
                            if unsafe { SetProcessAffinityMask(proc_handle.raw(), orig_mask) } != 0
                            {
                                touched = true;
                            }
                        } else if Self::clear_pid_affinity(pid, None) {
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
                }
            }

            if touched {
                restored_procs += 1;
            }
        }

        self.last_trimmed_at.clear();

        if cleared_cpu_sets > 0 {
            summary.push(format!(
                "Cleared Windows CPU Sets on {} process(es)",
                cleared_cpu_sets
            ));
        }

        if restored_procs > 0 {
            summary.push(format!(
                "Restored original CPU Sets, affinity, priority, EcoQoS, and working-set limits on {} process(es)",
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
        "Windows Win32 (CPU Sets + Job Objects + EcoQoS)"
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

    #[test]
    fn builds_hybrid_intel_topology_with_p_e_cores_and_smt() {
        // 2 P-cores with SMT (4 threads, EfficiencyClass=1) + 2 E-cores (no SMT, EfficiencyClass=0)
        let raw = vec![
            RawCpuSetRecord {
                id: 256,
                group: 0,
                logical_processor_index: 0,
                core_index: 0,
                last_level_cache_index: 0,
                efficiency_class: 1,
            },
            RawCpuSetRecord {
                id: 257,
                group: 0,
                logical_processor_index: 1,
                core_index: 0,
                last_level_cache_index: 0,
                efficiency_class: 1,
            },
            RawCpuSetRecord {
                id: 258,
                group: 0,
                logical_processor_index: 2,
                core_index: 2,
                last_level_cache_index: 0,
                efficiency_class: 1,
            },
            RawCpuSetRecord {
                id: 259,
                group: 0,
                logical_processor_index: 3,
                core_index: 2,
                last_level_cache_index: 0,
                efficiency_class: 1,
            },
            RawCpuSetRecord {
                id: 260,
                group: 0,
                logical_processor_index: 4,
                core_index: 4,
                last_level_cache_index: 0,
                efficiency_class: 0,
            },
            RawCpuSetRecord {
                id: 261,
                group: 0,
                logical_processor_index: 5,
                core_index: 5,
                last_level_cache_index: 0,
                efficiency_class: 0,
            },
        ];

        let topo = Win32Backend::build_topology_from_raw_records(&raw, "Intel Core i9".to_string());
        assert_eq!(topo.logical_count, 6);
        assert_eq!(topo.physical_count, 4);
        assert!(topo.has_hybrid_cores);
        assert!(topo.has_smt);
        assert_eq!(topo.ccd_count, 1);
        assert_eq!(topo.p_core_indices(), vec![0, 1, 2, 3]);
        assert_eq!(topo.e_core_indices(), vec![4, 5]);
        assert_eq!(topo.no_smt_core_indices(), vec![0, 2, 4, 5]);
        assert_eq!(topo.cpu_set_ids_for(&[0, 4]), vec![256, 260]);
    }

    #[test]
    fn builds_dual_ccd_amd_topology_with_normalized_llc_indices() {
        // Simulated dual-CCD AMD CPU where firmware reports LLC indices 0 and 8
        let raw = vec![
            RawCpuSetRecord {
                id: 256,
                group: 0,
                logical_processor_index: 0,
                core_index: 0,
                last_level_cache_index: 0,
                efficiency_class: 0,
            },
            RawCpuSetRecord {
                id: 257,
                group: 0,
                logical_processor_index: 1,
                core_index: 0,
                last_level_cache_index: 0,
                efficiency_class: 0,
            },
            RawCpuSetRecord {
                id: 258,
                group: 0,
                logical_processor_index: 2,
                core_index: 8,
                last_level_cache_index: 8,
                efficiency_class: 0,
            },
            RawCpuSetRecord {
                id: 259,
                group: 0,
                logical_processor_index: 3,
                core_index: 8,
                last_level_cache_index: 8,
                efficiency_class: 0,
            },
        ];

        let topo =
            Win32Backend::build_topology_from_raw_records(&raw, "AMD Ryzen 9 7950X3D".to_string());
        assert_eq!(topo.logical_count, 4);
        assert_eq!(topo.physical_count, 2);
        assert!(!topo.has_hybrid_cores);
        assert!(topo.has_smt);
        assert_eq!(topo.ccd_count, 2);
        assert_eq!(topo.ccd_core_indices(0), vec![0, 1]);
        assert_eq!(topo.ccd_core_indices(1), vec![2, 3]);
    }

    #[test]
    fn hard_blocks_anti_cheat_services_but_allows_game_name_check() {
        assert!(is_hard_blocked_anti_cheat_service("vgc.exe"));
        assert!(is_hard_blocked_anti_cheat_service("vgtray.exe"));
        assert!(is_hard_blocked_anti_cheat_service("EasyAntiCheat_EOS.exe"));
        assert!(is_hard_blocked_anti_cheat_service("BEService.exe"));
        assert!(is_hard_blocked_anti_cheat_service("BEDaisy.sys"));
        assert!(is_hard_blocked_anti_cheat_service("faceitservice.exe"));
        assert!(!is_hard_blocked_anti_cheat_service(
            "VALORANT-Win64-Shipping.exe"
        ));
        assert!(!is_hard_blocked_anti_cheat_service("Spotify.exe"));
    }
}
