//! Rename project joined to IIS, SQL Server, web.config, the projects folder and `dnnmanager.db`, with the texts the
//! app offers it with.
//!
//! Also what Edit host names shares: the site's database through `dnnm-sql` and web.config ([`SqlSiteDatabases`]),
//! with Change connection's `database_of`, `to_sql` and `write_site_sql_server`.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use dnnm_application::iis::IisBinding;
use dnnm_application::operation::{CancelToken, Operation};
use dnnm_application::use_cases::database_connection::{DatabaseConnection, DatabaseKind};
use dnnm_application::use_cases::rename_project::{
    self as use_case, KeepWarmTable, ProjectFolders, RenameDeps, RenameDialogFacts, RenameProjectRequest, SiteDatabases,
};
use dnnm_application::web_server::{WebServer, needs_iis};
use dnnm_infrastructure::app_db::ProjectTable;
use dnnm_keepwarm::KeepWarmRecords;
use dnnm_sql::connection_strings;
use dnnm_sql::provisioner::DatabaseProvisioner;

use crate::Services;
use crate::backups::SqlSettings;
use crate::change_database_connection::{to_sql, write_site_sql_server};

/// The command palette's entry.
pub const COMMAND_ID: &str = "project.rename";
pub const COMMAND: &str = "Rename project…";
pub const COMMAND_KEYWORDS: &str = "name folder iis site app pool";
/// The project's menu.
pub const MENU_ITEM: &str = "Rename…";
/// The Details' General tab.
pub const BUTTON: &str = "Rename…";
pub const BUTTON_TOOLTIP: &str =
    "Rename the project: its folder, IIS site and app pool - and its host name and database if you like";

/// The operation's title.
pub fn title(name: &str, new_name: &str) -> String {
    format!("Rename '{name}' → '{new_name}'")
}

/// The toast once it is done.
pub fn done_toast(name: &str, new_name: &str) -> String {
    format!("'{name}' is '{new_name}' now.")
}

/// `ProjectEdits.CanEdit`: not while another operation runs, and only for a site on IIS whose folder is there - for Rename,
/// Edit host names and Edit app pool alike. Reads the disk: call it where a folder check is fine (a menu opening).
pub fn can_edit(busy: bool, folder: &Path) -> bool {
    !busy && WebServer::of_folder(folder) == WebServer::Iis && folder.is_dir()
}

/// The host name suffix of Settings → Projects (`AppOptions.HostnameSuffix`).
pub(crate) fn hostname_suffix(services: &Services) -> String {
    services.settings.get("projects.hostnameSuffix").unwrap_or("dnndev.me").to_string()
}

/// What the Rename dialog shows for the project `name` serving `directory` with `bindings` (`ProjectEdits.Rename`).
/// Reads IIS and the site's web.config: call it off the UI thread.
pub fn dialog_facts(services: &Services, name: &str, directory: &Path, bindings: &[IisBinding]) -> RenameDialogFacts {
    let sites = services.iis.site_states().into_keys().collect();
    let database = SqlSiteDatabases::new(services).database_of(directory);
    RenameDialogFacts::new(name, sites, bindings, &hostname_suffix(services), database.as_ref())
}

/// Runs Rename project.
pub fn rename_project(services: &Services, request: RenameProjectRequest, op: &mut Operation) -> Result<(), String> {
    needs_iis(&request.directory, "Rename")?;
    let deps = RenameDeps {
        iis: services.iis.clone(),
        folders: Arc::new(FileProjectFolders { base: PathBuf::from(services.settings.base_directory()) }),
        databases: Arc::new(SqlSiteDatabases::new(services)),
        records: Arc::new(ProjectTable(services.db.clone())),
        keep_warm: Arc::new(KeepWarm(KeepWarmRecords::new(services.db.path()))),
        hostname_suffix: hostname_suffix(services),
    };
    use_case::rename_project(&deps, &request, op)
}

/// The projects folder of the settings (`FileSystemProjectRepository`).
struct FileProjectFolders {
    base: PathBuf,
}

impl ProjectFolders for FileProjectFolders {
    fn project_directory(&self, name: &str) -> PathBuf {
        self.base.join(name)
    }

    fn exists(&self, folder: &Path) -> bool {
        folder.is_dir()
    }

    fn move_folder(&self, from: &Path, to: &Path) -> Result<(), String> {
        // Directory.Move: refused when `to` exists; a link at `from` is moved as the link, never followed.
        if std::fs::symlink_metadata(to).is_ok() {
            return Err(format!("{} exists already.", to.display()));
        }
        std::fs::rename(from, to).map_err(|e| e.to_string())
    }
}

/// The `keep_warm` table.
struct KeepWarm(KeepWarmRecords);

impl KeepWarmTable for KeepWarm {
    fn find(&self, site: &str) -> Option<String> {
        self.0.find(site)
    }

    fn save(&self, site: &str) {
        self.0.save(site, true);
    }

    fn remove(&self, site: &str) {
        self.0.remove(site);
    }
}

/// A site's database through `dnnm-sql`, and web.config written as the site reads it.
pub(crate) struct SqlSiteDatabases(SqlSettings);

impl SqlSiteDatabases {
    pub(crate) fn new(services: &Services) -> Self {
        Self(SqlSettings::new(services))
    }

    /// `database` as who may rename it: in the container its user - the site's own login only owns the database, and
    /// SQL Server lets no such login rename one. Without the sa password the site's login is tried.
    fn as_admin(&self, database: &DatabaseConnection) -> dnnm_sql::DatabaseConnection {
        let mut connection = to_sql(database);
        if database.kind == DatabaseKind::Container
            && let Ok(login) = self.0.container_login(&database.database)
        {
            connection.authentication = dnnm_sql::SqlAuthentication::Sql;
            connection.user = login.user;
            connection.password = login.password;
        }
        connection
    }
}

impl SiteDatabases for SqlSiteDatabases {
    fn database_of(&self, directory: &Path) -> Option<DatabaseConnection> {
        self.0.database_of(directory)
    }

    fn exists(&self, database: &DatabaseConnection, cancel: &CancelToken) -> Result<bool, String> {
        DatabaseProvisioner.database_exists(&self.as_admin(database), Some(cancel))
    }

    fn rename(&self, database: &DatabaseConnection, new_name: &str, cancel: &CancelToken) -> Result<(), String> {
        DatabaseProvisioner.rename_database(&self.as_admin(database), new_name, Some(cancel))
    }

    fn write_connection(&self, web_config: &Path, database: &DatabaseConnection) -> Result<(), String> {
        write_site_sql_server(web_config, &connection_strings::for_site(&to_sql(database)))
    }

    fn grant_site_access(
        &self,
        database: &DatabaseConnection,
        login: &str,
        cancel: &CancelToken,
    ) -> Result<(), String> {
        DatabaseProvisioner.grant_site_access(&to_sql(database), login, Some(cancel))
    }

    fn update_portal_aliases(
        &self,
        database: &DatabaseConnection,
        site_directory: &Path,
        renamed: &[(String, String)],
        added: &[String],
        cancel: &CancelToken,
    ) -> Result<i64, String> {
        DatabaseProvisioner.update_portal_aliases(&to_sql(database), site_directory, renamed, added, Some(cancel))
    }

    fn may_sign_in_as_user(&self, server: &str) -> bool {
        dnnm_sql::address::may_sign_in_as_user(server, &self.0.database_server())
    }

    fn sign_in_question(&self, server: &str, why: &str) -> String {
        dnnm_sql::address::sign_in_question(server, why)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_containers_database_is_renamed_as_its_user_and_another_servers_as_the_site() {
        let mut settings = dnnm_application::settings::Settings::default();
        settings.set("sqlServer.saPassword", "Sa_1");
        let docker =
            dnnm_sql::DockerOptions { sql_user: "sa".into(), sa_password: "Sa_1".into(), ..Default::default() };
        let mut databases = SqlSiteDatabases(SqlSettings { docker: Ok(docker), settings });
        let of = |kind| {
            DatabaseConnection::new(
                kind,
                "localhost,1433",
                "shop",
                dnnm_application::use_cases::database_connection::SqlAuthentication::Sql,
            )
            .with_login("dnn_shop", "own")
        };
        let who = |d: &SqlSiteDatabases, kind| {
            let c = d.as_admin(&of(kind));
            (c.user, c.password)
        };
        assert_eq!(who(&databases, DatabaseKind::Container), ("sa".into(), "Sa_1".into()));
        assert_eq!(who(&databases, DatabaseKind::SqlServer), ("dnn_shop".into(), "own".into()));
        databases.0.docker = Err("no password".into());
        assert_eq!(who(&databases, DatabaseKind::Container), ("dnn_shop".into(), "own".into()));
    }

    #[test]
    fn folders_move_but_never_onto_one_that_is_there() {
        let dir = tempfile::tempdir().unwrap();
        let folders = FileProjectFolders { base: dir.path().to_path_buf() };
        let (a, b) = (folders.project_directory("a"), folders.project_directory("b"));
        std::fs::create_dir(&a).unwrap();
        std::fs::create_dir(&b).unwrap();
        assert!(folders.move_folder(&a, &b).unwrap_err().ends_with("exists already."));
        std::fs::remove_dir(&b).unwrap();
        folders.move_folder(&a, &b).unwrap();
        assert!(folders.exists(&b) && !folders.exists(&a));
    }

    #[test]
    fn texts() {
        assert_eq!(title("shop", "store"), "Rename 'shop' → 'store'");
        assert_eq!(done_toast("shop", "store"), "'shop' is 'store' now.");
        assert!(!can_edit(true, Path::new(".")));
        assert!(can_edit(false, &std::env::temp_dir()));
        assert!(!can_edit(false, &dnnm_application::web_server::oxiis_site_folder("shop")), "IIS only");
    }
}
