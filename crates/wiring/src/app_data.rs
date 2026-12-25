//! DNN Manager's own data joined to the system: its folder (`Documents\DnnManager`) and `dnnmanager.db` for Clean up
//! data and the resets, the OS's password store and the sign-in task for Settings. The order of a reset and what it
//! says are `dnnm_application::use_cases::app_data`'s.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use dnnm_application::use_cases::app_data::{self as use_case, AppData, SecretStore, SignInTask};
use dnnm_infrastructure::app_db::{AppDatabase, OwnTable};
use dnnm_system::files::safe_path::{has_link, is_link};
use dnnm_system::secrets::{SA_PASSWORD_KEY, decrypts, protect};

use crate::Services;

pub use dnnm_application::use_cases::app_data::{AppDataKind, CleanupResult};
pub use dnnm_infrastructure::paths::app_data_directory;

const OLD_SETTINGS_FILE_NAMES: [&str; 4] =
    ["settings.json", "settings.json.bak", "appsettings.json", "docker-compose.yml"];

/// The scheduled task of `dnnm_system::startup`.
pub struct SystemSignIn;

impl SignInTask for SystemSignIn {
    fn target(&self) -> Option<PathBuf> {
        dnnm_system::startup::get_target()
    }

    fn refusal(&self, exe: &Path) -> Option<String> {
        dnnm_system::startup::refusal(exe)
    }

    fn enable(&self, exe: &Path) -> Result<(), String> {
        dnnm_system::startup::enable(exe)
    }

    fn disable(&self) -> Result<(), String> {
        dnnm_system::startup::disable()
    }
}

/// Removes the sign-in task when it starts a DNN Manager that programs without administrator rights can change: it would
/// run with those rights, without asking. The reason to show, or None when there was nothing to remove.
pub fn remove_unsafe_sign_in_task() -> Option<String> {
    dnnm_system::startup::remove_if_unsafe()
}

/// The password store and the sign-in task of the stand-in IIS: in memory, so trying Settings changes neither.
#[derive(Default)]
pub struct StandInSystem {
    secrets: Mutex<BTreeMap<String, String>>,
    program: Mutex<Option<PathBuf>>,
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

impl SecretStore for StandInSystem {
    fn read(&self, name: &str) -> Option<String> {
        locked(&self.secrets).get(name).cloned()
    }

    fn write(&self, name: &str, secret: &str) -> Result<(), String> {
        locked(&self.secrets).insert(name.into(), secret.into());
        Ok(())
    }

    fn delete(&self, name: &str) -> Result<(), String> {
        locked(&self.secrets).remove(name);
        Ok(())
    }
}

impl SignInTask for StandInSystem {
    fn target(&self) -> Option<PathBuf> {
        locked(&self.program).clone()
    }

    fn refusal(&self, _: &Path) -> Option<String> {
        None
    }

    fn enable(&self, exe: &Path) -> Result<(), String> {
        *locked(&self.program) = Some(exe.to_path_buf());
        Ok(())
    }

    fn disable(&self) -> Result<(), String> {
        *locked(&self.program) = None;
        Ok(())
    }
}

/// Troubleshoot's Reset settings, with this user's password store and sign-in task. Not on the UI thread.
pub fn reset_settings(services: &Services) -> Result<Vec<String>, String> {
    let data = AppDataCleaner::for_current_user(&services.db);
    use_case::reset_settings(&data, &crate::setup_project::new_sql_password(), &*services.secrets, &*services.sign_in)
}

/// Troubleshoot's Reset to factory defaults, all but the restart. Not on the UI thread.
pub fn factory_reset(services: &Services) -> Result<Vec<String>, String> {
    let data = AppDataCleaner::for_current_user(&services.db);
    use_case::factory_reset(&data, &crate::setup_project::new_sql_password(), &*services.secrets, &*services.sign_in)
}

/// Measures and deletes DNN Manager's own data in `root` (`Documents\DnnManager`) and its database - never a
/// project's folder, IIS site or database, never through a link or junction.
#[derive(Debug, Clone)]
pub struct AppDataCleaner {
    root: PathBuf,
    database: AppDatabase,
}

impl AppDataCleaner {
    pub fn new(root: impl Into<PathBuf>, database: AppDatabase) -> Self {
        Self { root: root.into(), database }
    }

    /// The user's own: `Documents\DnnManager` and its `dnnmanager.db`.
    pub fn for_current_user(database: &AppDatabase) -> Self {
        Self::new(app_data_directory(), database.clone())
    }

    fn dir(&self, name: &str) -> PathBuf {
        self.root.join(name)
    }

    /// There, and neither it nor a folder on the way from the root a link.
    fn usable(&self, folder: &Path) -> bool {
        folder.is_dir() && !has_link(&self.root, folder, None)
    }

    /// Every file in `folder`, hidden and system ones too - never through a link or junction.
    fn all_files(&self, folder: &Path) -> Vec<PathBuf> {
        let mut files = Vec::new();
        if self.usable(folder) {
            walk(folder, &mut files);
        }
        files
    }

    fn safe_folders(folder: &Path) -> Vec<PathBuf> {
        std::fs::read_dir(folder)
            .map(|entries| entries.flatten().map(|e| e.path()).filter(|p| p.is_dir() && !is_link(p)).collect())
            .unwrap_or_default()
    }

    fn old_settings_files(&self) -> Vec<PathBuf> {
        let mut files = Vec::new();
        if !self.usable(&self.root) {
            return files;
        }
        for path in top_level_files(&self.root) {
            let name = path.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
            let damaged = name.starts_with("dnnmanager.damaged-")
                && [".db", ".db-wal", ".db-shm", ".db-journal"].iter().any(|e| name.ends_with(e));
            if OLD_SETTINGS_FILE_NAMES.contains(&name.as_str()) || damaged {
                files.push(path);
            }
        }
        let state = self.dir("state");
        if self.usable(&state) {
            files.extend(
                top_level_files(&state)
                    .into_iter()
                    .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("json"))),
            );
        }
        files
    }

    fn files(&self, kind: AppDataKind) -> Vec<PathBuf> {
        match kind {
            AppDataKind::Logs => self.all_files(&self.dir("logs")),
            AppDataKind::DnnPackages => self.all_files(&self.dir("packages")),
            AppDataKind::ProjectBackups | AppDataKind::Deployments => {
                let top = self.dir(if kind == AppDataKind::ProjectBackups { "backups" } else { "deployments" });
                if !self.usable(&top) {
                    return Vec::new();
                }
                Self::safe_folders(&top).iter().flat_map(|d| self.all_files(d)).collect()
            }
            AppDataKind::OldSettingsFiles => self.old_settings_files(),
            AppDataKind::KeepWarmChoices => Vec::new(),
        }
    }

    /// The table a kind has in the database.
    fn table(kind: AppDataKind) -> Option<OwnTable> {
        match kind {
            AppDataKind::KeepWarmChoices => Some(OwnTable::KeepWarm),
            AppDataKind::DnnPackages => Some(OwnTable::DnnReleases),
            _ => None,
        }
    }

    /// The folders deleted too once `kind` leaves them empty.
    fn emptied_folders(&self, kind: AppDataKind) -> Vec<PathBuf> {
        let usable = |name: &str| Some(self.dir(name)).filter(|d| self.usable(d));
        match kind {
            AppDataKind::DnnPackages => usable("packages").into_iter().collect(),
            AppDataKind::ProjectBackups => usable("backups").map(|d| Self::safe_folders(&d)).unwrap_or_default(),
            AppDataKind::Deployments => usable("deployments").map(|d| Self::safe_folders(&d)).unwrap_or_default(),
            AppDataKind::OldSettingsFiles => usable("state").into_iter().collect(),
            AppDataKind::Logs | AppDataKind::KeepWarmChoices => Vec::new(),
        }
    }
}

impl AppData for AppDataCleaner {
    fn root(&self) -> &Path {
        &self.root
    }

    fn measure(&self, kind: AppDataKind) -> u64 {
        let files: u64 = self.files(kind).iter().map(|f| length(f)).sum();
        let rows = Self::table(kind)
            .filter(|_| self.database.path().is_file())
            .and_then(|table| self.database.table_bytes(table).ok())
            .unwrap_or(0);
        files + rows
    }

    /// Deletes `kind`, then the folders it leaves empty.
    fn clean(&self, kind: AppDataKind) -> CleanupResult {
        let mut result = delete_files(&self.files(kind));
        for folder in self.emptied_folders(kind) {
            delete_empty_folders(&folder);
        }
        if let Some(table) = Self::table(kind) {
            match self.database.clear_table(table) {
                Ok(size) => result.freed += size,
                Err(_) => result.skipped += 1,
            }
        }
        result
    }

    /// Every row goes but the version and the container's sa password - the container was made with it. When this
    /// account can't decrypt it, the new one is kept, encrypted; when it can't be encrypted (no keyring service on a
    /// Linux), there is none.
    fn reset_settings(&self, new_sa_password: &str) -> Result<(), String> {
        self.database
            .reset_settings(SA_PASSWORD_KEY, |kept| sa_password(kept, decrypts, || protect(new_sa_password).ok()))
    }

    fn forget_workspace(&self) -> Result<(), String> {
        self.database.clear_state()
    }
}

/// The container's stored sa password when this account can decrypt it, else the `new` one.
fn sa_password(
    kept: Option<String>,
    decrypts: impl Fn(&str) -> bool,
    new: impl Fn() -> Option<String>,
) -> Option<String> {
    kept.filter(|kept| !kept.is_empty() && decrypts(kept)).or_else(new)
}

fn walk(folder: &Path, files: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(folder) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if is_link(&path) {
            continue;
        }
        match entry.file_type() {
            Ok(t) if t.is_dir() => walk(&path, files),
            Ok(t) if t.is_file() => files.push(path),
            _ => {}
        }
    }
}

fn top_level_files(folder: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(folder)
        .map(|entries| {
            entries
                .flatten()
                .map(|e| e.path())
                .filter(|p| !is_link(p) && std::fs::symlink_metadata(p).is_ok_and(|m| m.is_file()))
                .collect()
        })
        .unwrap_or_default()
}

fn length(file: &Path) -> u64 {
    std::fs::metadata(file).map(|m| m.len()).unwrap_or(0)
}

fn delete_files(files: &[PathBuf]) -> CleanupResult {
    let mut result = CleanupResult::default();
    for file in files {
        let size = length(file);
        // A read-only file would refuse.
        if let Ok(meta) = std::fs::metadata(file) {
            let mut permissions = meta.permissions();
            #[allow(clippy::permissions_set_readonly_false)]
            permissions.set_readonly(false);
            let _ = std::fs::set_permissions(file, permissions);
        }
        match std::fs::remove_file(file) {
            Ok(()) => result.freed += size,
            Err(_) => result.skipped += 1,
        }
    }
    result
}

/// Removes the empty folders inside `folder`, and it too when it is left empty - never through a link.
fn delete_empty_folders(folder: &Path) {
    if !folder.is_dir() || is_link(folder) {
        return;
    }
    for child in AppDataCleaner::safe_folders(folder) {
        delete_empty_folders(&child);
    }
    // In use (Explorer has it open): an empty folder costs nothing.
    if std::fs::read_dir(folder).is_ok_and(|mut e| e.next().is_none()) {
        let _ = std::fs::remove_dir(folder);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: &Path, bytes: usize) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, vec![b'x'; bytes]).unwrap();
    }

    fn setup() -> (tempfile::TempDir, AppDataCleaner) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("DnnManager");
        let db = AppDatabase::new(root.join("dnnmanager.db"));
        db.set_keep_warm("abcd", true).unwrap();
        write(&root.join("logs/2026-11-16.log"), 100);
        write(&root.join("packages/dnnsoftware.Dnn.Platform/DNN_10.zip"), 1000);
        write(&root.join("backups/site1/site1_20200101_120000/site1.zip"), 50);
        write(&root.join("deployments/site1_20200101_120000/site1.bacpac"), 70);
        write(&root.join("settings.json"), 10);
        write(&root.join("dnnmanager.damaged-1.db"), 5);
        write(&root.join("state/forms.json"), 3);
        write(&root.join("keep.txt"), 1);
        (dir, AppDataCleaner::new(root, db))
    }

    #[test]
    fn measures_files_and_table_rows() {
        let (_dir, cleaner) = setup();
        assert_eq!(cleaner.measure(AppDataKind::Logs), 100);
        assert_eq!(cleaner.measure(AppDataKind::DnnPackages), 1000);
        assert_eq!(cleaner.measure(AppDataKind::ProjectBackups), 50);
        assert_eq!(cleaner.measure(AppDataKind::Deployments), 70);
        assert_eq!(cleaner.measure(AppDataKind::OldSettingsFiles), 18);
        assert_eq!(cleaner.measure(AppDataKind::KeepWarmChoices), 4);
    }

    #[test]
    fn cleans_only_its_own_kind_and_the_folders_left_empty() {
        let (_dir, cleaner) = setup();
        let root = cleaner.root.clone();
        assert_eq!(cleaner.clean(AppDataKind::ProjectBackups), CleanupResult { freed: 50, skipped: 0 });
        assert!(!root.join("backups/site1").exists());
        assert!(root.join("backups").is_dir(), "the backups folder itself stays");
        assert_eq!(cleaner.clean(AppDataKind::OldSettingsFiles).freed, 18);
        assert!(root.join("keep.txt").is_file() && root.join("dnnmanager.db").is_file());
        assert_eq!(cleaner.clean(AppDataKind::KeepWarmChoices), CleanupResult { freed: 4, skipped: 0 });
        assert_eq!(cleaner.measure(AppDataKind::KeepWarmChoices), 0);
        assert!(root.join("logs/2026-11-16.log").is_file());
        assert_eq!(cleaner.clean(AppDataKind::DnnPackages).freed, 1000);
        assert!(!root.join("packages").exists());
    }

    #[test]
    fn a_read_only_file_goes_too_and_forgetting_the_workspace_keeps_the_settings() {
        use dnnm_application::settings::{Settings, SettingsStore};
        use dnnm_application::state::StateStore;
        let (_dir, cleaner) = setup();
        let log = cleaner.root.join("logs/2026-11-16.log");
        let mut permissions = std::fs::metadata(&log).unwrap().permissions();
        permissions.set_readonly(true);
        std::fs::set_permissions(&log, permissions).unwrap();
        assert_eq!(cleaner.clean(AppDataKind::Logs), CleanupResult { freed: 100, skipped: 0 });

        let mut settings = Settings::default();
        settings.set("projects.sitePort", "8080");
        cleaner.database.save(&Settings::default(), &settings).unwrap();
        cleaner.database.set_state("window", "width", "900").unwrap();
        cleaner.forget_workspace().unwrap();
        assert_eq!(cleaner.database.state("window", "width").unwrap(), None);
        assert_eq!(cleaner.database.load().unwrap().get("projects.sitePort"), Some("8080"));
    }

    #[test]
    fn a_reset_keeps_the_containers_password_unless_this_account_cant_read_it() {
        let decrypts = |value: &str| !value.contains('!');
        let new = || Some("enc:new".to_string());
        assert_eq!(sa_password(Some("enc:old".into()), decrypts, new), Some("enc:old".into()));
        assert_eq!(sa_password(Some("enc:other-account!".into()), decrypts, new), Some("enc:new".into()));
        assert_eq!(sa_password(Some(String::new()), |_| true, new), Some("enc:new".into()));
        assert_eq!(sa_password(None, decrypts, || None), None, "nothing can encrypt it: reset without one");
    }
}
