//! Opt-in live diagnostic: switches to an occupied desktop, then restores the original.
#[cfg(windows)]
#[path = "../src/backend.rs"]
#[allow(dead_code)]
mod backend;

#[cfg(windows)]
fn main() -> Result<(), String> {
    if std::env::var("WINJUMP_LIVE_FOCUS_TEST").as_deref() != Ok("1") {
        return Err("Live test switches desktops. Set WINJUMP_LIVE_FOCUS_TEST=1 only after consent; keep keyboard/mouse idle during the test.".into());
    }
    use std::{thread, time::Duration};
    use windows::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetForegroundWindow, IsIconic, IsWindowVisible, SetForegroundWindow,
    };
    unsafe extern "system" fn collect(
        hwnd: windows_sys::Win32::Foundation::HWND,
        data: isize,
    ) -> i32 {
        if unsafe { IsWindowVisible(hwnd) != 0 && IsIconic(hwnd) == 0 } {
            unsafe { &mut *(data as *mut Vec<usize>) }.push(hwnd as usize);
        }
        1
    }
    let mode = std::env::args().nth(1).unwrap_or_else(|| "jump".into());
    let (desktops, original) = backend::snapshot()?;
    let mut foreground = unsafe { GetForegroundWindow() };
    println!(
        "original_desktop={} foreground={foreground:?}",
        original + 1
    );
    let mut windows: Vec<usize> = Vec::new();
    unsafe {
        EnumWindows(Some(collect), &mut windows as *mut _ as isize);
    }
    let requested = std::env::args()
        .nth(2)
        .map(|s| s.parse::<usize>().map_err(|e| e.to_string()))
        .transpose()?;
    let target = desktops
        .iter()
        .enumerate()
        .find_map(|(i, d)| {
            (i != original
                && requested.is_none_or(|n| n == i + 1)
                && windows.iter().any(|w| {
                    winvd::get_desktop_by_window(HWND(*w as *mut _))
                        .and_then(|desktop| desktop.get_id())
                        .ok()
                        == d.get_id().ok()
                }))
            .then_some(i)
        })
        .ok_or("BLOCKED: no requested other desktop with a visible, non-minimized window")?;
    let source_id = desktops[original].get_id().map_err(|e| format!("{e:?}"))?;
    if winvd::get_desktop_by_window(HWND(foreground))
        .and_then(|d| d.get_id())
        .ok()
        != Some(source_id)
    {
        let source = windows
            .iter()
            .find(|&&w| {
                winvd::get_desktop_by_window(HWND(w as *mut _))
                    .and_then(|d| d.get_id())
                    .ok()
                    == Some(source_id)
            })
            .ok_or("BLOCKED: no source desktop window")?;
        unsafe {
            SetForegroundWindow(*source as *mut _);
        }
        thread::sleep(Duration::from_millis(200));
        foreground = unsafe { GetForegroundWindow() };
    }
    if winvd::get_desktop_by_window(HWND(foreground))
        .and_then(|d| d.get_id())
        .ok()
        != Some(source_id)
    {
        return Err("BLOCKED: cannot establish source foreground".into());
    }
    println!("source_foreground={foreground:?} source_member=true");
    struct Restore(winvd::Desktop, windows_sys::Win32::Foundation::HWND);
    impl Drop for Restore {
        fn drop(&mut self) {
            println!("restore_result={:?}", winvd::switch_desktop(self.0));
            unsafe {
                SetForegroundWindow(self.1);
            }
            thread::sleep(Duration::from_millis(800));
            println!(
                "restored_desktop={:?}",
                winvd::get_current_desktop().and_then(|d| d.get_index())
            );
        }
    }
    let restore = Restore(desktops[original], foreground);
    let mut probe_window = None;
    let action = match mode.as_str() {
        "jump" => backend::Action::Jump(target),
        "group" => backend::Action::Group(vec![original, target]),
        "scroll" => backend::Action::Scroll(target as i32 - original as i32),
        "move-follow" => {
            use windows_sys::Win32::UI::WindowsAndMessaging::*;
            let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
            let title: Vec<u16> = "WinJump disposable focus probe\0".encode_utf16().collect();
            let hwnd = unsafe {
                CreateWindowExW(
                    0,
                    class.as_ptr(),
                    title.as_ptr(),
                    WS_OVERLAPPEDWINDOW | WS_VISIBLE,
                    100,
                    100,
                    400,
                    180,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null(),
                )
            };
            if hwnd.is_null() {
                return Err("Could not create disposable probe window".into());
            }
            probe_window = Some(hwnd);
            if unsafe { SetForegroundWindow(hwnd) } == 0 {
                return Err("Could not focus disposable probe window".into());
            }
            foreground = hwnd;
            backend::Action::Move {
                desktop: target,
                follow: true,
            }
        }
        _ => return Err("Use jump, group, scroll or move-follow [one-based target]".into()),
    };
    println!("mode={mode}");
    let mut config = winjump::Config::defaults();
    config.sticky_desktops = 0;
    let (tx, updates, worker) = backend::start(config);
    // A real registered hotkey grants the same foreground eligibility as the tray app.
    {
        use windows_sys::Win32::UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*};
        if unsafe { RegisterHotKey(std::ptr::null_mut(), 1, MOD_NOREPEAT, VK_F24 as u32) } == 0 {
            return Err("BLOCKED: F24 diagnostic hotkey is unavailable".into());
        }
        let inputs = [0, KEYEVENTF_KEYUP].map(|flags| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VK_F24,
                    dwFlags: flags,
                    ..unsafe { std::mem::zeroed() }
                },
            },
        });
        let sent = unsafe { SendInput(2, inputs.as_ptr(), std::mem::size_of::<INPUT>() as i32) };
        let mut received = false;
        for _ in 0..50 {
            let mut message = unsafe { std::mem::zeroed() };
            if unsafe {
                PeekMessageW(
                    &mut message,
                    std::ptr::null_mut(),
                    WM_HOTKEY,
                    WM_HOTKEY,
                    PM_REMOVE,
                )
            } != 0
            {
                received = true;
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        unsafe {
            UnregisterHotKey(std::ptr::null_mut(), 1);
        }
        if sent != 2 || !received {
            return Err("BLOCKED: diagnostic hotkey input was not received".into());
        }
        thread::sleep(Duration::from_millis(30));
        println!("received_diagnostic_hotkey=true");
    }
    tx.send(backend::Request::Act(
        action,
        if mode == "scroll" {
            0
        } else {
            foreground as usize
        },
    ))
    .map_err(|e| e.to_string())?;
    let mut passed = false;
    for sample in 0..10 {
        thread::sleep(Duration::from_millis(200));
        if probe_window.is_some() {
            use windows_sys::Win32::UI::WindowsAndMessaging::*;
            let mut message = unsafe { std::mem::zeroed() };
            while unsafe { PeekMessageW(&mut message, std::ptr::null_mut(), 0, 0, PM_REMOVE) } != 0
            {
                unsafe {
                    TranslateMessage(&message);
                    DispatchMessageW(&message);
                }
            }
        }
        for update in updates.try_iter() {
            match update {
                backend::Update::Error(e) | backend::Update::Unavailable(e) => {
                    println!("backend_error={e}")
                }
                backend::Update::Current(i) => println!("backend_current={}", i + 1),
            }
        }
        let current = winvd::get_current_desktop()
            .and_then(|d| d.get_id())
            .map_err(|e| format!("{e:?}"))?;
        let fg = unsafe { GetForegroundWindow() };
        let member = !fg.is_null()
            && winvd::get_desktop_by_window(HWND(fg))
                .and_then(|d| d.get_id())
                .ok()
                == desktops[target].get_id().ok();
        passed = current == desktops[target].get_id().map_err(|e| format!("{e:?}"))?
            && member
            && probe_window.is_none_or(|w| w == fg);
        println!(
            "sample={sample} target={} foreground={fg:?} destination_member={member} PASS={passed}",
            target + 1
        );
    }
    drop(tx);
    worker.join().map_err(|_| "Worker panicked")?;
    if let Some(hwnd) = probe_window {
        unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::DestroyWindow(hwnd);
        }
    }
    drop(restore);
    if winvd::get_current_desktop().and_then(|d| d.get_id()).ok() != Some(source_id) {
        return Err("FAIL: original desktop was not restored".into());
    }
    if passed {
        Ok(())
    } else {
        Err("FAIL: switched desktop without destination foreground focus".into())
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("Windows required");
}
