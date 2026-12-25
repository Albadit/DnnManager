//! Starting docker, sqlcmd's SqlLocalDB, dotnet and SqlPackage as the C# does: DNN Manager runs as Administrator, so a
//! program is only started from a copy that nobody but administrators can change - a bare name looked up on the
//! computer's PATH, never the user's - with an argument list (never a shell), without a window, in an environment with
//! the variables that make programs load other code dropped, and ended with its child processes on a cancel or when its
//! time is up.
//!
//! Not elevated (the tests), there is no such boundary, and any program goes - as in the C#.
//!
//! Deviation: the C# runs docker as the signed-in user when its only copy is one installed for this account
//! (`UserProcess`); this port refuses that copy with the C#'s message instead. Programs are also not put in one job
//! for the whole of DNN Manager: each run has a job of its own, which ends it (and what it started) on a cancel, when
//! its time is up, and when DNN Manager ends while it runs.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use dnnm_application::operation::{CANCELLED, CancelToken};
pub use dnnm_infrastructure::machine_path::Found as Resolved;
use dnnm_infrastructure::machine_path::{find, machine_path, machine_path_ext, system_folders};
use dnnm_infrastructure::trust;

/// What a program wrote and how it ended (`ProcessResult`); exit code -1 when it couldn't be started or its time was up.
#[derive(Debug, Clone, Default)]
pub struct ProcessResult {
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
}

impl ProcessResult {
    pub fn success(&self) -> bool {
        self.exit_code == 0
    }

    fn failed(stderr: String) -> Self {
        Self { exit_code: -1, stdout: String::new(), stderr }
    }
}

/// What goes to a program's standard input.
pub enum Input<'a> {
    None,
    Text(&'a str),
    Bytes(&'a mut (dyn Read + Send)),
}

/// One run of a program (`ProcessRunner.RunAsync`'s parameters).
pub struct Run<'a> {
    pub program: &'a str,
    pub args: Vec<String>,
    /// Set after the environment is made safe - the only way a secret (SQLCMDPASSWORD) reaches a program.
    pub env: Vec<(String, String)>,
    pub input: Input<'a>,
    /// The standard output as it is (bytes, e.g. a file) - instead of [`ProcessResult::stdout`].
    pub output: Option<&'a mut (dyn Write + Send)>,
    /// Called with each stdout / stderr line as it arrives.
    pub on_output: Option<&'a (dyn Fn(&str) + Sync)>,
    /// Ended, with what it started, when it runs longer: a failed run (exit code -1).
    pub timeout: Option<Duration>,
    pub cancel: Option<&'a CancelToken>,
    /// SqlLocalDB starts the LocalDB instance sites use: what it starts outlives it.
    pub keep_children: bool,
}

impl<'a> Run<'a> {
    pub fn new(program: &'a str, args: &[&str]) -> Self {
        Self {
            program,
            args: args.iter().map(|a| a.to_string()).collect(),
            env: Vec::new(),
            input: Input::None,
            output: None,
            on_output: None,
            timeout: None,
            cancel: None,
            keep_children: false,
        }
    }

    pub fn cancel(mut self, cancel: &'a CancelToken) -> Self {
        self.cancel = Some(cancel);
        self
    }

    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = Some(timeout);
        self
    }

    pub fn env(mut self, name: &str, value: &str) -> Self {
        self.env.push((name.into(), value.into()));
        self
    }

    pub fn stdin_text(mut self, text: &'a str) -> Self {
        self.input = Input::Text(text);
        self
    }

    /// Runs it. Err only for a cancel ("Cancelled."); a program that can't be started is a failed result, as in the C#.
    pub fn run(self) -> Result<ProcessResult, String> {
        run(self)
    }
}

fn run(mut r: Run<'_>) -> Result<ProcessResult, String> {
    let program = match resolve(r.program) {
        Resolved::Path(path) => path,
        Resolved::Refused { copy, reason } => {
            return Ok(ProcessResult::failed(trust::not_started(&copy, reason)));
        }
        Resolved::Missing => {
            return Ok(ProcessResult::failed(format!(
                "Could not start '{}': it isn't installed (or not on PATH).",
                r.program
            )));
        }
    };
    let mut command = Command::new(&program);
    command.args(&r.args).stdout(Stdio::piped()).stderr(Stdio::piped());
    command.stdin(if matches!(r.input, Input::None) { Stdio::null() } else { Stdio::piped() });
    if is_elevated() {
        for (name, value) in
            harden(std::env::vars_os().filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?))))
        {
            match value {
                Some(value) => command.env(name, value),
                None => command.env_remove(name),
            };
        }
    }
    for (name, value) in &r.env {
        command.env(name, value);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(e) => return Ok(ProcessResult::failed(format!("Could not start '{}': {e}", r.program))),
    };
    let job = job::Job::for_child(&child, !r.keep_children);

    let stdout = child.stdout.take().expect("piped");
    let stderr = child.stderr.take().expect("piped");
    let stdin = child.stdin.take();
    let on_output = r.on_output;
    let started = Instant::now();
    let mut outcome = Ok(());
    let (out_text, err_text) = std::thread::scope(|scope| {
        let input = std::mem::replace(&mut r.input, Input::None);
        if let Some(mut stdin) = stdin {
            scope.spawn(move || {
                let _ = match input {
                    Input::Text(text) => stdin.write_all(text.as_bytes()),
                    Input::Bytes(reader) => std::io::copy(reader, &mut stdin).map(|_| ()),
                    Input::None => Ok(()),
                };
                // Dropped: closed, so the program sees the end of its input.
            });
        }
        let output = r.output.take();
        let out = scope.spawn(move || match output {
            Some(writer) => {
                let mut stdout = stdout;
                let _ = std::io::copy(&mut stdout, writer);
                String::new()
            }
            None => read_lines(stdout, on_output),
        });
        let err = scope.spawn(move || read_lines(stderr, on_output));

        loop {
            match child.try_wait() {
                Ok(Some(_)) => break,
                Ok(None) => {}
                Err(_) => break,
            }
            if r.cancel.is_some_and(CancelToken::is_cancelled) {
                outcome = Err(CANCELLED.to_string());
            } else if r.timeout.is_some_and(|t| started.elapsed() > t) {
                outcome = Err(format!(
                    "'{}' didn't finish within {} seconds.",
                    r.program,
                    r.timeout.map_or(0, |t| t.as_secs_f64().round() as u64)
                ));
            }
            if outcome.is_err() {
                // The whole tree: docker starts helpers, which would otherwise keep the pipes (and the wait) open.
                job.terminate();
                let _ = child.kill();
                let _ = child.wait();
                break;
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        (out.join().unwrap_or_default(), err.join().unwrap_or_default())
    });
    let code = child.wait().ok().and_then(|s| s.code()).unwrap_or(-1);
    drop(job);
    match outcome {
        Ok(()) => Ok(ProcessResult { exit_code: code, stdout: out_text, stderr: err_text }),
        Err(e) if e == CANCELLED => Err(e),
        Err(timed_out) => Ok(ProcessResult { exit_code: -1, stdout: out_text, stderr: timed_out }),
    }
}

fn read_lines(stream: impl Read, on_output: Option<&(dyn Fn(&str) + Sync)>) -> String {
    let mut text = String::new();
    let mut reader = BufReader::new(stream);
    let mut line = Vec::new();
    while reader.read_until(b'\n', &mut line).unwrap_or(0) > 0 {
        let decoded = String::from_utf8_lossy(&line);
        let trimmed = decoded.trim_end_matches(['\r', '\n']);
        if let Some(callback) = on_output {
            callback(trimmed);
        }
        text.push_str(trimmed);
        text.push_str("\r\n");
        line.clear();
    }
    text
}

/// DNN Manager runs with administrator rights - what it starts runs with them too.
pub fn is_elevated() -> bool {
    dnnm_infrastructure::windows_security::is_elevated()
}

// ─── Which copy may be started (TrustedPrograms) ───────────────────────────

/// `name` (`docker`, `dotnet`, or a full path) as it may be started: a full path is checked as it is, a bare name
/// looked up on the computer's PATH - its first copy only administrators can change. Not elevated: the name itself.
pub fn resolve(name: &str) -> Resolved {
    if !is_elevated() {
        return Resolved::Path(PathBuf::from(name));
    }
    if Path::new(name).is_absolute() {
        return check(Path::new(name));
    }
    find(name)
}

fn check(file: &Path) -> Resolved {
    // Not there at all: missing - not "can't be opened to check it", which said the wrong thing when run as
    // Administrator (as on CI's runners) and never reached "isn't installed".
    if !file.exists() {
        return Resolved::Missing;
    }
    match trust::check(file) {
        Ok(path) => Resolved::Path(path),
        Err(reason) => Resolved::Refused { copy: file.display().to_string(), reason },
    }
}

// ─── The environment of a program started elevated (ChildEnvironment) ──────

// .NET's runtime, host and SDK settings (startup hooks, profilers, diagnostic ports), NuGet's, docker's and sqlcmd's.
const DROPPED_PREFIXES: [&str; 7] = ["DOTNET_", "COMPlus_", "COR_", "CORECLR_", "NUGET_", "DOCKER_", "SQLCMD"];

/// What to change in `environment` (name → Some(value) to set, None to remove) so a program started with
/// administrator rights loads no code the user's environment points it at (`ChildEnvironment.Harden`).
pub fn harden(environment: impl Iterator<Item = (String, String)>) -> Vec<(String, Option<String>)> {
    let mut changes: Vec<(String, Option<String>)> = environment
        .filter(|(name, _)| {
            DROPPED_PREFIXES.iter().any(|p| name.len() >= p.len() && name[..p.len()].eq_ignore_ascii_case(p))
        })
        .map(|(name, _)| (name, None))
        .collect();
    for (name, folder) in system_folders().variables() {
        changes.push((name.to_string(), Some(folder)));
    }
    changes.push(("PATH".into(), Some(machine_path().join(";"))));
    changes.push(("PATHEXT".into(), Some(machine_path_ext().join(";"))));
    changes.push(("DOTNET_EnableDiagnostics".into(), Some("0".into())));
    let docker_config =
        crate::dirs::docker_config().unwrap_or_else(|_| system32_dir().join("config").join("DnnManager-docker"));
    changes.push(("DOCKER_CONFIG".into(), Some(docker_config.display().to_string())));
    changes
}

fn system32_dir() -> PathBuf {
    known_folders::windows().join("System32")
}

/// Windows' own folders, from Windows rather than the user's environment.
pub mod known_folders {
    use std::path::PathBuf;

    #[cfg(windows)]
    fn known(id: &windows::core::GUID) -> Option<PathBuf> {
        use windows::Win32::System::Com::CoTaskMemFree;
        use windows::Win32::UI::Shell::{KF_FLAG_DEFAULT, SHGetKnownFolderPath};
        unsafe {
            let path = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
            let text = path.to_string().ok();
            CoTaskMemFree(Some(path.0 as *const _));
            text.map(PathBuf::from)
        }
    }

    #[cfg(windows)]
    pub fn windows() -> PathBuf {
        known(&windows::Win32::UI::Shell::FOLDERID_Windows).unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
    }
    #[cfg(windows)]
    pub fn program_files() -> String {
        known(&windows::Win32::UI::Shell::FOLDERID_ProgramFiles).map(|p| p.display().to_string()).unwrap_or_default()
    }
    #[cfg(windows)]
    pub fn program_data() -> PathBuf {
        known(&windows::Win32::UI::Shell::FOLDERID_ProgramData).unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"))
    }

    #[cfg(not(windows))]
    pub fn windows() -> PathBuf {
        PathBuf::from("/")
    }
    #[cfg(not(windows))]
    pub fn program_files() -> String {
        String::new()
    }
    #[cfg(not(windows))]
    pub fn program_data() -> PathBuf {
        std::env::temp_dir()
    }
}

/// Reading LocalDB's registry keys as written - %variables% not filled in from anyone's environment.
pub mod registry {
    #[cfg(windows)]
    fn read(root: windows::Win32::System::Registry::HKEY, key: &str, name: &str) -> Option<String> {
        use windows::Win32::System::Registry::{RRF_NOEXPAND, RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ, RegGetValueW};
        use windows::core::HSTRING;
        let (key, name) = (HSTRING::from(key), HSTRING::from(name));
        let flags = RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ | RRF_NOEXPAND;
        let mut size = 0u32;
        unsafe {
            RegGetValueW(root, &key, &name, flags, None, None, Some(&mut size)).ok().ok()?;
            let mut buffer = vec![0u16; (size as usize).div_ceil(2) + 1];
            RegGetValueW(root, &key, &name, flags, None, Some(buffer.as_mut_ptr().cast()), Some(&mut size))
                .ok()
                .ok()?;
            let length = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
            Some(String::from_utf16_lossy(&buffer[..length]))
        }
    }

    /// A string value under HKLM.
    #[cfg(windows)]
    pub fn local_machine(key: &str, name: &str) -> Option<String> {
        read(windows::Win32::System::Registry::HKEY_LOCAL_MACHINE, key, name)
    }

    /// The names of the keys under an HKLM key.
    #[cfg(windows)]
    pub fn local_machine_subkeys(key: &str) -> Vec<String> {
        use windows::Win32::System::Registry::{
            HKEY, HKEY_LOCAL_MACHINE, KEY_READ, RegCloseKey, RegEnumKeyExW, RegOpenKeyExW,
        };
        use windows::core::{HSTRING, PWSTR};
        let mut names = Vec::new();
        unsafe {
            let mut handle = HKEY::default();
            if RegOpenKeyExW(HKEY_LOCAL_MACHINE, &HSTRING::from(key), None, KEY_READ, &mut handle).is_err() {
                return names;
            }
            for index in 0.. {
                let mut buffer = [0u16; 256];
                let mut length = buffer.len() as u32;
                if RegEnumKeyExW(handle, index, Some(PWSTR(buffer.as_mut_ptr())), &mut length, None, None, None, None)
                    .is_err()
                {
                    break;
                }
                names.push(String::from_utf16_lossy(&buffer[..length as usize]));
            }
            let _ = RegCloseKey(handle);
        }
        names
    }

    #[cfg(not(windows))]
    pub fn local_machine(_key: &str, _name: &str) -> Option<String> {
        None
    }
    #[cfg(not(windows))]
    pub fn local_machine_subkeys(_key: &str) -> Vec<String> {
        Vec::new()
    }
}

/// A job object per run: ends the program and what it started on a cancel or a time-out, and - with
/// `kill_on_close` - when DNN Manager ends while it runs.
mod job {
    #[cfg(windows)]
    pub struct Job(Option<windows::Win32::Foundation::HANDLE>);

    #[cfg(windows)]
    impl Job {
        pub fn for_child(child: &std::process::Child, kill_on_close: bool) -> Self {
            use std::os::windows::io::AsRawHandle;
            use windows::Win32::Foundation::{CloseHandle, HANDLE};
            use windows::Win32::System::JobObjects::{
                AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
                JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation, SetInformationJobObject,
            };
            unsafe {
                let Ok(job) = CreateJobObjectW(None, None) else { return Self(None) };
                if kill_on_close {
                    let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
                    info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                    let _ = SetInformationJobObject(
                        job,
                        JobObjectExtendedLimitInformation,
                        (&info as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                        size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                    );
                }
                if AssignProcessToJobObject(job, HANDLE(child.as_raw_handle())).is_err() {
                    let _ = CloseHandle(job);
                    return Self(None);
                }
                Self(Some(job))
            }
        }

        pub fn terminate(&self) {
            if let Some(job) = self.0 {
                unsafe {
                    let _ = windows::Win32::System::JobObjects::TerminateJobObject(job, 1);
                }
            }
        }
    }

    #[cfg(windows)]
    impl Drop for Job {
        fn drop(&mut self) {
            if let Some(job) = self.0.take() {
                unsafe {
                    let _ = windows::Win32::Foundation::CloseHandle(job);
                }
            }
        }
    }

    #[cfg(not(windows))]
    pub struct Job;

    #[cfg(not(windows))]
    impl Job {
        pub fn for_child(_child: &std::process::Child, _kill_on_close: bool) -> Self {
            Self
        }
        pub fn terminate(&self) {}
    }

    // Nothing to close off Windows; dropped like the Windows job, where dropping ends the processes it holds.
    #[cfg(not(windows))]
    impl Drop for Job {
        fn drop(&mut self) {}
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    fn cmd() -> String {
        system32_dir().join("cmd.exe").display().to_string()
    }

    #[test]
    fn runs_a_program_with_its_input_environment_and_output() {
        let r = Run::new(&cmd(), &["/c", "echo %DNNM_TEST%"]).env("DNNM_TEST", "hello").run().unwrap();
        assert!(r.success());
        assert_eq!(r.stdout.trim(), "hello");

        let more = system32_dir().join("more.com").display().to_string();
        let r = Run::new(&more, &[]).stdin_text("from stdin\r\n").run().unwrap();
        assert_eq!(r.stdout.trim(), "from stdin");
    }

    #[test]
    fn a_program_past_its_time_is_ended_and_a_cancel_is_cancelled() {
        let ping = system32_dir().join("PING.EXE").display().to_string();
        let r = Run::new(&ping, &["-n", "30", "127.0.0.1"]).timeout(Duration::from_millis(300)).run().unwrap();
        assert_eq!(r.exit_code, -1);
        assert!(r.stderr.contains("didn't finish within"), "{}", r.stderr);

        let cancel = CancelToken::new();
        cancel.cancel();
        assert_eq!(Run::new(&ping, &["-n", "30", "127.0.0.1"]).cancel(&cancel).run().unwrap_err(), CANCELLED);
    }

    #[test]
    fn a_program_that_isnt_there_is_missing_however_it_is_run() {
        // The check run as Administrator - what `resolve` does then for a full path.
        assert!(matches!(check(Path::new(r"C:\no\such\program.exe")), Resolved::Missing));
    }

    #[test]
    fn a_missing_program_is_a_failed_run() {
        let r = Run::new(r"C:\no\such\program.exe", &[]).run().unwrap();
        assert_eq!(r.exit_code, -1);
        assert!(r.stderr.contains("Could not start"));
    }

    #[test]
    fn the_hardened_environment_drops_code_loading_variables_and_uses_the_machine_path() {
        let changes = harden(
            [
                ("DOTNET_STARTUP_HOOKS".to_string(), "x".to_string()),
                ("SQLCMDPASSWORD".into(), "p".into()),
                ("HOME".into(), "h".into()),
            ]
            .into_iter(),
        );
        let get = |name: &str| changes.iter().find(|(n, _)| n == name).map(|(_, v)| v.clone());
        assert_eq!(get("DOTNET_STARTUP_HOOKS"), Some(None));
        assert_eq!(get("SQLCMDPASSWORD"), Some(None));
        assert_eq!(get("HOME"), None);
        assert_eq!(get("DOTNET_EnableDiagnostics"), Some(Some("0".into())));
        let path = get("PATH").flatten().unwrap();
        assert!(path.to_lowercase().contains(r"\windows\system32"), "{path}");
        assert!(!path.contains('%'), "{path}");
    }
}
