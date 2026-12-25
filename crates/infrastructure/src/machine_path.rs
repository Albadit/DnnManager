//! Finding a program on the computer's PATH - the one lookup for what DNN Manager starts as Administrator. The PATH, the
//! folders and the variables in it come from Windows and the computer's own settings (HKLM), which only administrators
//! change: never from the user's environment, where any program of theirs could put a folder in front.

use std::path::{Path, PathBuf};

use crate::trust;

/// Windows' own folders, from Windows itself rather than the user's environment.
#[derive(Debug, Clone, Default)]
pub struct SystemFolders {
    pub windows: String,
    pub system: String,
    pub program_files: String,
    pub program_files_x86: String,
    pub common_program_files: String,
    pub common_program_files_x86: String,
    pub program_data: String,
}

impl SystemFolders {
    /// The variables naming those folders; the ones that aren't known are left out.
    pub fn variables(&self) -> Vec<(&'static str, String)> {
        let drive = self.windows.split('\\').next().unwrap_or_default().to_string();
        let command = if self.system.is_empty() { String::new() } else { format!(r"{}\cmd.exe", self.system) };
        let mut variables = vec![
            ("SystemRoot", self.windows.clone()),
            ("windir", self.windows.clone()),
            ("SystemDrive", drive),
            ("ComSpec", command),
            ("ProgramFiles", self.program_files.clone()),
            ("ProgramW6432", self.program_files.clone()),
            ("ProgramFiles(x86)", self.program_files_x86.clone()),
            ("CommonProgramFiles", self.common_program_files.clone()),
            ("CommonProgramW6432", self.common_program_files.clone()),
            ("CommonProgramFiles(x86)", self.common_program_files_x86.clone()),
            ("ProgramData", self.program_data.clone()),
            ("ALLUSERSPROFILE", self.program_data.clone()),
        ];
        variables.retain(|(_, folder)| !folder.is_empty());
        variables
    }
}

/// A program looked up by its name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Found {
    /// The first copy only administrators can change: its own path, links resolved.
    Path(PathBuf),
    /// A copy that is there but isn't trusted, and why ([`trust::not_started`]).
    Refused {
        copy: String,
        reason: &'static str,
    },
    Missing,
}

/// `name` (`docker`, `dotnet.exe`) as it may be started with administrator rights: the first copy on the computer's PATH
/// that only administrators can change - or why there is none.
pub fn find(name: &str) -> Found {
    let mut refused = None;
    for candidate in on_machine_path(name) {
        match trust::check(&candidate) {
            Ok(path) => return Found::Path(path),
            Err(reason) => {
                refused.get_or_insert(Found::Refused { copy: candidate.display().to_string(), reason });
            }
        }
    }
    // Only on the user's own PATH (installed for this account): there, but never started - said as such.
    refused.unwrap_or_else(|| match on_user_path(name) {
        Some(own) => Found::Refused { copy: own.display().to_string(), reason: trust::FOR_THIS_ACCOUNT_ONLY },
        None => Found::Missing,
    })
}

/// Where `name` is on the computer's PATH (with PATHEXT's extensions when it has none) - every copy, in PATH's order.
pub fn on_machine_path(name: &str) -> Vec<PathBuf> {
    copies(&machine_path(), name, &machine_path_ext())
}

// The first copy of `name` on the user's own PATH - only to name it in a message; never started.
fn on_user_path(name: &str) -> Option<PathBuf> {
    let path = user_value("Path")?;
    let folders: Vec<String> =
        entries(&path).map(|entry| fill_in(entry, &|name| std::env::var(name).ok()).unwrap_or_default()).collect();
    copies(&folders, name, &machine_path_ext()).into_iter().next()
}

/// The files `name` can be in `folders`. A folder that isn't a full path would depend on the current folder: left out.
fn copies(folders: &[String], name: &str, extensions: &[String]) -> Vec<PathBuf> {
    let as_named = [String::new()];
    let extensions = if Path::new(name).extension().is_some() { &as_named } else { extensions };
    folders
        .iter()
        .flat_map(|folder| extensions.iter().map(move |ext| Path::new(folder).join(format!("{name}{ext}"))))
        .filter(|candidate| candidate.is_absolute() && candidate.is_file())
        .collect()
}

/// The computer's PATH, from the registry: its folders, their %variables% filled in with the folders of Windows and
/// Program Files and the computer's own variables - never the user's. A folder with a variable that can't be filled in
/// so is left out.
pub fn machine_path() -> Vec<String> {
    path_from(&machine_value("Path").unwrap_or_default(), &system_folders(), &machine_value)
}

/// The computer's PATHEXT.
pub fn machine_path_ext() -> Vec<String> {
    let value = machine_value("PATHEXT").and_then(|value| expand(&value, &system_folders(), &machine_value, 0));
    let extensions: Vec<String> = entries(&value.unwrap_or_default()).map(str::to_string).collect();
    if extensions.is_empty() { [".COM", ".EXE", ".BAT", ".CMD"].map(String::from).to_vec() } else { extensions }
}

fn entries(list: &str) -> impl Iterator<Item = &str> {
    list.split(';').map(str::trim).filter(|entry| !entry.is_empty())
}

fn path_from(path: &str, folders: &SystemFolders, machine: &dyn Fn(&str) -> Option<String>) -> Vec<String> {
    entries(path).filter_map(|entry| expand(entry, folders, machine, 0)).collect()
}

/// `value` with its %variables% filled in from `folders` or `machine` (the computer's own variables, whose own variables
/// are filled in too, three deep); None when one is neither.
fn expand(
    value: &str,
    folders: &SystemFolders,
    machine: &dyn Fn(&str) -> Option<String>,
    depth: u32,
) -> Option<String> {
    let known = folders.variables();
    fill_in(value, &|name| match known.iter().find(|(known, _)| known.eq_ignore_ascii_case(name)) {
        Some((_, folder)) => Some(folder.clone()),
        None if depth < 3 => machine(name).and_then(|inner| expand(&inner, folders, machine, depth + 1)),
        None => None,
    })
}

/// `value` with each `%name%` replaced by what `lookup` says - None when it knows one of them not. A `%` that isn't part
/// of a pair stays.
fn fill_in(value: &str, lookup: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    let mut filled = String::new();
    let mut rest = value;
    while let Some(start) = rest.find('%') {
        let after = &rest[start + 1..];
        match after.find('%') {
            Some(end) if end > 0 && !after[..end].contains(';') => {
                filled.push_str(&rest[..start]);
                filled.push_str(&lookup(&after[..end])?);
                rest = &after[end + 1..];
            }
            _ => {
                filled.push_str(&rest[..=start]);
                rest = after;
            }
        }
    }
    filled.push_str(rest);
    Some(filled)
}

/// Windows' own folders. Where Windows doesn't say its own, the usual places - never what the user's environment says.
#[cfg(windows)]
pub fn system_folders() -> SystemFolders {
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{
        FOLDERID_ProgramData, FOLDERID_ProgramFiles, FOLDERID_ProgramFilesCommon, FOLDERID_ProgramFilesCommonX86,
        FOLDERID_ProgramFilesX86, FOLDERID_System, FOLDERID_Windows, KF_FLAG_DEFAULT, SHGetKnownFolderPath,
    };
    let known = |id| {
        // SAFETY: SHGetKnownFolderPath returns a NUL-terminated string Windows allocated; it is copied, then freed.
        unsafe {
            let path = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
            let text = path.to_string().ok();
            CoTaskMemFree(Some(path.0 as *const _));
            text.filter(|text| !text.is_empty())
        }
    };
    let windows = known(&FOLDERID_Windows).unwrap_or_else(|| r"C:\Windows".into());
    SystemFolders {
        system: known(&FOLDERID_System).unwrap_or_else(|| format!(r"{windows}\System32")),
        windows,
        program_files: known(&FOLDERID_ProgramFiles).unwrap_or_default(),
        program_files_x86: known(&FOLDERID_ProgramFilesX86).unwrap_or_default(),
        common_program_files: known(&FOLDERID_ProgramFilesCommon).unwrap_or_default(),
        common_program_files_x86: known(&FOLDERID_ProgramFilesCommonX86).unwrap_or_default(),
        program_data: known(&FOLDERID_ProgramData).unwrap_or_else(|| r"C:\ProgramData".into()),
    }
}

#[cfg(not(windows))]
pub fn system_folders() -> SystemFolders {
    SystemFolders::default()
}

/// A variable of the computer's (HKLM), as written.
fn machine_value(name: &str) -> Option<String> {
    environment_value(Hive::Machine, name)
}

/// A variable of the user's (HKCU), as written - only to name a copy in a message.
fn user_value(name: &str) -> Option<String> {
    environment_value(Hive::User, name)
}

enum Hive {
    Machine,
    User,
}

/// An environment variable as the registry has it - its %variables% not filled in from anyone's environment.
#[cfg(windows)]
fn environment_value(hive: Hive, name: &str) -> Option<String> {
    use windows::Win32::System::Registry::{
        HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_NOEXPAND, RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ, RegGetValueW,
    };
    use windows::core::HSTRING;
    let (root, key) = match hive {
        Hive::Machine => (HKEY_LOCAL_MACHINE, r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment"),
        Hive::User => (HKEY_CURRENT_USER, "Environment"),
    };
    let (key, name) = (HSTRING::from(key), HSTRING::from(name));
    let flags = RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ | RRF_NOEXPAND;
    // SAFETY: the first call asks for the size in bytes; the second gets a buffer of that size, and is told so.
    unsafe {
        let mut size = 0u32;
        RegGetValueW(root, &key, &name, flags, None, None, Some(&mut size)).ok().ok()?;
        let mut buffer = vec![0u16; (size as usize).div_ceil(2) + 1];
        let mut size = (buffer.len() * 2) as u32;
        RegGetValueW(root, &key, &name, flags, None, Some(buffer.as_mut_ptr().cast()), Some(&mut size)).ok().ok()?;
        let length = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
        Some(String::from_utf16_lossy(&buffer[..length]))
    }
}

/// Only Windows has a registry.
#[cfg(not(windows))]
fn environment_value(hive: Hive, _name: &str) -> Option<String> {
    match hive {
        Hive::Machine | Hive::User => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folders() -> SystemFolders {
        SystemFolders {
            windows: r"C:\Windows".into(),
            system: r"C:\Windows\system32".into(),
            program_files: r"C:\Program Files".into(),
            ..Default::default()
        }
    }

    #[test]
    fn the_path_takes_only_windows_folders_and_the_computers_variables() {
        let machine = |name: &str| match name {
            "JAVA_HOME" => Some(r"%ProgramFiles%\Java".to_string()),
            "LOOP" => Some("%LOOP%".to_string()),
            _ => None,
        };
        let path = path_from(
            r"%systemroot%\system32; %JAVA_HOME%\bin;%USERPROFILE%\bin;;C:\Tools;%LOOP%;%ProgramData%\x;C:\100%",
            &folders(),
            &machine,
        );
        // Left out: the user's own, one that never ends, and a folder Windows didn't name.
        assert_eq!(path, [r"C:\Windows\system32", r"C:\Program Files\Java\bin", r"C:\Tools", r"C:\100%"]);
    }

    #[test]
    fn a_percent_sign_on_its_own_stays() {
        let expanded = |value: &str| expand(value, &folders(), &|_| None, 0);
        assert_eq!(expanded("100%").as_deref(), Some("100%"));
        assert_eq!(expanded("50%;60%").as_deref(), Some("50%;60%"), "no variable across two entries");
        assert_eq!(expanded("%%").as_deref(), Some("%%"));
    }

    #[test]
    fn finds_every_copy_in_paths_order_and_only_in_full_paths() {
        let dir = tempfile::tempdir().unwrap();
        let (one, two) = (dir.path().join("one"), dir.path().join("two"));
        for (folder, file) in [(&one, "tool.cmd"), (&two, "tool.exe"), (&two, "tool.cmd")] {
            std::fs::create_dir_all(folder).unwrap();
            std::fs::write(folder.join(file), b"x").unwrap();
        }
        let path = [".", "src", one.to_str().unwrap(), two.to_str().unwrap()].map(String::from);
        let extensions = [".exe", ".cmd"].map(String::from);
        assert_eq!(
            copies(&path, "tool", &extensions),
            [one.join("tool.cmd"), two.join("tool.exe"), two.join("tool.cmd")]
        );
        assert_eq!(copies(&path, "tool.exe", &extensions), [two.join("tool.exe")]);
        assert!(copies(&[String::from("src")], "lib.rs", &extensions).is_empty(), "not from the current folder");
    }

    #[cfg(windows)]
    #[test]
    fn finds_windows_own_programs_on_the_computers_path() {
        let folders = system_folders();
        assert!(machine_path().iter().any(|f| f.trim_end_matches('\\').eq_ignore_ascii_case(&folders.system)));
        assert!(machine_path_ext().iter().any(|ext| ext.eq_ignore_ascii_case(".exe")));
        let Found::Path(cmd) = find("cmd") else { panic!("{:?}", find("cmd")) };
        assert!(cmd.display().to_string().eq_ignore_ascii_case(&format!(r"{}\cmd.exe", folders.system)));
        assert_eq!(find("dnnm-no-such-program"), Found::Missing);
    }
}
