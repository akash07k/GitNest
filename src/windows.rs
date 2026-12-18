//! Windows-only integration with owned hotkeys and per-user startup registration.

mod hotkey;
mod instance;
pub(crate) mod notifications;
pub(crate) use hotkey::{Hotkey, validate as validate_hotkey};
pub(crate) use instance::{InstanceScope, InstanceSlot};

use std::{ffi::OsStr, os::windows::ffi::OsStrExt, path::Path};

use ::windows::{
    Win32::{
        Foundation::{
            ERROR_FILE_NOT_FOUND, ERROR_MORE_DATA, ERROR_SUCCESS, HANDLE, HWND, LPARAM, RECT,
            WAIT_OBJECT_0, WPARAM,
        },
        System::{
            Registry::{
                HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_OPTION_NON_VOLATILE,
                REG_SZ, RRF_RT_REG_SZ, RegCreateKeyExW, RegDeleteValueW, RegGetValueW,
                RegSetValueExW,
            },
            Threading::{
                AttachThreadInput, CreateEventW, EVENT_MODIFY_STATE, GetCurrentProcessId,
                GetCurrentThreadId, OpenEventW, SetEvent, WaitForSingleObject,
            },
        },
        UI::{
            Controls::{LVIR_BOUNDS, LVM_GETITEMRECT},
            Input::KeyboardAndMouse::{GetFocus, IsWindowEnabled, SetActiveWindow, SetFocus},
            Shell::ShellExecuteW,
            WindowsAndMessaging::{
                ASFW_ANY, AllowSetForegroundWindow, EnumWindows, GetClassNameW,
                GetForegroundWindow, GetLastActivePopup, GetWindowThreadProcessId, IsChild,
                IsWindow, IsWindowVisible, MB_ICONERROR, MB_OK, MessageBoxW, PostMessageW,
                SW_SHOWNORMAL, SendMessageW, SetForegroundWindow, WM_CLOSE,
            },
        },
    },
    core::{Error, Owned, PCWSTR, w},
};
use anyhow::{Context, Result, ensure};

pub(crate) struct RestoreSignal {
    event: Owned<HANDLE>,
}

impl RestoreSignal {
    pub(crate) fn create(scope: &InstanceScope) -> Result<Self> {
        let name = ::windows::core::HSTRING::from(scope.event_name("Restore"));
        // SAFETY: The name remains live through creation and is NUL-terminated internally.
        let event = unsafe { CreateEventW(None, false, false, &name) }
            .context("creating GitNest restore event")?;
        // SAFETY: CreateEventW transferred unique ownership to this guard.
        let event = unsafe { Owned::new(event) };
        Ok(Self { event })
    }

    pub(crate) fn requested(&self) -> bool {
        // SAFETY: The owned event handle remains live for this call.
        let result = unsafe { WaitForSingleObject(*self.event, 0) };
        result == WAIT_OBJECT_0
    }
}

pub(crate) fn request_restore(scope: &InstanceScope) -> Result<()> {
    // SAFETY: Explorer grants the second launch foreground rights; extending them lets
    // the existing GitNest process restore itself after consuming the restore event.
    let _ = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
    let name = ::windows::core::HSTRING::from(scope.event_name("Restore"));
    // SAFETY: The name is NUL-terminated and an existing named event is opened only for SetEvent.
    let event = unsafe { OpenEventW(EVENT_MODIFY_STATE, false, &name) }
        .context("opening the running GitNest instance")?;
    // SAFETY: OpenEventW returned a unique handle owned by this guard.
    let event = unsafe { Owned::new(event) };
    // SAFETY: The owned event remains valid through the call.
    unsafe { SetEvent(*event) }.context("requesting the running GitNest window")
}

pub(crate) struct ExitSignal {
    event: Owned<HANDLE>,
}

impl ExitSignal {
    pub(crate) fn create(scope: &InstanceScope) -> Result<Self> {
        let name = ::windows::core::HSTRING::from(scope.event_name("Exit"));
        // SAFETY: The name remains live through creation and is NUL-terminated internally.
        let event = unsafe { CreateEventW(None, false, false, &name) }
            .context("creating GitNest exit event")?;
        // SAFETY: CreateEventW transferred unique ownership to this guard.
        let event = unsafe { Owned::new(event) };
        Ok(Self { event })
    }

    pub(crate) fn requested(&self) -> bool {
        // SAFETY: The owned event handle remains live for this call.
        let result = unsafe { WaitForSingleObject(*self.event, 0) };
        result == WAIT_OBJECT_0
    }
}

pub(crate) fn request_exit(scope: &InstanceScope, pid: u32) -> Result<()> {
    let name = ::windows::core::HSTRING::from(scope.event_name("Exit"));
    // SAFETY: The name remains live and the event is opened only for SetEvent.
    let event = unsafe { OpenEventW(EVENT_MODIFY_STATE, false, &name) }
        .context("opening the running GitNest instance for exit")?;
    // SAFETY: OpenEventW returned a unique handle owned by this guard.
    let event = unsafe { Owned::new(event) };
    // SAFETY: The owned event remains valid through the call.
    unsafe { SetEvent(*event) }.context("requesting the running GitNest instance to exit")?;
    let process =
        LPARAM(isize::try_from(pid).context("running GitNest process ID does not fit LPARAM")?);
    // SAFETY: The callback posts a close message only to windows belonging to the supplied PID.
    unsafe { EnumWindows(Some(wake_exit_window), process) }
        .context("waking the running GitNest window for exit")
}

unsafe extern "system" fn wake_exit_window(window: HWND, process: LPARAM) -> windows_core::BOOL {
    let Ok(target_process) = u32::try_from(process.0) else {
        return true.into();
    };
    let mut window_process = 0;
    // SAFETY: process is a live output parameter and no memory is dereferenced through window.
    let thread = unsafe { GetWindowThreadProcessId(window, Some(&raw mut window_process)) };
    // SAFETY: Visibility inspection only reads the state of the existing window handle.
    let visible = unsafe { IsWindowVisible(window) }.as_bool();
    if thread != 0 && window_process == target_process && visible {
        // SAFETY: WM_CLOSE is a parameterless standard message for the existing window.
        let _ = unsafe { PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0)) };
    }
    true.into()
}

fn wide(value: &OsStr) -> Result<Vec<u16>> {
    let mut units: Vec<u16> = value.encode_wide().collect();
    ensure!(!units.contains(&0), "text contains a NUL character");
    units.push(0);
    Ok(units)
}

/// Register only this application's current-user startup entry; no elevation.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Startup {
    Enabled,
    Disabled,
}

pub(crate) fn set_startup(executable: &Path, startup: Startup) -> Result<()> {
    let path = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
    let name = w!("GitNest");
    let mut handle = HKEY::default();
    // SAFETY: All strings are NUL-terminated; handle receives an owned key.
    unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            path,
            None,
            None,
            REG_OPTION_NON_VOLATILE,
            KEY_QUERY_VALUE | KEY_SET_VALUE,
            None,
            std::ptr::from_mut(&mut handle),
            None,
        )
    }
    .ok()
    .context("opening Windows startup settings")?;
    // SAFETY: RegCreateKeyExW returned a unique handle; Owned closes it exactly once.
    let key = unsafe { Owned::new(handle) };
    if matches!(startup, Startup::Disabled) {
        // SAFETY: The key is valid and the value name lives through the call.
        let result = unsafe { RegDeleteValueW(*key, name) };
        return if result == ERROR_FILE_NOT_FOUND {
            Ok(())
        } else {
            result.ok().context("disabling GitNest startup")
        };
    }
    let mut command = vec![u16::from(b'"')];
    command.extend(executable.as_os_str().encode_wide());
    command.extend("\" --background".encode_utf16());
    ensure!(
        !command.contains(&0),
        "startup path contains a NUL character"
    );
    ensure!(
        command.len() <= 260,
        "Windows startup command exceeds 260 characters"
    );
    command.push(0);
    let bytes = u32::try_from(command.len() * 2)?;
    let mut current = vec![0_u16; command.len()];
    let mut current_bytes = bytes;
    // SAFETY: Buffer size is measured in bytes and matches its UTF-16 allocation.
    let result = unsafe {
        RegGetValueW(
            *key,
            None,
            name,
            RRF_RT_REG_SZ,
            None,
            Some(current.as_mut_ptr().cast()),
            Some(std::ptr::from_mut(&mut current_bytes)),
        )
    };
    if result == ERROR_SUCCESS && current == command {
        return Ok(());
    }
    if result != ERROR_FILE_NOT_FOUND && result != ERROR_MORE_DATA {
        result.ok().context("reading GitNest startup settings")?;
    }
    let data: Vec<u8> = command.iter().flat_map(|unit| unit.to_le_bytes()).collect();
    // SAFETY: The byte slice contains NUL-terminated UTF-16LE, as required by REG_SZ.
    unsafe { RegSetValueExW(*key, name, None, REG_SZ, Some(&data)) }
        .ok()
        .context("enabling GitNest startup")
}

pub(crate) fn open_path(path: &Path) -> Result<()> {
    let target = wide(path.as_os_str())?;
    // SAFETY: Strings are terminated and remain alive; ShellExecute owns no supplied memory.
    let result = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            PCWSTR(target.as_ptr()),
            None,
            None,
            SW_SHOWNORMAL,
        )
    };
    ensure!(
        result.0.addr() > 32,
        "Windows could not open {} (code {})",
        path.display(),
        result.0.addr()
    );
    Ok(())
}

pub(crate) fn show_error(message: &str) -> Result<()> {
    let text = wide(OsStr::new(message))?;
    // SAFETY: The message is terminated and lives until the native modal call returns.
    let result = unsafe {
        MessageBoxW(
            None,
            PCWSTR(text.as_ptr()),
            w!("GitNest"),
            MB_OK | MB_ICONERROR,
        )
    };
    ensure!(
        result.0 != 0,
        "displaying the error failed: {}",
        Error::from_thread()
    );
    Ok(())
}

pub(crate) fn focused_child(parent: HWND) -> Option<HWND> {
    // SAFETY: Reading focus does not dereference the result handle.
    let focus = unsafe { GetFocus() };
    // SAFETY: The handles are used only for native ancestry inspection on this GUI thread.
    unsafe { IsChild(parent, focus) }.as_bool().then_some(focus)
}

pub(crate) fn is_foreground(window: HWND) -> bool {
    // SAFETY: Comparing window handles does not dereference either handle.
    unsafe { GetForegroundWindow() == window }
}

pub(crate) fn owns_foreground() -> bool {
    let mut process = 0;
    // SAFETY: Reading the foreground window does not dereference its handle.
    let foreground = unsafe { GetForegroundWindow() };
    // SAFETY: process is live for this call and no window memory is dereferenced.
    let thread = unsafe { GetWindowThreadProcessId(foreground, Some(&raw mut process)) };
    // SAFETY: The call has no pointer or ownership requirements.
    thread != 0 && process == unsafe { GetCurrentProcessId() }
}

pub(crate) fn active_popup(parent: HWND) -> Option<HWND> {
    // SAFETY: parent is a live wxDragon HWND used only on its GUI thread.
    let popup = unsafe { GetLastActivePopup(parent) };
    // SAFETY: The returned window is used only for a native visibility query.
    (popup != parent && unsafe { IsWindowVisible(popup) }.as_bool()).then_some(popup)
}

pub(crate) fn foreground(window: HWND) -> Result<()> {
    // SAFETY: The caller supplies a live window belonging to this application.
    if unsafe { SetForegroundWindow(window) }.as_bool() {
        return Ok(());
    }

    // SAFETY: Reading the foreground window does not dereference its handle.
    let foreground_window = unsafe { GetForegroundWindow() };
    // SAFETY: The returned live thread ID is not dereferenced.
    let foreground_thread = unsafe { GetWindowThreadProcessId(foreground_window, None) };
    // SAFETY: The call has no pointer or ownership requirements.
    let current_thread = unsafe { GetCurrentThreadId() };
    let attached = if foreground_thread != 0 && foreground_thread != current_thread {
        // SAFETY: Both thread IDs are live; any successful attachment is detached below.
        unsafe { AttachThreadInput(current_thread, foreground_thread, true) }.as_bool()
    } else {
        false
    };
    // SAFETY: window belongs to this GUI thread.
    let active = unsafe { SetActiveWindow(window) }.is_ok();
    // SAFETY: window remains live through the native activation call.
    let foreground = unsafe { SetForegroundWindow(window) }.as_bool();
    let activated = active && foreground;
    if attached {
        // SAFETY: This exactly reverses the successful attachment above.
        let _ = unsafe { AttachThreadInput(current_thread, foreground_thread, false) };
    }
    ensure!(activated, "Windows declined foreground activation");
    Ok(())
}

pub(crate) fn restore_focus(parent: HWND, focus: HWND) -> Result<bool> {
    // SAFETY: The stored HWND is only validated by the native window API.
    let is_window = unsafe { IsWindow(Some(focus)) }.as_bool();
    // SAFETY: Both handles are inspected only for GUI-thread ancestry.
    let is_child = unsafe { IsChild(parent, focus) }.as_bool();
    // SAFETY: The stored HWND is only inspected for enabled state.
    let is_enabled = unsafe { IsWindowEnabled(focus) }.as_bool();
    if !is_window || !is_child || !is_enabled {
        return Ok(false);
    }
    // SAFETY: focus belongs to this GUI thread and has been validated above.
    let previous = unsafe { SetFocus(Some(focus)) };
    // SAFETY: Reading focus does not dereference the returned handle.
    if unsafe { GetFocus() } == focus {
        return Ok(true);
    }
    previous.context("restoring keyboard focus")?;
    anyhow::bail!("Windows declined keyboard focus");
}

pub(crate) fn list_row_bounds(window: HWND, row: i32) -> Result<RECT> {
    let row = usize::try_from(row).context("no focused repository row")?;
    let mut class = [0u16; 32];
    // SAFETY: The arbitrary HWND is inspected only for its owning thread.
    let thread = unsafe { GetWindowThreadProcessId(window, None) };
    // SAFETY: class is a live UTF-16 output buffer with the correct element capacity.
    let length = unsafe { GetClassNameW(window, &mut class) };
    // SAFETY: The call has no pointer or ownership requirements.
    let current_thread = unsafe { GetCurrentThreadId() };
    ensure!(
        thread == current_thread
            && usize::try_from(length)
                .ok()
                .and_then(|length| class.get(..length))
                .is_some_and(|class| String::from_utf16_lossy(class) == "SysListView32"),
        "repository list is not a native list view owned by this UI thread"
    );
    let left = i32::try_from(LVIR_BOUNDS).context("native bounds selector exceeds RECT width")?;
    let mut bounds = RECT {
        left,
        ..RECT::default()
    };
    // SAFETY: The validated same-thread list view receives a live RECT for this synchronous call.
    let found = unsafe {
        SendMessageW(
            window,
            LVM_GETITEMRECT,
            Some(WPARAM(row)),
            Some(LPARAM((&raw mut bounds).expose_provenance().cast_signed())),
        )
    };
    ensure!(
        found.0 != 0,
        "Windows could not locate repository row {row}"
    );
    Ok(bounds)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn second_launch_can_request_window_restore() -> Result<()> {
        let scope = InstanceScope::isolated_test();
        let signal = RestoreSignal::create(&scope)?;
        assert!(!signal.requested());
        request_restore(&scope)?;
        assert!(signal.requested());
        assert!(
            !signal.requested(),
            "auto-reset restore signals must be consumed once"
        );
        Ok(())
    }

    #[test]
    #[ignore = "requires native Windows common controls"]
    fn list_row_bounds_are_client_coordinates() {
        use ::windows::{
            Win32::UI::{
                Controls::{
                    ICC_LISTVIEW_CLASSES, INITCOMMONCONTROLSEX, InitCommonControlsEx, LVCF_WIDTH,
                    LVCOLUMNW, LVIF_TEXT, LVITEMW, LVM_INSERTCOLUMNW, LVM_INSERTITEMW, LVS_REPORT,
                },
                WindowsAndMessaging::{CreateWindowExW, DestroyWindow, WINDOW_STYLE, WS_POPUP},
            },
            core::PWSTR,
        };
        let init = INITCOMMONCONTROLSEX {
            dwSize: u32::try_from(std::mem::size_of::<INITCOMMONCONTROLSEX>())
                .expect("common-control initialization size fits u32"),
            dwICC: ICC_LISTVIEW_CLASSES,
        };
        // SAFETY: The structure is correctly sized and requests only native list-view controls.
        assert!(unsafe { InitCommonControlsEx(std::ptr::from_ref(&init)) }.as_bool());
        // SAFETY: This thread owns a hidden native list view; all optional handles are absent.
        let list = unsafe {
            CreateWindowExW(
                ::windows::Win32::UI::WindowsAndMessaging::WINDOW_EX_STYLE::default(),
                w!("SysListView32"),
                None,
                WS_POPUP | WINDOW_STYLE(LVS_REPORT),
                300,
                200,
                300,
                180,
                None,
                None,
                None,
                None,
            )
        }
        .expect("create the test's hidden list view");
        let result = (|| -> Result<RECT> {
            ensure!(
                list_row_bounds(list, 0).is_err(),
                "an empty list has no row"
            );
            let column = LVCOLUMNW {
                mask: LVCF_WIDTH,
                cx: 200,
                ..Default::default()
            };
            let mut text: Vec<u16> = "Test repository\0".encode_utf16().collect();
            let item = LVITEMW {
                mask: LVIF_TEXT,
                pszText: PWSTR(text.as_mut_ptr()),
                ..Default::default()
            };
            // SAFETY: The owned list copies the live column synchronously.
            let column_result = unsafe {
                SendMessageW(
                    list,
                    LVM_INSERTCOLUMNW,
                    Some(WPARAM(0)),
                    Some(LPARAM(
                        (&raw const column).expose_provenance().cast_signed(),
                    )),
                )
            };
            ensure!(column_result.0 >= 0, "insert test column");
            // SAFETY: The owned list copies the live item synchronously; text remains alive.
            let item_result = unsafe {
                SendMessageW(
                    list,
                    LVM_INSERTITEMW,
                    Some(WPARAM(0)),
                    Some(LPARAM((&raw const item).expose_provenance().cast_signed())),
                )
            };
            ensure!(item_result.0 >= 0, "insert test row");
            list_row_bounds(list, 0)
        })();
        // SAFETY: This thread destroys its owned window, even if row insertion or lookup failed.
        unsafe { DestroyWindow(list) }.expect("destroy the test's hidden list view");
        let bounds = result.expect("retrieve the native row bounds");
        assert_eq!(
            bounds.left, 0,
            "coordinates must be relative to the list, not screen x=300"
        );
        assert!(bounds.top >= 0 && bounds.bottom > bounds.top && bounds.bottom < 180);
    }
}
