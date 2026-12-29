//! What only Windows can do: links, notifications, starting at sign-in and the browser's own settings.
use std::path::Path;
use tauri::WebviewWindow;
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, REG_SZ, RegDeleteKeyValueW, RegSetKeyValueW};
use windows::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};
use windows::core::{HSTRING, PCWSTR, w};

/// Must match the identifier in tauri.conf.json, which the installer gives to the Start menu entry.
const APP_ID: &str = "local.tesseract.app";

/// Opens a folder or web address the way a double click would.
pub fn open(target: &str) -> bool {
    // SAFETY: both texts are valid and end with a zero for the whole call.
    let result = unsafe { ShellExecuteW(None, w!("open"), &HSTRING::from(target), None, None, SW_SHOWNORMAL) };
    result.0 as usize > 32
}
pub fn open_link(url: &tauri::Url) {
    if url.scheme() == "https" {
        open(url.as_str());
    }
}

pub fn notify(title: &str, body: &str, silent: bool, clicked: impl Fn() + Send + 'static) {
    use tauri_winrt_notification::{Sound, Toast};
    let toast = Toast::new(APP_ID).title(title).text1(body).sound(if silent { None } else { Some(Sound::Default) })
        .on_activated(move |_| {
            clicked();
            Ok(())
        });
    if let Err(err) = toast.show() {
        eprintln!("Could not show a notification: {err}");
    }
}

/// Presses Win+H. False when Windows took only part of it or nothing.
pub fn voice_typing() -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::*;
    let key = |key, flags| INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: key, dwFlags: flags, ..Default::default() } } };
    let press = KEYBD_EVENT_FLAGS(0);
    let keys = [key(VK_LWIN, press), key(VK_H, press), key(VK_H, KEYEVENTF_KEYUP), key(VK_LWIN, KEYEVENTF_KEYUP)];
    // SAFETY: the list and the size of one entry are what the call expects.
    unsafe { SendInput(&keys, size_of::<INPUT>() as i32) == keys.len() as u32 }
}

/// For how many seconds nobody has touched the keyboard or mouse.
pub fn idle_seconds() -> u32 {
    use windows::Win32::{System::SystemInformation::GetTickCount, UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO}};
    let mut last = LASTINPUTINFO { cbSize: size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
    // SAFETY: `last` is ours and says its own size, as the call expects.
    unsafe { if GetLastInputInfo(&mut last).as_bool() { GetTickCount().wrapping_sub(last.dwTime) / 1000 } else { 0 } }
}

/// The same entry the Electron version used, so updating never leaves two.
pub fn open_at_login(on: bool, program: &Path) {
    let (key, name) = (w!(r"Software\Microsoft\Windows\CurrentVersion\Run"), HSTRING::from(APP_ID));
    // SAFETY: the data pointer and its size in bytes describe `value`, which lives through the call.
    unsafe {
        if on {
            let value: Vec<u16> = format!("\"{}\"", program.display()).encode_utf16().chain([0]).collect();
            let _ = RegSetKeyValueW(HKEY_CURRENT_USER, key, PCWSTR(name.as_ptr()), REG_SZ.0, Some(value.as_ptr().cast()), (value.len() * 2) as u32);
        } else {
            let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, key, PCWSTR(name.as_ptr()));
        }
    }
}

/// Turns off what belongs to a browser and not to this app: its menu, its shortcuts and every permission.
pub fn quiet_browser(window: &WebviewWindow) {
    use webview2_com::{Microsoft::Web::WebView2::Win32::*, MoveFocusRequestedEventHandler, PermissionRequestedEventHandler};
    use windows::core::Interface;
    let _ = window.with_webview(|webview| {
        // SAFETY: called on the thread that owns the web view, as WebView2 requires.
        let done = || -> windows::core::Result<()> {
            unsafe {
                let core = webview.controller().CoreWebView2()?;
                let settings = core.Settings()?;
                settings.SetAreDefaultContextMenusEnabled(false)?;
                settings.SetIsStatusBarEnabled(false)?;
                settings.SetIsZoomControlEnabled(false)?;
                settings.cast::<ICoreWebView2Settings3>()?.SetAreBrowserAcceleratorKeysEnabled(false)?;
                let mut token = 0;
                core.add_PermissionRequested(&PermissionRequestedEventHandler::create(Box::new(|_, args| {
                    if let Some(args) = args {
                        args.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY)?;
                    }
                    Ok(())
                })), &mut token)?;
                // Tab goes round inside the page: there is nothing else in the window to reach.
                webview.controller().add_MoveFocusRequested(&MoveFocusRequestedEventHandler::create(Box::new(|controller, args| {
                    if let (Some(controller), Some(args)) = (controller, args) {
                        let mut reason = COREWEBVIEW2_MOVE_FOCUS_REASON::default();
                        args.Reason(&mut reason)?;
                        controller.MoveFocus(reason)?;
                        args.SetHandled(true)?;
                    }
                    Ok(())
                })), &mut token)
            }
        };
        if let Err(err) = done() {
            eprintln!("Could not set up the web view: {err}");
        }
    });
}
