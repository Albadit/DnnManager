//! Which shells an Administrator terminal may start.
//!
//! Only a program that nobody but administrators can change: one in a folder the signed-in user can write to could be
//! swapped by any program they run, which would then run as Administrator. Not elevated, there is no such boundary,
//! and any program goes.

use std::path::Path;

use dnnm_infrastructure::trust;

/// `file` (a full path) as it may be started with DNN Manager's rights (`elevated`): its own path with every link
/// resolved, or why it isn't started. Not elevated, the path itself.
pub fn resolve(file: &str, elevated: bool) -> Result<String, String> {
    if !elevated {
        return Ok(file.to_string());
    }
    match trust::check(Path::new(file)) {
        Ok(path) => Ok(path.display().to_string()),
        Err(reason) => Err(trust::not_started(file, reason)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn not_elevated_any_program_goes() {
        assert_eq!(resolve("C:\\x.exe", false).as_deref(), Ok("C:\\x.exe"));
    }

    #[test]
    fn windows_own_cmd_is_admin_only_and_a_temp_file_is_not() {
        let system = dnnm_infrastructure::machine_path::system_folders().system;
        let cmd = resolve(&crate::environment::join(&system, "cmd.exe"), true);
        assert!(cmd.is_ok(), "{cmd:?}");
        let temp = std::env::temp_dir().join(format!("dnnm-terminal-trust-{}.exe", std::process::id()));
        std::fs::write(&temp, b"x").unwrap();
        let refused = resolve(&temp.to_string_lossy(), true);
        std::fs::remove_file(&temp).unwrap();
        assert!(refused.unwrap_err().starts_with("DNN Manager doesn't start "));
    }
}
