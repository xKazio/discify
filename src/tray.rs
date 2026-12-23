//! Tray icon, its menu and the startup entry.

use crate::STATUS;
use std::sync::mpsc::{Receiver, channel};
use windows::Win32::Foundation::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::*;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR, w};

const NAME: PCWSTR = w!("Discify");
const SETTINGS_KEY: PCWSTR = w!(r"Software\Discify");
const RUN_KEY: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
const LAUNCHED_BEFORE: PCWSTR = w!("LaunchedBefore");

const WM_TRAY: u32 = WM_APP + 1;
const CMD_STARTUP: usize = 1;
const CMD_QUIT: usize = 2;

pub fn run(worker: impl FnOnce(Receiver<()>) + Send + 'static) {
    unsafe {
        let _mutex = CreateMutexW(None, true, w!("discify-single-instance"));
        if GetLastError() == ERROR_ALREADY_EXISTS {
            return;
        }
        // On by default. After that the user's choice stands, and only the path is kept up to date.
        if !value_exists(SETTINGS_KEY, LAUNCHED_BEFORE) {
            set_startup(true);
            set_value(SETTINGS_KEY, LAUNCHED_BEFORE, "1");
        } else if startup_enabled() {
            set_startup(true);
        }

        let instance: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            lpszClassName: NAME,
            ..Default::default()
        };
        RegisterClassW(&class);
        let Ok(window) = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            NAME,
            NAME,
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance),
            None,
        ) else {
            return;
        };

        let (stop, stopped) = channel();
        let thread = std::thread::spawn(move || worker(stopped));
        add_icon(window, instance);

        // Broadcast when Explorer restarts and has lost all tray icons.
        let taskbar_created = RegisterWindowMessageW(w!("TaskbarCreated"));
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            if msg.message == taskbar_created {
                add_icon(window, instance);
            }
            DispatchMessageW(&msg);
        }
        _ = Shell_NotifyIconW(NIM_DELETE, &icon_data(window));
        drop(stop);
        _ = thread.join();
    }
}

fn icon_data(window: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: window,
        uID: 1,
        ..Default::default()
    }
}

unsafe fn add_icon(window: HWND, instance: HINSTANCE) {
    unsafe {
        let (width, height) = (GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CYSMICON));
        let icon = LoadImageW(
            Some(instance),
            PCWSTR(1 as _),
            IMAGE_ICON,
            width,
            height,
            LR_SHARED,
        )
        .unwrap_or_default();
        let mut data = icon_data(window);
        data.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
        data.uCallbackMessage = WM_TRAY;
        data.hIcon = HICON(icon.0);
        for (to, from) in data.szTip.iter_mut().zip(NAME.as_wide()) {
            *to = *from;
        }
        _ = Shell_NotifyIconW(NIM_ADD, &data);
    }
}

unsafe extern "system" fn window_proc(window: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_TRAY if matches!(l.0 as u32, WM_LBUTTONUP | WM_RBUTTONUP) => show_menu(window),
            WM_CLOSE | WM_DESTROY => PostQuitMessage(0),
            _ => return DefWindowProcW(window, msg, w, l),
        }
    }
    LRESULT(0)
}

unsafe fn show_menu(window: HWND) {
    unsafe {
        let Ok(menu) = CreatePopupMenu() else { return };
        let status = STATUS.lock().unwrap().replace('&', "&&");
        let check = if startup_enabled() {
            MF_CHECKED
        } else {
            MF_UNCHECKED
        };
        _ = AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, &HSTRING::from(status));
        _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        _ = AppendMenuW(
            menu,
            MF_STRING | check,
            CMD_STARTUP,
            w!("Start with Windows"),
        );
        _ = AppendMenuW(menu, MF_STRING, CMD_QUIT, w!("Quit"));

        let mut cursor = POINT::default();
        _ = GetCursorPos(&mut cursor);
        _ = SetForegroundWindow(window); // otherwise the menu stays open when clicking elsewhere
        let picked = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
            cursor.x,
            cursor.y,
            None,
            window,
            None,
        );
        _ = DestroyMenu(menu);
        match picked.0 as usize {
            CMD_STARTUP => set_startup(!startup_enabled()),
            CMD_QUIT => PostQuitMessage(0),
            _ => {}
        }
    }
}

fn startup_enabled() -> bool {
    value_exists(RUN_KEY, NAME)
}

fn set_startup(on: bool) {
    if !on {
        unsafe { _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN_KEY, NAME) }
    } else if let Ok(exe) = std::env::current_exe() {
        set_value(RUN_KEY, NAME, &format!("\"{}\"", exe.display()));
    }
}

fn value_exists(key: PCWSTR, name: PCWSTR) -> bool {
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key,
            name,
            RRF_RT_REG_SZ,
            None,
            None,
            None,
        ) == ERROR_SUCCESS
    }
}

fn set_value(key: PCWSTR, name: PCWSTR, value: &str) {
    let value: Vec<u16> = value.encode_utf16().chain([0]).collect();
    unsafe {
        _ = RegSetKeyValueW(
            HKEY_CURRENT_USER,
            key,
            name,
            REG_SZ.0,
            Some(value.as_ptr().cast()),
            (value.len() * 2) as u32,
        )
    }
}
