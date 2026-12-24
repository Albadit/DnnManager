//! The user's desktop, for the window: opening a folder or an address, asking for a file, and the few Windows things
//! GPUI doesn't do.

use std::path::{Path, PathBuf};

pub use dnnm_infrastructure::local_time::{from_round_trip, hms, short_date_time};
pub use dnnm_infrastructure::shell::{open_folder, open_url};
pub use dnnm_system::motion::system_animations;
#[cfg(windows)]
pub use dnnm_system::{file_picker, move_pointer};

/// The user's Documents folder - where a file dialog starts.
pub fn documents_folder() -> PathBuf {
    let data = crate::app_data::app_data_directory();
    data.parent().map(Path::to_path_buf).unwrap_or(data)
}

/// Opens one of DNN Manager's own folders - made first when nothing has needed it yet.
pub fn open_own_folder(folder: &Path) -> Result<(), String> {
    std::fs::create_dir_all(folder).map_err(|e| format!("{} couldn't be made: {e}", folder.display()))?;
    open_folder(folder)
}

/// A small text file the user chose, without its byte order mark; `too_big` is the error for one over `max` bytes.
pub fn read_text_file(file: &Path, max: u64, too_big: &str) -> Result<String, String> {
    if std::fs::metadata(file).map_err(|e| e.to_string())?.len() > max {
        return Err(too_big.into());
    }
    let bytes = std::fs::read(file).map_err(|e| e.to_string())?;
    Ok(String::from_utf8_lossy(&bytes).trim_start_matches('\u{feff}').to_string())
}

pub fn write_text_file(file: &Path, text: &str) -> Result<(), String> {
    std::fs::write(file, text).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_chosen_file_without_its_mark_and_refuses_a_big_one() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("path.json");
        write_text_file(&file, "\u{feff}{}").unwrap();
        assert_eq!(read_text_file(&file, 100, "big").unwrap(), "{}");
        assert_eq!(read_text_file(&file, 4, "big").unwrap_err(), "big");
        assert!(read_text_file(&dir.path().join("none"), 4, "big").is_err());
    }
}
