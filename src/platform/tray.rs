use crate::branding::APP_NAME;
use crate::platform::{TrayCommand, TrayStatusUpdate};

/// Named Windows kernel mutex enforcing a single running instance per user logon session.
pub const SINGLE_INSTANCE_MUTEX_NAME: &str = "Local\\SystemBudgeter_SingleInstance_Mutex";

/// Hidden Win32 tray host window class name used for both tray callbacks and single-instance wakeup.
pub const TRAY_CLASS_NAME: &str = "SystemBudgeterTrayWindow";

/// Hidden Win32 tray host window title matched by `FindWindowW` when waking an existing instance.
pub const TRAY_WINDOW_TITLE: &str = "SystemBudgeterTrayHost";

/// Win32 `WM_APP` base (`0x8000`) and custom tray host window messages.
pub const WM_APP_BASE: u32 = 0x8000;
pub const WM_TRAY_ICON_MSG: u32 = WM_APP_BASE + 1;
pub const WM_TRAY_UPDATE_TIP_MSG: u32 = WM_APP_BASE + 2;
pub const WM_TRAY_SHUTDOWN_MSG: u32 = WM_APP_BASE + 3;
pub const WM_APP_SHOW_EXISTING_MSG: u32 = WM_APP_BASE + 4;

/// Tray context menu command identifiers.
pub const ID_MENU_OPEN: usize = 1001;
pub const ID_MENU_TOGGLE: usize = 1002;
pub const ID_MENU_RESTORE: usize = 1003;
pub const ID_MENU_QUIT: usize = 1004;

/// Standard Win32 notification-area callback event codes (low word of `lParam` on `WM_TRAY_ICON`).
pub const TRAY_EVENT_CONTEXTMENU: u32 = 0x007B; // WM_CONTEXTMENU
pub const TRAY_EVENT_LBUTTONUP: u32 = 0x0202; // WM_LBUTTONUP
pub const TRAY_EVENT_LBUTTONDBLCLK: u32 = 0x0203; // WM_LBUTTONDBLCLK
pub const TRAY_EVENT_RBUTTONUP: u32 = 0x0205; // WM_RBUTTONUP
pub const TRAY_EVENT_NIN_SELECT: u32 = 0x0400; // NIN_SELECT (WM_USER + 0)
pub const TRAY_EVENT_NIN_KEYSELECT: u32 = 0x0401; // NIN_KEYSELECT (NIN_SELECT | NINF_KEY)

/// High-level action classified from a raw Win32 tray icon callback event (`WM_TRAY_ICON`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayIconCallbackAction {
    /// Restore / show and focus the main System Budgeter window.
    ShowWindow,
    /// Display the native Win32 tray popup context menu at the cursor.
    OpenContextMenu,
}

/// Classifies a low-word Win32 tray icon callback event (`lparam & 0xFFFF`).
///
/// Single left-click, double-click, and keyboard activation (`NIN_SELECT` / `NIN_KEYSELECT`)
/// all immediately open/restore the window; right-click / context-menu opens the popup menu.
pub fn classify_tray_icon_event(event: u32) -> Option<TrayIconCallbackAction> {
    match event {
        TRAY_EVENT_LBUTTONUP
        | TRAY_EVENT_LBUTTONDBLCLK
        | TRAY_EVENT_NIN_SELECT
        | TRAY_EVENT_NIN_KEYSELECT => Some(TrayIconCallbackAction::ShowWindow),
        TRAY_EVENT_RBUTTONUP | TRAY_EVENT_CONTEXTMENU => {
            Some(TrayIconCallbackAction::OpenContextMenu)
        }
        _ => None,
    }
}

/// Maps a Win32 `TrackPopupMenu(..., TPM_RETURNCMD, ...)` selection ID into a [`TrayCommand`].
pub fn classify_menu_selection(selected_id: usize) -> Option<TrayCommand> {
    match selected_id {
        ID_MENU_OPEN => Some(TrayCommand::ShowWindow),
        ID_MENU_TOGGLE => Some(TrayCommand::ToggleEnforcement),
        ID_MENU_RESTORE => Some(TrayCommand::RestoreAll),
        ID_MENU_QUIT => Some(TrayCommand::Quit),
        _ => None,
    }
}

/// Maps custom app messages delivered to the hidden tray host window into a [`TrayCommand`].
pub fn classify_tray_app_message(msg: u32) -> Option<TrayCommand> {
    match msg {
        WM_APP_SHOW_EXISTING_MSG => Some(TrayCommand::ShowWindow),
        _ => None,
    }
}

/// Metadata describing a candidate top-level Win32 window when locating the main GUI `HWND`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowCandidate<'a> {
    pub hwnd: isize,
    pub pid: u32,
    pub has_owner: bool,
    pub is_tool_window: bool,
    pub title: &'a str,
    pub class_name: &'a str,
}

/// Scores a candidate top-level window for being the main `eframe`/`winit` application window.
///
/// Works even when the target window is hidden (`SW_HIDE` / `--minimized`), while rejecting
/// other processes, the hidden tray host window, winit's internal thread event target window,
/// owned dialogs, and tool windows.
pub fn score_main_app_window(
    candidate: &WindowCandidate<'_>,
    current_pid: u32,
    tray_hwnd: isize,
) -> Option<u8> {
    if candidate.hwnd == 0 || candidate.hwnd == tray_hwnd {
        return None;
    }
    if candidate.pid != current_pid {
        return None;
    }
    if candidate.has_owner || candidate.is_tool_window {
        return None;
    }
    if candidate.class_name == TRAY_CLASS_NAME
        || candidate.title == TRAY_WINDOW_TITLE
        || candidate.class_name == "Winit Thread Event Target"
    {
        return None;
    }

    let title_trimmed = candidate.title.trim();
    if title_trimmed == APP_NAME {
        return Some(100);
    }
    if title_trimmed.contains(APP_NAME) {
        return Some(90);
    }
    if candidate.class_name.eq_ignore_ascii_case("Window Class") {
        return Some(50);
    }
    None
}

/// Selects the highest-scoring main application `HWND` from a slice of candidate windows.
pub fn select_best_main_app_hwnd(
    candidates: &[WindowCandidate<'_>],
    current_pid: u32,
    tray_hwnd: isize,
) -> Option<isize> {
    candidates
        .iter()
        .filter_map(|c| {
            score_main_app_window(c, current_pid, tray_hwnd).map(|score| (score, c.hwnd))
        })
        .max_by_key(|(score, _)| *score)
        .map(|(_, hwnd)| hwnd)
}

/// Operations emitted by [`TrayIconMachine`] to drive `Shell_NotifyIconW` without ever duplicating icons.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayIconAction {
    /// Register the tray icon once (`NIM_ADD` with `NIF_MESSAGE | NIF_ICON | NIF_TIP`).
    Add,
    /// Update ONLY the tooltip text on an already-added icon (`NIM_MODIFY` with `NIF_TIP`).
    ModifyTip,
    /// Remove the tray icon (`NIM_DELETE`) — best-effort idempotent cleanup.
    Delete,
}

/// Deterministic state machine guarding `Shell_NotifyIconW` lifecycle invariants:
/// - `NIM_ADD` is emitted at most once on window creation (or after `NIM_DELETE` when a valid
///   non-zero `TaskbarCreated` message fires).
/// - Tooltip/status updates (including switching presets/profiles) ONLY emit `NIM_MODIFY` when
///   `icon_added` is true and the formatted tooltip actually changed — NEVER `NIM_ADD`.
/// - Shutdown/teardown always emits `NIM_DELETE` once if `NIM_ADD` was ever attempted, preventing
///   ghost tray icons even if Explorer timed out on the initial `NIM_ADD`.
#[derive(Clone, Debug)]
pub struct TrayIconMachine {
    icon_added: bool,
    icon_add_attempted: bool,
    taskbar_created_msg: u32,
    last_tooltip: Option<String>,
}

impl TrayIconMachine {
    pub fn new(taskbar_created_msg: u32) -> Self {
        Self {
            icon_added: false,
            icon_add_attempted: false,
            taskbar_created_msg,
            last_tooltip: None,
        }
    }

    pub fn is_icon_added(&self) -> bool {
        self.icon_added
    }

    pub fn taskbar_created_msg(&self) -> u32 {
        self.taskbar_created_msg
    }

    /// Emits `Some(TrayIconAction::Add)` at most once when the hidden tray window is created.
    pub fn on_window_created(&mut self, initial_tooltip: String) -> Option<TrayIconAction> {
        if self.icon_added || self.icon_add_attempted {
            return None;
        }
        self.icon_add_attempted = true;
        self.last_tooltip = Some(initial_tooltip);
        Some(TrayIconAction::Add)
    }

    /// Records the boolean outcome of `Shell_NotifyIconW(NIM_ADD, ...)`.
    pub fn mark_add_result(&mut self, succeeded: bool) {
        self.icon_added = succeeded;
    }

    /// Evaluates a tooltip/status update (e.g. preset switch, enforcement toggle, game detection).
    ///
    /// Strictly NEVER returns [`TrayIconAction::Add`]. Returns `Some(TrayIconAction::ModifyTip)`
    /// ONLY when `icon_added` is true and the formatted tooltip string changed.
    pub fn on_tooltip_update(&mut self, next_tooltip: String) -> Option<TrayIconAction> {
        if !self.icon_added {
            self.last_tooltip = Some(next_tooltip);
            return None;
        }
        if self.last_tooltip.as_deref() == Some(next_tooltip.as_str()) {
            return None;
        }
        self.last_tooltip = Some(next_tooltip);
        Some(TrayIconAction::ModifyTip)
    }

    /// Evaluates an incoming window message for `TaskbarCreated` recovery.
    ///
    /// Ignores `taskbar_created_msg == 0` and any unrelated `msg`. When Explorer genuinely
    /// broadcasts `TaskbarCreated`, emits `[Delete, Add]` so any stale entry is cleared before
    /// re-adding the single icon.
    pub fn on_taskbar_message(&mut self, msg: u32, current_tooltip: String) -> Vec<TrayIconAction> {
        if self.taskbar_created_msg == 0 || msg != self.taskbar_created_msg {
            return Vec::new();
        }
        self.icon_added = false;
        self.icon_add_attempted = true;
        self.last_tooltip = Some(current_tooltip);
        vec![TrayIconAction::Delete, TrayIconAction::Add]
    }

    /// Emits `Some(TrayIconAction::Delete)` once on shutdown if `NIM_ADD` was ever attempted,
    /// and `None` on any subsequent call.
    pub fn on_shutdown(&mut self) -> Option<TrayIconAction> {
        if self.icon_added || self.icon_add_attempted {
            self.icon_added = false;
            self.icon_add_attempted = false;
            Some(TrayIconAction::Delete)
        } else {
            None
        }
    }
}

/// Result of evaluating a named OS mutex acquisition attempt for single-instance enforcement.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SingleInstanceDecision {
    /// This process owns the mutex and is the sole running instance.
    PrimaryInstance,
    /// Another instance already holds the mutex; wake its window and exit cleanly.
    AlreadyRunning,
}

/// Pure classifier mapping Win32 `CreateMutexW` handle validity and `GetLastError()` code
/// into a single-instance startup decision.
pub fn classify_mutex_result(
    handle_is_valid: bool,
    last_error: u32,
    err_already_exists: u32,
    err_access_denied: u32,
) -> SingleInstanceDecision {
    if !handle_is_valid {
        // If an elevated primary instance created `Local\SystemBudgeter_SingleInstance_Mutex`,
        // a non-elevated second launch receives NULL + `ERROR_ACCESS_DENIED`.
        if last_error == err_access_denied || last_error == err_already_exists {
            return SingleInstanceDecision::AlreadyRunning;
        }
        // Fail open on unexpected OS error rather than permanently blocking launch.
        return SingleInstanceDecision::PrimaryInstance;
    }

    if last_error == err_already_exists {
        SingleInstanceDecision::AlreadyRunning
    } else {
        SingleInstanceDecision::PrimaryInstance
    }
}

/// Formats the system tray tooltip text shown on hover (max 127 UTF-16 code units on Windows).
pub fn format_tray_tooltip(status: &TrayStatusUpdate) -> String {
    let raw = if status.enforcement_active {
        if let Some(game) = status
            .active_game
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            format!("{} — Active ({})", APP_NAME, game)
        } else if !status.profile_name.trim().is_empty() {
            format!("{} — Active ({})", APP_NAME, status.profile_name.trim())
        } else {
            format!("{} — Active", APP_NAME)
        }
    } else if let Some(game) = status
        .active_game
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        format!("{} — Standby ({} detected)", APP_NAME, game)
    } else {
        format!("{} — Idle (Background)", APP_NAME)
    };

    // Keep safely within Win32 NOTIFYICONDATAW::szTip (128 UTF-16 units including null terminator).
    if raw.chars().count() > 120 {
        let truncated: String = raw.chars().take(117).collect();
        format!("{}...", truncated)
    } else {
        raw
    }
}

#[cfg(windows)]
mod platform_impl {
    use std::ffi::c_void;
    use std::mem::{size_of, zeroed};
    use std::ptr;
    use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
    use std::sync::{mpsc, Arc, Mutex};
    use std::thread::{self, JoinHandle};
    use std::time::Duration;

    use windows_sys::Win32::Foundation::{
        CloseHandle, GetLastError, BOOL, ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS, FALSE, HANDLE,
        HINSTANCE, HWND, INVALID_HANDLE_VALUE, LPARAM, LRESULT, POINT, TRUE, WPARAM,
    };
    use windows_sys::Win32::Graphics::Gdi::{
        CreateBitmap, CreateDIBSection, DeleteObject, GetDC, InvalidateRect, ReleaseDC, BITMAPINFO,
        BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP, HGDIOBJ,
    };
    use windows_sys::Win32::System::Console::{
        SetConsoleCtrlHandler, CTRL_BREAK_EVENT, CTRL_CLOSE_EVENT, CTRL_C_EVENT, CTRL_LOGOFF_EVENT,
        CTRL_SHUTDOWN_EVENT,
    };
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::System::Threading::{
        CreateMutexW, GetCurrentProcessId, GetCurrentThreadId,
    };
    use windows_sys::Win32::UI::Shell::{
        Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY,
        NOTIFYICONDATAW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        AllowSetForegroundWindow, AppendMenuW, BringWindowToTop, ChangeWindowMessageFilterEx,
        CreateIconIndirect, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyIcon,
        DestroyMenu, DestroyWindow, DispatchMessageW, EnumThreadWindows, EnumWindows, FindWindowW,
        GetClassNameW, GetCursorPos, GetMessageW, GetWindow, GetWindowLongW, GetWindowTextLengthW,
        GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible,
        PostMessageW, PostQuitMessage, RegisterClassExW, RegisterWindowMessageW,
        SetForegroundWindow, SetWindowPos, ShowWindowAsync, TrackPopupMenu, TranslateMessage,
        UnregisterClassW, CREATESTRUCTW, GWLP_USERDATA, GWL_EXSTYLE, GW_OWNER, HICON,
        HWND_NOTOPMOST, HWND_TOPMOST, ICONINFO, MF_SEPARATOR, MF_STRING, MSG, MSGFLT_ALLOW,
        SWP_ASYNCWINDOWPOS, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SW_RESTORE, SW_SHOWNOACTIVATE,
        SW_SHOWNORMAL, TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_NONOTIFY, TPM_RETURNCMD,
        TPM_RIGHTBUTTON, WM_CLOSE, WM_DESTROY, WM_ENDSESSION, WM_NCCREATE, WM_NULL, WNDCLASSEXW,
        WS_EX_TOOLWINDOW, WS_OVERLAPPED,
    };

    use super::{
        classify_menu_selection, classify_mutex_result, classify_tray_app_message,
        classify_tray_icon_event, format_tray_tooltip, score_main_app_window,
        SingleInstanceDecision, TrayIconAction, TrayIconCallbackAction, TrayIconMachine,
        WindowCandidate, ID_MENU_OPEN, ID_MENU_QUIT, ID_MENU_RESTORE, ID_MENU_TOGGLE,
        SINGLE_INSTANCE_MUTEX_NAME, TRAY_CLASS_NAME, TRAY_WINDOW_TITLE, WM_APP_SHOW_EXISTING_MSG,
        WM_TRAY_ICON_MSG, WM_TRAY_SHUTDOWN_MSG, WM_TRAY_UPDATE_TIP_MSG,
    };
    use crate::branding::{logo_bgra, APP_NAME};
    use crate::platform::{TrayCommand, TrayStatusUpdate};

    const TRAY_ICON_ID: u32 = 1;

    /// Global active tray host `HWND` used by the Win32 console/logoff handler to guarantee
    /// immediate `NIM_DELETE` cleanup on Ctrl+C, console close, logoff, or shutdown.
    static ACTIVE_TRAY_HWND: AtomicIsize = AtomicIsize::new(0);

    fn to_wide_null(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn write_tip_utf16(dest: &mut [u16; 128], text: &str) {
        dest.fill(0);
        for (slot, unit) in dest.iter_mut().take(127).zip(text.encode_utf16()) {
            *slot = unit;
        }
    }

    /// Best-effort synchronous `NIM_DELETE` for a given tray host `HWND`.
    unsafe fn delete_icon_raw(hwnd: HWND) {
        if hwnd.is_null() {
            return;
        }
        let mut nid: NOTIFYICONDATAW = zeroed();
        nid.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = hwnd;
        nid.uID = TRAY_ICON_ID;
        Shell_NotifyIconW(NIM_DELETE, &nid);
    }

    /// Win32 console/session control handler ensuring zero ghost tray icons on Ctrl+C or logoff.
    unsafe extern "system" fn console_ctrl_handler(ctrl_type: u32) -> BOOL {
        match ctrl_type {
            CTRL_C_EVENT | CTRL_BREAK_EVENT | CTRL_CLOSE_EVENT | CTRL_LOGOFF_EVENT
            | CTRL_SHUTDOWN_EVENT => {
                let hwnd_raw = ACTIVE_TRAY_HWND.swap(0, Ordering::AcqRel);
                if hwnd_raw != 0 {
                    let hwnd = hwnd_raw as HWND;
                    delete_icon_raw(hwnd);
                    PostMessageW(hwnd, WM_TRAY_SHUTDOWN_MSG, 0, 0);
                }
            }
            _ => {}
        }
        // Return FALSE so default termination / app handlers still proceed normally.
        FALSE
    }

    /// RAII guard owning the named Windows single-instance mutex (`Local\SystemBudgeter_SingleInstance_Mutex`).
    /// Keep alive for the full duration of `main()` and drop cleanly on exit.
    pub struct SingleInstanceGuard {
        handle: HANDLE,
    }

    // SAFETY: Win32 mutex handles are process-wide kernel objects closed exclusively once on `Drop`.
    unsafe impl Send for SingleInstanceGuard {}
    unsafe impl Sync for SingleInstanceGuard {}

    impl SingleInstanceGuard {
        /// Attempts to claim the single-instance mutex.
        ///
        /// - Returns `Some(SingleInstanceGuard)` if this is the sole running instance.
        /// - Returns `None` if another instance is already running, after notifying the
        ///   existing instance's hidden tray host window (`WM_APP_SHOW_EXISTING_MSG`) so it
        ///   immediately restores and focuses its window without creating a duplicate tray icon.
        pub fn acquire_or_wake_existing() -> Option<Self> {
            Self::acquire_named(SINGLE_INSTANCE_MUTEX_NAME, true)
        }

        pub(crate) fn acquire_named(
            mutex_name: &str,
            wake_existing_on_conflict: bool,
        ) -> Option<Self> {
            let name_w = to_wide_null(mutex_name);
            // SAFETY: `name_w` is null-terminated UTF-16; `bInitialOwner = FALSE` keeps the named
            // kernel object alive for the handle's lifetime without thread-affinity requirements.
            let raw = unsafe { CreateMutexW(ptr::null(), FALSE, name_w.as_ptr()) };
            let last_err = unsafe { GetLastError() };
            let handle_valid = !raw.is_null() && raw != INVALID_HANDLE_VALUE;

            match classify_mutex_result(
                handle_valid,
                last_err,
                ERROR_ALREADY_EXISTS,
                ERROR_ACCESS_DENIED,
            ) {
                SingleInstanceDecision::AlreadyRunning => {
                    if handle_valid {
                        // SAFETY: Closing our duplicate handle to the existing mutex before exiting.
                        unsafe {
                            CloseHandle(raw);
                        }
                    }
                    if wake_existing_on_conflict {
                        wake_existing_instance();
                    }
                    None
                }
                SingleInstanceDecision::PrimaryInstance => Some(Self {
                    handle: if handle_valid { raw } else { ptr::null_mut() },
                }),
            }
        }
    }

    impl Drop for SingleInstanceGuard {
        fn drop(&mut self) {
            if !self.handle.is_null() && self.handle != INVALID_HANDLE_VALUE {
                // SAFETY: `self.handle` is exclusively owned by this guard.
                unsafe {
                    CloseHandle(self.handle);
                }
                self.handle = ptr::null_mut();
            }
        }
    }

    /// Finds the existing instance's hidden tray host window (`SystemBudgeterTrayWindow` /
    /// `SystemBudgeterTrayHost`), grants foreground permission, and posts `WM_APP_SHOW_EXISTING_MSG`
    /// to restore & focus its UI immediately.
    fn wake_existing_instance() -> bool {
        let class_w = to_wide_null(TRAY_CLASS_NAME);
        let title_w = to_wide_null(TRAY_WINDOW_TITLE);

        // Briefly retry in case the first instance just started and is still registering its
        // hidden tray window (e.g. accidental rapid double-click on the executable).
        for attempt in 0..5 {
            // SAFETY: Both strings are null-terminated UTF-16; `PostMessageW` is asynchronous.
            let hwnd = unsafe { FindWindowW(class_w.as_ptr(), title_w.as_ptr()) };
            if !hwnd.is_null() {
                let mut target_pid: u32 = 0;
                unsafe {
                    GetWindowThreadProcessId(hwnd, &mut target_pid);
                    if target_pid != 0 {
                        let _ = AllowSetForegroundWindow(target_pid);
                    }
                    return PostMessageW(hwnd, WM_APP_SHOW_EXISTING_MSG, 0, 0) != 0;
                }
            }
            if attempt < 4 {
                thread::sleep(Duration::from_millis(50));
            }
        }
        false
    }

    #[cfg(target_pointer_width = "64")]
    unsafe fn set_window_user_data(hwnd: HWND, value: isize) {
        use windows_sys::Win32::UI::WindowsAndMessaging::SetWindowLongPtrW;
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, value);
    }

    #[cfg(target_pointer_width = "32")]
    unsafe fn set_window_user_data(hwnd: HWND, value: isize) {
        use windows_sys::Win32::UI::WindowsAndMessaging::SetWindowLongW;
        SetWindowLongW(hwnd, GWLP_USERDATA, value as i32);
    }

    #[cfg(target_pointer_width = "64")]
    unsafe fn get_window_user_data(hwnd: HWND) -> isize {
        use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowLongPtrW;
        GetWindowLongPtrW(hwnd, GWLP_USERDATA)
    }

    #[cfg(target_pointer_width = "32")]
    unsafe fn get_window_user_data(hwnd: HWND) -> isize {
        use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowLongW;
        GetWindowLongW(hwnd, GWLP_USERDATA) as isize
    }

    /// Creates a crisp 32x32 System Budgeter `HICON` purely in memory via `CreateDIBSection` + `CreateIconIndirect`.
    fn create_tray_icon() -> HICON {
        const SIZE: i32 = 32;
        let bgra = logo_bgra(SIZE as u32);

        // SAFETY: All GDI objects (`hdc`, `color_bmp`, `mask_bmp`) are released before returning.
        unsafe {
            let hdc = GetDC(ptr::null_mut());
            let mut bmi: BITMAPINFO = zeroed();
            bmi.bmiHeader = BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: SIZE,
                // Negative height = top-down DIB matching `crate::branding::logo_bgra` row order.
                biHeight: -SIZE,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                biSizeImage: (SIZE * SIZE * 4) as u32,
                biXPelsPerMeter: 0,
                biYPelsPerMeter: 0,
                biClrUsed: 0,
                biClrImportant: 0,
            };

            let mut bits_ptr: *mut c_void = ptr::null_mut();
            let color_bmp: HBITMAP =
                CreateDIBSection(hdc, &bmi, DIB_RGB_COLORS, &mut bits_ptr, ptr::null_mut(), 0);

            if !hdc.is_null() {
                ReleaseDC(ptr::null_mut(), hdc);
            }

            if color_bmp.is_null() || bits_ptr.is_null() {
                if !color_bmp.is_null() {
                    DeleteObject(color_bmp as HGDIOBJ);
                }
                return ptr::null_mut();
            }

            ptr::copy_nonoverlapping(bgra.as_ptr(), bits_ptr.cast::<u8>(), bgra.len());

            // 1bpp AND mask (all 0s) so per-pixel alpha channel in the 32bpp DIB controls transparency.
            let mask_bits = [0u8; (SIZE as usize * SIZE as usize) / 8];
            let mask_bmp: HBITMAP = CreateBitmap(SIZE, SIZE, 1, 1, mask_bits.as_ptr().cast());
            if mask_bmp.is_null() {
                DeleteObject(color_bmp as HGDIOBJ);
                return ptr::null_mut();
            }

            let icon_info = ICONINFO {
                fIcon: TRUE,
                xHotspot: 0,
                yHotspot: 0,
                hbmMask: mask_bmp,
                hbmColor: color_bmp,
            };

            let hicon = CreateIconIndirect(&icon_info);

            // `CreateIconIndirect` copies both bitmaps; delete our source bitmaps immediately.
            DeleteObject(color_bmp as HGDIOBJ);
            DeleteObject(mask_bmp as HGDIOBJ);

            hicon
        }
    }

    struct EnumMainWindowContext {
        current_pid: u32,
        tray_hwnd: isize,
        best_hwnd: HWND,
        best_score: u8,
    }

    fn read_window_text(hwnd: HWND) -> String {
        // SAFETY: `GetWindowTextLengthW` / `GetWindowTextW` read into our owned buffer.
        unsafe {
            let len = GetWindowTextLengthW(hwnd);
            if len <= 0 {
                return String::new();
            }
            let mut buf = vec![0u16; (len as usize) + 1];
            let copied = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
            if copied <= 0 {
                return String::new();
            }
            String::from_utf16_lossy(&buf[..copied as usize])
        }
    }

    fn read_window_class(hwnd: HWND) -> String {
        let mut buf = [0u16; 256];
        // SAFETY: `GetClassNameW` writes at most `buf.len()` UTF-16 code units.
        let copied = unsafe { GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
        if copied <= 0 {
            return String::new();
        }
        String::from_utf16_lossy(&buf[..copied as usize])
    }

    unsafe extern "system" fn enum_main_window_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = &mut *(lparam as *mut EnumMainWindowContext);
        let mut pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid != ctx.current_pid || hwnd as isize == ctx.tray_hwnd {
            return TRUE;
        }

        let has_owner = !GetWindow(hwnd, GW_OWNER).is_null();
        let ex_style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        let is_tool_window = (ex_style & WS_EX_TOOLWINDOW) != 0;
        let title = read_window_text(hwnd);
        let class_name = read_window_class(hwnd);

        let candidate = WindowCandidate {
            hwnd: hwnd as isize,
            pid,
            has_owner,
            is_tool_window,
            title: &title,
            class_name: &class_name,
        };

        if let Some(score) = score_main_app_window(&candidate, ctx.current_pid, ctx.tray_hwnd) {
            if score > ctx.best_score {
                ctx.best_score = score;
                ctx.best_hwnd = hwnd;
                if score >= 100 {
                    return FALSE;
                }
            }
        }
        TRUE
    }

    /// Locates the main `eframe`/`winit` top-level `HWND` belonging to this process, even when
    /// it is hidden (`SW_HIDE` / `--minimized`) and not visible in the taskbar.
    fn find_main_app_hwnd(tray_hwnd: HWND) -> HWND {
        let current_pid = unsafe { GetCurrentProcessId() };
        let mut ctx = EnumMainWindowContext {
            current_pid,
            tray_hwnd: tray_hwnd as isize,
            best_hwnd: ptr::null_mut(),
            best_score: 0,
        };
        // SAFETY: `ctx` lives for the entire synchronous `EnumWindows` callback duration.
        unsafe {
            EnumWindows(
                Some(enum_main_window_proc),
                (&mut ctx as *mut EnumMainWindowContext) as LPARAM,
            );
        }
        ctx.best_hwnd
    }

    /// Directly restores, shows, raises, and invalidates the native Win32 main application window
    /// from any thread without risking cross-thread deadlocks.
    ///
    /// Crucial on Windows because `eframe`/`winit` hides to tray via `ShowWindow(SW_HIDE)`, which
    /// stops Windows from dispatching `WM_PAINT` — so `egui::Context::request_repaint()` alone
    /// never wakes `App::update()`. Calling `ShowWindowAsync` + `InvalidateRect` restores `WS_VISIBLE`
    /// and immediately triggers `WM_PAINT` -> `RedrawRequested` -> `App::update()`.
    unsafe fn wake_and_show_main_window(main_hwnd: HWND) {
        if main_hwnd.is_null() || IsWindow(main_hwnd) == 0 {
            return;
        }

        let _ = AllowSetForegroundWindow(GetCurrentProcessId());

        if IsIconic(main_hwnd) != 0 {
            ShowWindowAsync(main_hwnd, SW_RESTORE);
        } else {
            ShowWindowAsync(main_hwnd, SW_SHOWNORMAL);
        }

        // Briefly toggle TOPMOST -> NOTOPMOST asynchronously so Windows reliably lifts the
        // restored window above other foreground windows without leaving it pinned on top.
        let pos_flags = SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW | SWP_ASYNCWINDOWPOS;
        SetWindowPos(main_hwnd, HWND_TOPMOST, 0, 0, 0, 0, pos_flags);
        SetWindowPos(main_hwnd, HWND_NOTOPMOST, 0, 0, 0, 0, pos_flags);
        BringWindowToTop(main_hwnd);
        SetForegroundWindow(main_hwnd);
        InvalidateRect(main_hwnd, ptr::null(), FALSE);
    }

    /// Ensures a hidden or minimized main application window wakes its `winit` event loop and
    /// receives `WM_CLOSE` so "Quit & Restore" from the tray exits immediately.
    unsafe fn wake_and_close_main_window(main_hwnd: HWND) {
        if main_hwnd.is_null() || IsWindow(main_hwnd) == 0 {
            return;
        }

        if IsIconic(main_hwnd) != 0 {
            ShowWindowAsync(main_hwnd, SW_RESTORE);
        } else if IsWindowVisible(main_hwnd) == 0 {
            ShowWindowAsync(main_hwnd, SW_SHOWNOACTIVATE);
        }
        InvalidateRect(main_hwnd, ptr::null(), FALSE);
        PostMessageW(main_hwnd, WM_CLOSE, 0, 0);
    }

    struct TrayShared {
        egui_ctx: Mutex<Option<eframe::egui::Context>>,
        status: Mutex<TrayStatusUpdate>,
        hwnd: AtomicIsize,
        main_hwnd: AtomicIsize,
        show_requested: AtomicBool,
        force_quit: AtomicBool,
        shutdown_requested: AtomicBool,
    }

    impl TrayShared {
        fn wake_egui(&self) {
            if let Ok(guard) = self.egui_ctx.lock() {
                if let Some(ctx) = guard.as_ref() {
                    ctx.request_repaint();
                }
            }
        }

        fn register_main_hwnd(&self, hwnd: isize) {
            if hwnd != 0 {
                self.main_hwnd.store(hwnd, Ordering::Release);
            }
        }

        fn resolve_main_hwnd(&self, tray_hwnd_hint: HWND) -> HWND {
            let cached = self.main_hwnd.load(Ordering::Acquire) as HWND;
            if !cached.is_null() && unsafe { IsWindow(cached) != 0 } {
                return cached;
            }
            let tray_hwnd = if !tray_hwnd_hint.is_null() {
                tray_hwnd_hint
            } else {
                self.hwnd.load(Ordering::Acquire) as HWND
            };
            let found = find_main_app_hwnd(tray_hwnd);
            if !found.is_null() {
                self.main_hwnd.store(found as isize, Ordering::Release);
            }
            found
        }

        fn wake_main_window_for_show(&self, tray_hwnd_hint: HWND) {
            self.show_requested.store(true, Ordering::SeqCst);
            let main_hwnd = self.resolve_main_hwnd(tray_hwnd_hint);
            if !main_hwnd.is_null() {
                // SAFETY: `main_hwnd` is validated via `IsWindow` inside `wake_and_show_main_window`.
                unsafe {
                    wake_and_show_main_window(main_hwnd);
                }
            }
            self.wake_egui();
        }

        fn wake_main_window_for_quit(&self, tray_hwnd_hint: HWND) {
            self.force_quit.store(true, Ordering::SeqCst);
            let main_hwnd = self.resolve_main_hwnd(tray_hwnd_hint);
            if !main_hwnd.is_null() {
                // SAFETY: `main_hwnd` is validated via `IsWindow` inside `wake_and_close_main_window`.
                unsafe {
                    wake_and_close_main_window(main_hwnd);
                }
            }
            self.wake_egui();
        }

        fn current_tooltip(&self) -> String {
            self.status
                .lock()
                .map(|s| format_tray_tooltip(&s))
                .unwrap_or_else(|_| format!("{} — Idle (Background)", APP_NAME))
        }
    }

    struct TrayWindowState {
        shared: Arc<TrayShared>,
        cmd_tx: mpsc::Sender<TrayCommand>,
        hicon: HICON,
        machine: TrayIconMachine,
    }

    impl TrayWindowState {
        fn build_add_notify_icon_data(&self, hwnd: HWND, tooltip: &str) -> NOTIFYICONDATAW {
            let mut nid: NOTIFYICONDATAW = unsafe { zeroed() };
            nid.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
            nid.hWnd = hwnd;
            nid.uID = TRAY_ICON_ID;
            nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
            nid.uCallbackMessage = WM_TRAY_ICON_MSG;
            nid.hIcon = self.hicon;
            write_tip_utf16(&mut nid.szTip, tooltip);
            nid
        }

        fn build_modify_tip_data(&self, hwnd: HWND, tooltip: &str) -> NOTIFYICONDATAW {
            let mut nid: NOTIFYICONDATAW = unsafe { zeroed() };
            nid.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
            nid.hWnd = hwnd;
            nid.uID = TRAY_ICON_ID;
            nid.uFlags = NIF_TIP;
            write_tip_utf16(&mut nid.szTip, tooltip);
            nid
        }

        fn execute_action(&mut self, hwnd: HWND, action: TrayIconAction, tooltip: &str) {
            match action {
                TrayIconAction::Add => {
                    let nid = self.build_add_notify_icon_data(hwnd, tooltip);
                    // SAFETY: `nid` is initialized with `cbSize`, valid `hwnd`, `hIcon`, and null-terminated `szTip`.
                    let ok = unsafe { Shell_NotifyIconW(NIM_ADD, &nid) } != 0;
                    self.machine.mark_add_result(ok);
                }
                TrayIconAction::ModifyTip => {
                    let nid = self.build_modify_tip_data(hwnd, tooltip);
                    // SAFETY: Updating ONLY tooltip text (`uFlags = NIF_TIP`) on an existing tray icon.
                    unsafe {
                        Shell_NotifyIconW(NIM_MODIFY, &nid);
                    }
                }
                TrayIconAction::Delete => {
                    // SAFETY: Best-effort idempotent removal of our `(hwnd, TRAY_ICON_ID)` icon.
                    unsafe {
                        delete_icon_raw(hwnd);
                    }
                }
            }
        }

        fn add_icon_once(&mut self, hwnd: HWND) {
            let tooltip = self.shared.current_tooltip();
            if let Some(action) = self.machine.on_window_created(tooltip.clone()) {
                self.execute_action(hwnd, action, &tooltip);
            }
        }

        fn update_tooltip(&mut self, hwnd: HWND) {
            let tooltip = self.shared.current_tooltip();
            // `on_tooltip_update` NEVER emits `TrayIconAction::Add` — only `ModifyTip` if added.
            if let Some(action) = self.machine.on_tooltip_update(tooltip.clone()) {
                self.execute_action(hwnd, action, &tooltip);
            }
        }

        fn handle_taskbar_created(&mut self, hwnd: HWND, msg: u32) -> bool {
            let tooltip = self.shared.current_tooltip();
            let actions = self.machine.on_taskbar_message(msg, tooltip.clone());
            if actions.is_empty() {
                return false;
            }
            for action in actions {
                self.execute_action(hwnd, action, &tooltip);
            }
            true
        }

        fn remove_icon(&mut self, hwnd: HWND) {
            if let Some(action) = self.machine.on_shutdown() {
                self.execute_action(hwnd, action, "");
            }
        }

        fn emit_command(&self, tray_hwnd: HWND, cmd: TrayCommand) {
            match cmd {
                TrayCommand::ShowWindow => {
                    let _ = self.cmd_tx.send(cmd);
                    self.shared.wake_main_window_for_show(tray_hwnd);
                }
                TrayCommand::Quit => {
                    self.shared.force_quit.store(true, Ordering::SeqCst);
                    let _ = self.cmd_tx.send(cmd);
                    self.shared.wake_main_window_for_quit(tray_hwnd);
                }
                TrayCommand::ToggleEnforcement | TrayCommand::RestoreAll => {
                    let _ = self.cmd_tx.send(cmd);
                    self.shared.wake_egui();
                }
            }
        }

        fn show_context_menu(&self, hwnd: HWND) {
            let enforcement_active = self
                .shared
                .status
                .lock()
                .map(|s| s.enforcement_active)
                .unwrap_or(false);

            let open_label = to_wide_null(&format!("Open {}", APP_NAME));
            let toggle_label = to_wide_null(if enforcement_active {
                "Pause Budget"
            } else {
                "Engage Budget"
            });
            let restore_label = to_wide_null("Restore All Masks");
            let quit_label = to_wide_null("Quit & Restore");

            // SAFETY: Win32 popup menu created, displayed synchronously with `TPM_RETURNCMD`,
            // and immediately destroyed before returning.
            unsafe {
                let hmenu = CreatePopupMenu();
                if hmenu.is_null() {
                    return;
                }

                AppendMenuW(hmenu, MF_STRING, ID_MENU_OPEN, open_label.as_ptr());
                AppendMenuW(hmenu, MF_STRING, ID_MENU_TOGGLE, toggle_label.as_ptr());
                AppendMenuW(hmenu, MF_STRING, ID_MENU_RESTORE, restore_label.as_ptr());
                AppendMenuW(hmenu, MF_SEPARATOR, 0, ptr::null());
                AppendMenuW(hmenu, MF_STRING, ID_MENU_QUIT, quit_label.as_ptr());

                let mut pt = POINT { x: 0, y: 0 };
                let _ = GetCursorPos(&mut pt);

                // Standard MSDN idiom so clicking outside the popup menu dismisses it immediately.
                SetForegroundWindow(hwnd);
                let selected = TrackPopupMenu(
                    hmenu,
                    TPM_LEFTALIGN
                        | TPM_BOTTOMALIGN
                        | TPM_RIGHTBUTTON
                        | TPM_NONOTIFY
                        | TPM_RETURNCMD,
                    pt.x,
                    pt.y,
                    0,
                    hwnd,
                    ptr::null(),
                );
                PostMessageW(hwnd, WM_NULL, 0, 0);
                DestroyMenu(hmenu);

                if let Some(cmd) = classify_menu_selection(selected as usize) {
                    self.emit_command(hwnd, cmd);
                }
            }
        }
    }

    unsafe extern "system" fn tray_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if msg == WM_NCCREATE {
            let cs = lparam as *const CREATESTRUCTW;
            if !cs.is_null() {
                let state_ptr = (*cs).lpCreateParams as isize;
                set_window_user_data(hwnd, state_ptr);
            }
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }

        let state_ptr = get_window_user_data(hwnd) as *mut TrayWindowState;
        if state_ptr.is_null() {
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        let state = &mut *state_ptr;

        if state.handle_taskbar_created(hwnd, msg) {
            return 0;
        }

        match msg {
            WM_TRAY_ICON_MSG => {
                let event = (lparam as u32) & 0xFFFF;
                match classify_tray_icon_event(event) {
                    Some(TrayIconCallbackAction::ShowWindow) => {
                        state.emit_command(hwnd, TrayCommand::ShowWindow);
                    }
                    Some(TrayIconCallbackAction::OpenContextMenu) => {
                        state.show_context_menu(hwnd);
                    }
                    None => {}
                }
                0
            }
            WM_TRAY_UPDATE_TIP_MSG => {
                state.update_tooltip(hwnd);
                0
            }
            WM_TRAY_SHUTDOWN_MSG | WM_CLOSE => {
                state.remove_icon(hwnd);
                DestroyWindow(hwnd);
                0
            }
            WM_ENDSESSION => {
                if wparam != 0 {
                    state.remove_icon(hwnd);
                }
                0
            }
            WM_DESTROY => {
                state.remove_icon(hwnd);
                set_window_user_data(hwnd, 0);
                PostQuitMessage(0);
                0
            }
            _ => {
                if let Some(cmd) = classify_tray_app_message(msg) {
                    state.emit_command(hwnd, cmd);
                    return 0;
                }
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
        }
    }

    /// Thread-safe handle used by the UI and background watchdog to wake the GUI, register the
    /// native main window `HWND`, and update the Windows System Tray tooltip/menu status.
    #[derive(Clone)]
    pub struct TrayHandle {
        shared: Arc<TrayShared>,
    }

    impl TrayHandle {
        /// Registers the `egui::Context` so tray clicks and background actions wake `App::update`.
        pub fn set_egui_context(&self, ctx: eframe::egui::Context) {
            if let Ok(mut guard) = self.shared.egui_ctx.lock() {
                *guard = Some(ctx);
            }
        }

        /// Registers the native main application window `HWND` for direct Win32 restore/focus/quit.
        pub fn register_main_hwnd(&self, hwnd: isize) {
            self.shared.register_main_hwnd(hwnd);
        }

        /// Locates the main `eframe`/`winit` window on the current UI thread (falling back to
        /// process-wide `EnumWindows`) and caches its `HWND`.
        pub fn capture_main_hwnd(&self) -> isize {
            let tray_hwnd = self.shared.hwnd.load(Ordering::Acquire);
            let current_pid = unsafe { GetCurrentProcessId() };
            let mut ctx = EnumMainWindowContext {
                current_pid,
                tray_hwnd,
                best_hwnd: ptr::null_mut(),
                best_score: 0,
            };

            // Fast path: check top-level windows owned by the calling UI thread first.
            unsafe {
                EnumThreadWindows(
                    GetCurrentThreadId(),
                    Some(enum_main_window_proc),
                    (&mut ctx as *mut EnumMainWindowContext) as LPARAM,
                );
            }

            let found = if !ctx.best_hwnd.is_null() {
                ctx.best_hwnd
            } else {
                find_main_app_hwnd(tray_hwnd as HWND)
            };

            if !found.is_null() {
                let raw = found as isize;
                self.register_main_hwnd(raw);
                raw
            } else {
                0
            }
        }

        /// Returns the cached native main window `HWND` (`0` if not yet captured).
        pub fn main_hwnd(&self) -> isize {
            self.shared.main_hwnd.load(Ordering::Acquire)
        }

        /// Marks a pending window-show request for `SystemBudgeterApp::update()`.
        pub fn request_show(&self) {
            self.shared.show_requested.store(true, Ordering::SeqCst);
        }

        /// Atomically consumes any pending window-show request.
        pub fn take_show_requested(&self) -> bool {
            self.shared.show_requested.swap(false, Ordering::AcqRel)
        }

        /// Marks that a full application quit ("Quit & Restore") was requested.
        pub fn request_force_quit(&self) {
            self.shared.force_quit.store(true, Ordering::SeqCst);
        }

        /// Returns `true` if a full application quit has been requested.
        pub fn is_force_quit_requested(&self) -> bool {
            self.shared.force_quit.load(Ordering::Acquire)
        }

        /// Requests an `egui` repaint if the context has been registered.
        pub fn wake_egui(&self) {
            self.shared.wake_egui();
        }

        /// Directly restores/focuses the main Win32 window and wakes `egui`.
        pub fn wake_main_window_for_show(&self) {
            self.shared.wake_main_window_for_show(ptr::null_mut());
        }

        /// Wakes a hidden/minimized main Win32 window and posts `WM_CLOSE` so `eframe` exits cleanly.
        pub fn wake_main_window_for_quit(&self) {
            self.shared.wake_main_window_for_quit(ptr::null_mut());
        }

        /// Updates the live tray tooltip and dynamic Engage/Pause menu label.
        ///
        /// Only posts `WM_TRAY_UPDATE_TIP_MSG` (`NIM_MODIFY` with `NIF_TIP`) when the rendered
        /// tooltip string actually changes — never triggers `NIM_ADD`.
        pub fn update_status(&self, status: TrayStatusUpdate) {
            let tooltip_changed = if let Ok(mut guard) = self.shared.status.lock() {
                if *guard != status {
                    let prev_tip = format_tray_tooltip(&guard);
                    let next_tip = format_tray_tooltip(&status);
                    *guard = status;
                    prev_tip != next_tip
                } else {
                    false
                }
            } else {
                false
            };

            if tooltip_changed {
                let hwnd_raw = self.shared.hwnd.load(Ordering::Acquire);
                if hwnd_raw != 0 {
                    // SAFETY: `hwnd_raw` is a live tray host window posted asynchronously via `PostMessageW`.
                    unsafe {
                        PostMessageW(hwnd_raw as HWND, WM_TRAY_UPDATE_TIP_MSG, 0, 0);
                    }
                }
            }
        }
    }

    /// Owns the native Windows System Tray icon and its dedicated Win32 message-loop thread.
    /// Automatically removes the tray icon (`NIM_DELETE`) and exits the thread cleanly on `Drop`.
    pub struct TrayController {
        shared: Arc<TrayShared>,
        thread: Option<JoinHandle<()>>,
    }

    impl TrayController {
        /// Spawns the hidden Win32 tray window & message loop thread with default initial status.
        pub fn spawn() -> (Self, mpsc::Receiver<TrayCommand>, TrayHandle) {
            Self::spawn_with_status(TrayStatusUpdate::default())
        }

        /// Spawns the hidden Win32 tray window & message loop thread pre-populated with `initial_status`
        /// so the initial `NIM_ADD` carries the exact startup tooltip without an extra update message.
        pub fn spawn_with_status(
            initial_status: TrayStatusUpdate,
        ) -> (Self, mpsc::Receiver<TrayCommand>, TrayHandle) {
            let (cmd_tx, cmd_rx) = mpsc::channel();
            let (ready_tx, ready_rx) = mpsc::sync_channel::<()>(1);

            let shared = Arc::new(TrayShared {
                egui_ctx: Mutex::new(None),
                status: Mutex::new(initial_status),
                hwnd: AtomicIsize::new(0),
                main_hwnd: AtomicIsize::new(0),
                show_requested: AtomicBool::new(false),
                force_quit: AtomicBool::new(false),
                shutdown_requested: AtomicBool::new(false),
            });

            let thread_shared = Arc::clone(&shared);
            let join = thread::Builder::new()
                .name("sysbudget-tray".to_string())
                .spawn(move || {
                    run_tray_message_loop(thread_shared, cmd_tx, ready_tx);
                })
                .ok();

            // Wait briefly for window registration so immediate `update_status()` calls take effect.
            let _ = ready_rx.recv_timeout(Duration::from_secs(2));

            let handle = TrayHandle {
                shared: Arc::clone(&shared),
            };
            let controller = Self {
                shared,
                thread: join,
            };
            (controller, cmd_rx, handle)
        }

        pub fn handle(&self) -> TrayHandle {
            TrayHandle {
                shared: Arc::clone(&self.shared),
            }
        }

        /// Deterministically removes the tray icon (`NIM_DELETE`), destroys the hidden tray host
        /// window, and joins the tray message-loop thread. Safe to call more than once.
        pub fn shutdown(&mut self) {
            self.shared.shutdown_requested.store(true, Ordering::SeqCst);
            let hwnd_raw = self.shared.hwnd.swap(0, Ordering::AcqRel);
            if hwnd_raw != 0 {
                // SAFETY: Signals the tray thread to remove the icon, destroy the window, and quit.
                unsafe {
                    PostMessageW(hwnd_raw as HWND, WM_TRAY_SHUTDOWN_MSG, 0, 0);
                }
            }
            if let Some(join) = self.thread.take() {
                let _ = join.join();
            }
        }
    }

    impl Drop for TrayController {
        fn drop(&mut self) {
            self.shutdown();
        }
    }

    fn run_tray_message_loop(
        shared: Arc<TrayShared>,
        cmd_tx: mpsc::Sender<TrayCommand>,
        ready_tx: mpsc::SyncSender<()>,
    ) {
        let class_name_w = to_wide_null(TRAY_CLASS_NAME);
        let window_title_w = to_wide_null(TRAY_WINDOW_TITLE);
        let taskbar_msg_name_w = to_wide_null("TaskbarCreated");

        // SAFETY: All Win32 window/icon resources are created and destroyed on this dedicated thread.
        unsafe {
            let hinstance: HINSTANCE = GetModuleHandleW(ptr::null());
            let taskbar_created_msg = RegisterWindowMessageW(taskbar_msg_name_w.as_ptr());

            let wc = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                style: 0,
                lpfnWndProc: Some(tray_wnd_proc),
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: hinstance,
                hIcon: ptr::null_mut(),
                hCursor: ptr::null_mut(),
                hbrBackground: ptr::null_mut(),
                lpszMenuName: ptr::null(),
                lpszClassName: class_name_w.as_ptr(),
                hIconSm: ptr::null_mut(),
            };

            let _atom = RegisterClassExW(&wc);

            let hicon = create_tray_icon();
            let state_box = Box::new(TrayWindowState {
                shared: Arc::clone(&shared),
                cmd_tx,
                hicon,
                machine: TrayIconMachine::new(taskbar_created_msg),
            });
            let state_ptr = Box::into_raw(state_box);

            let hwnd = CreateWindowExW(
                0,
                class_name_w.as_ptr(),
                window_title_w.as_ptr(),
                WS_OVERLAPPED,
                0,
                0,
                0,
                0,
                ptr::null_mut(),
                ptr::null_mut(),
                hinstance,
                state_ptr.cast::<c_void>(),
            );

            if hwnd.is_null() {
                if !hicon.is_null() {
                    DestroyIcon(hicon);
                }
                drop(Box::from_raw(state_ptr));
                UnregisterClassW(class_name_w.as_ptr(), hinstance);
                let _ = ready_tx.send(());
                return;
            }

            // Allow both single-instance wakeup messages and Explorer's `TaskbarCreated` broadcast
            // through Windows UIPI so elevated instances still receive them from standard-user processes.
            let _ = ChangeWindowMessageFilterEx(
                hwnd,
                WM_APP_SHOW_EXISTING_MSG,
                MSGFLT_ALLOW,
                ptr::null_mut(),
            );
            if taskbar_created_msg != 0 {
                let _ = ChangeWindowMessageFilterEx(
                    hwnd,
                    taskbar_created_msg,
                    MSGFLT_ALLOW,
                    ptr::null_mut(),
                );
            }

            (*state_ptr).add_icon_once(hwnd);
            ACTIVE_TRAY_HWND.store(hwnd as isize, Ordering::Release);
            let _ = SetConsoleCtrlHandler(Some(console_ctrl_handler), TRUE);
            shared.hwnd.store(hwnd as isize, Ordering::Release);
            let _ = ready_tx.send(());

            if !shared.shutdown_requested.load(Ordering::SeqCst) {
                let mut msg: MSG = zeroed();
                while GetMessageW(&mut msg, ptr::null_mut(), 0, 0) > FALSE {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            } else {
                (*state_ptr).remove_icon(hwnd);
                DestroyWindow(hwnd);
            }

            // Guarantee complete cleanup even if the loop exited unexpectedly.
            let _ = SetConsoleCtrlHandler(Some(console_ctrl_handler), FALSE);
            let _ = ACTIVE_TRAY_HWND.compare_exchange(
                hwnd as isize,
                0,
                Ordering::AcqRel,
                Ordering::Relaxed,
            );
            shared.hwnd.store(0, Ordering::Release);
            (*state_ptr).remove_icon(hwnd);
            set_window_user_data(hwnd, 0);
            if !hicon.is_null() {
                DestroyIcon(hicon);
            }
            drop(Box::from_raw(state_ptr));
            UnregisterClassW(class_name_w.as_ptr(), hinstance);
        }
    }
}

#[cfg(not(windows))]
mod platform_impl {
    use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
    use std::sync::{mpsc, Arc, Mutex};

    use crate::platform::{TrayCommand, TrayStatusUpdate};

    /// Cross-platform no-op single-instance guard matching the Windows `SingleInstanceGuard` API.
    pub struct SingleInstanceGuard;

    impl SingleInstanceGuard {
        pub fn acquire_or_wake_existing() -> Option<Self> {
            Some(Self)
        }
    }

    impl Drop for SingleInstanceGuard {
        fn drop(&mut self) {}
    }

    #[derive(Default)]
    struct StubShared {
        egui_ctx: Mutex<Option<eframe::egui::Context>>,
        status: Mutex<TrayStatusUpdate>,
        main_hwnd: AtomicIsize,
        show_requested: AtomicBool,
        force_quit: AtomicBool,
    }

    /// Cross-platform handle matching the Windows `TrayHandle` API so Linux builds & tests cleanly.
    #[derive(Clone)]
    pub struct TrayHandle {
        shared: Arc<StubShared>,
    }

    impl TrayHandle {
        pub fn set_egui_context(&self, ctx: eframe::egui::Context) {
            if let Ok(mut guard) = self.shared.egui_ctx.lock() {
                *guard = Some(ctx);
            }
        }

        pub fn register_main_hwnd(&self, hwnd: isize) {
            if hwnd != 0 {
                self.shared.main_hwnd.store(hwnd, Ordering::Release);
            }
        }

        pub fn capture_main_hwnd(&self) -> isize {
            self.shared.main_hwnd.load(Ordering::Acquire)
        }

        pub fn main_hwnd(&self) -> isize {
            self.shared.main_hwnd.load(Ordering::Acquire)
        }

        pub fn request_show(&self) {
            self.shared.show_requested.store(true, Ordering::SeqCst);
        }

        pub fn take_show_requested(&self) -> bool {
            self.shared.show_requested.swap(false, Ordering::AcqRel)
        }

        pub fn request_force_quit(&self) {
            self.shared.force_quit.store(true, Ordering::SeqCst);
        }

        pub fn is_force_quit_requested(&self) -> bool {
            self.shared.force_quit.load(Ordering::Acquire)
        }

        pub fn wake_egui(&self) {
            if let Ok(guard) = self.shared.egui_ctx.lock() {
                if let Some(ctx) = guard.as_ref() {
                    ctx.request_repaint();
                }
            }
        }

        pub fn wake_main_window_for_show(&self) {
            self.request_show();
            self.wake_egui();
        }

        pub fn wake_main_window_for_quit(&self) {
            self.request_force_quit();
            self.wake_egui();
        }

        pub fn update_status(&self, status: TrayStatusUpdate) {
            if let Ok(mut guard) = self.shared.status.lock() {
                *guard = status;
            }
        }
    }

    /// Cross-platform no-op `TrayController` stub for non-Windows hosts.
    pub struct TrayController {
        shared: Arc<StubShared>,
        _cmd_tx: mpsc::Sender<TrayCommand>,
    }

    impl TrayController {
        pub fn spawn() -> (Self, mpsc::Receiver<TrayCommand>, TrayHandle) {
            Self::spawn_with_status(TrayStatusUpdate::default())
        }

        pub fn spawn_with_status(
            initial_status: TrayStatusUpdate,
        ) -> (Self, mpsc::Receiver<TrayCommand>, TrayHandle) {
            let (cmd_tx, cmd_rx) = mpsc::channel();
            let shared = Arc::new(StubShared {
                egui_ctx: Mutex::new(None),
                status: Mutex::new(initial_status),
                main_hwnd: AtomicIsize::new(0),
                show_requested: AtomicBool::new(false),
                force_quit: AtomicBool::new(false),
            });
            let handle = TrayHandle {
                shared: Arc::clone(&shared),
            };
            let controller = Self {
                shared,
                _cmd_tx: cmd_tx,
            };
            (controller, cmd_rx, handle)
        }

        pub fn handle(&self) -> TrayHandle {
            TrayHandle {
                shared: Arc::clone(&self.shared),
            }
        }

        pub fn shutdown(&mut self) {}
    }
}

pub use platform_impl::{SingleInstanceGuard, TrayController, TrayHandle};

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use super::*;

    #[test]
    fn tray_tooltip_formats_active_standby_and_idle_states() {
        let active_game = TrayStatusUpdate {
            enforcement_active: true,
            active_game: Some("Valorant".to_string()),
            profile_name: "Valorant + Spotify + Discord".to_string(),
        };
        assert_eq!(
            format_tray_tooltip(&active_game),
            "System Budgeter — Active (Valorant)"
        );

        let active_profile = TrayStatusUpdate {
            enforcement_active: true,
            active_game: None,
            profile_name: "Custom Balanced".to_string(),
        };
        assert_eq!(
            format_tray_tooltip(&active_profile),
            "System Budgeter — Active (Custom Balanced)"
        );

        let standby = TrayStatusUpdate {
            enforcement_active: false,
            active_game: Some("Counter-Strike 2".to_string()),
            profile_name: "CS2".to_string(),
        };
        assert_eq!(
            format_tray_tooltip(&standby),
            "System Budgeter — Standby (Counter-Strike 2 detected)"
        );

        let idle = TrayStatusUpdate::default();
        assert_eq!(
            format_tray_tooltip(&idle),
            "System Budgeter — Idle (Background)"
        );
    }

    #[test]
    fn tray_tooltip_truncates_safely_within_win32_sztip_limit() {
        let huge = TrayStatusUpdate {
            enforcement_active: true,
            active_game: Some("A".repeat(200)),
            profile_name: String::new(),
        };
        let tip = format_tray_tooltip(&huge);
        assert!(tip.encode_utf16().count() <= 127);
        assert!(tip.ends_with("..."));
    }

    #[test]
    fn rendered_tray_icon_has_expected_bgra32_dimensions_and_visible_pixels() {
        let pixels = crate::branding::logo_bgra(32);
        assert_eq!(pixels.len(), 32 * 32 * 4);
        // Center pixel should be opaque inside the rounded dark obsidian tile.
        let center_idx = (16 * 32 + 16) * 4;
        assert_eq!(pixels[center_idx + 3], 255);
        // Outer corner (0, 0) should be transparent outside rounded badge.
        assert_eq!(pixels[3], 0);
    }

    #[test]
    fn tray_controller_spawn_and_handle_lifecycle_works() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<TrayHandle>();
        assert_send_sync::<SingleInstanceGuard>();

        let (mut controller, rx, handle) = TrayController::spawn();
        handle.update_status(TrayStatusUpdate {
            enforcement_active: true,
            active_game: Some("Valorant".to_string()),
            profile_name: "Valorant + Spotify + Discord".to_string(),
        });
        let handle2 = controller.handle();
        handle2.update_status(TrayStatusUpdate::default());
        assert!(matches!(rx.try_recv(), Err(mpsc::TryRecvError::Empty)));
        controller.shutdown();
        drop(controller);
    }

    #[test]
    fn tray_machine_never_calls_add_on_repeated_preset_updates() {
        let mut machine = TrayIconMachine::new(0xC123);
        let initial_tip = format_tray_tooltip(&TrayStatusUpdate::default());

        // Initial window creation emits Add exactly once.
        assert_eq!(
            machine.on_window_created(initial_tip.clone()),
            Some(TrayIconAction::Add)
        );
        machine.mark_add_result(true);
        assert!(machine.is_icon_added());

        // Calling on_window_created again must never emit a second Add.
        assert_eq!(machine.on_window_created(initial_tip), None);

        let mut add_count = 1usize;
        let mut modify_count = 0usize;

        // Simulate 10 consecutive preset/profile switches while enforced.
        for i in 0..10 {
            let status = TrayStatusUpdate {
                enforcement_active: true,
                active_game: None,
                profile_name: format!("Gaming Preset {}", i + 1),
            };
            let tip = format_tray_tooltip(&status);
            match machine.on_tooltip_update(tip) {
                Some(TrayIconAction::Add) => add_count += 1,
                Some(TrayIconAction::ModifyTip) => modify_count += 1,
                Some(TrayIconAction::Delete) => panic!("tooltip update must never delete icon"),
                None => {}
            }
        }

        assert_eq!(
            add_count, 1,
            "NIM_ADD must never be called again across preset switches"
        );
        assert_eq!(
            modify_count, 10,
            "each distinct tooltip change should emit NIM_MODIFY only"
        );

        // Identical repeated status must be a no-op (no redundant NIM_MODIFY).
        let same_tip = format_tray_tooltip(&TrayStatusUpdate {
            enforcement_active: true,
            active_game: None,
            profile_name: "Gaming Preset 10".to_string(),
        });
        assert_eq!(machine.on_tooltip_update(same_tip), None);
    }

    #[test]
    fn tray_machine_never_calls_add_from_tooltip_update_even_when_initial_add_failed() {
        let mut machine = TrayIconMachine::new(0xC123);
        assert_eq!(
            machine.on_window_created("System Budgeter — Idle (Background)".to_string()),
            Some(TrayIconAction::Add)
        );
        // Simulate Explorer returning FALSE (e.g. IPC timeout even when Explorer still showed the icon).
        machine.mark_add_result(false);
        assert!(!machine.is_icon_added());

        // Switching presets 10 times must NEVER trigger NIM_ADD or NIM_MODIFY while icon_added is false.
        for i in 0..10 {
            let tip = format_tray_tooltip(&TrayStatusUpdate {
                enforcement_active: true,
                active_game: None,
                profile_name: format!("Preset {}", i),
            });
            assert_eq!(
                machine.on_tooltip_update(tip),
                None,
                "update_status must never re-issue NIM_ADD"
            );
        }

        // Shutdown must STILL emit NIM_DELETE once because NIM_ADD was attempted (zero ghost icons).
        assert_eq!(machine.on_shutdown(), Some(TrayIconAction::Delete));
        assert_eq!(machine.on_shutdown(), None);
    }

    #[test]
    fn tray_machine_ignores_zero_taskbar_created_message() {
        let mut machine = TrayIconMachine::new(0);
        assert_eq!(machine.taskbar_created_msg(), 0);
        assert_eq!(
            machine.on_window_created("System Budgeter — Idle (Background)".to_string()),
            Some(TrayIconAction::Add)
        );
        machine.mark_add_result(true);

        // When RegisterWindowMessageW returned 0, msg == 0 (WM_NULL) MUST NOT re-add the icon.
        assert!(machine
            .on_taskbar_message(0, "System Budgeter — Idle (Background)".to_string())
            .is_empty());
        assert!(machine.is_icon_added());
    }

    #[test]
    fn tray_machine_deduplicates_taskbar_created_with_delete_before_add() {
        const TASKBAR_MSG: u32 = 0xC245;
        let mut machine = TrayIconMachine::new(TASKBAR_MSG);
        assert_eq!(
            machine.on_window_created("System Budgeter — Idle (Background)".to_string()),
            Some(TrayIconAction::Add)
        );
        machine.mark_add_result(true);

        // Unrelated message does nothing.
        assert!(machine
            .on_taskbar_message(0xC999, "System Budgeter — Idle (Background)".to_string())
            .is_empty());

        // Real TaskbarCreated deletes any stale entry first, then adds once.
        let actions =
            machine.on_taskbar_message(TASKBAR_MSG, "System Budgeter — Active (CS2)".to_string());
        assert_eq!(actions, vec![TrayIconAction::Delete, TrayIconAction::Add]);
        machine.mark_add_result(true);
        assert!(machine.is_icon_added());

        // Subsequent preset update emits ModifyTip only.
        assert_eq!(
            machine.on_tooltip_update("System Budgeter — Active (Valorant)".to_string()),
            Some(TrayIconAction::ModifyTip)
        );

        // Shutdown is idempotent.
        assert_eq!(machine.on_shutdown(), Some(TrayIconAction::Delete));
        assert_eq!(machine.on_shutdown(), None);
    }

    #[test]
    fn single_instance_mutex_classification_handles_primary_duplicate_and_elevated() {
        const ERR_ALREADY_EXISTS: u32 = 183;
        const ERR_ACCESS_DENIED: u32 = 5;

        // Fresh mutex created -> primary instance.
        assert_eq!(
            classify_mutex_result(true, 0, ERR_ALREADY_EXISTS, ERR_ACCESS_DENIED),
            SingleInstanceDecision::PrimaryInstance
        );
        // Existing mutex opened at same privilege level -> already running.
        assert_eq!(
            classify_mutex_result(
                true,
                ERR_ALREADY_EXISTS,
                ERR_ALREADY_EXISTS,
                ERR_ACCESS_DENIED
            ),
            SingleInstanceDecision::AlreadyRunning
        );
        // Existing elevated mutex hit by standard-user launch -> NULL + ERROR_ACCESS_DENIED.
        assert_eq!(
            classify_mutex_result(
                false,
                ERR_ACCESS_DENIED,
                ERR_ALREADY_EXISTS,
                ERR_ACCESS_DENIED
            ),
            SingleInstanceDecision::AlreadyRunning
        );
        // Unexpected OS failure (not already-exists / access-denied) -> fail open as primary.
        assert_eq!(
            classify_mutex_result(false, 8, ERR_ALREADY_EXISTS, ERR_ACCESS_DENIED),
            SingleInstanceDecision::PrimaryInstance
        );
    }

    #[test]
    fn single_instance_guard_constants_and_acquisition_work() {
        assert_eq!(
            SINGLE_INSTANCE_MUTEX_NAME,
            "Local\\SystemBudgeter_SingleInstance_Mutex"
        );
        assert_eq!(TRAY_CLASS_NAME, "SystemBudgeterTrayWindow");
        assert_eq!(TRAY_WINDOW_TITLE, "SystemBudgeterTrayHost");

        #[cfg(not(windows))]
        {
            let guard = SingleInstanceGuard::acquire_or_wake_existing();
            assert!(guard.is_some());
        }

        #[cfg(windows)]
        {
            let test_mutex = format!(
                "Local\\SystemBudgeter_UnitTest_SingleInstance_{}",
                std::process::id()
            );
            let first = SingleInstanceGuard::acquire_named(&test_mutex, false);
            assert!(first.is_some(), "first mutex acquisition should succeed");
            let second = SingleInstanceGuard::acquire_named(&test_mutex, false);
            assert!(
                second.is_none(),
                "second acquisition while held should detect existing instance"
            );
            drop(first);
            let third = SingleInstanceGuard::acquire_named(&test_mutex, false);
            assert!(
                third.is_some(),
                "acquisition after dropping first guard should succeed cleanly"
            );
        }
    }

    #[test]
    fn tray_command_dispatch_covers_clicks_keyboard_menu_and_second_instance() {
        // Left-click, double-click, and keyboard activation all open/restore the window.
        assert_eq!(
            classify_tray_icon_event(TRAY_EVENT_LBUTTONUP),
            Some(TrayIconCallbackAction::ShowWindow)
        );
        assert_eq!(
            classify_tray_icon_event(TRAY_EVENT_LBUTTONDBLCLK),
            Some(TrayIconCallbackAction::ShowWindow)
        );
        assert_eq!(
            classify_tray_icon_event(TRAY_EVENT_NIN_SELECT),
            Some(TrayIconCallbackAction::ShowWindow)
        );
        assert_eq!(
            classify_tray_icon_event(TRAY_EVENT_NIN_KEYSELECT),
            Some(TrayIconCallbackAction::ShowWindow)
        );

        // Right-click & context menu open the native Win32 popup menu.
        assert_eq!(
            classify_tray_icon_event(TRAY_EVENT_RBUTTONUP),
            Some(TrayIconCallbackAction::OpenContextMenu)
        );
        assert_eq!(
            classify_tray_icon_event(TRAY_EVENT_CONTEXTMENU),
            Some(TrayIconCallbackAction::OpenContextMenu)
        );
        assert_eq!(classify_tray_icon_event(0x0200), None); // WM_MOUSEMOVE ignored

        // Popup menu command IDs map cleanly to TrayCommand variants.
        assert_eq!(
            classify_menu_selection(ID_MENU_OPEN),
            Some(TrayCommand::ShowWindow)
        );
        assert_eq!(
            classify_menu_selection(ID_MENU_TOGGLE),
            Some(TrayCommand::ToggleEnforcement)
        );
        assert_eq!(
            classify_menu_selection(ID_MENU_RESTORE),
            Some(TrayCommand::RestoreAll)
        );
        assert_eq!(
            classify_menu_selection(ID_MENU_QUIT),
            Some(TrayCommand::Quit)
        );
        assert_eq!(classify_menu_selection(0), None);
        assert_eq!(classify_menu_selection(9999), None);

        // Second-instance wakeup message maps to ShowWindow.
        assert_eq!(
            classify_tray_app_message(WM_APP_SHOW_EXISTING_MSG),
            Some(TrayCommand::ShowWindow)
        );
        assert_eq!(classify_tray_app_message(WM_TRAY_UPDATE_TIP_MSG), None);
    }

    #[test]
    fn tray_handle_atomic_show_force_quit_and_main_hwnd_handoff() {
        let (mut controller, _rx, handle) = TrayController::spawn();
        let peer_handle = controller.handle();

        assert_eq!(handle.main_hwnd(), 0);
        handle.register_main_hwnd(0x1234_5678);
        assert_eq!(peer_handle.main_hwnd(), 0x1234_5678);

        // Registering 0 must not wipe an already-registered HWND.
        handle.register_main_hwnd(0);
        assert_eq!(handle.main_hwnd(), 0x1234_5678);

        // show_requested is consume-once across cloned handles.
        assert!(!peer_handle.take_show_requested());
        handle.request_show();
        assert!(peer_handle.take_show_requested());
        assert!(!peer_handle.take_show_requested());

        // wake_main_window_for_show also arms show_requested.
        handle.wake_main_window_for_show();
        assert!(peer_handle.take_show_requested());

        // force_quit is sticky across clones once triggered.
        assert!(!peer_handle.is_force_quit_requested());
        handle.request_force_quit();
        assert!(peer_handle.is_force_quit_requested());
        assert!(handle.is_force_quit_requested());

        controller.shutdown();
    }

    #[test]
    fn find_main_app_hwnd_scoring_matches_title_pid_and_rejects_tray_or_helpers() {
        const MY_PID: u32 = 4242;
        const OTHER_PID: u32 = 9999;
        const TRAY_HWND: isize = 0x1000;

        let candidates = [
            // Another process with the same title -> must be rejected.
            WindowCandidate {
                hwnd: 0x2000,
                pid: OTHER_PID,
                has_owner: false,
                is_tool_window: false,
                title: APP_NAME,
                class_name: "Window Class",
            },
            // Our own hidden tray host window -> must be rejected.
            WindowCandidate {
                hwnd: TRAY_HWND,
                pid: MY_PID,
                has_owner: false,
                is_tool_window: false,
                title: TRAY_WINDOW_TITLE,
                class_name: TRAY_CLASS_NAME,
            },
            // Tray host matched by class/title even when tray_hwnd hint is 0 -> rejected.
            WindowCandidate {
                hwnd: 0x2001,
                pid: MY_PID,
                has_owner: false,
                is_tool_window: false,
                title: TRAY_WINDOW_TITLE,
                class_name: TRAY_CLASS_NAME,
            },
            // winit internal thread event target -> rejected.
            WindowCandidate {
                hwnd: 0x2002,
                pid: MY_PID,
                has_owner: false,
                is_tool_window: false,
                title: "",
                class_name: "Winit Thread Event Target",
            },
            // Owned modal/dialog -> rejected.
            WindowCandidate {
                hwnd: 0x2003,
                pid: MY_PID,
                has_owner: true,
                is_tool_window: false,
                title: APP_NAME,
                class_name: "Window Class",
            },
            // Tool window -> rejected.
            WindowCandidate {
                hwnd: 0x2004,
                pid: MY_PID,
                has_owner: false,
                is_tool_window: true,
                title: APP_NAME,
                class_name: "Window Class",
            },
            // Generic winit window (fallback score 50).
            WindowCandidate {
                hwnd: 0x3000,
                pid: MY_PID,
                has_owner: false,
                is_tool_window: false,
                title: "",
                class_name: "Window Class",
            },
            // Real main System Budgeter window (even when SW_HIDE / --minimized) -> wins with 100.
            WindowCandidate {
                hwnd: 0x4000,
                pid: MY_PID,
                has_owner: false,
                is_tool_window: false,
                title: APP_NAME,
                class_name: "Window Class",
            },
        ];

        assert_eq!(
            score_main_app_window(&candidates[0], MY_PID, TRAY_HWND),
            None
        );
        assert_eq!(
            score_main_app_window(&candidates[1], MY_PID, TRAY_HWND),
            None
        );
        assert_eq!(score_main_app_window(&candidates[2], MY_PID, 0), None);
        assert_eq!(
            score_main_app_window(&candidates[3], MY_PID, TRAY_HWND),
            None
        );
        assert_eq!(
            score_main_app_window(&candidates[4], MY_PID, TRAY_HWND),
            None
        );
        assert_eq!(
            score_main_app_window(&candidates[5], MY_PID, TRAY_HWND),
            None
        );
        assert_eq!(
            score_main_app_window(&candidates[6], MY_PID, TRAY_HWND),
            Some(50)
        );
        assert_eq!(
            score_main_app_window(&candidates[7], MY_PID, TRAY_HWND),
            Some(100)
        );

        assert_eq!(
            select_best_main_app_hwnd(&candidates, MY_PID, TRAY_HWND),
            Some(0x4000)
        );

        // Partial title match ("System Budgeter — Demo") beats generic winit class fallback.
        let partial = [
            candidates[6].clone(),
            WindowCandidate {
                hwnd: 0x5000,
                pid: MY_PID,
                has_owner: false,
                is_tool_window: false,
                title: "System Budgeter — Demo",
                class_name: "Window Class",
            },
        ];
        assert_eq!(
            select_best_main_app_hwnd(&partial, MY_PID, TRAY_HWND),
            Some(0x5000)
        );
    }
}
