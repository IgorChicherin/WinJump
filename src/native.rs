use crate::backend::{self, Action, Request, Update};
use std::{
    cell::RefCell,
    collections::VecDeque,
    env,
    mem::{size_of, zeroed},
    path::PathBuf,
    ptr::{null, null_mut},
    sync::atomic::{AtomicIsize, AtomicU32, Ordering},
    time::Instant,
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::{Console::*, LibraryLoader::*, Registry::*, Threading::*},
    UI::{Input::KeyboardAndMouse::*, Shell::*, WindowsAndMessaging::*},
};
use winjump::{
    Config, Shortcut, config_file::load_or_create, desktop::require_verified_windows_build,
    key_code,
};

const TRAY: u32 = WM_APP + 1;
const SCROLL: u32 = WM_APP + 2;
const RECOVER_TRAY: u32 = WM_APP + 3;
const TRAY_EVENT: u32 = WM_APP + 4;
thread_local! {
    // Modal Win32 loops dispatch messages outside our outer loop; retain them here.
    static PENDING: RefCell<VecDeque<MSG>> = const { RefCell::new(VecDeque::new()) };
}
fn app_message(message: u32) -> bool {
    matches!(
        message,
        WM_HOTKEY | SCROLL | RECOVER_TRAY | TRAY_EVENT | WM_TIMER | WM_SETTINGCHANGE
    )
}
static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);
static HOOK_WINDOW: AtomicIsize = AtomicIsize::new(0);
fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(Some(0)).collect()
}
fn error(message: &str) {
    unsafe {
        MessageBoxW(
            null_mut(),
            wide(message).as_ptr(),
            wide("WinJump").as_ptr(),
            MB_OK | MB_ICONERROR,
        );
    }
}
fn os_error(context: &str) -> String {
    format!("{context}: {}", std::io::Error::last_os_error())
}

pub fn main() {
    let args: Vec<_> = env::args().skip(1).collect();
    if !args.is_empty() {
        unsafe {
            AttachConsole(ATTACH_PARENT_PROCESS);
        }
        let result = match args.as_slice() {
            [arg] if arg == "--check-backend" || arg == "--check" => check_backend(),
            [arg] if arg == "--version" => {
                println!("WinJump {}", env!("CARGO_PKG_VERSION"));
                Ok(())
            }
            [arg] if arg == "--help" => {
                println!(
                    "WinJump: run without arguments for tray; --check-backend (read-only), --version, --help"
                );
                Ok(())
            }
            _ => Err("Unknown arguments. Use --help.".into()),
        };
        if let Err(e) = result {
            eprintln!("{e}");
            std::process::exit(1);
        }
        return;
    }
    if let Err(e) = run() {
        error(&e);
    }
}

fn check_backend() -> Result<(), String> {
    let started = Instant::now();
    let (build, revision) = windows_version()?;
    require_verified_windows_build(build, revision)?;
    let (desktops, current) = backend::snapshot()?;
    let ids = desktops
        .iter()
        .map(|d| d.get_id().map(|id| format!("{id:?}")))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("Desktop identity: {e:?}"))?;
    println!(
        "{}",
        serde_json::json!({"backend":"winvd 0.0.49", "build":build,"revision":revision,"desktops":desktops.len(),"current":current+1,"ids":ids,"read_only":true,"elapsed_ms":started.elapsed().as_secs_f64()*1000.0})
    );
    Ok(())
}

fn registry_dword(key: HKEY, path: &str, name: &str) -> Option<u32> {
    let mut value = 0u32;
    let mut size = size_of::<u32>() as u32;
    let status = unsafe {
        RegGetValueW(
            key,
            wide(path).as_ptr(),
            wide(name).as_ptr(),
            RRF_RT_REG_DWORD,
            null_mut(),
            (&mut value as *mut u32).cast(),
            &mut size,
        )
    };
    (status == ERROR_SUCCESS).then_some(value)
}
fn windows_version() -> Result<(u32, u32), String> {
    let path = "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion";
    let mut buffer = [0u16; 64];
    let mut size = size_of_val(&buffer) as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            wide(path).as_ptr(),
            wide("CurrentBuildNumber").as_ptr(),
            RRF_RT_REG_SZ,
            null_mut(),
            buffer.as_mut_ptr().cast(),
            &mut size,
        )
    };
    if status != ERROR_SUCCESS {
        return Err(format!("Cannot read Windows build: {status}"));
    }
    let build = String::from_utf16_lossy(
        &buffer[..buffer.iter().position(|v| *v == 0).unwrap_or(buffer.len())],
    )
    .parse()
    .map_err(|_| "Invalid Windows build")?;
    let revision =
        registry_dword(HKEY_LOCAL_MACHINE, path, "UBR").ok_or("Cannot read Windows revision")?;
    Ok((build, revision))
}
fn light_theme() -> bool {
    registry_dword(
        HKEY_CURRENT_USER,
        "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize",
        "SystemUsesLightTheme",
    )
    .unwrap_or(0)
        != 0
}

struct MutexHandle(HANDLE);
impl Drop for MutexHandle {
    fn drop(&mut self) {
        unsafe {
            ReleaseMutex(self.0);
            CloseHandle(self.0);
        }
    }
}
struct Ui {
    hwnd: HWND,
    icon: HICON,
    hook: HHOOK,
    hotkeys: Vec<(i32, Shortcut, Action)>,
    tray_present: bool,
}
impl Drop for Ui {
    fn drop(&mut self) {
        unsafe {
            HOOK_WINDOW.store(0, Ordering::Relaxed);
            if !self.hook.is_null() {
                UnhookWindowsHookEx(self.hook);
            }
            for (id, _, _) in &self.hotkeys {
                UnregisterHotKey(self.hwnd, *id);
            }
            let data = self.tray_data();
            Shell_NotifyIconW(NIM_DELETE, &data);
            if !self.icon.is_null() {
                DestroyIcon(self.icon);
            }
            KillTimer(self.hwnd, 1);
            DestroyWindow(self.hwnd);
        }
    }
}
impl Ui {
    fn tray_data(&self) -> NOTIFYICONDATAW {
        let mut data: NOTIFYICONDATAW = unsafe { zeroed() };
        data.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
        data.hWnd = self.hwnd;
        data.uID = 1;
        data
    }
    fn update_tray(&mut self, current: Option<usize>, light: bool) -> Result<(), String> {
        let icon = numbered_icon(
            &current
                .map(|n| (n + 1).to_string())
                .unwrap_or_else(|| "?".into()),
            light,
        )?;
        let mut data = self.tray_data();
        data.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
        data.uCallbackMessage = TRAY;
        data.hIcon = icon;
        let tip = wide(
            &current
                .map(|n| format!("WinJump — Desktop {}", n + 1))
                .unwrap_or_else(|| "WinJump — waiting for desktop service".into()),
        );
        data.szTip[..tip.len()].copy_from_slice(&tip);
        let ok = unsafe {
            Shell_NotifyIconW(
                if self.tray_present {
                    NIM_MODIFY
                } else {
                    NIM_ADD
                },
                &data,
            )
        };
        unsafe {
            if !self.icon.is_null() {
                DestroyIcon(self.icon);
            }
        }
        self.icon = icon;
        self.tray_present = ok != 0;
        Ok(())
    }
    fn balloon(&self, message: &str) {
        let mut data = self.tray_data();
        data.uFlags = NIF_INFO;
        data.dwInfoFlags = NIIF_ERROR;
        let title = wide("WinJump");
        data.szInfoTitle[..title.len()].copy_from_slice(&title);
        for (dst, src) in data.szInfo.iter_mut().take(255).zip(message.encode_utf16()) {
            *dst = src;
        }
        unsafe {
            Shell_NotifyIconW(NIM_MODIFY, &data);
        }
    }
    fn configure(
        &mut self,
        config: &Config,
        commit: impl FnOnce() -> Result<(), String>,
    ) -> Result<(), String> {
        let old_hook = self.hook;
        let bindings = bindings(config);
        // Keep unchanged registrations; acquire additions before removing the old configuration.
        let mut added = Vec::new();
        let mut next = Vec::new();
        for (shortcut, action) in bindings {
            if let Some((id, _, _)) = self.hotkeys.iter().find(|(_, old, _)| old == &shortcut) {
                next.push((*id, shortcut, action));
                continue;
            }
            let id = (1..=0xbfff)
                .find(|id| !self.hotkeys.iter().any(|(old, _, _)| old == id) && !added.contains(id))
                .ok_or("Too many hotkeys")?;
            let modifiers = shortcut.modifiers.iter().fold(MOD_NOREPEAT, |bits, m| {
                bits | match m.as_str() {
                    "alt" => MOD_ALT,
                    "ctrl" => MOD_CONTROL,
                    "shift" => MOD_SHIFT,
                    "win" => MOD_WIN,
                    _ => 0,
                }
            });
            let vk = key_code(&shortcut.key).ok_or("Invalid shortcut key")?.1;
            if unsafe { RegisterHotKey(self.hwnd, id, modifiers, vk) } == 0 {
                let message = os_error(&format!(
                    "Cannot register {shortcut}; another app or Windows may reserve it. Explorer will not be restarted"
                ));
                for id in added {
                    unsafe {
                        UnregisterHotKey(self.hwnd, id);
                    }
                }
                return Err(message);
            }
            added.push(id);
            next.push((id, shortcut, action));
        }
        if config.change_desktops_with_scroll && self.hook.is_null() {
            self.hook = unsafe {
                SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_hook), GetModuleHandleW(null()), 0)
            };
            if self.hook.is_null() {
                let message = os_error("Cannot install taskbar scroll hook");
                for id in added {
                    unsafe {
                        UnregisterHotKey(self.hwnd, id);
                    }
                }
                return Err(message);
            }
        }
        if let Err(error) = commit() {
            for id in added {
                unsafe {
                    UnregisterHotKey(self.hwnd, id);
                }
            }
            if old_hook.is_null() && !self.hook.is_null() {
                unsafe {
                    UnhookWindowsHookEx(self.hook);
                }
                self.hook = null_mut();
            }
            return Err(error);
        }
        if !config.change_desktops_with_scroll && !self.hook.is_null() {
            unsafe {
                UnhookWindowsHookEx(self.hook);
            }
            self.hook = null_mut();
        }
        for (id, _, _) in &self.hotkeys {
            if !next.iter().any(|(new, _, _)| new == id) {
                unsafe {
                    UnregisterHotKey(self.hwnd, *id);
                }
            }
        }
        self.hotkeys = next;
        Ok(())
    }
}
fn bindings(config: &Config) -> Vec<(Shortcut, Action)> {
    config
        .jump_to
        .iter()
        .map(|j| (j.shortcut.clone(), Action::Jump((j.desktop - 1) as usize)))
        .chain(config.toggle_groups.iter().map(|g| {
            (
                g.shortcut.clone(),
                Action::Group(g.desktops.iter().map(|d| (d - 1) as usize).collect()),
            )
        }))
        .chain(config.move_window_to.iter().map(|m| {
            (
                m.shortcut.clone(),
                Action::Move {
                    desktop: (m.desktop - 1) as usize,
                    follow: m.follow,
                },
            )
        }))
        .collect()
}

fn run() -> Result<(), String> {
    let started = Instant::now();
    let mut readiness_reported = false;
    let mutex = unsafe { CreateMutexW(null(), 1, wide("WinJump").as_ptr()) };
    if mutex.is_null() {
        return Err(os_error("Cannot create WinJump mutex"));
    }
    let existed = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
    let _mutex = MutexHandle(mutex);
    if existed {
        return Err("WinJump is already running (including the original app). Close it yourself before starting this version.".into());
    }
    let (build, revision) = windows_version()?;
    require_verified_windows_build(build, revision)?;
    let config_path =
        PathBuf::from(env::var_os("USERPROFILE").ok_or("USERPROFILE is not set")?).join(".winjump");
    let config = load_or_create(&config_path)?;
    let class = wide("WinJumpRustTray");
    let instance = unsafe { GetModuleHandleW(null()) };
    let wc = WNDCLASSW {
        lpfnWndProc: Some(window_proc),
        hInstance: instance,
        lpszClassName: class.as_ptr(),
        ..unsafe { zeroed() }
    };
    if unsafe { RegisterClassW(&wc) } == 0 {
        return Err(os_error("Cannot register window class"));
    }
    // A hidden top-level window receives TaskbarCreated; message-only windows do not.
    let hwnd = unsafe {
        CreateWindowExW(
            0,
            class.as_ptr(),
            wide("WinJump").as_ptr(),
            0,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            instance,
            null(),
        )
    };
    if hwnd.is_null() {
        return Err(os_error("Cannot create tray window"));
    }
    let mut ui = Ui {
        hwnd,
        icon: null_mut(),
        hook: null_mut(),
        hotkeys: Vec::new(),
        tray_present: false,
    };
    HOOK_WINDOW.store(hwnd as isize, Ordering::Relaxed);
    ui.configure(&config, || Ok(()))?;
    let taskbar_created = unsafe { RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()) };
    if taskbar_created == 0 {
        return Err(os_error("Cannot register TaskbarCreated"));
    }
    TASKBAR_CREATED.store(taskbar_created, Ordering::Relaxed);
    if unsafe { SetTimer(hwnd, 1, 100, None) } == 0 {
        return Err(os_error("Cannot create UI timer"));
    }
    let mut current = None;
    let mut light = light_theme();
    ui.update_tray(current, light)?;
    let (sender, events, worker) = backend::start(config.clone());
    let mut ticks = 0u32;
    let mut last_error = String::new();
    let mut message: MSG = unsafe { zeroed() };
    loop {
        if let Some(pending) = PENDING.with(|queue| queue.borrow_mut().pop_front()) {
            message = pending;
        } else {
            let result = unsafe { GetMessageW(&mut message, null_mut(), 0, 0) };
            if result <= 0 {
                break;
            }
        }
        if message.hwnd == hwnd && app_message(message.message) {
            match message.message {
                WM_HOTKEY => {
                    if let Some((_, _, action)) = ui
                        .hotkeys
                        .iter()
                        .find(|(id, _, _)| *id == message.wParam as i32)
                        && sender
                            .try_send(Request::Act(
                                action.clone(),
                                unsafe { GetForegroundWindow() } as usize,
                            ))
                            .is_err()
                    {
                        ui.balloon("Desktop command queue is busy; try again.");
                    }
                }
                SCROLL => {
                    let _ = sender.try_send(Request::Act(Action::Scroll(message.wParam as i32), 0));
                }
                WM_TIMER => {
                    let mut changed = false;
                    for event in events.try_iter() {
                        match event {
                            Update::Current(index) => {
                                changed |= current != Some(index);
                                current = Some(index);
                            }
                            Update::Unavailable(error) => {
                                current = None;
                                changed = true;
                                last_error = error;
                                ui.balloon(&last_error);
                            }
                            Update::Error(error) => {
                                last_error = error;
                                ui.balloon(&last_error);
                            }
                        }
                    }
                    ticks = ticks.wrapping_add(1);
                    if ticks.is_multiple_of(10) {
                        let theme = light_theme();
                        changed |= light != theme;
                        light = theme;
                    }
                    if changed || (!ui.tray_present && ticks.is_multiple_of(10)) {
                        let _ = ui.update_tray(current, light);
                    }
                    if current.is_some() && ui.tray_present && !readiness_reported {
                        readiness_reported = true;
                        if let Some(path) = env::var_os("WINJUMP_READY_FILE") {
                            let report = format!(
                                "{{\"pid\":{},\"ready_ms\":{}}}",
                                std::process::id(),
                                started.elapsed().as_millis()
                            );
                            if let Err(e) = std::fs::write(path, report) {
                                ui.balloon(&format!("Cannot write startup readiness marker: {e}"));
                            }
                        }
                    }
                }
                TRAY_EVENT
                    if matches!(
                        message.lParam as u32,
                        WM_RBUTTONUP | WM_LBUTTONUP | WM_CONTEXTMENU
                    ) =>
                {
                    let selection = show_menu(hwnd, build, revision, !last_error.is_empty());
                    let result = match selection {
                        1 => std::process::Command::new("notepad.exe")
                            .arg(&config_path)
                            .spawn()
                            .map(|_| ())
                            .map_err(|e| e.to_string()),
                        2 => std::process::Command::new("explorer.exe")
                            .arg(format!("/select,\"{}\"", config_path.display()))
                            .spawn()
                            .map(|_| ())
                            .map_err(|e| e.to_string()),
                        3 => load_or_create(&config_path).and_then(|new| {
                            ui.configure(&new, || {
                                sender
                                    .try_send(Request::Configure(new.clone()))
                                    .map_err(|e| {
                                        format!("Reload not applied; desktop worker is busy: {e}")
                                    })
                            })?;
                            Ok(())
                        }),
                        4 => open_documentation(),
                        5 => {
                            error(&last_error);
                            Ok(())
                        }
                        6 => break,
                        _ => Ok(()),
                    };
                    if let Err(e) = result {
                        last_error = e;
                        error(&last_error);
                    }
                }
                RECOVER_TRAY => {
                    ui.tray_present = false;
                    let _ = ui.update_tray(current, light);
                }
                _ => {}
            }
        }
        if message.hwnd != hwnd || !app_message(message.message) {
            unsafe {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    }
    drop(sender);
    let _ = worker.join();
    Ok(())
}
unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // Broadcasts and shell callbacks may be sent directly, bypassing GetMessage.
    if message == TASKBAR_CREATED.load(Ordering::Relaxed) && message != 0 {
        unsafe {
            PostMessageW(hwnd, RECOVER_TRAY, 0, 0);
        }
        return 0;
    }
    if message == TRAY {
        unsafe {
            PostMessageW(hwnd, TRAY_EVENT, wparam, lparam);
        }
        return 0;
    }
    if app_message(message) {
        PENDING.with(|queue| {
            let mut queue = queue.borrow_mut();
            if message != WM_TIMER || !queue.iter().any(|m| m.message == WM_TIMER) {
                queue.push_back(MSG {
                    hwnd,
                    message,
                    wParam: wparam,
                    lParam: lparam,
                    ..unsafe { zeroed() }
                });
            }
        });
        return 0;
    }
    if message == WM_DESTROY {
        unsafe {
            PostQuitMessage(0);
        }
        return 0;
    }
    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}
unsafe extern "system" fn mouse_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 && wparam as u32 == WM_MOUSEWHEEL {
        let event = unsafe { &*(lparam as *const MSLLHOOKSTRUCT) };
        let mut hwnd = unsafe { WindowFromPoint(event.pt) };
        while !hwnd.is_null() {
            let mut class = [0u16; 128];
            let len = unsafe { GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32) };
            let name = String::from_utf16_lossy(&class[..len.max(0) as usize]);
            if name == "Shell_TrayWnd" || name == "Shell_SecondaryTrayWnd" {
                let delta = (event.mouseData >> 16) as i16;
                if delta != 0 {
                    unsafe {
                        PostMessageW(
                            HOOK_WINDOW.load(Ordering::Relaxed) as HWND,
                            SCROLL,
                            if delta > 0 { 1 } else { (-1i32) as usize },
                            0,
                        );
                    }
                }
                break;
            }
            hwnd = unsafe { GetParent(hwnd) };
        }
    }
    unsafe { CallNextHookEx(null_mut(), code, wparam, lparam) }
}
fn open_documentation() -> Result<(), String> {
    let result = unsafe {
        ShellExecuteW(
            null_mut(),
            wide("open").as_ptr(),
            wide("https://github.com/widavies/WinJump").as_ptr(),
            null(),
            null(),
            SW_SHOWNORMAL,
        )
    };
    if result as isize <= 32 {
        Err(format!("Could not open documentation: {}", result as isize))
    } else {
        Ok(())
    }
}
fn show_menu(hwnd: HWND, build: u32, revision: u32, has_error: bool) -> u32 {
    unsafe {
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return 0;
        }
        for (id, title) in [
            (0, format!("WinJump {} (Rust)", env!("CARGO_PKG_VERSION"))),
            (0, format!("Windows {build}.{revision}")),
            (1, "Open config in Notepad".into()),
            (2, "Reveal config".into()),
            (3, "Reload config".into()),
            (4, "Documentation".into()),
            (5, "Last error".into()),
            (6, "Exit".into()),
        ] {
            AppendMenuW(
                menu,
                MF_STRING
                    | if id == 0 || (id == 5 && !has_error) {
                        MF_GRAYED
                    } else {
                        0
                    },
                id,
                wide(&title).as_ptr(),
            );
        }
        let mut point = zeroed();
        GetCursorPos(&mut point);
        SetForegroundWindow(hwnd);
        let selected = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            point.x,
            point.y,
            0,
            hwnd,
            null(),
        );
        PostMessageW(hwnd, WM_NULL, 0, 0);
        DestroyMenu(menu);
        selected as u32
    }
}

fn numbered_icon(text: &str, light: bool) -> Result<HICON, String> {
    unsafe {
        let size = GetSystemMetrics(SM_CXSMICON).max(16);
        let dc = CreateCompatibleDC(null_mut());
        if dc.is_null() {
            return Err(os_error("Create icon DC"));
        }
        let mut info: BITMAPINFO = zeroed();
        info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biWidth = size;
        info.bmiHeader.biHeight = -size;
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        info.bmiHeader.biCompression = BI_RGB;
        let mut bits = null_mut();
        let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        let mask = CreateBitmap(size, size, 1, 1, null());
        let font = CreateFontW(
            -(size - 2),
            0,
            0,
            0,
            FW_BOLD as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            OUT_DEFAULT_PRECIS as u32,
            CLIP_DEFAULT_PRECIS as u32,
            ANTIALIASED_QUALITY as u32,
            DEFAULT_PITCH as u32,
            wide("Segoe UI").as_ptr(),
        );
        if bitmap.is_null() || mask.is_null() || font.is_null() {
            DeleteObject(bitmap);
            DeleteObject(mask);
            DeleteObject(font);
            DeleteDC(dc);
            return Err("Cannot allocate tray icon graphics".into());
        }
        let old_bitmap = SelectObject(dc, bitmap);
        let old_font = SelectObject(dc, font);
        std::slice::from_raw_parts_mut(bits as *mut u32, (size * size) as usize).fill(if light {
            0x00ffffff
        } else {
            0x00202020
        });
        SetBkMode(dc, TRANSPARENT as i32);
        SetTextColor(dc, if light { 0x00000000 } else { 0x00ffffff });
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: size,
            bottom: size,
        };
        DrawTextW(
            dc,
            wide(text).as_ptr(),
            -1,
            &mut rect,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
        );
        GdiFlush();
        for pixel in std::slice::from_raw_parts_mut(bits as *mut u32, (size * size) as usize) {
            *pixel |= 0xff000000;
        }
        SelectObject(dc, old_font);
        SelectObject(dc, old_bitmap);
        let icon = CreateIconIndirect(&ICONINFO {
            fIcon: 1,
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: mask,
            hbmColor: bitmap,
        });
        DeleteObject(font);
        DeleteObject(bitmap);
        DeleteObject(mask);
        DeleteDC(dc);
        if icon.is_null() {
            Err(os_error("Create tray icon"))
        } else {
            Ok(icon)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_backend_enqueue_keeps_old_binding_map() {
        // Fake handles are never passed to Win32: failure precedes removal/cleanup.
        let mut ui = std::mem::ManuallyDrop::new(Ui {
            hwnd: null_mut(),
            icon: null_mut(),
            hook: null_mut(),
            tray_present: false,
            hotkeys: vec![(7, "ctrl+a".parse().unwrap(), Action::Jump(0))],
        });
        let config = Config::parse(r#"{"jump-to":[],"move-window-to":[]}"#).unwrap();
        assert_eq!(
            ui.configure(&config, || Err("queue full".into())),
            Err("queue full".into())
        );
        assert_eq!(ui.hotkeys.len(), 1);
        assert_eq!(ui.hotkeys[0].0, 7);
    }

    #[test]
    fn modal_dispatch_retains_commands_and_coalesces_timers() {
        PENDING.with(|q| q.borrow_mut().clear());
        unsafe {
            window_proc(null_mut(), WM_HOTKEY, 7, 0);
            window_proc(null_mut(), RECOVER_TRAY, 0, 0);
            window_proc(null_mut(), WM_TIMER, 1, 0);
            window_proc(null_mut(), WM_TIMER, 1, 0);
        }
        PENDING.with(|q| {
            let events: Vec<_> = q
                .borrow_mut()
                .drain(..)
                .map(|m| (m.message, m.wParam))
                .collect();
            assert_eq!(
                events,
                vec![(WM_HOTKEY, 7), (RECOVER_TRAY, 0), (WM_TIMER, 1)]
            );
        });
    }
}
