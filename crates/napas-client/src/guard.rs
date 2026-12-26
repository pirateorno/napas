//! Windows process protection for the vault: harder to read Napas's memory or slip code into it,
//! plus the signals that lock the vault (global hotkey, locked workstation, idle, debugger).
//!
//! Without admin rights other programs cannot read the process; an admin still can, these only
//! raise the cost. Nothing here is a kernel driver or test-signing, so anti-cheats are unaffected.

use std::{
    ffi::c_void,
    mem::size_of,
    ptr::null_mut,
    sync::atomic::{AtomicU32, Ordering},
};

use windows_sys::Win32::{
    Security::{
        Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1, SE_KERNEL_OBJECT, SetSecurityInfo},
        DACL_SECURITY_INFORMATION, GetSecurityDescriptorDacl, PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR,
    },
    System::{
        Diagnostics::Debug::IsDebuggerPresent,
        ErrorReporting::WerAddExcludedApplication,
        StationsAndDesktops::{CloseDesktop, DESKTOP_SWITCHDESKTOP, OpenInputDesktop},
        SystemInformation::GetTickCount,
        Threading::{
            GetCurrentProcess, GetCurrentThreadId, ProcessExtensionPointDisablePolicy, ProcessImageLoadPolicy,
            SetProcessMitigationPolicy,
        },
    },
    UI::{
        Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, RegisterHotKey, UnregisterHotKey},
        WindowsAndMessaging::{GetMessageW, MSG, PostThreadMessageW, WM_HOTKEY, WM_QUIT},
    },
};

const PANIC_HOTKEY: i32 = 0x5052; // "PR"

/// Ctrl+Alt+Shift+L: zeroizes the file keys and ends the process; exiting frees every other secret.
fn panic_exit() -> ! {
    napas_core::vault::deactivate();
    #[cfg(feature = "telegram")]
    crate::round::remove_current();
    std::process::exit(0)
}

/// Whether a process with this ID runs; one that cannot be opened for another reason counts as running.
#[cfg(feature = "telegram")]
pub(crate) fn process_running(pid: u32) -> bool {
    use windows_sys::Win32::{
        Foundation::{CloseHandle, ERROR_INVALID_PARAMETER, GetLastError, WAIT_OBJECT_0},
        System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject},
    };
    let process = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) };
    if process.is_null() {
        return unsafe { GetLastError() } != ERROR_INVALID_PARAMETER;
    }
    // An ended process stays openable while someone holds a handle to it.
    let ended = unsafe { WaitForSingleObject(process, 0) } == WAIT_OBJECT_0;
    unsafe { CloseHandle(process) };
    !ended
}

/// The vault should close: the workstation is locked, nobody touched input for `idle_ms`,
/// or (release builds) a debugger attached to Napas.
pub(crate) fn should_lock(idle_ms: u32) -> bool {
    // OpenInputDesktop fails while Windows shows its lock screen (the input desktop is Winlogon).
    let desktop = unsafe { OpenInputDesktop(0, 0, DESKTOP_SWITCHDESKTOP) };
    let locked = desktop.is_null();
    if !locked {
        unsafe { CloseDesktop(desktop) };
    }
    let mut input = LASTINPUTINFO { cbSize: size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
    let idle = unsafe { GetLastInputInfo(&mut input) } != 0
        && unsafe { GetTickCount() }.wrapping_sub(input.dwTime) >= idle_ms;
    let debugged = !cfg!(debug_assertions) && unsafe { IsDebuggerPresent() } != 0;
    locked || idle || debugged
}

static PANIC_READY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether Ctrl+Alt+Shift+L really works (another app may hold the combination).
pub(crate) fn panic_key_ready() -> bool {
    PANIC_READY.load(Ordering::Relaxed)
}

/// Hardens the process and owns the panic hotkey thread; lives for `run()`.
pub(crate) struct Guard(u32);

/// The hotkey thread, so dropping the guard can end its message loop.
static HOTKEY_THREAD: AtomicU32 = AtomicU32::new(0);

impl Guard {
    pub(crate) fn install() -> Self {
        harden();
        let (ready, registered) = std::sync::mpsc::sync_channel(1);
        // Its own thread and queue: a busy UI thread cannot delay the emergency exit.
        let spawned = std::thread::Builder::new().name("napas-panic-key".into()).spawn(move || unsafe {
            HOTKEY_THREAD.store(GetCurrentThreadId(), Ordering::Release);
            let key = RegisterHotKey(null_mut(), PANIC_HOTKEY, MOD_CONTROL | MOD_ALT | MOD_SHIFT | MOD_NOREPEAT, u32::from(b'L')) != 0;
            let _ = ready.send(key);
            if !key {
                return;
            }
            let mut message: MSG = std::mem::zeroed();
            while GetMessageW(&mut message, null_mut(), 0, 0) > 0 {
                if message.message == WM_HOTKEY && message.wParam == PANIC_HOTKEY as usize {
                    panic_exit();
                }
            }
            UnregisterHotKey(null_mut(), PANIC_HOTKEY);
        });
        let key = spawned.is_ok() && registered.recv().unwrap_or(false);
        PANIC_READY.store(key, Ordering::Relaxed);
        Self(HOTKEY_THREAD.load(Ordering::Acquire))
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        if self.0 != 0 {
            unsafe { PostThreadMessageW(self.0, WM_QUIT, 0, 0) };
        }
    }
}

/// Best effort: each step can fail on older Windows without affecting the others.
fn harden() {
    unsafe {
        // Same-user programs may see, wait for and end Napas (Task Manager, Stop-Process need
        // TERMINATE | QUERY_INFORMATION | QUERY_LIMITED | READ_CONTROL | SYNCHRONIZE = 0x121401),
        // but get no memory reads or writes, injected threads or handle duplication.
        // SYSTEM keeps full access; elevated admins with SeDebugPrivilege still pass.
        let sddl: Vec<u16> = "D:P(A;;0x00121401;;;WD)(A;;GA;;;SY)\0".encode_utf16().collect();
        let mut descriptor: PSECURITY_DESCRIPTOR = null_mut();
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl.as_ptr(), SDDL_REVISION_1, &mut descriptor, null_mut()) != 0 {
            let (mut present, mut defaulted, mut dacl) = (0, 0, null_mut());
            if GetSecurityDescriptorDacl(descriptor, &mut present, &mut dacl, &mut defaulted) != 0 {
                SetSecurityInfo(
                    GetCurrentProcess(),
                    SE_KERNEL_OBJECT,
                    DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
                    null_mut(),
                    null_mut(),
                    dacl,
                    null_mut(),
                );
            }
            windows_sys::Win32::Foundation::LocalFree(descriptor as _);
        }
        // No DLLs from network shares or low-integrity files, System32 first.
        let image_load: u32 = 0b1 | 0b10 | 0b100; // NoRemoteImages | NoLowMandatoryLabelImages | PreferSystem32Images
        SetProcessMitigationPolicy(ProcessImageLoadPolicy, (&image_load as *const u32).cast::<c_void>(), 4);
        // No AppInit_DLLs, Winsock LSPs or other programs' global window hooks loading into Napas.
        let extension_points: u32 = 1;
        SetProcessMitigationPolicy(ProcessExtensionPointDisablePolicy, (&extension_points as *const u32).cast::<c_void>(), 4);
        // A crash dump would hold the vault key: keep Windows Error Reporting from writing one.
        if let Ok(path) = std::env::current_exe() {
            let wide: Vec<u16> = path.as_os_str().to_string_lossy().encode_utf16().chain([0]).collect();
            WerAddExcludedApplication(wide.as_ptr(), 0);
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn idle_check_runs_without_input() {
        // Zero idle time always counts as idle; the call itself must not fail on any desktop.
        assert!(super::should_lock(0));
    }
}
