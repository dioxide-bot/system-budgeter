use crate::platform::TrayStatusUpdate;

/// Formats the system tray tooltip text shown on hover (max 127 UTF-16 code units on Windows).
pub fn format_tray_tooltip(status: &TrayStatusUpdate) -> String {
    let raw = if status.enforcement_active {
        if let Some(game) = status
            .active_game
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            format!("CoreAlloc — Active ({})", game)
        } else if !status.profile_name.trim().is_empty() {
            format!("CoreAlloc — Active ({})", status.profile_name.trim())
        } else {
            "CoreAlloc — Active".to_string()
        }
    } else if let Some(game) = status
        .active_game
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        format!("CoreAlloc — Standby ({} detected)", game)
    } else {
        "CoreAlloc — Idle (Background)".to_string()
    };

    // Keep safely within Win32 NOTIFYICONDATAW::szTip (128 UTF-16 units including null terminator).
    if raw.chars().count() > 120 {
        let truncated: String = raw.chars().take(117).collect();
        format!("{}...", truncated)
    } else {
        raw
    }
}

/// Generates a 32x32 BGRA32 pixel buffer for CoreAlloc's crisp tactical obsidian & crimson icon.
/// Used on Windows to construct an in-memory `HICON` via `CreateIconIndirect` with zero external files.
#[cfg_attr(not(windows), allow(dead_code))]
fn render_tray_icon_bgra32() -> Vec<u8> {
    const SIZE: i32 = 32;
    let mut pixels = vec![0u8; (SIZE * SIZE * 4) as usize];

    for y in 0..SIZE {
        for x in 0..SIZE {
            let idx = ((y * SIZE + x) * 4) as usize;

            // Signed distance to a rounded square badge (radius 6px, inset 1px).
            let cx = x as f32 - 15.5;
            let cy = y as f32 - 15.5;
            let half = 14.5;
            let corner_r = 5.5;
            let qx = cx.abs() - (half - corner_r);
            let qy = cy.abs() - (half - corner_r);
            let dist_rect = qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - corner_r;

            if dist_rect > 0.6 {
                // Fully transparent outside badge.
                continue;
            }

            let alpha_edge = (0.6 - dist_rect).clamp(0.0, 1.0);
            let dist_center = cx.hypot(cy);

            // Base obsidian background (#12151C) with subtle dark-slate border (#2A3142).
            let (mut r, mut g, mut b) = if dist_rect > -1.3 {
                (0x2Au8, 0x31u8, 0x42u8)
            } else {
                (0x12u8, 0x15u8, 0x1Cu8)
            };

            // Tactical crimson "C" core ring (#FF4655) with open right notch.
            let in_ring = (7.2..=10.8).contains(&dist_center);
            let in_notch = cx > 2.5 && cy.abs() < 3.6;
            if in_ring && !in_notch {
                (r, g, b) = (0xFF, 0x46, 0x55);
            }

            // Inner cyan active core dot (#38BDF8).
            if dist_center <= 3.6 {
                (r, g, b) = (0x38, 0xBD, 0xF8);
            }

            // Subtle corner tactical tick marks on the top-left / bottom-right inside the ring.
            let a = (alpha_edge * 255.0).round().clamp(0.0, 255.0) as u8;
            // BGRA byte order for 32-bit Windows DIBs.
            pixels[idx] = b;
            pixels[idx + 1] = g;
            pixels[idx + 2] = r;
            pixels[idx + 3] = a;
        }
    }

    pixels
}

#[cfg(windows)]
mod platform_impl {
    use std::ffi::c_void;
    use std::mem::{size_of, zeroed};
    use std::ptr;
    use std::sync::atomic::{AtomicIsize, Ordering};
    use std::sync::{mpsc, Arc, Mutex};
    use std::thread::{self, JoinHandle};
    use std::time::Duration;

    use windows_sys::Win32::Foundation::{
        FALSE, HINSTANCE, HWND, LPARAM, LRESULT, POINT, TRUE, WPARAM,
    };
    use windows_sys::Win32::Graphics::Gdi::{
        CreateBitmap, CreateDIBSection, DeleteObject, GetDC, ReleaseDC, BITMAPINFO,
        BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP, HGDIOBJ,
    };
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::Shell::{
        Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY,
        NOTIFYICONDATAW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        AppendMenuW, CreateIconIndirect, CreatePopupMenu, CreateWindowExW, DefWindowProcW,
        DestroyIcon, DestroyMenu, DestroyWindow, DispatchMessageW, GetCursorPos, GetMessageW,
        PostMessageW, PostQuitMessage, RegisterClassExW, RegisterWindowMessageW,
        SetForegroundWindow, TrackPopupMenu, TranslateMessage, UnregisterClassW, CREATESTRUCTW,
        GWLP_USERDATA, HICON, ICONINFO, MF_SEPARATOR, MF_STRING, MSG, TPM_BOTTOMALIGN,
        TPM_LEFTALIGN, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, WM_APP, WM_CONTEXTMENU,
        WM_DESTROY, WM_LBUTTONDBLCLK, WM_LBUTTONUP, WM_NCCREATE, WM_NULL, WM_RBUTTONUP,
        WNDCLASSEXW, WS_OVERLAPPED,
    };

    use super::{format_tray_tooltip, render_tray_icon_bgra32};
    use crate::platform::{TrayCommand, TrayStatusUpdate};

    const TRAY_ICON_ID: u32 = 1;
    const WM_TRAY_ICON: u32 = WM_APP + 1;
    const WM_TRAY_UPDATE_TIP: u32 = WM_APP + 2;
    const WM_TRAY_SHUTDOWN: u32 = WM_APP + 3;

    const IDM_OPEN: usize = 1001;
    const IDM_TOGGLE_ENFORCEMENT: usize = 1002;
    const IDM_RESTORE_ALL: usize = 1003;
    const IDM_QUIT: usize = 1004;

    const TRAY_CLASS_NAME: &str = "CoreAllocSystemTrayWindowClass";
    const TRAY_WINDOW_TITLE: &str = "CoreAllocTrayHost";

    fn to_wide_null(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn write_tip_utf16(dest: &mut [u16; 128], text: &str) {
        dest.fill(0);
        for (slot, unit) in dest.iter_mut().take(127).zip(text.encode_utf16()) {
            *slot = unit;
        }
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

    /// Creates a crisp 32x32 CoreAlloc `HICON` purely in memory via `CreateDIBSection` + `CreateIconIndirect`.
    fn create_corealloc_icon() -> HICON {
        const SIZE: i32 = 32;
        let bgra = render_tray_icon_bgra32();

        // SAFETY: All GDI objects (`hdc`, `color_bmp`, `mask_bmp`) are released before returning.
        unsafe {
            let hdc = GetDC(ptr::null_mut());
            let mut bmi: BITMAPINFO = zeroed();
            bmi.bmiHeader = BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: SIZE,
                // Negative height = top-down DIB matching `render_tray_icon_bgra32` row order.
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

    struct TrayShared {
        egui_ctx: Mutex<Option<eframe::egui::Context>>,
        status: Mutex<TrayStatusUpdate>,
        hwnd: AtomicIsize,
    }

    impl TrayShared {
        fn wake_egui(&self) {
            if let Ok(guard) = self.egui_ctx.lock() {
                if let Some(ctx) = guard.as_ref() {
                    ctx.request_repaint();
                }
            }
        }
    }

    struct TrayWindowState {
        shared: Arc<TrayShared>,
        cmd_tx: mpsc::Sender<TrayCommand>,
        hicon: HICON,
        taskbar_created_msg: u32,
        icon_added: bool,
    }

    impl TrayWindowState {
        fn build_notify_icon_data(&self, hwnd: HWND) -> NOTIFYICONDATAW {
            let mut nid: NOTIFYICONDATAW = unsafe { zeroed() };
            nid.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
            nid.hWnd = hwnd;
            nid.uID = TRAY_ICON_ID;
            nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
            nid.uCallbackMessage = WM_TRAY_ICON;
            nid.hIcon = self.hicon;

            let tooltip = self
                .shared
                .status
                .lock()
                .map(|s| format_tray_tooltip(&s))
                .unwrap_or_else(|_| "CoreAlloc — Background".to_string());
            write_tip_utf16(&mut nid.szTip, &tooltip);
            nid
        }

        fn add_icon(&mut self, hwnd: HWND) {
            let nid = self.build_notify_icon_data(hwnd);
            // SAFETY: `nid` is initialized with `cbSize`, valid `hwnd`, `hIcon`, and null-terminated `szTip`.
            if unsafe { Shell_NotifyIconW(NIM_ADD, &nid) } != 0 {
                self.icon_added = true;
            }
        }

        fn update_tooltip(&mut self, hwnd: HWND) {
            if !self.icon_added {
                self.add_icon(hwnd);
                return;
            }
            let mut nid: NOTIFYICONDATAW = unsafe { zeroed() };
            nid.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
            nid.hWnd = hwnd;
            nid.uID = TRAY_ICON_ID;
            nid.uFlags = NIF_TIP;

            let tooltip = self
                .shared
                .status
                .lock()
                .map(|s| format_tray_tooltip(&s))
                .unwrap_or_else(|_| "CoreAlloc — Background".to_string());
            write_tip_utf16(&mut nid.szTip, &tooltip);

            // SAFETY: Updating tooltip text on an existing tray icon.
            unsafe {
                Shell_NotifyIconW(NIM_MODIFY, &nid);
            }
        }

        fn remove_icon(&mut self, hwnd: HWND) {
            if !self.icon_added {
                return;
            }
            let mut nid: NOTIFYICONDATAW = unsafe { zeroed() };
            nid.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
            nid.hWnd = hwnd;
            nid.uID = TRAY_ICON_ID;
            // SAFETY: Removing our tray icon before destroying the window.
            unsafe {
                Shell_NotifyIconW(NIM_DELETE, &nid);
            }
            self.icon_added = false;
        }

        fn emit_command(&self, cmd: TrayCommand) {
            let _ = self.cmd_tx.send(cmd);
            self.shared.wake_egui();
        }

        fn show_context_menu(&self, hwnd: HWND) {
            let enforcement_active = self
                .shared
                .status
                .lock()
                .map(|s| s.enforcement_active)
                .unwrap_or(false);

            let open_label = to_wide_null("Open CoreAlloc");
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

                AppendMenuW(hmenu, MF_STRING, IDM_OPEN, open_label.as_ptr());
                AppendMenuW(
                    hmenu,
                    MF_STRING,
                    IDM_TOGGLE_ENFORCEMENT,
                    toggle_label.as_ptr(),
                );
                AppendMenuW(hmenu, MF_STRING, IDM_RESTORE_ALL, restore_label.as_ptr());
                AppendMenuW(hmenu, MF_SEPARATOR, 0, ptr::null());
                AppendMenuW(hmenu, MF_STRING, IDM_QUIT, quit_label.as_ptr());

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

                match selected as usize {
                    IDM_OPEN => self.emit_command(TrayCommand::ShowWindow),
                    IDM_TOGGLE_ENFORCEMENT => self.emit_command(TrayCommand::ToggleEnforcement),
                    IDM_RESTORE_ALL => self.emit_command(TrayCommand::RestoreAll),
                    IDM_QUIT => self.emit_command(TrayCommand::Quit),
                    _ => {}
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

        if state.taskbar_created_msg != 0 && msg == state.taskbar_created_msg {
            state.icon_added = false;
            state.add_icon(hwnd);
            return 0;
        }

        match msg {
            WM_TRAY_ICON => {
                let event = (lparam as u32) & 0xFFFF;
                match event {
                    WM_LBUTTONUP | WM_LBUTTONDBLCLK => {
                        state.emit_command(TrayCommand::ShowWindow);
                    }
                    WM_RBUTTONUP | WM_CONTEXTMENU => {
                        state.show_context_menu(hwnd);
                    }
                    _ => {}
                }
                0
            }
            WM_TRAY_UPDATE_TIP => {
                state.update_tooltip(hwnd);
                0
            }
            WM_TRAY_SHUTDOWN => {
                state.remove_icon(hwnd);
                DestroyWindow(hwnd);
                0
            }
            WM_DESTROY => {
                state.remove_icon(hwnd);
                set_window_user_data(hwnd, 0);
                PostQuitMessage(0);
                0
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }

    /// Thread-safe handle used by the UI and background watchdog to wake the GUI and update
    /// the Windows System Tray tooltip/menu status.
    #[derive(Clone)]
    pub struct TrayHandle {
        shared: Arc<TrayShared>,
    }

    impl TrayHandle {
        /// Registers the `egui::Context` so tray clicks immediately wake `eframe::App::update`.
        pub fn set_egui_context(&self, ctx: eframe::egui::Context) {
            if let Ok(mut guard) = self.shared.egui_ctx.lock() {
                *guard = Some(ctx);
            }
        }

        /// Updates the live tray tooltip and dynamic Engage/Pause menu label.
        pub fn update_status(&self, status: TrayStatusUpdate) {
            let changed = if let Ok(mut guard) = self.shared.status.lock() {
                if *guard != status {
                    *guard = status;
                    true
                } else {
                    false
                }
            } else {
                false
            };

            if changed {
                let hwnd_raw = self.shared.hwnd.load(Ordering::Acquire);
                if hwnd_raw != 0 {
                    // SAFETY: `hwnd_raw` is a live tray host window posted asynchronously via `PostMessageW`.
                    unsafe {
                        PostMessageW(hwnd_raw as HWND, WM_TRAY_UPDATE_TIP, 0, 0);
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
        /// Spawns the hidden Win32 tray window & message loop thread.
        pub fn spawn() -> (Self, mpsc::Receiver<TrayCommand>, TrayHandle) {
            let (cmd_tx, cmd_rx) = mpsc::channel();
            let (ready_tx, ready_rx) = mpsc::sync_channel::<()>(1);

            let shared = Arc::new(TrayShared {
                egui_ctx: Mutex::new(None),
                status: Mutex::new(TrayStatusUpdate::default()),
                hwnd: AtomicIsize::new(0),
            });

            let thread_shared = Arc::clone(&shared);
            let join = thread::Builder::new()
                .name("corealloc-tray".to_string())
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
    }

    impl Drop for TrayController {
        fn drop(&mut self) {
            let hwnd_raw = self.shared.hwnd.swap(0, Ordering::AcqRel);
            if hwnd_raw != 0 {
                // SAFETY: Signals the tray thread to remove the icon, destroy the window, and quit.
                unsafe {
                    PostMessageW(hwnd_raw as HWND, WM_TRAY_SHUTDOWN, 0, 0);
                }
            }
            if let Some(join) = self.thread.take() {
                let _ = join.join();
            }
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

            let hicon = create_corealloc_icon();
            let state_box = Box::new(TrayWindowState {
                shared: Arc::clone(&shared),
                cmd_tx,
                hicon,
                taskbar_created_msg,
                icon_added: false,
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

            (*state_ptr).add_icon(hwnd);
            shared.hwnd.store(hwnd as isize, Ordering::Release);
            let _ = ready_tx.send(());

            let mut msg: MSG = zeroed();
            while GetMessageW(&mut msg, ptr::null_mut(), 0, 0) > FALSE {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }

            // Guarantee complete cleanup even if the loop exited unexpectedly.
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
    use std::sync::{mpsc, Arc, Mutex};

    use crate::platform::{TrayCommand, TrayStatusUpdate};

    #[derive(Default)]
    struct StubShared {
        egui_ctx: Mutex<Option<eframe::egui::Context>>,
        status: Mutex<TrayStatusUpdate>,
    }

    /// Cross-platform no-op handle matching the Windows `TrayHandle` API so Linux builds & tests cleanly.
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
            let (cmd_tx, cmd_rx) = mpsc::channel();
            let shared = Arc::new(StubShared::default());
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
    }
}

pub use platform_impl::{TrayController, TrayHandle};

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
            "CoreAlloc — Active (Valorant)"
        );

        let active_profile = TrayStatusUpdate {
            enforcement_active: true,
            active_game: None,
            profile_name: "Custom Balanced".to_string(),
        };
        assert_eq!(
            format_tray_tooltip(&active_profile),
            "CoreAlloc — Active (Custom Balanced)"
        );

        let standby = TrayStatusUpdate {
            enforcement_active: false,
            active_game: Some("Counter-Strike 2".to_string()),
            profile_name: "CS2".to_string(),
        };
        assert_eq!(
            format_tray_tooltip(&standby),
            "CoreAlloc — Standby (Counter-Strike 2 detected)"
        );

        let idle = TrayStatusUpdate::default();
        assert_eq!(format_tray_tooltip(&idle), "CoreAlloc — Idle (Background)");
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
        let pixels = render_tray_icon_bgra32();
        assert_eq!(pixels.len(), 32 * 32 * 4);
        // Center pixel should be opaque cyan core dot.
        let center_idx = ((16 * 32 + 16) * 4) as usize;
        assert_eq!(pixels[center_idx + 3], 255);
        // Outer corner (0, 0) should be transparent outside rounded badge.
        assert_eq!(pixels[3], 0);
    }

    #[test]
    fn tray_controller_spawn_and_handle_lifecycle_works() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<TrayHandle>();

        let (controller, rx, handle) = TrayController::spawn();
        handle.update_status(TrayStatusUpdate {
            enforcement_active: true,
            active_game: Some("Valorant".to_string()),
            profile_name: "Valorant + Spotify + Discord".to_string(),
        });
        let handle2 = controller.handle();
        handle2.update_status(TrayStatusUpdate::default());
        assert!(matches!(rx.try_recv(), Err(mpsc::TryRecvError::Empty)));
        drop(controller);
    }
}
