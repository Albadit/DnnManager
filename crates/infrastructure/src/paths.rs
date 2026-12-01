//! Where DNN Manager keeps its files: `Documents\DnnManager` (`AppDataPaths`), shared with the WPF app.

use std::path::{Path, PathBuf};

/// `Documents\DnnManager` - the Documents folder Windows knows, also when it is moved (OneDrive, another drive); on
/// macOS and Linux `~/Documents/DnnManager`.
pub fn app_data_directory() -> PathBuf {
    documents_folder().unwrap_or_else(|| documents_in(home_folder().as_deref())).join("DnnManager")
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
}
