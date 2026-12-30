//! Which web server a site runs on: IIS, or oxiis - an experimental choice of New project, a site in a Docker container
//! of its own. The folder a site is served from says which: an oxiis site's files are in Docker's own storage, in a
//! volume DNN Manager named, so nothing has to remember it.

use std::path::{Path, PathBuf};

/// Where Windows shows the volumes of Docker Desktop (its WSL 2 engine).
pub const DOCKER_VOLUMES: &str = r"\\wsl.localhost\docker-desktop\mnt\docker-desktop-disk\data\docker\volumes";
/// What the volume and the container of an oxiis site are called, before the site's name.
pub const OXIIS_PREFIX: &str = "dnnmanager-oxiis-";
/// The port New project proposes for an oxiis site: IIS has port 80.
pub const OXIIS_FIRST_PORT: u16 = 8090;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WebServer {
    #[default]
    Iis,
    Oxiis,
}

impl WebServer {
    /// The server of the site served from `folder`.
    pub fn of_folder(folder: &Path) -> Self {
        if oxiis_volume(folder).is_some() { Self::Oxiis } else { Self::Iis }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Iis => "IIS",
            Self::Oxiis => "oxiis",
        }
    }
}

/// The container and the volume of the oxiis site `site`: both have this name.
pub fn oxiis_name(site: &str) -> String {
    format!("{OXIIS_PREFIX}{site}")
}

fn oxiis_storage(site: &str) -> String {
    format!(r"{DOCKER_VOLUMES}\{}\_data", oxiis_name(site))
}

/// The folder of the oxiis site `site`.
pub fn oxiis_site_folder(site: &str) -> PathBuf {
    PathBuf::from(format!(r"{}\site", oxiis_storage(site)))
}

/// The folder of its request logs; it is the only site of its server, so its number is 1.
pub fn oxiis_log_folder(site: &str) -> PathBuf {
    PathBuf::from(format!(r"{}\logs\LogFiles\W3SVC1", oxiis_storage(site)))
}

/// The Docker volume that holds `folder` - None unless it is exactly the folder of an oxiis site: what is deleted by
/// this answer is a whole volume.
pub fn oxiis_volume(folder: &Path) -> Option<String> {
    let folder = folder.to_str()?;
    let head = folder.get(..DOCKER_VOLUMES.len())?;
    if !head.eq_ignore_ascii_case(DOCKER_VOLUMES) {
        return None;
    }
    let volume =
        folder[DOCKER_VOLUMES.len()..].strip_prefix('\\')?.trim_end_matches('\\').strip_suffix(r"\_data\site")?;
    let site = volume.strip_prefix(OXIIS_PREFIX)?;
    let named = !site.is_empty() && site.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    named.then(|| volume.to_string())
}

/// Err for a site on oxiis: `what` ("Backups", "Clone") is there for IIS sites only as long as oxiis is experimental.
pub fn needs_iis(folder: &Path, what: &str) -> Result<(), String> {
    match WebServer::of_folder(folder) {
        WebServer::Iis => Ok(()),
        WebServer::Oxiis => Err(iis_only(what)),
    }
}

/// Why an action that is for IIS sites only is off for the site in `folder`; None for a site on IIS.
pub fn iis_only_reason(folder: &Path) -> Option<&'static str> {
    (WebServer::of_folder(folder) == WebServer::Oxiis)
        .then_some("Only for sites on IIS - this site runs on oxiis, which is experimental")
}

pub fn iis_only(what: &str) -> String {
    format!("{what}: only for sites on IIS. This site runs on oxiis, which is experimental.")
}

/// Why the connection can't be a site's on oxiis, or None: its container has no Windows account to sign in with, no
/// LocalDB, and no SQL Server Browser to find a named instance by.
pub fn oxiis_database_problem(local_db: bool, windows_authentication: bool, server: &str) -> Option<String> {
    if local_db {
        Some("A site on oxiis can't use LocalDB. Choose the SQL container or a SQL Server.".into())
    } else if windows_authentication {
        Some("A site on oxiis can't use Windows authentication. Choose SQL Server authentication.".into())
    } else if server.contains('\\') && !server.contains(',') {
        Some(r"A site on oxiis needs the port of a named instance: .\SQLEXPRESS,1433.".into())
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_folder_says_which_server() {
        assert_eq!(WebServer::of_folder(&oxiis_site_folder("shop")), WebServer::Oxiis);
        assert_eq!(oxiis_volume(&oxiis_site_folder("my.shop-2")).as_deref(), Some("dnnmanager-oxiis-my.shop-2"));
        assert_eq!(WebServer::of_folder(Path::new(r"C:\DNN\shop")), WebServer::Iis);
        assert_eq!(WebServer::of_folder(Path::new("")), WebServer::Iis);
        assert_eq!(
            WebServer::of_folder(Path::new("ééééééééééééééééééééééééééééééééééééééééééééééééé")),
            WebServer::Iis
        );
    }

    #[test]
    fn only_a_volume_of_dnn_managers_own_is_ever_named() {
        for folder in [
            format!(r"{DOCKER_VOLUMES}\dnn_sqlserver_data\_data\site"),
            format!(r"{DOCKER_VOLUMES}\{OXIIS_PREFIX}\_data\site"),
            format!(r"{DOCKER_VOLUMES}\{OXIIS_PREFIX}shop\_data"),
            format!(r"{DOCKER_VOLUMES}\{OXIIS_PREFIX}shop\_data\site\bin"),
            format!(r"{DOCKER_VOLUMES}\{OXIIS_PREFIX}a\..\other\_data\site"),
            DOCKER_VOLUMES.to_string(),
        ] {
            assert_eq!(oxiis_volume(Path::new(&folder)), None, "{folder}");
        }
    }

    #[test]
    fn what_oxiis_cant_do_is_said() {
        assert!(needs_iis(Path::new(r"C:\DNN\shop"), "Clone").is_ok());
        assert!(
            needs_iis(&oxiis_site_folder("shop"), "Clone").unwrap_err().starts_with("Clone: only for sites on IIS")
        );
        assert!(oxiis_database_problem(true, true, "").unwrap().contains("LocalDB"));
        assert!(oxiis_database_problem(false, true, "localhost").unwrap().contains("Windows authentication"));
        assert!(oxiis_database_problem(false, false, r".\SQLEXPRESS").unwrap().contains("port"));
        assert_eq!(oxiis_database_problem(false, false, r".\SQLEXPRESS,1433"), None);
        assert_eq!(oxiis_database_problem(false, false, "localhost,1433"), None);
    }
}
