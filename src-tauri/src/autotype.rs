#[cfg(all(not(target_os = "android"), not(target_os = "windows")))]
use enigo::{Direction, Enigo, Key, Keyboard, Settings};
#[cfg(all(not(target_os = "android"), not(target_os = "windows")))]
use std::thread::sleep;
#[cfg(all(not(target_os = "android"), not(target_os = "windows")))]
use std::time::Duration;
#[cfg(not(target_os = "android"))]
use tauri::{AppHandle, Manager};

#[cfg(not(target_os = "android"))]
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtraField {
    pub label: Option<String>,
    pub field_type: String,
    pub value: String,
}

/// Auto-types credentials into the previously active window.
///
/// Workflow:
/// 1. Minimizes the Passvault window so focus returns to the target app (Browser, PuTTY, Arcon PAM, PowerShell).
/// 2. Waits for the foreground window to switch away from Passvault (up to 2s on Windows, 600ms fallback).
/// 3. For GUI/Web/PAM fields (non-terminal), probes the focused field with Ctrl+A -> Ctrl+C to detect
///    if the username is already pre-filled; if filled, skips typing username and tabs straight to password.
/// 4. Uses Windows hardware scancodes (`VkKeyScanW` + `SendInput`) for Arcon/PuTTY reliability.
/// 5. Types password (and hits Enter in terminal/PuTTY sessions).
#[cfg(not(target_os = "android"))]
#[tauri::command]
pub async fn auto_type(
    app: AppHandle,
    username: Option<String>,
    password: Option<String>,
    connection_type: Option<String>,
    inter_key_delay_ms: Option<u64>,
    skip_username: Option<bool>,
    extra_fields: Option<Vec<ExtraField>>,
) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    let own_hwnd = app
        .get_webview_window("main")
        .and_then(|w| w.hwnd().ok())
        .map(|h| h.0 as isize)
        .unwrap_or(0);

    // 1. Minimize (or hide on macOS) main window to restore focus to target application
    if let Some(window) = app.get_webview_window("main") {
        #[cfg(target_os = "macos")]
        let _ = window.hide();
        #[cfg(not(target_os = "macos"))]
        let _ = window.minimize();
    }

    // 2. Wait for OS window manager to focus the target application
    #[cfg(target_os = "windows")]
    let (target_hwnd, target_class, target_title) = win::wait_for_target_window(own_hwnd, 2000);

    #[cfg(not(target_os = "windows"))]
    let (_target_hwnd, target_class, target_title) = {
        sleep(Duration::from_millis(600));
        (0isize, String::new(), String::new())
    };

    let conn = connection_type
        .unwrap_or_else(|| "web".to_string())
        .to_lowercase();
    let class_lower = target_class.to_lowercase();
    let title_lower = target_title.to_lowercase();

    let is_terminal = conn == "putty"
        || conn == "powershell"
        || conn == "terminal"
        || conn == "ssh"
        || class_lower == "putty"
        || title_lower.contains("putty")
        || class_lower == "consolewindowclass"
        || class_lower == "cascadia_hosting_window_class"
        || title_lower.contains("powershell");

    let is_pam = conn == "pam" || title_lower.contains("arcon") || class_lower.contains("arcon");

    // Keystroke pacing: Arcon/PAM needs 30ms, PuTTY/terminal 15ms, local web 5ms
    let char_delay = inter_key_delay_ms.unwrap_or(if is_pam {
        30
    } else if is_terminal {
        15
    } else {
        5
    });

    let force_skip_user = skip_username.unwrap_or(false);

    let extra = extra_fields.unwrap_or_default();

    #[cfg(target_os = "windows")]
    {
        return win::perform_autotype(
            target_hwnd,
            username.as_deref(),
            password.as_deref(),
            &extra,
            is_terminal,
            is_pam,
            force_skip_user,
            char_delay,
        );
    }

    #[cfg(not(target_os = "windows"))]
    {
        let mut enigo = Enigo::new(&Settings::default())
            .map_err(|e| format!("Failed to initialize keyboard simulator: {:?}", e))?;

        let type_paced = |enigo: &mut Enigo, text: &str| -> Result<(), String> {
            if char_delay > 0 {
                for ch in text.chars() {
                    let mut buf = [0u8; 4];
                    let s = ch.encode_utf8(&mut buf);
                    enigo
                        .text(s)
                        .map_err(|e| format!("Typing error: {:?}", e))?;
                    sleep(Duration::from_millis(char_delay));
                }
            } else {
                enigo
                    .text(text)
                    .map_err(|e| format!("Typing error: {:?}", e))?;
            }
            Ok(())
        };

        if !force_skip_user {
            if let Some(user) = username.as_ref().filter(|u| !u.is_empty()) {
                type_paced(&mut enigo, user)?;
                sleep(Duration::from_millis(100));
                if is_terminal {
                    enigo
                        .key(Key::Return, Direction::Click)
                        .map_err(|e| format!("Enter key error: {:?}", e))?;
                    sleep(Duration::from_millis(800));
                } else {
                    enigo
                        .key(Key::Tab, Direction::Click)
                        .map_err(|e| format!("Tab key error: {:?}", e))?;
                    sleep(Duration::from_millis(200));
                }
            }
        }

        if let Some(pass) = password.as_ref().filter(|p| !p.is_empty()) {
            type_paced(&mut enigo, pass)?;
            if is_terminal {
                sleep(Duration::from_millis(150));
                enigo
                    .key(Key::Return, Direction::Click)
                    .map_err(|e| format!("Enter key error: {:?}", e))?;
            }
        }

        if !is_terminal {
            for field in &extra {
                let ft = field.field_type.to_lowercase();
                if ft != "radio" && field.value.is_empty() {
                    continue;
                }
                sleep(Duration::from_millis(120));
                enigo
                    .key(Key::Tab, Direction::Click)
                    .map_err(|e| format!("Tab key error: {:?}", e))?;
                sleep(Duration::from_millis(200));
                if ft == "radio" {
                    if let Ok(idx) = field.value.trim().parse::<usize>() {
                        for _ in 1..idx.min(20) {
                            enigo
                                .key(Key::RightArrow, Direction::Click)
                                .map_err(|e| format!("Arrow key error: {:?}", e))?;
                            sleep(Duration::from_millis(50));
                        }
                    }
                    enigo
                        .key(Key::Space, Direction::Click)
                        .map_err(|e| format!("Space key error: {:?}", e))?;
                } else if ft == "dropdown" {
                    enigo
                        .key(Key::Space, Direction::Click)
                        .map_err(|e| format!("Space key error: {:?}", e))?;
                    sleep(Duration::from_millis(200));
                    if let Ok(idx) = field.value.trim().parse::<usize>() {
                        for _ in 1..idx.min(50) {
                            enigo
                                .key(Key::DownArrow, Direction::Click)
                                .map_err(|e| format!("Down arrow key error: {:?}", e))?;
                            sleep(Duration::from_millis(80));
                        }
                    } else {
                        type_paced(&mut enigo, &field.value)?;
                    }
                    sleep(Duration::from_millis(150));
                    enigo
                        .key(Key::Return, Direction::Click)
                        .map_err(|e| format!("Enter key error: {:?}", e))?;
                } else {
                    type_paced(&mut enigo, &field.value)?;
                }
            }
        }

        Ok(())
    }
}

#[cfg(target_os = "windows")]
mod win {
    use std::mem::size_of;
    use std::ptr;
    use std::thread::sleep;
    use std::time::{Duration, Instant};
    use windows_sys::Win32::Foundation::{HANDLE, HGLOBAL, HWND};
    use windows_sys::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData,
    };
    use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
    use windows_sys::Win32::System::Ole::CF_UNICODETEXT;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, MapVirtualKeyW, SendInput, VkKeyScanW, INPUT, INPUT_0, INPUT_KEYBOARD,
        KEYBDINPUT, KEYEVENTF_KEYUP, KEYEVENTF_SCANCODE, KEYEVENTF_UNICODE, MAPVK_VK_TO_VSC,
        VK_CONTROL, VK_DOWN, VK_LBUTTON, VK_MENU, VK_RETURN, VK_RIGHT, VK_SHIFT, VK_SPACE, VK_TAB,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetClassNameW, GetForegroundWindow, GetWindowTextW,
    };

    pub fn wait_for_target_window(own_hwnd: isize, max_wait_ms: u64) -> (isize, String, String) {
        let start = Instant::now();
        let mut fg: HWND = ptr::null_mut();

        while start.elapsed() < Duration::from_millis(max_wait_ms) {
            fg = unsafe { GetForegroundWindow() };
            if !fg.is_null() && (fg as isize) != own_hwnd {
                break;
            }
            sleep(Duration::from_millis(50));
        }

        // Let the target window settle after gaining focus
        sleep(Duration::from_millis(250));

        if fg.is_null() {
            return (0, String::new(), String::new());
        }

        let mut class_buf = [0u16; 256];
        let class_len = unsafe { GetClassNameW(fg, class_buf.as_mut_ptr(), class_buf.len() as i32) };
        let class_name = if class_len > 0 {
            String::from_utf16_lossy(&class_buf[..class_len as usize])
        } else {
            String::new()
        };

        let mut title_buf = [0u16; 512];
        let title_len =
            unsafe { GetWindowTextW(fg, title_buf.as_mut_ptr(), title_buf.len() as i32) };
        let title = if title_len > 0 {
            String::from_utf16_lossy(&title_buf[..title_len as usize])
        } else {
            String::new()
        };

        (fg as isize, class_name, title)
    }

    /// Waits for the user to click once into the target PAM/Electron `<webview>` input field
    /// after PassVault minimizes, since Electron `<webview tabindex="-1">` drops inner DOM
    /// focus when the host window loses focus.
    fn wait_for_left_click(timeout_ms: u64) -> bool {
        let start = Instant::now();

        // Ensure the click on PassVault's Auto-Type button is released first
        while start.elapsed() < Duration::from_millis(timeout_ms) {
            let down = unsafe { (GetAsyncKeyState(VK_LBUTTON as i32) as u16 & 0x8000) != 0 };
            if !down {
                break;
            }
            sleep(Duration::from_millis(20));
        }

        // Wait for a fresh left-button press in the target field
        let mut pressed = false;
        while start.elapsed() < Duration::from_millis(timeout_ms) {
            let down = unsafe { (GetAsyncKeyState(VK_LBUTTON as i32) as u16 & 0x8000) != 0 };
            if down {
                pressed = true;
                break;
            }
            sleep(Duration::from_millis(20));
        }

        if !pressed {
            return false;
        }

        // Wait for button release so keystrokes don't collide with mouse-down
        while start.elapsed() < Duration::from_millis(timeout_ms) {
            let down = unsafe { (GetAsyncKeyState(VK_LBUTTON as i32) as u16 & 0x8000) != 0 };
            if !down {
                break;
            }
            sleep(Duration::from_millis(20));
        }

        sleep(Duration::from_millis(120));
        true
    }

    pub fn perform_autotype(
        _target_hwnd: isize,
        username: Option<&str>,
        password: Option<&str>,
        extra_fields: &[super::ExtraField],
        is_terminal: bool,
        is_pam: bool,
        force_skip_user: bool,
        char_delay: u64,
    ) -> Result<(), String> {
        if is_pam && !wait_for_left_click(15_000) {
            return Err("Timed out waiting for click in ARCON input field.".to_string());
        }

        let user = username.unwrap_or("");
        let pass = password.unwrap_or("");

        if !force_skip_user && !user.is_empty() {
            // For standard GUI/Web windows, check if the focused username field is already filled.
            // Never send Ctrl+C to a terminal/PuTTY window (SIGINT), and skip on PAM/Electron
            // webviews where Ctrl+A/Ctrl+C can select page text or disrupt inner focus.
            let already_filled = if !is_terminal && !is_pam {
                is_focused_field_filled()
            } else {
                false
            };

            if already_filled {
                // Deselect text and jump to the password field
                send_vk(VK_RIGHT, false)?;
                sleep(Duration::from_millis(60));
                send_vk(VK_TAB, false)?;
                sleep(Duration::from_millis(200));
            } else {
                type_string(user, char_delay)?;
                sleep(Duration::from_millis(120));
                if is_terminal {
                    send_vk(VK_RETURN, false)?;
                    sleep(Duration::from_millis(800));
                } else {
                    send_vk(VK_TAB, false)?;
                    sleep(Duration::from_millis(200));
                }
            }
        }

        if !pass.is_empty() {
            type_string(pass, char_delay)?;
            if is_terminal {
                sleep(Duration::from_millis(150));
                send_vk(VK_RETURN, false)?;
            }
        }

        if !is_terminal {
            for field in extra_fields {
                let ft = field.field_type.to_lowercase();
                if ft != "radio" && field.value.is_empty() {
                    continue;
                }
                sleep(Duration::from_millis(120));
                send_vk(VK_TAB, false)?;
                sleep(Duration::from_millis(200));

                if ft == "radio" {
                    if let Ok(idx) = field.value.trim().parse::<usize>() {
                        for _ in 1..idx.min(20) {
                            send_vk(VK_RIGHT, false)?;
                            sleep(Duration::from_millis(50));
                        }
                    }
                    send_vk(VK_SPACE, false)?;
                } else if ft == "dropdown" {
                    // Open native <select> or custom dropdown (Select2 / Bootstrap-Select),
                    // move down by N-1 if a 1-based option index is given, else type option text,
                    // then confirm with Enter.
                    send_vk(VK_SPACE, false)?;
                    sleep(Duration::from_millis(200));
                    if let Ok(idx) = field.value.trim().parse::<usize>() {
                        for _ in 1..idx.min(50) {
                            send_vk(VK_DOWN, false)?;
                            sleep(Duration::from_millis(80));
                        }
                    } else {
                        type_string(&field.value, char_delay)?;
                    }
                    sleep(Duration::from_millis(150));
                    send_vk(VK_RETURN, false)?;
                    sleep(Duration::from_millis(120));
                } else {
                    type_string(&field.value, char_delay)?;
                    sleep(Duration::from_millis(120));
                }
            }
        }

        Ok(())
    }

    /// Probes the currently focused GUI input using Ctrl+A -> Ctrl+C,
    /// preserving and restoring the user's previous clipboard contents.
    fn is_focused_field_filled() -> bool {
        let saved_clipboard = get_clipboard_text();
        let _ = set_clipboard_text("");

        // Ctrl+A (0x41) then Ctrl+C (0x43)
        let _ = send_ctrl_combo(0x41);
        sleep(Duration::from_millis(60));
        let _ = send_ctrl_combo(0x43);
        sleep(Duration::from_millis(90));

        let probed = get_clipboard_text();

        // Restore previous clipboard content
        match saved_clipboard {
            Some(prev) => {
                let _ = set_clipboard_text(&prev);
            }
            None => {
                let _ = set_clipboard_text("");
            }
        }

        probed.map(|s| !s.trim().is_empty()).unwrap_or(false)
    }

    fn send_ctrl_combo(vk_key: u16) -> Result<(), String> {
        let scan_ctrl = unsafe { MapVirtualKeyW(VK_CONTROL as u32, MAPVK_VK_TO_VSC) } as u16;
        let scan_key = unsafe { MapVirtualKeyW(vk_key as u32, MAPVK_VK_TO_VSC) } as u16;

        let inputs = [
            make_vk_input(VK_CONTROL, scan_ctrl, 0),
            make_vk_input(vk_key, scan_key, 0),
            make_vk_input(vk_key, scan_key, KEYEVENTF_KEYUP),
            make_vk_input(VK_CONTROL, scan_ctrl, KEYEVENTF_KEYUP),
        ];

        send_inputs(&inputs)
    }

    fn type_string(text: &str, char_delay: u64) -> Result<(), String> {
        for ch in text.chars() {
            send_char(ch)?;
            if char_delay > 0 {
                sleep(Duration::from_millis(char_delay));
            }
        }
        Ok(())
    }

    fn send_char(ch: char) -> Result<(), String> {
        let code = ch as u32;
        if code <= 0xFFFF {
            let vk_scan = unsafe { VkKeyScanW(code as u16) };
            if vk_scan != -1 {
                let vk = (vk_scan & 0xFF) as u16;
                let shift_state = (vk_scan >> 8) & 0xFF;
                let need_shift = (shift_state & 1) != 0;
                let need_ctrl = (shift_state & 2) != 0;
                let need_alt = (shift_state & 4) != 0;

                let scan_vk = unsafe { MapVirtualKeyW(vk as u32, MAPVK_VK_TO_VSC) } as u16;
                let mut inputs = Vec::with_capacity(8);

                if need_shift {
                    let s = unsafe { MapVirtualKeyW(VK_SHIFT as u32, MAPVK_VK_TO_VSC) } as u16;
                    inputs.push(make_vk_input(VK_SHIFT, s, 0));
                }
                if need_ctrl {
                    let s = unsafe { MapVirtualKeyW(VK_CONTROL as u32, MAPVK_VK_TO_VSC) } as u16;
                    inputs.push(make_vk_input(VK_CONTROL, s, 0));
                }
                if need_alt {
                    let s = unsafe { MapVirtualKeyW(VK_MENU as u32, MAPVK_VK_TO_VSC) } as u16;
                    inputs.push(make_vk_input(VK_MENU, s, 0));
                }

                inputs.push(make_vk_input(vk, scan_vk, 0));
                inputs.push(make_vk_input(vk, scan_vk, KEYEVENTF_KEYUP));

                if need_alt {
                    let s = unsafe { MapVirtualKeyW(VK_MENU as u32, MAPVK_VK_TO_VSC) } as u16;
                    inputs.push(make_vk_input(VK_MENU, s, KEYEVENTF_KEYUP));
                }
                if need_ctrl {
                    let s = unsafe { MapVirtualKeyW(VK_CONTROL as u32, MAPVK_VK_TO_VSC) } as u16;
                    inputs.push(make_vk_input(VK_CONTROL, s, KEYEVENTF_KEYUP));
                }
                if need_shift {
                    let s = unsafe { MapVirtualKeyW(VK_SHIFT as u32, MAPVK_VK_TO_VSC) } as u16;
                    inputs.push(make_vk_input(VK_SHIFT, s, KEYEVENTF_KEYUP));
                }

                return send_inputs(&inputs);
            }
        }

        // Fallback to UTF-16 Unicode input for characters outside active keyboard layout
        let mut buf = [0u16; 2];
        let encoded = ch.encode_utf16(&mut buf);
        for &unit in encoded.iter() {
            let inputs = [
                make_unicode_input(unit, 0),
                make_unicode_input(unit, KEYEVENTF_KEYUP),
            ];
            send_inputs(&inputs)?;
        }
        Ok(())
    }

    fn send_vk(vk: u16, use_scancode_only: bool) -> Result<(), String> {
        let scan = unsafe { MapVirtualKeyW(vk as u32, MAPVK_VK_TO_VSC) } as u16;
        let flags = if use_scancode_only { KEYEVENTF_SCANCODE } else { 0 };
        let inputs = [
            make_vk_input(vk, scan, flags),
            make_vk_input(vk, scan, flags | KEYEVENTF_KEYUP),
        ];
        send_inputs(&inputs)
    }

    fn make_vk_input(vk: u16, scan: u16, flags: u32) -> INPUT {
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: scan,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        }
    }

    fn make_unicode_input(scan_unit: u16, flags: u32) -> INPUT {
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: 0,
                    wScan: scan_unit,
                    dwFlags: KEYEVENTF_UNICODE | flags,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        }
    }

    fn send_inputs(inputs: &[INPUT]) -> Result<(), String> {
        let sent = unsafe {
            SendInput(
                inputs.len() as u32,
                inputs.as_ptr(),
                size_of::<INPUT>() as i32,
            )
        };
        if sent == 0 {
            return Err(
                "Windows blocked simulated keystrokes (UIPI). If Arcon/PuTTY is running as Administrator, run PassVault as Administrator."
                    .to_string(),
            );
        }
        Ok(())
    }

    fn get_clipboard_text() -> Option<String> {
        unsafe {
            if OpenClipboard(ptr::null_mut()) == 0 {
                return None;
            }
            let handle: HANDLE = GetClipboardData(CF_UNICODETEXT as u32);
            let result = if !handle.is_null() {
                let locked = GlobalLock(handle as HGLOBAL) as *const u16;
                if !locked.is_null() {
                    let mut len = 0usize;
                    while *locked.add(len) != 0 {
                        len += 1;
                    }
                    let text = String::from_utf16_lossy(std::slice::from_raw_parts(locked, len));
                    GlobalUnlock(handle as HGLOBAL);
                    Some(text)
                } else {
                    None
                }
            } else {
                None
            };
            CloseClipboard();
            result
        }
    }

    fn set_clipboard_text(text: &str) -> Result<(), String> {
        unsafe {
            if OpenClipboard(ptr::null_mut()) == 0 {
                return Err("Could not open clipboard".to_string());
            }
            EmptyClipboard();
            if !text.is_empty() {
                let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
                let byte_len = wide.len() * 2;
                let hmem = GlobalAlloc(GMEM_MOVEABLE, byte_len);
                if !hmem.is_null() {
                    let dst = GlobalLock(hmem) as *mut u16;
                    if !dst.is_null() {
                        ptr::copy_nonoverlapping(wide.as_ptr(), dst, wide.len());
                        GlobalUnlock(hmem);
                        SetClipboardData(CF_UNICODETEXT as u32, hmem);
                    }
                }
            }
            CloseClipboard();
            Ok(())
        }
    }
}

#[cfg(target_os = "android")]
#[tauri::command]
pub async fn auto_type(
    _app: tauri::AppHandle,
    _username: Option<String>,
    _password: Option<String>,
    _connection_type: Option<String>,
    _inter_key_delay_ms: Option<u64>,
    _skip_username: Option<bool>,
    _extra_fields: Option<Vec<serde_json::Value>>,
) -> Result<(), String> {
    // On Android, typing is performed wirelessly via Bluetooth HID
    Ok(())
}
