//! Ports `Presentation/Unelevated.cs`: starts a program as the signed-in user - not with DNN Manager's administrator
//! rights: handed to the desktop's shell (Explorer, which runs as the user), as Windows' own "run as the user" does. For
//! programs DNN Manager opens for the user (an editor), which have no need of its rights - and which, installed in the
//! user's own folders, any program of theirs could have changed.
//!
//! Unlike the terminal's restricted token (`dnnm-terminal`'s `token.rs`), which keeps DNN Manager's sign-in session and
//! profile, this is the user's own everyday Explorer starting the program - as the C# does.

use std::path::Path;

use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, IDispatch, IServiceProvider,
};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Shell::{
    IShellBrowser, IShellDispatch2, IShellFolderViewDual, IShellWindows, SID_STopLevelBrowser, SVGIO_BACKGROUND,
    SWC_DESKTOP, SWFO_NEEDDISPATCH, ShellWindows,
};
use windows::core::{BSTR, Interface};

/// Starts `exe` with `arguments` (quoted where needed) in `working_directory`. False when the shell isn't there to start
/// it (no Explorer). Runs its COM calls on a thread of its own; it returns once the shell has the request.
pub fn start_unelevated(exe: &Path, arguments: &[&str], working_directory: Option<&Path>) -> bool {
    let exe = exe.display().to_string();
    let arguments = arguments.iter().map(|a| quote(a)).collect::<Vec<_>>().join(" ");
    let directory = working_directory.map(|d| d.display().to_string()).unwrap_or_default();
    let (e, a, d) = (exe.clone(), arguments.clone(), directory.clone());
    let through_shell = crate::win::on_com_thread(COINIT_APARTMENTTHREADED, move || {
        let Some(shell) = desktop_shell() else { return false };
        // SAFETY: COM calls on this thread's apartment with values that outlive them.
        unsafe {
            shell
                .ShellExecute(
                    &BSTR::from(e.as_str()),
                    &VARIANT::from(a.as_str()),
                    &VARIANT::from(d.as_str()),
                    &VARIANT::from("open"),
                    &VARIANT::from(1i32), // SW_SHOWNORMAL
                )
                .is_ok()
        }
    })
    .unwrap_or(false);
    // Some Explorers don't hand out the desktop's shell view: started with Explorer's own (unelevated) token instead.
    through_shell || with_shell_token(&exe, &arguments, &directory)
}

/// Starts `exe` with the token of the desktop's shell process (Explorer, as the signed-in user, not elevated). Needs the
/// impersonate privilege an elevated DNN Manager has; false without it or without a shell window.
fn with_shell_token(exe: &str, arguments: &str, directory: &str) -> bool {
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::Security::{
        DuplicateTokenEx, SecurityImpersonation, TOKEN_ADJUST_DEFAULT, TOKEN_ADJUST_SESSIONID, TOKEN_ASSIGN_PRIMARY,
        TOKEN_DUPLICATE, TOKEN_QUERY, TokenPrimary,
    };
    use windows::Win32::System::Threading::{
        CreateProcessWithTokenW, LOGON_WITH_PROFILE, OpenProcess, OpenProcessToken, PROCESS_CREATION_FLAGS,
        PROCESS_INFORMATION, PROCESS_QUERY_LIMITED_INFORMATION, STARTUPINFOW,
    };
    use windows::Win32::UI::WindowsAndMessaging::{GetShellWindow, GetWindowThreadProcessId};
    use windows::core::{HSTRING, PCWSTR, PWSTR};

    // SAFETY: plain Win32 calls; every handle opened here is closed before returning.
    unsafe {
        let mut pid = 0u32;
        GetWindowThreadProcessId(GetShellWindow(), Some(&mut pid));
        if pid == 0 {
            return false;
        }
        let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return false };
        let mut token = HANDLE::default();
        let opened = OpenProcessToken(process, TOKEN_DUPLICATE, &mut token).is_ok();
        let _ = CloseHandle(process);
        if !opened {
            return false;
        }
        let mut primary = HANDLE::default();
        let access =
            TOKEN_QUERY | TOKEN_DUPLICATE | TOKEN_ASSIGN_PRIMARY | TOKEN_ADJUST_DEFAULT | TOKEN_ADJUST_SESSIONID;
        let duplicated =
            DuplicateTokenEx(token, access, None, SecurityImpersonation, TokenPrimary, &mut primary).is_ok();
        let _ = CloseHandle(token);
        if !duplicated {
            return false;
        }
        let mut command_line: Vec<u16> =
            format!("{} {arguments}", quote(exe)).encode_utf16().chain(std::iter::once(0)).collect();
        let startup = STARTUPINFOW { cb: size_of::<STARTUPINFOW>() as u32, ..Default::default() };
        let mut info = PROCESS_INFORMATION::default();
        let (exe, directory) = (HSTRING::from(exe), HSTRING::from(directory));
        let started = CreateProcessWithTokenW(
            primary,
            LOGON_WITH_PROFILE,
            &exe,
            Some(PWSTR(command_line.as_mut_ptr())),
            PROCESS_CREATION_FLAGS(0),
            None,
            if directory.is_empty() { PCWSTR::null() } else { PCWSTR(directory.as_ptr()) },
            &startup,
            &mut info,
        )
        .is_ok();
        let _ = CloseHandle(primary);
        if started {
            let _ = CloseHandle(info.hThread);
            let _ = CloseHandle(info.hProcess);
        }
        started
    }
}

/// The desktop's Shell.Application (IShellDispatch2), from the shell window of the desktop - Explorer's.
fn desktop_shell() -> Option<IShellDispatch2> {
    // SAFETY: COM calls on the caller's apartment; every interface is reference counted and released on drop.
    unsafe {
        let windows: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_ALL).ok()?;
        let location = VARIANT::from(0i32); // CSIDL_DESKTOP
        let root = VARIANT::default();
        let mut hwnd = 0i32;
        let desktop: IDispatch =
            windows.FindWindowSW(&location, &root, SWC_DESKTOP, &mut hwnd, SWFO_NEEDDISPATCH).ok()?;
        let provider: IServiceProvider = desktop.cast().ok()?;
        let browser: IShellBrowser = provider.QueryService(&SID_STopLevelBrowser).ok()?;
        let view = browser.QueryActiveShellView().ok()?;
        let folder_view: IShellFolderViewDual = view.GetItemObject(SVGIO_BACKGROUND).ok()?;
        folder_view.Application().ok()?.cast().ok()
    }
}

/// A command line argument as the program reads it back (CommandLineToArgvW's rules): in quotes when it has a space or
/// a quote, with backslashes before a quote - or before the closing one - doubled.
pub fn quote(argument: &str) -> String {
    if !argument.is_empty() && !argument.chars().any(|c| c.is_whitespace() || c == '"') {
        return argument.to_string();
    }
    let mut text = String::from("\"");
    let mut slashes = 0;
    for c in argument.chars() {
        if c == '\\' {
            slashes += 1;
            continue;
        }
        if c == '"' {
            text.push_str(&"\\".repeat(slashes * 2 + 1));
        } else {
            text.push_str(&"\\".repeat(slashes));
        }
        text.push(c);
        slashes = 0;
    }
    text.push_str(&"\\".repeat(slashes * 2));
    text.push('"');
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_arguments_stay_as_they_are() {
        assert_eq!(quote(r"C:\Sites\shop"), r"C:\Sites\shop");
        assert_eq!(quote("-nosplash"), "-nosplash");
    }

    #[test]
    fn arguments_with_spaces_or_quotes_are_quoted_as_windows_reads_them_back() {
        assert_eq!(quote(""), "\"\"");
        assert_eq!(quote(r"C:\My Sites\shop"), r#""C:\My Sites\shop""#);
        // A trailing backslash would escape the closing quote: doubled.
        assert_eq!(quote(r"C:\My Sites\"), r#""C:\My Sites\\""#);
        assert_eq!(quote(r#"say "hi""#), r#""say \"hi\"""#);
        assert_eq!(quote(r#"a\"b c"#), r#""a\\\"b c""#);
    }

    // Starts Notepad through Explorer: a program on the desktop, so not in a normal test run.
    #[test]
    #[ignore = "starts Notepad on the desktop"]
    fn starts_a_program_through_the_desktop_shell() {
        assert!(start_unelevated(Path::new(r"C:\Windows\System32\notepad.exe"), &[], None));
    }
}
