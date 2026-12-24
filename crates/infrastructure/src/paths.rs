//! Where DNN Manager keeps its files: `Documents\DnnManager` (`AppDataPaths`), shared with the WPF app.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// A file of appcmd's site XML: the app shows those sites instead of IIS's, and Start / Stop change only its copy.
pub const FIXTURE: &str = "DNNMANAGER_GPUI_FIXTURE";
/// With [`FIXTURE`] only: a folder of its own for the settings, logs and backups, so trying the window doesn't change
/// the user's. Alone it does nothing - an elevated DNN Manager never takes its folder from the environment.
pub const STAND_IN_DATA: &str = "DNNMANAGER_GPUI_DATA";

/// `Documents\DnnManager` - the Documents folder Windows knows, also when it is moved (OneDrive, another drive); on
/// macOS and Linux `~/Documents/DnnManager`.
pub fn app_data_directory() -> PathBuf {
    if let Some(folder) = stand_in_data(std::env::var_os(FIXTURE), std::env::var_os(STAND_IN_DATA)) {
        return folder;
    }
    documents_folder().unwrap_or_else(|| documents_in(home_folder().as_deref())).join("DnnManager")
}

fn stand_in_data(fixture: Option<OsString>, data: Option<OsString>) -> Option<PathBuf> {
    fixture?;
    data.map(PathBuf::from).filter(|d| d.is_absolute())
}

/// `dnnmanager.db`: settings, workspace, project records, keep warm and the saved DNN versions.
pub fn database_file() -> PathBuf {
    app_data_directory().join("dnnmanager.db")
}

/// The user's home folder: USERPROFILE on Windows, HOME on macOS and Linux - None when unset or empty.
fn home_folder() -> Option<PathBuf> {
    let name = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    std::env::var_os(name).filter(|h| !h.is_empty()).map(PathBuf::from)
}

/// `<home>/Documents`. Never a relative path: an app started from the Finder or a desktop launcher has `/` as its
/// working folder, where `./Documents` can't be made ("Read-only file system") - without a home the temp folder is
/// the last resort.
fn documents_in(home: Option<&Path>) -> PathBuf {
    home.map_or_else(std::env::temp_dir, Path::to_path_buf).join("Documents")
}

#[cfg(windows)]
fn documents_folder() -> Option<PathBuf> {
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{FOLDERID_Documents, KF_FLAG_DEFAULT, SHGetKnownFolderPath};
    // SAFETY: SHGetKnownFolderPath returns a NUL-terminated string Windows allocated; it is copied, then freed.
    unsafe {
        let path = SHGetKnownFolderPath(&FOLDERID_Documents, KF_FLAG_DEFAULT, None).ok()?;
        let text = path.to_string().ok();
        CoTaskMemFree(Some(path.0 as *const _));
        text.map(PathBuf::from)
    }
}

#[cfg(not(windows))]
fn documents_folder() -> Option<PathBuf> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn documents_is_in_the_home_folder_and_never_relative() {
        let home = std::env::temp_dir().join("someone");
        assert_eq!(documents_in(Some(&home)), home.join("Documents"));
        assert!(documents_in(None).is_absolute(), "no home: the temp folder, not ./Documents");
        assert!(app_data_directory().is_absolute(), "{}", app_data_directory().display());
    }

    #[test]
    fn only_the_stand_in_iis_can_have_a_data_folder_of_its_own() {
        let folder = std::env::temp_dir().join("dnnm-ui");
        let fixture = Some(OsString::from("sites.xml"));
        assert_eq!(stand_in_data(fixture.clone(), Some(folder.clone().into())), Some(folder.clone()));
        assert_eq!(stand_in_data(None, Some(folder.into())), None, "the real DNN Manager keeps its folder");
        assert_eq!(stand_in_data(fixture.clone(), Some("relative".into())), None);
        assert_eq!(stand_in_data(fixture, None), None);
    }
}
