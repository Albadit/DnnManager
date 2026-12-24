//! Administrator rights (`AdminElevation`): IIS's configuration is only readable elevated, so DNN Manager relaunches
//! itself with the UAC prompt when started without.

/// The process runs with an elevated token.
#[cfg(windows)]
pub fn is_elevated() -> bool {
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation};
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    // SAFETY: the token handle is closed after use; TOKEN_ELEVATION is the size GetTokenInformation is told.
    unsafe {
        let mut token = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
            return false;
        }
        let mut elevation = TOKEN_ELEVATION::default();
        let mut size = 0u32;
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            Some(&mut elevation as *mut _ as *mut _),
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut size,
        )
        .is_ok();
        let _ = CloseHandle(token);
        ok && elevation.TokenIsElevated != 0
    }
}

#[cfg(not(windows))]
pub fn is_elevated() -> bool {
    false
}

/// Opens a process to end it and wait for that. A site's worker process and what it started belong to the app pool's
/// account and let administrators only look: ending them takes the administrator's debug privilege, off until asked
/// for (as taskkill /F does). Without administrator rights only the user's own programs open. The caller closes it.
#[cfg(windows)]
pub fn open_to_end(pid: u32) -> windows::core::Result<windows::Win32::Foundation::HANDLE> {
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::Security::{
        AdjustTokenPrivileges, LookupPrivilegeValueW, SE_DEBUG_NAME, SE_PRIVILEGE_ENABLED, TOKEN_ADJUST_PRIVILEGES,
        TOKEN_PRIVILEGES,
    };
    use windows::Win32::System::Threading::{
        GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
    };
    // SAFETY: the token handle is closed after use; the structures outlive the calls that read or fill them.
    unsafe {
        let mut token = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES, &mut token).is_ok() {
            let mut wanted = TOKEN_PRIVILEGES { PrivilegeCount: 1, ..Default::default() };
            wanted.Privileges[0].Attributes = SE_PRIVILEGE_ENABLED;
            if LookupPrivilegeValueW(None, SE_DEBUG_NAME, &mut wanted.Privileges[0].Luid).is_ok() {
                let _ = AdjustTokenPrivileges(token, false, Some(&wanted), 0, None, None);
            }
            let _ = CloseHandle(token);
        }
        OpenProcess(PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, false, pid)
    }
}

/// Starts this exe again with the UAC prompt ("runas"); false when the user said no or it couldn't start.
#[cfg(windows)]
pub fn relaunch_elevated(args: &[String]) -> bool {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    use windows::core::PCWSTR;

    let Ok(exe) = std::env::current_exe() else { return false };
    let wide = |s: &std::ffi::OsStr| s.encode_wide().chain(Some(0)).collect::<Vec<u16>>();
    let exe = wide(exe.as_os_str());
    // Each argument quoted, quotes inside doubled away - the exe is ours, the arguments came from our own command line.
    let joined = args.iter().map(|a| format!("\"{}\"", a.replace('"', ""))).collect::<Vec<_>>().join(" ");
    let parameters = wide(joined.as_ref());
    let verb = wide("runas".as_ref());
    // SAFETY: all strings are NUL-terminated and outlive the call.
    let result = unsafe {
        ShellExecuteW(
            None,
            PCWSTR(verb.as_ptr()),
            PCWSTR(exe.as_ptr()),
            PCWSTR(parameters.as_ptr()),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    // ShellExecute returns a value above 32 on success.
    result.0 as usize > 32
}

#[cfg(not(windows))]
pub fn relaunch_elevated(_args: &[String]) -> bool {
    false
}
