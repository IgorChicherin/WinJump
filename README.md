# WinJump — Rust rewrite

**A native Rust rewrite of the original C#/.NET [WinJump](https://github.com/widavies/WinJump) Windows virtual-desktop utility.** Switch desktops, move windows, and cycle desktop groups using configurable shortcuts, with a small native tray app instead of WPF.

This rewrite targets the original app's slow startup and large published executable by removing .NET/WPF initialization and unnecessary startup work. It retains the `.winjump` configuration format and core desktop controls, while replacing the implementation with Rust and Win32. No webview; no Explorer-kill workaround. Original attribution and Unlicense are preserved in [LICENSE](LICENSE).

**Current target: Windows 11 build 26300.9974, x64.** The app has been reported working on this build, and the read-only backend check succeeds. Other builds are deliberately rejected until their private desktop API compatibility is checked. Full interactive regression coverage and startup benchmarks remain outstanding.

## Original executable vs. Rust rewrite

| Area | Original WinJump 2.0.15 | Rust rewrite 0.1.0 |
| --- | --- | --- |
| Implementation | C# / .NET 9, WPF tray UI | Rust, native Win32 tray/menu |
| Local release executable size | **74,799,831 bytes (71.33 MiB)** | **624,128 bytes (609.5 KiB)** |
| .NET/WPF runtime | Used | Not used |
| Tray icons | Preloads 32 light/dark icon resources | Generates the current numbered icon as needed |
| Core controls | Desktop shortcuts, groups, window move/follow, taskbar scroll, sticky desktops | Same core controls implemented |
| Configuration | `%USERPROFILE%/.winjump` | Same path and JSON format; existing file preserved |
| Invalid configuration | Falls back to defaults | Reports errors; invalid reload retains current settings |
| Configuration reload | Restarts the app | Updates in place; stages hotkey changes before committing |
| Hotkey conflicts | Can forcibly restart Explorer and retry | Reports conflict; never kills Explorer |
| Explorer recovery | Restarts the app | Reconnects backend and restores tray in process |
| Windows compatibility | Multiple version-specific COM implementations | Pinned `winvd` backend; currently gated to build 26300.9974 |
| Startup / shortcut latency | No comparable measurements recorded | No comparable measurements recorded |

**Measured size reduction: 99.17%.** The original published executable is approximately **119.85×** the size of the Rust release executable. This is a comparison of these specific local build artifacts, not every possible .NET/Rust packaging configuration, installed footprint, or memory usage. **Smaller binary does not establish a measured startup speedup.**

### Size-comparison provenance

File sizes and SHA-256 hashes were read without launching either executable:

| Artifact | Location within its repository | SHA-256 |
| --- | --- | --- |
| Original, file version 2.0.15 | `WinJump/bin/Release/net9.0-windows/win-x64/publish/WinJump.exe` | `3CE33E14C282C046545A775124161982AA232E44F6355B19ECABF2C2AB112D21` |
| Rust, release build | `target/release/winjump.exe` | `628DE10492292271E859218B443AC72A5E3698ED4A72E815570291FC84DBCF87` |

Use the original **published** executable for comparison, not its small .NET apphost stub or an installed copy already replaced with the Rust binary. Sizes and hashes will change when builds change.

### Moving from the original

1. Close the original app yourself; both versions share the same single-instance mutex.
2. Keep your existing `%USERPROFILE%/.winjump` file. No conversion is required; stricter validation may report previously accepted invalid settings.
3. Run the Rust release executable. Default shortcuts remain **Alt+1…9,0** to switch and **Alt+Shift+1…9,0** to move windows.
4. Use the tray menu to edit configuration in Notepad, then select reload.

The original's nonfunctional “Start with Windows” toggle is intentionally not included. Do not treat this rewrite as support for every Windows build supported by the original.

## Build and run

Requires Rust stable (tested with 1.93.1), `x86_64-pc-windows-msvc`, and the Visual Studio MSVC linker.

```powershell
cargo fmt --check
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
cargo build --locked --release
# Run only when you intend to activate shortcuts and sticky desktop creation:
.\target\release\winjump.exe
```

The executable is **`target/release/winjump.exe`**. It uses the same session-local named mutex, `WinJump`, as the original app. If either version is already running, normal startup reports the conflict and exits before touching configuration or registering shortcuts. Close the other app yourself before using this version. No automatic process termination or Explorer restart is performed.

Non-interactive commands:

```powershell
.\target\release\winjump.exe --check-backend
.\target\release\winjump.exe --version
.\target\release\winjump.exe --help
```

`--check-backend` (also `--check`) only checks the build and reads enumeration/count/current GUIDs, returning JSON and a nonzero exit status on failure. It does not create config, acquire the single-instance mutex, register shortcuts, start the tray/notification listener, or change desktops. It may safely run beside the original app. CLI output attaches to the parent console; the normal tray app has no console window.

## Features and behavior

- Global configurable hotkeys via `RegisterHotKey`, with repeat suppression. Registration conflicts are reported; Windows-reserved shortcuts are not stolen by restarting Explorer.
- Direct desktop switching, and optionally pressing the current desktop's shortcut to return to the previous observed desktop.
- Ordered group cycling. **Original behavior is preserved:** when outside a group, the first press chooses its **second** entry (or its sole entry for a singleton). For `[1,5,6]`, pressing outside the group selects 5.
- Move the foreground window captured at hotkey receipt; optionally follow after a successful move. Unsupported/elevated/vanished windows can return an error. A failed move never triggers follow.
- Sticky desktops: create enough to reach the configured minimum at startup or successful config reload, at most 10 requested desktops. Never remove desktops or shrink an existing larger set. This is not a continuous policy that recreates desktops you manually close.
- Optional scroll switching **only over actual primary/secondary taskbar windows or their children**, not an arbitrary bottom-of-screen region. Wheel-up moves to the next numbered desktop by default; inversion reverses it. Scroll passes through to Windows. No wrap at the first/last desktop.
- Numbered tray icon follows the system taskbar light/dark theme. `?` means desktop state is unavailable. Click the icon to open the native menu: config in Notepad, reveal config in Explorer, reload, original documentation, last error, app/Windows versions, exit.
- Missing/out-of-range desktop targets are harmless no-ops, matching the original direct-switch behavior. Desktop history follows surviving desktop identities across creation, deletion, and reordering.
- Invalid reloads retain the running config. Hotkey additions are registered before old bindings are removed, with rollback on registration failure. Config reload does not restart the process or release the mutex.

## Configuration

Path: **`%USERPROFILE%/.winjump`**. Existing files are read and validated, **never migrated, truncated, or rewritten**, including unknown fields and invalid files. UTF-8 with or without a BOM and BOM-marked UTF-16/UTF-32 (either byte order) are accepted. A missing file is created using exclusive `create_new` with original defaults. Invalid files produce a visible error instead of silently switching to defaults.

Original JSON names are retained:

```json
{
  "jump-to": [{"shortcut":"alt+d1", "desktop":1}],
  "move-window-to": [{"shortcut":"alt+shift+d1", "desktop":1, "follow":false}],
  "toggle-groups": [{"shortcut":"ctrl+g", "desktops":[1,5,6]}],
  "jump-current-goes-to-last": true,
  "change-desktops-with-scroll": false,
  "scroll-invert-direction": false,
  "sticky-desktops": 0
}
```

This is a minimal example, not the complete default file. Missing properties use original defaults: Alt+D1…D9,D0 maps to desktops 1…10, corresponding Alt+Shift bindings move windows without following, groups empty, jump-current-to-last enabled, scroll disabled, sticky count zero. An explicit empty binding list disables that category. Original PascalCase nested move/group properties (`Shortcut`, `Desktop`, `Follow`, `Desktops`) are also accepted.

Shortcuts require one or more `+`-separated modifiers (`ctrl`, `alt`, `shift`, `win`) and a key. Names are case-insensitive; surrounding whitespace is allowed. `control` and `windows` are modifier aliases. Supported common WinForms keys include letters, digits/D0…D9, F1…F24, NumPad0…NumPad9, navigation/editing keys, numpad arithmetic, locks, PrintScreen, Pause, Apps, browser/media/volume keys, and OEM punctuation keys (`Oemplus`, `OemMinus`, `Oem1`…`Oem7`, `Oem102`, and their named equivalents). Use `Oemplus`, not a literal `+`. Aliases include Return/Enter, Prior/PageUp, Next/PageDown, Capital/CapsLock, Snapshot/PrintScreen, Esc/Escape, Backspace/Back. Legacy WinForms IME, mouse, and modifier-key names are also mapped to their virtual-key values; actual hotkey availability remains subject to Windows. Unknown names, `None`, and enum flag masks are rejected.

Duplicate shortcuts, including aliases such as `alt+1` and `alt+d1`, are rejected across all action categories. Desktop numbers must be positive, groups nonempty, and sticky count 0…10. Keys can parse successfully but still be reserved by Windows or another app; registration reports that separately.

## Backend and independent Explorer recovery

The dependency is exactly **`winvd = "=0.0.49"`**, from [Ciantic/VirtualDesktopAccessor](https://github.com/Ciantic/VirtualDesktopAccessor/tree/rust), published source revision **`8172097993b1194e3d5e2ff38421ebb06f867b6c`**. `Cargo.lock` pins the fetched crate and checksum. It requests internal-manager IID **`53F5CA0B-158F-4124-900C-057158060B27`**, not the original app's older IID/vtable. See [backend and validation notes](docs/validation.md).

Desktop reads/mutations are serialized on one worker, separate from the UI/mouse hook. Notifications track desktop changes; a coherent list/count/current snapshot is also refreshed every 500 ms and before commands. The upstream notification listener independently reconnects after shell loss; read-only refreshes and upstream COM reconnection restore operation without restarting this app. If notification setup fails, polling still tracks state, though very rapid externally initiated switches may not all enter history.

Tray recovery is separate: the hidden top-level window receives `TaskbarCreated`, and the UI re-adds its icon; failed tray additions retry once per second. Theme changes are checked once per second. Temporary desktop-service failures show an unavailable icon and pause mutation dispatch until a fresh coherent snapshot succeeds. Exit unregisters hotkeys, removes the mouse hook/icon, and closes the mutex. **No code kills or restarts Explorer.**

The upstream library itself retries certain COM failures, including inside mutations. Consequently sticky creation is not promised exactly once: after any ambiguous failure this app stops creating, reports it, and requires a deliberate reload to retry. Check Task View before doing so.

