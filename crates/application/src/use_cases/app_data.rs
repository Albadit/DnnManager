//! DNN Manager's own data (Settings and Troubleshoot): what Clean up data can delete, resetting the settings, and the
//! factory reset - which part goes first, and what is said about the parts that couldn't be done. The files, the
//! database, the passwords and the sign-in task are behind the traits; nothing here touches a project's IIS site,
//! folder or database.

use std::path::{Path, PathBuf};

use crate::project::view::byte_size;

/// The saved secrets' names in the OS's store - fixed: a saved password is found by its name.
pub mod secret_names {
    /// The host password new projects start with.
    pub const DEFAULT_HOST_PASSWORD: &str = "dnn-defaults/host-password";
    /// The password of the SQL Server login new projects use (Settings → Database server, SQL Server authentication).
    pub const DATABASE_SERVER_PASSWORD: &str = "database-server/password";
}

/// The OS's store for passwords (Credential Manager, Keychain, Secret Service).
pub trait SecretStore: Send + Sync {
    fn read(&self, name: &str) -> Option<String>;
    fn write(&self, name: &str, secret: &str) -> Result<(), String>;
    fn delete(&self, name: &str) -> Result<(), String>;
}

/// Starting DNN Manager at sign-in - the scheduled task (`StartupTask`).
pub trait SignInTask: Send + Sync {
    /// The program the task starts; None when there is no task.
    fn target(&self) -> Option<PathBuf>;
    /// Why the task can't start `exe` (installed for this user only); None when it can.
    fn refusal(&self, exe: &Path) -> Option<String>;
    fn enable(&self, exe: &Path) -> Result<(), String>;
    fn disable(&self) -> Result<(), String>;
}

/// What Clean up data can delete from `Documents\DnnManager` (`AppDataKind`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppDataKind {
    /// The activity log files (`logs\`).
    Logs,
    /// Kept DNN install packages (`packages\`), and the DNN versions saved with them (`dnn_releases`).
    DnnPackages,
    /// Project backups (`backups\<project>\`).
    ProjectBackups,
    /// Packages made by Export for deployment (`deployments\`).
    Deployments,
    /// Which sites are kept warm (`keep_warm`) - for a factory reset.
    KeepWarmChoices,
    /// What versions before 1.8 left: their settings files, the old workspace, damaged databases put aside.
    OldSettingsFiles,
}

/// What a clean-up freed, and how many files it couldn't delete (in use, or not allowed).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CleanupResult {
    pub freed: u64,
    pub skipped: usize,
}

/// DNN Manager's own folder and database.
pub trait AppData: Send + Sync {
    /// The folder, as Clean up data's question names it.
    fn root(&self) -> &Path;
    /// How much `kind` takes now, in bytes.
    fn measure(&self, kind: AppDataKind) -> u64;
    fn clean(&self, kind: AppDataKind) -> CleanupResult;
    /// Every setting back to its default; the container's sa password stays, or becomes `new_sa_password` when this
    /// account can't read it.
    fn reset_settings(&self, new_sa_password: &str) -> Result<(), String>;
    /// The remembered window, page and unsaved form values.
    fn forget_workspace(&self) -> Result<(), String>;
}

/// How something went, for a toast or an error dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Notice {
    Success,
    Warning,
    Error,
}

/// Removes the saved passwords and starting at sign-in (`ForgetSecretsAndStartAsync`) - what went wrong, if anything.
pub fn forget_secrets_and_start(secrets: &dyn SecretStore, sign_in: &dyn SignInTask) -> Vec<String> {
    let mut problems = Vec::new();
    for name in [secret_names::DEFAULT_HOST_PASSWORD, secret_names::DATABASE_SERVER_PASSWORD] {
        if let Err(e) = secrets.delete(name) {
            problems.push(e);
        }
    }
    if sign_in.target().is_some()
        && let Err(e) = sign_in.disable()
    {
        problems.push(format!("Starting at sign-in: {e}"));
    }
    problems
}

/// Reset settings (`ResetSettings_Click`): Err when the settings couldn't be reset - nothing else is removed then -
/// else what couldn't be removed with them.
pub fn reset_settings(
    data: &dyn AppData,
    new_sa_password: &str,
    secrets: &dyn SecretStore,
    sign_in: &dyn SignInTask,
) -> Result<Vec<String>, String> {
    data.reset_settings(new_sa_password).map_err(|e| format!("The settings could not be reset: {e}"))?;
    Ok(forget_secrets_and_start(secrets, sign_in))
}

/// Reset to factory defaults, all but the restart (`Reset_Click`): [`reset_settings`], then the logs, kept packages,
/// keep warm's sites, old settings files and the workspace.
pub fn factory_reset(
    data: &dyn AppData,
    new_sa_password: &str,
    secrets: &dyn SecretStore,
    sign_in: &dyn SignInTask,
) -> Result<Vec<String>, String> {
    let mut problems = reset_settings(data, new_sa_password, secrets, sign_in)?;
    for kind in
        [AppDataKind::Logs, AppDataKind::DnnPackages, AppDataKind::KeepWarmChoices, AppDataKind::OldSettingsFiles]
    {
        data.clean(kind);
    }
    if let Err(e) = data.forget_workspace() {
        problems.push(format!("The remembered workspace: {e}"));
    }
    Ok(problems)
}

/// The text of an error dialog for what a reset couldn't do: "<intro>\n\n• a\n• b".
pub fn problems_text(intro: &str, problems: &[String]) -> String {
    let list: Vec<String> = problems.iter().map(|p| format!("• {p}")).collect();
    format!("{intro}\n\n{}", list.join("\n"))
}

/// What Reset settings says when done: a toast, or the error dialog's text.
pub fn reset_settings_outcome(problems: &[String]) -> (Notice, String) {
    if problems.is_empty() {
        (Notice::Success, "The settings are back to their defaults.".into())
    } else {
        (Notice::Error, problems_text("The settings are reset, except:", problems))
    }
}

/// What Clean up data says when done.
pub fn cleanup_outcome(results: &[CleanupResult]) -> (Notice, String) {
    let freed = byte_size(results.iter().map(|r| r.freed).sum::<u64>() as f64);
    let skipped: usize = results.iter().map(|r| r.skipped).sum();
    if skipped == 0 {
        (Notice::Success, format!("Cleaned up {freed}."))
    } else {
        (Notice::Warning, format!("Cleaned up {freed} - {skipped} file(s) are in use and were left."))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[derive(Default)]
    struct Data {
        calls: Mutex<Vec<String>>,
        refuses_reset: bool,
        refuses_workspace: bool,
    }

    impl AppData for Data {
        fn root(&self) -> &Path {
            Path::new("data")
        }
        fn measure(&self, _: AppDataKind) -> u64 {
            0
        }
        fn clean(&self, kind: AppDataKind) -> CleanupResult {
            self.calls.lock().unwrap().push(format!("{kind:?}"));
            CleanupResult::default()
        }
        fn reset_settings(&self, _: &str) -> Result<(), String> {
            self.calls.lock().unwrap().push("settings".into());
            if self.refuses_reset { Err("locked".into()) } else { Ok(()) }
        }
        fn forget_workspace(&self) -> Result<(), String> {
            self.calls.lock().unwrap().push("workspace".into());
            if self.refuses_workspace { Err("locked".into()) } else { Ok(()) }
        }
    }

    #[derive(Default)]
    struct Secrets(Mutex<Vec<String>>);
    impl SecretStore for Secrets {
        fn read(&self, _: &str) -> Option<String> {
            None
        }
        fn write(&self, _: &str, _: &str) -> Result<(), String> {
            Ok(())
        }
        fn delete(&self, name: &str) -> Result<(), String> {
            self.0.lock().unwrap().push(name.into());
            if name == secret_names::DATABASE_SERVER_PASSWORD { Err("refused".into()) } else { Ok(()) }
        }
    }

    struct SignIn(bool);
    impl SignInTask for SignIn {
        fn target(&self) -> Option<PathBuf> {
            self.0.then(|| PathBuf::from("x.exe"))
        }
        fn refusal(&self, _: &Path) -> Option<String> {
            None
        }
        fn enable(&self, _: &Path) -> Result<(), String> {
            Ok(())
        }
        fn disable(&self) -> Result<(), String> {
            Err("Access is denied.".into())
        }
    }

    #[test]
    fn a_factory_reset_does_every_part_and_lists_what_it_couldnt() {
        let (data, secrets) = (Data { refuses_workspace: true, ..Default::default() }, Secrets::default());
        let problems = factory_reset(&data, "New-Sa-1", &secrets, &SignIn(true)).unwrap();
        assert_eq!(problems, ["refused", "Starting at sign-in: Access is denied.", "The remembered workspace: locked"]);
        assert_eq!(secrets.0.lock().unwrap().len(), 2);
        // The backups and deployment packages stay.
        assert_eq!(
            *data.calls.lock().unwrap(),
            ["settings", "Logs", "DnnPackages", "KeepWarmChoices", "OldSettingsFiles", "workspace"]
        );
        assert_eq!(
            problems_text("DNN Manager is reset, except:", &problems[..2]),
            "DNN Manager is reset, except:\n\n• refused\n• Starting at sign-in: Access is denied."
        );
    }

    #[test]
    fn nothing_is_removed_when_the_settings_cant_be_reset() {
        let (data, secrets) = (Data { refuses_reset: true, ..Default::default() }, Secrets::default());
        let e = factory_reset(&data, "New-Sa-1", &secrets, &SignIn(true)).unwrap_err();
        assert_eq!(e, "The settings could not be reset: locked");
        assert_eq!(*data.calls.lock().unwrap(), ["settings"]);
        assert!(secrets.0.lock().unwrap().is_empty());
    }

    #[test]
    fn no_sign_in_task_is_no_problem() {
        assert_eq!(forget_secrets_and_start(&Secrets::default(), &SignIn(false)), ["refused"]);
    }

    #[test]
    fn says_what_a_reset_or_a_clean_up_did() {
        assert_eq!(reset_settings_outcome(&[]).1, "The settings are back to their defaults.");
        assert_eq!(reset_settings_outcome(&["x".into()]).0, Notice::Error);
        assert_eq!(
            cleanup_outcome(&[CleanupResult { freed: 2048, skipped: 0 }]),
            (Notice::Success, "Cleaned up 2 KB.".to_string())
        );
        assert_eq!(
            cleanup_outcome(&[CleanupResult { freed: 0, skipped: 2 }]),
            (Notice::Warning, "Cleaned up 0 B - 2 file(s) are in use and were left.".to_string())
        );
    }
}
