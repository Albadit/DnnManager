//! Which programs DNN Manager - running as Administrator - may start with its rights: only one that nobody but
//! administrators can change, looked up on the computer's PATH, never the user's. Not elevated (the tests), there is no
//! such boundary, and any program goes.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use dnnm_infrastructure::machine_path::{self, Found};
use dnnm_infrastructure::trust;
use windows::Win32::UI::Shell::FOLDERID_ProgramFiles;

use crate::win::known_folder;

/// DNN Manager runs with administrator rights - what it starts runs with them too.
pub fn is_elevated() -> bool {
    static ELEVATED: OnceLock<bool> = OnceLock::new();
    *ELEVATED.get_or_init(dnnm_infrastructure::windows_security::is_elevated)
}

/// A program DNN Manager may start with its rights: `path`, the file's own path with every link, junction and short
/// name resolved - or None, with `refused` naming a copy that was found but not trusted and `reason` saying why.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Resolved {
    pub path: Option<PathBuf>,
    pub refused: Option<String>,
    pub reason: Option<String>,
}

impl Resolved {
    /// Why it isn't started, as a sentence for the user - also when it isn't there at all.
    pub fn problem(&self, name: &str) -> String {
        match &self.refused {
            None => format!("{name} isn't installed (or not on the computer's PATH)."),
            Some(refused) => trust::not_started(refused, self.reason.as_deref().unwrap_or_default()),
        }
    }

    fn refused(file: impl Into<String>, reason: &str) -> Self {
        Self { path: None, refused: Some(file.into()), reason: Some(reason.into()) }
    }
}

/// The program `name` (`docker`, `winget`, or a full path) as it may be started with DNN Manager's rights: a full path
/// is checked as it is, a bare name looked up on the computer's PATH - its first copy that only administrators can
/// change. Not elevated, there is no boundary: the name itself.
pub fn resolve(name: &str) -> Resolved {
    if !is_elevated() {
        return Resolved { path: Some(PathBuf::from(name)), ..Default::default() };
    }
    if Path::new(name).is_absolute() {
        return check(Path::new(name));
    }
    if name.eq_ignore_ascii_case("winget") || name.eq_ignore_ascii_case("winget.exe") {
        return winget();
    }
    match machine_path::find(name) {
        Found::Path(path) => Resolved { path: Some(path), ..Default::default() },
        Found::Refused { copy, reason } => Resolved::refused(copy, reason),
        Found::Missing => Resolved::default(),
    }
}

/// `file` checked: its own path when only administrators can change it.
fn check(file: &Path) -> Resolved {
    match trust::check(file) {
        Ok(path) => Resolved { path: Some(path), ..Default::default() },
        Err(reason) => Resolved::refused(file.display().to_string(), reason),
    }
}

pub(crate) fn is_reparse_point(meta: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

// winget is the App Installer package's: in the user's WindowsApps it is a link anyone of theirs could change; in
// Program Files\WindowsApps it is TrustedInstaller's.
fn winget() -> Resolved {
    if let Some(program_files) = known_folder(&FOLDERID_ProgramFiles)
        && let Ok(entries) = std::fs::read_dir(program_files.join("WindowsApps"))
    {
        let mut candidates: Vec<PathBuf> = entries
            .flatten()
            .filter(|e| {
                let name = e.file_name().to_string_lossy().to_ascii_lowercase();
                name.starts_with("microsoft.desktopappinstaller_")
                    && (name.ends_with("_x64__8wekyb3d8bbwe") || name.ends_with("_neutral__8wekyb3d8bbwe"))
            })
            .map(|e| e.path().join("winget.exe"))
            .filter(|p| p.is_file())
            .collect();
        candidates.sort_by_key(|p| std::cmp::Reverse(p.display().to_string().to_ascii_lowercase()));
        if let Some(found) = candidates.iter().map(|p| check(p)).find(|r| r.path.is_some()) {
            return found;
        }
    }
    Resolved::refused(
        "winget (the App Installer)",
        "no copy of it only administrators can change was found in Program Files\\WindowsApps.",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_why_a_program_isnt_started() {
        assert_eq!(Resolved::default().problem("docker"), "docker isn't installed (or not on the computer's PATH).");
        let refused = Resolved::refused(r"C:\Users\x\docker.exe", "it can't be opened to check it.");
        assert_eq!(
            refused.problem("docker"),
            r"DNN Manager doesn't start C:\Users\x\docker.exe as Administrator: it can't be opened to check it. Install it for all users (in Program Files) - DNN Manager uses that copy."
        );
    }
}
